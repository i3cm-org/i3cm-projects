//! Operations and hooks of the projects module, written against a small `Host` trait so that they
//! can be tested without the kernel. The component (`projects-ops`) implements `Host` on the
//! kernel's connection.
//!
//! Every operation first acts in the caller's identity and checks the caller's rights there. Only
//! then does it switch to the module's carrier `projects:system`, and only to create rooms, to move
//! items and to read what a check needs. Everything runs in one order: all or nothing.
//!
//! A right is checked by writing an attribute back with the value just read ("write probe"): the
//! kernel refuses the write when the caller lacks the right, and the whole order is rolled back.

use chrono::{Duration, NaiveDate};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, VecDeque};

#[cfg(test)]
mod tests;

pub const CARRIER: &str = "projects:system";
pub const PROJECT: &str = "projects:Project";
pub const STEP: &str = "projects:Step";
pub const DEPENDENCY: &str = "projects:Dependency";
const DOCUMENT: &str = "dms:Document";
const TASK: &str = "tasks:Task";
/// Explicit types an item may carry and still be moved into a project room.
const MOVABLE: [&str; 4] = ["dms:Document", "dms:Rendition", "tasks:Task", "tasks:Deadline"];
/// Most dependencies on one side of a step that a schedule check reads.
pub const MAX_DEPENDENCIES: usize = 500;
/// Most steps the cycle search visits.
pub const MAX_STEPS: usize = 1000;
const PAGE: u32 = 500;

/// What the operations need from the kernel. Every call is checked against the rights of the
/// handle's identity.
pub trait Host {
    /// One object: `room`, `types` (`[{type, implied}]`), `parts` (`[{type, attributes}]`),
    /// `references` (`{end: [id, …]}`, at most 100 per end) and `referencesTruncated`.
    fn get(&self, id: &str) -> Result<Value, String>;
    /// IDs at a reference end, from `offset`, at most `limit` (1 to 500).
    fn ends(&self, id: &str, end: &str, offset: u32, limit: u32) -> Result<Vec<String>, String>;
    /// Apply operations in the open order; returns `{local name: id}`.
    fn order(&self, ops: &Value) -> Result<Value, String>;
    /// The rooms of this module, `{name: id}`.
    fn rooms(&self) -> Result<Value, String>;
    /// A handle acting as the module's carrier.
    fn system(&self) -> Result<Box<dyn Host + '_>, String>;
}

/// A module error: JSON with `error_id`, `description`, `params` and `hint`.
pub fn error(id: &str, description: &str, params: Value, hint: &str) -> String {
    json!({ "error_id": id, "description": description, "params": params, "hint": hint }).to_string()
}

fn bad_params(param: &str, hint: &str) -> String {
    error("projects.bad_params", "a parameter is missing or has the wrong form", json!({ "param": param }), hint)
}

/// Whether a kernel error says the object does not exist (any more).
fn is_not_found(e: &str) -> bool {
    e.contains("\"object.not_found\"")
}

/// Run an operation or hook by name.
pub fn dispatch(host: &dyn Host, op: &str, params: &Value) -> Result<Value, String> {
    match op {
        "createProject" => create_project(host, params),
        "addStep" => add_step(host, params),
        "addDependency" => add_dependency(host, params),
        "removeStep" => remove_step(host, params),
        "removeProject" => remove_project(host, params),
        "fileItem" => file_item(host, params),
        "checkSchedule" => check_schedule_hook(host, params),
        "onStepDone" => on_step_done(host, params),
        "settleProject" => settle_project_hook(host, params),
        other => Err(error("projects.unknown_operation", "no such operation", json!({ "op": other }), "call one of the operations the module declares")),
    }
}

// ---------- reading object views ----------

fn attrs<'a>(view: &'a Value, t: &str) -> Option<&'a Map<String, Value>> {
    view["parts"].as_array()?.iter().find(|p| p["type"] == t)?["attributes"].as_object()
}

fn attr<'a>(view: &'a Value, t: &str, key: &str) -> Option<&'a Value> {
    attrs(view, t)?.get(key).filter(|v| !v.is_null())
}

fn attr_str<'a>(view: &'a Value, t: &str, key: &str) -> Option<&'a str> {
    attr(view, t, key)?.as_str()
}

fn date(view: &Value, key: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(attr_str(view, STEP, key)?, "%Y-%m-%d").ok()
}

/// All types the object carries, with or without the implied ones.
fn types(view: &Value, with_implied: bool) -> BTreeSet<String> {
    view["types"]
        .as_array()
        .map(|a| a.iter().filter(|t| with_implied || t["implied"] != true).filter_map(|t| t["type"].as_str().map(String::from)).collect())
        .unwrap_or_default()
}

fn carries(view: &Value, t: &str) -> bool {
    types(view, true).contains(t)
}

fn room_of(view: &Value) -> Option<String> {
    view["room"].as_str().map(String::from)
}

/// All IDs at a reference end, page by page.
fn all_ends(host: &dyn Host, id: &str, end: &str) -> Result<Vec<String>, String> {
    let mut out = vec![];
    loop {
        let page = host.ends(id, end, out.len() as u32, PAGE)?;
        let n = page.len();
        out.extend(page);
        if n < PAGE as usize {
            return Ok(out);
        }
    }
}

/// IDs at a reference end, at most `max`; more is an error with the given id.
fn ends_at_most(host: &dyn Host, id: &str, end: &str, max: usize, err: impl Fn() -> String) -> Result<Vec<String>, String> {
    let ids = host.ends(id, end, 0, max.min(PAGE as usize) as u32)?;
    if ids.len() == max && !host.ends(id, end, max as u32, 1)?.is_empty() {
        return Err(err());
    }
    Ok(ids)
}

/// The one ID at a reference end of a viewed object (`stepProject`, `room`, …).
fn one_ref(view: &Value, end: &str) -> Option<String> {
    view["references"][end].as_array()?.first()?.as_str().map(String::from)
}

fn param_str<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params[key].as_str().filter(|s| !s.trim().is_empty())
}

fn ids_param(params: &Value, key: &str) -> Result<Vec<String>, String> {
    match &params[key] {
        Value::Null => Ok(vec![]),
        Value::String(s) => Ok(vec![s.clone()]),
        Value::Array(a) => a.iter().map(|x| x.as_str().map(String::from).ok_or_else(|| bad_params(key, "give IDs of accounts or groups"))).collect(),
        _ => Err(bad_params(key, "give IDs of accounts or groups")),
    }
}

// ---------- write probe ----------

/// Check that the caller may write `id`'s part of type `t` by writing `key` back unchanged.
fn probe(host: &dyn Host, view: &Value, id: &str, t: &str, key: &str) -> Result<(), String> {
    let value = attr(view, t, key).cloned().ok_or_else(|| {
        error("projects.cannot_check", "the object has no value to check the right with", json!({ "id": id, "type": t, "attribute": key }), "the object must carry this attribute")
    })?;
    host.order(&json!([{ "op": "update", "id": id, "types": { t: { key: value } } }]))?;
    Ok(())
}

fn get_kind(host: &dyn Host, id: &str, t: &str, param: &str) -> Result<Value, String> {
    let view = host.get(id)?;
    if !carries(&view, t) {
        return Err(error("projects.wrong_type", "the object is not of the expected type", json!({ "param": param, "id": id, "type": t }), "pass the ID of an object of this type"));
    }
    Ok(view)
}

// ---------- schedule rules ----------

/// A step's own rules: start before finish, milestones on one day, progress 0 to 100.
fn check_own(step: &Value, id: &str) -> Result<(), String> {
    let (start, finish) = (date(step, "start"), date(step, "finish"));
    if let (Some(s), Some(f)) = (start, finish) {
        if s > f {
            return Err(violation(id, "order", None, None, "set the finish on or after the start"));
        }
        if attr(step, STEP, "milestone").and_then(Value::as_bool) == Some(true) && s != f {
            return Err(violation(id, "milestone", None, None, "a milestone starts and finishes on the same day"));
        }
    }
    if let Some(p) = attr(step, STEP, "progress").and_then(Value::as_i64) {
        if !(0..=100).contains(&p) {
            return Err(violation(id, "progress", None, None, "give the progress in percent, from 0 to 100"));
        }
    }
    Ok(())
}

fn violation(step: &str, rule: &str, dependency: Option<&str>, earliest: Option<NaiveDate>, hint: &str) -> String {
    let mut p = json!({ "step": step, "rule": rule });
    if let Some(d) = dependency {
        p["dependency"] = json!(d);
    }
    if let Some(e) = earliest {
        p["earliestStart"] = json!(e.format("%Y-%m-%d").to_string());
    }
    error("projects.schedule_violated", "the step's dates break a scheduling rule", p, hint)
}

fn cancelled(step: &Value) -> bool {
    attr_str(step, STEP, "status") == Some("cancelled")
}

/// The earliest start of a successor: the day after the predecessor finishes, plus the lag.
fn earliest_start(pred: &Value, lag: i64) -> Option<NaiveDate> {
    Some(date(pred, "finish")? + Duration::days(1 + lag))
}

/// Check one dependency between two step views (cancelled steps do not count).
fn check_pair(pred: &Value, succ: &Value, lag: i64, step_id: &str, dep_id: &str) -> Result<(), String> {
    if cancelled(pred) || cancelled(succ) {
        return Ok(());
    }
    if one_ref(pred, "stepProject") != one_ref(succ, "stepProject") {
        return Err(violation(step_id, "project", Some(dep_id), None, "a dependency links two steps of the same project"));
    }
    if let (Some(e), Some(s)) = (earliest_start(pred, lag), date(succ, "start")) {
        if s < e {
            return Err(violation(step_id, "dependency", Some(dep_id), Some(e), "start the successor on or after the earliest start, or change the lag"));
        }
    }
    Ok(())
}

fn lag_of(dep: &Value) -> i64 {
    attr(dep, DEPENDENCY, "lag").and_then(Value::as_i64).unwrap_or(0)
}

/// The schedule check of one step, reading with `sys` (the carrier sees all steps).
fn check_step(sys: &dyn Host, id: &str) -> Result<(), String> {
    let step = match sys.get(id) {
        Ok(v) => v,
        Err(e) if is_not_found(&e) => return Ok(()),
        Err(e) => return Err(e),
    };
    check_own(&step, id)?;
    if cancelled(&step) {
        return Ok(());
    }
    let too_many = || error("projects.too_many_dependencies", "the step has more dependencies than one check reads", json!({ "step": id, "max": MAX_DEPENDENCIES }), "split the step or remove dependencies");
    for dep_id in ends_at_most(sys, id, "predecessorLinks", MAX_DEPENDENCIES, too_many)? {
        let dep = sys.get(&dep_id)?;
        let Some(pred_id) = one_ref(&dep, "predecessor") else { continue };
        let pred = sys.get(&pred_id)?;
        check_pair(&pred, &step, lag_of(&dep), id, &dep_id)?;
    }
    for dep_id in ends_at_most(sys, id, "successorLinks", MAX_DEPENDENCIES, too_many)? {
        let dep = sys.get(&dep_id)?;
        let Some(succ_id) = one_ref(&dep, "successor") else { continue };
        let succ = sys.get(&succ_id)?;
        check_pair(&step, &succ, lag_of(&dep), id, &dep_id)?;
    }
    Ok(())
}

// ---------- operations ----------

/// Room (`base:Room`) below `parent`, created by the carrier; returns its ID.
fn create_room(sys: &dyn Host, name: &str, parent: &str, holder_ref: &str, holder: &str) -> Result<String, String> {
    let out = sys.order(&json!([
        { "op": "create", "ref": "r", "room": parent, "types": { "base:Room": { "name": name } } },
        { "op": "link", "reference": "base:Room.parent", "from": "r", "to": parent },
        { "op": "link", "reference": holder_ref, "from": holder, "to": "r" },
    ]))?;
    out["r"].as_str().map(String::from).ok_or_else(|| "order returned no room".to_string())
}

pub fn create_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let name = param_str(params, "name").ok_or_else(|| bad_params("name", "give the project a name"))?;
    let manager = param_str(params, "projectManager").ok_or_else(|| bad_params("projectManager", "give the account or group that manages the project"))?;
    let status = param_str(params, "status").unwrap_or("planned");
    let mut ops = vec![
        json!({ "op": "create", "ref": "p", "room": "projects", "types": { PROJECT: { "name": name, "status": status } } }),
        json!({ "op": "link", "reference": "projects:Project.projectManager", "from": "p", "to": manager }),
    ];
    for m in ids_param(params, "projectMembers")? {
        ops.push(json!({ "op": "link", "reference": "projects:Project.projectMembers", "from": "p", "to": m }));
    }
    let out = host.order(&Value::Array(ops))?;
    let project = out["p"].as_str().ok_or("order returned no project")?.to_string();
    let sys = host.system()?;
    let module_room = sys.rooms()?["projects"].as_str().ok_or("module room projects is missing")?.to_string();
    let room = create_room(sys.as_ref(), name, &module_room, "projects:Project.room", &project)?;
    sys.order(&json!([{ "op": "move", "id": project, "room": room }]))?;
    Ok(json!({ "project": project, "room": room }))
}

pub fn add_step(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let project_id = param_str(params, "project").ok_or_else(|| bad_params("project", "give the ID of the project"))?;
    let name = param_str(params, "name").ok_or_else(|| bad_params("name", "give the step a name"))?;
    let start = param_str(params, "start").ok_or_else(|| bad_params("start", "give the start as YYYY-MM-DD"))?;
    let finish = param_str(params, "finish").ok_or_else(|| bad_params("finish", "give the finish as YYYY-MM-DD"))?;
    let status = param_str(params, "status").unwrap_or("planned");
    let mut values = json!({ "name": name, "start": start, "finish": finish, "status": status });
    if let Some(m) = params["milestone"].as_bool() {
        values["milestone"] = json!(m);
    }
    // check the step's own rules first, with a clear message
    check_own(&json!({ "parts": [{ "type": STEP, "attributes": values.clone() }] }), "new")?;
    let project = get_kind(host, project_id, PROJECT, "project")?;
    probe(host, &project, project_id, PROJECT, "name")?;
    let here = room_of(&project).ok_or("project has no room")?;
    let mut ops = vec![
        json!({ "op": "create", "ref": "s", "room": here, "types": { STEP: values } }),
        json!({ "op": "link", "reference": "projects:Step.stepProject", "from": "s", "to": project_id }),
    ];
    if let Some(lead) = param_str(params, "stepLead") {
        ops.push(json!({ "op": "link", "reference": "projects:Step.stepLead", "from": "s", "to": lead }));
    }
    let out = host.order(&Value::Array(ops))?;
    let step = out["s"].as_str().ok_or("order returned no step")?.to_string();
    let sys = host.system()?;
    let project_room = one_ref(&sys.get(project_id)?, "room").ok_or("project has no project room")?;
    let room = create_room(sys.as_ref(), name, &project_room, "projects:Step.room", &step)?;
    Ok(json!({ "step": step, "room": room }))
}

pub fn add_dependency(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let pred_id = param_str(params, "predecessor").ok_or_else(|| bad_params("predecessor", "give the ID of the step that comes first"))?;
    let succ_id = param_str(params, "successor").ok_or_else(|| bad_params("successor", "give the ID of the step that follows"))?;
    let kind = param_str(params, "kind").unwrap_or("finish_start");
    let lag = params["lag"].as_i64().unwrap_or(0);
    if pred_id == succ_id {
        return Err(error("projects.dependency_cycle", "a step cannot depend on itself", json!({ "predecessor": pred_id, "successor": succ_id }), "choose two different steps"));
    }
    let succ = get_kind(host, succ_id, STEP, "successor")?;
    let project_id = one_ref(&succ, "stepProject").ok_or("successor has no project")?;
    let project = host.get(&project_id)?;
    probe(host, &project, &project_id, PROJECT, "name")?;
    let sys = host.system()?;
    let pred = get_kind(sys.as_ref(), pred_id, STEP, "predecessor")?;
    let succ_sys = sys.get(succ_id)?;
    if one_ref(&pred, "stepProject") != one_ref(&succ_sys, "stepProject") {
        return Err(violation(succ_id, "project", None, None, "a dependency links two steps of the same project"));
    }
    for dep_id in all_ends(sys.as_ref(), succ_id, "predecessorLinks")? {
        if one_ref(&sys.get(&dep_id)?, "predecessor").as_deref() == Some(pred_id) {
            return Err(error("projects.dependency_exists", "the two steps are already linked", json!({ "dependency": dep_id }), "change the lag of the existing dependency instead"));
        }
    }
    if reaches(sys.as_ref(), pred_id, succ_id)? {
        return Err(error("projects.dependency_cycle", "the dependency would close a cycle", json!({ "predecessor": pred_id, "successor": succ_id }), "remove the dependency that leads back, or swap the steps"));
    }
    check_pair(&pred, &succ_sys, lag, succ_id, "new")?;
    let here = room_of(&succ).ok_or("successor has no room")?;
    let out = host.order(&json!([
        { "op": "create", "ref": "d", "room": here, "types": { DEPENDENCY: { "kind": kind, "lag": lag } } },
        { "op": "link", "reference": "projects:Dependency.successor", "from": "d", "to": succ_id },
        { "op": "link", "reference": "projects:Dependency.predecessor", "from": "d", "to": pred_id },
    ]))?;
    Ok(json!({ "dependency": out["d"] }))
}

/// Whether `target` is reached from `from` going back over predecessors (breadth first, each step
/// once, at most `MAX_STEPS`).
fn reaches(sys: &dyn Host, from: &str, target: &str) -> Result<bool, String> {
    let mut seen = BTreeSet::from([from.to_string()]);
    let mut queue = VecDeque::from([from.to_string()]);
    while let Some(step) = queue.pop_front() {
        if step == target {
            return Ok(true);
        }
        for dep_id in all_ends(sys, &step, "predecessorLinks")? {
            let Some(pred) = one_ref(&sys.get(&dep_id)?, "predecessor") else { continue };
            if seen.insert(pred.clone()) {
                if seen.len() > MAX_STEPS {
                    return Err(error("projects.too_many_steps", "the project has more steps than the cycle check visits", json!({ "max": MAX_STEPS }), "split the project"));
                }
                queue.push_back(pred);
            }
        }
    }
    Ok(false)
}

pub fn remove_step(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param_str(params, "id").ok_or_else(|| bad_params("id", "give the ID of the step"))?;
    let step = get_kind(host, id, STEP, "id")?;
    let project_id = one_ref(&step, "stepProject").ok_or("step has no project")?;
    probe(host, &host.get(&project_id)?, &project_id, PROJECT, "name")?;
    let mut items = all_ends(host, id, "documents")?;
    items.extend(all_ends(host, id, "relatedTasks")?);
    let mut ops: Vec<Value> = all_ends(host, id, "successorLinks")?.into_iter().map(|d| json!({ "op": "delete", "id": d })).collect();
    ops.push(json!({ "op": "delete", "id": id }));
    let sys = host.system()?;
    let step_room = one_ref(&sys.get(id)?, "room");
    let project_room = one_ref(&sys.get(&project_id)?, "room").ok_or("project has no project room")?;
    host.order(&Value::Array(ops))?;
    if let Some(r) = &step_room {
        let mut moves = vec![];
        for item in items {
            if room_of(&sys.get(&item)?).as_ref() == Some(r) {
                moves.push(json!({ "op": "move", "id": item, "room": project_room }));
            }
        }
        if !moves.is_empty() {
            sys.order(&Value::Array(moves))?;
        }
    }
    settle(sys.as_ref(), &project_id)?;
    Ok(json!({ "keptRoom": step_room }))
}

pub fn remove_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param_str(params, "id").ok_or_else(|| bad_params("id", "give the ID of the project"))?;
    let project = get_kind(host, id, PROJECT, "id")?;
    probe(host, &project, id, PROJECT, "name")?;
    let sys = host.system()?;
    let mut kept: Vec<String> = one_ref(&sys.get(id)?, "room").into_iter().collect();
    for step in all_ends(sys.as_ref(), id, "steps")? {
        kept.extend(one_ref(&sys.get(&step)?, "room"));
    }
    // steps and their dependencies are parts of the project and go with it
    host.order(&json!([{ "op": "delete", "id": id }]))?;
    Ok(json!({ "keptRooms": kept }))
}

pub fn file_item(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let item_id = param_str(params, "item").ok_or_else(|| bad_params("item", "give the ID of a document or task"))?;
    let target_id = param_str(params, "target").ok_or_else(|| bad_params("target", "give the ID of a project or step"))?;
    let target = host.get(target_id)?;
    let target_type = if carries(&target, STEP) {
        STEP
    } else if carries(&target, PROJECT) {
        PROJECT
    } else {
        return Err(error("projects.wrong_type", "the target is neither a project nor a step", json!({ "param": "target", "id": target_id }), "pass the ID of a project or a step"));
    };
    probe(host, &target, target_id, target_type, "name")?;
    let item = host.get(item_id)?;
    let (reference, item_type, key) = if carries(&item, DOCUMENT) {
        ("dms:Document.concerns", DOCUMENT, "title")
    } else if carries(&item, TASK) {
        ("tasks:Task.concerns", TASK, "subject")
    } else {
        return Err(error("projects.wrong_type", "the item is neither a document nor a task", json!({ "param": "item", "id": item_id }), "pass the ID of a document or a task"));
    };
    probe(host, &item, item_id, item_type, key)?;
    let already = item["references"]["concerns"].as_array().is_some_and(|a| a.iter().any(|x| x == target_id));
    if !already {
        host.order(&json!([{ "op": "link", "reference": reference, "from": item_id, "to": target_id }]))?;
    }
    let explicit = types(&item, false);
    if !explicit.iter().all(|t| MOVABLE.contains(&t.as_str())) {
        return Ok(json!({ "linked": !already, "moved": false, "reason": "subtype" }));
    }
    if item["references"]["parent"].as_array().is_some_and(|a| !a.is_empty()) {
        return Ok(json!({ "linked": !already, "moved": false, "reason": "part" }));
    }
    let sys = host.system()?;
    let target_sys = sys.get(target_id)?;
    let room = match one_ref(&target_sys, "room") {
        Some(r) => r,
        None => {
            let project = one_ref(&target_sys, "stepProject").ok_or("step has no project")?;
            one_ref(&sys.get(&project)?, "room").ok_or("project has no project room")?
        }
    };
    if room_of(&sys.get(item_id)?).as_deref() == Some(room.as_str()) {
        return Ok(json!({ "linked": !already, "moved": false, "reason": "already" }));
    }
    sys.order(&json!([{ "op": "move", "id": item_id, "room": room }]))?;
    Ok(json!({ "linked": !already, "moved": true, "room": room }))
}

// ---------- hooks ----------

fn hook_id(params: &Value) -> Result<&str, String> {
    param_str(params, "id").ok_or_else(|| bad_params("id", "hooks are called by the kernel with the object's ID"))
}

/// After `create` or `update` of a step, or `update` of a dependency.
pub fn check_schedule_hook(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let sys = host.system()?;
    if params["type"] == DEPENDENCY {
        let dep = match sys.get(id) {
            Ok(v) => v,
            Err(e) if is_not_found(&e) => return Ok(json!({})),
            Err(e) => return Err(e),
        };
        if let Some(succ) = one_ref(&dep, "successor") {
            check_step(sys.as_ref(), &succ)?;
        }
    } else {
        check_step(sys.as_ref(), id)?;
    }
    Ok(json!({}))
}

/// A step became done: progress 100, then the project's status.
pub fn on_step_done(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let sys = host.system()?;
    let step = match sys.get(id) {
        Ok(v) => v,
        Err(e) if is_not_found(&e) => return Ok(json!({})),
        Err(e) => return Err(e),
    };
    if attr_str(&step, STEP, "status") == Some("done") && attr(&step, STEP, "progress").and_then(Value::as_i64) != Some(100) {
        sys.order(&json!([{ "op": "update", "id": id, "types": { STEP: { "progress": 100 } } }]))?;
    }
    if let Some(p) = one_ref(&step, "stepProject") {
        settle(sys.as_ref(), &p)?;
    }
    Ok(json!({}))
}

/// A step entered or left a closed state.
pub fn settle_project_hook(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let sys = host.system()?;
    let step = match sys.get(id) {
        Ok(v) => v,
        Err(e) if is_not_found(&e) => return Ok(json!({})),
        Err(e) => return Err(e),
    };
    if let Some(p) = one_ref(&step, "stepProject") {
        settle(sys.as_ref(), &p)?;
    }
    Ok(json!({}))
}

/// Recompute a project's status from its steps; writes only on a change.
pub fn settle(sys: &dyn Host, project_id: &str) -> Result<(), String> {
    let project = match sys.get(project_id) {
        Ok(v) => v,
        Err(e) if is_not_found(&e) => return Ok(()),
        Err(e) => return Err(e),
    };
    let current = attr_str(&project, PROJECT, "status").unwrap_or("planned").to_string();
    if current == "cancelled" || current == "on_hold" {
        return Ok(());
    }
    let mut all_closed = true;
    let mut any_done = false;
    for step in all_ends(sys, project_id, "steps")? {
        match attr_str(&sys.get(&step)?, STEP, "status") {
            Some("done") => any_done = true,
            Some("cancelled") => {}
            _ => all_closed = false,
        }
    }
    let next = if all_closed && any_done {
        "done"
    } else if current == "done" {
        "active"
    } else {
        return Ok(());
    };
    if next != current {
        sys.order(&json!([{ "op": "update", "id": project_id, "types": { PROJECT: { "status": next } } }]))?;
    }
    Ok(())
}
