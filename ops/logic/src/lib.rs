//! Operations and hooks of the projects module, written against a small `Host` trait so that they
//! can be tested without the kernel. The component (`projects-ops`) implements `Host` on the
//! kernel's connection.
//!
//! Every operation first acts in the caller's identity and checks the caller's rights there. Only
//! then does it switch to the module's carrier `projects:system`, and only to create and delete
//! rooms, to move items and to read what a check needs. Everything runs in one order: all or
//! nothing. The hooks read as the carrier and write a done step's progress and the project status
//! as the carrier.
//!
//! Rights are asked with `may` before anything is written; `createProject` asks nothing, there the
//! kernel decides on the creation in the caller's identity. A failed `order` aborts the whole order
//! even if the code catches the error, so nothing here tries a write to find out whether it works.
//! Schedule rules are checked on the end state of an order (phase `commit`).

use chrono::{Duration, NaiveDate};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, VecDeque};

#[cfg(test)]
mod tests;

pub const CARRIER: &str = "projects:system";
pub const PROJECT: &str = "projects:Project";
pub const STEP: &str = "projects:Step";
pub const DEPENDENCY: &str = "projects:Dependency";
/// The reference from a project to the rooms of its steps, which the rights over `_room` run over.
const STEP_ROOMS: &str = "projects:Project.stepRooms";
const DOCUMENT: &str = "dms:Document";
const TASK: &str = "tasks:Task";
/// Explicit types an item may carry and still be moved into a project room.
const MOVABLE: [&str; 4] = [
    "dms:Document",
    "dms:Rendition",
    "tasks:Task",
    "tasks:Deadline",
];
/// Most dependencies on one side of a step that a schedule check reads.
pub const MAX_DEPENDENCIES: usize = 500;
/// Most steps the cycle search visits before it gives up with `projects.too_many_steps`.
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
    /// May the handle's identity do `art` (`read`, `write`, `write@ns:Type`, `delete`, …) on `id`?
    fn may(&self, id: &str, art: &str) -> Result<bool, String>;
    /// What lies directly in a room: `{objects, rooms, roomsMore, next}`.
    fn room_children(&self, room: &str, limit: u32, cursor: &str) -> Result<Value, String>;
    /// A handle acting as the module's carrier.
    fn system(&self) -> Result<Box<dyn Host + '_>, String>;
}

/// The HTTP status a module error answers with; 400 for `projects.bad_params`,
/// `projects.wrong_type` and `projects.unknown_operation`.
fn status_of(id: &str) -> u16 {
    match id {
        "projects.not_permitted" => 404,
        "projects.dependency_exists" => 409,
        "projects.schedule_violated"
        | "projects.dependency_cycle"
        | "projects.too_many_dependencies"
        | "projects.too_many_steps"
        | "projects.foreign_room" => 422,
        _ => 400,
    }
}

/// A module error: JSON with `error_id`, `description`, `params`, `hint` and `status`.
pub fn error(id: &str, description: &str, params: Value, hint: &str) -> String {
    json!({ "error_id": id, "description": description, "params": params, "hint": hint, "status": status_of(id) }).to_string()
}

fn bad_params(param: &str, hint: &str) -> String {
    error(
        "projects.bad_params",
        "a parameter is missing or has the wrong form",
        json!({ "param": param }),
        hint,
    )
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
        "linkStepRooms" => link_step_rooms(host, params),
        "checkSchedule" => check_schedule_hook(host, params),
        "onStepDone" => on_step_done(host, params),
        "settleProject" => settle_project_hook(host, params),
        other => Err(error(
            "projects.unknown_operation",
            "no such operation",
            json!({ "op": other }),
            "call one of the operations the module declares",
        )),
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

/// The explicit types the object carries (`types` without the implied ones).
fn explicit_types(view: &Value) -> BTreeSet<String> {
    view["types"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|t| t["implied"] != true)
                .filter_map(|t| t["type"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether the object has a part of type `t`; `parts` holds every type part, supertypes included,
/// so a subtype of a document counts as a document.
fn carries(view: &Value, t: &str) -> bool {
    view["parts"]
        .as_array()
        .is_some_and(|a| a.iter().any(|p| p["type"] == t))
}

/// Whether an item may be moved into a project room by the carrier: only the types it may move,
/// and not a part of another object.
fn movable(view: &Value) -> bool {
    explicit_types(view)
        .iter()
        .all(|t| MOVABLE.contains(&t.as_str()))
        && view["references"]["parent"]
            .as_array()
            .is_none_or(|a| a.is_empty())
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
fn ends_at_most(
    host: &dyn Host,
    id: &str,
    end: &str,
    max: usize,
    err: impl Fn() -> String,
) -> Result<Vec<String>, String> {
    let ids = host.ends(id, end, 0, max.min(PAGE as usize) as u32)?;
    if ids.len() == max && !host.ends(id, end, max as u32, 1)?.is_empty() {
        return Err(err());
    }
    Ok(ids)
}

/// The one ID at a reference end of a viewed object (`stepProject`, `room`, …).
fn one_ref(view: &Value, end: &str) -> Option<String> {
    view["references"][end]
        .as_array()?
        .first()?
        .as_str()
        .map(String::from)
}

fn param_str<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params[key].as_str().filter(|s| !s.trim().is_empty())
}

fn ids_param(params: &Value, key: &str) -> Result<Vec<String>, String> {
    match &params[key] {
        Value::Null => Ok(vec![]),
        Value::String(s) => Ok(vec![s.clone()]),
        Value::Array(a) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(String::from)
                    .ok_or_else(|| bad_params(key, "give IDs of accounts or groups"))
            })
            .collect(),
        _ => Err(bad_params(key, "give IDs of accounts or groups")),
    }
}

// ---------- rights and expected versions ----------

/// Refuse unless the caller may do `art` on `id`.
fn require(host: &dyn Host, id: &str, art: &str, hint: &str) -> Result<(), String> {
    if host.may(id, art)? {
        return Ok(());
    }
    Err(error(
        "projects.not_permitted",
        "the caller may not do this",
        json!({ "id": id, "art": art }),
        hint,
    ))
}

/// The optional `expectVersions` of an operation, limited to the objects the operation writes
/// (only those the kernel checks); any other entry is refused rather than ignored.
fn expected(params: &Value, checked: &[&str]) -> Result<Option<Map<String, Value>>, String> {
    let m = match &params["expectVersions"] {
        Value::Null => return Ok(None),
        Value::Object(m) if m.is_empty() => return Ok(None),
        Value::Object(m) => m.clone(),
        _ => {
            return Err(bad_params(
                "expectVersions",
                "give {\"<id>\": <version>} with the _version of objects read before",
            ));
        }
    };
    if let Some(other) = m.keys().find(|k| !checked.contains(&k.as_str())) {
        let hint = if checked.is_empty() {
            "this call writes nothing, so there is no version to check; leave expectVersions out"
                .to_string()
        } else {
            format!(
                "this operation checks the versions of {} only",
                checked.join(", ")
            )
        };
        return Err(error(
            "projects.bad_params",
            "expectVersions names an object this operation does not write",
            json!({ "param": "expectVersions", "id": other, "checked": checked }),
            &hint,
        ));
    }
    Ok(Some(m))
}

/// Operations for `order`, with the expected versions if any.
fn with_versions(ops: Value, expect: Option<Map<String, Value>>) -> Value {
    match expect {
        Some(m) => json!({ "ops": ops, "expectVersions": m }),
        None => ops,
    }
}

/// Whether a room holds nothing: no object, no child room, as the carrier sees it.
fn room_empty(sys: &dyn Host, room: &str) -> Result<bool, String> {
    let c = sys.room_children(room, 1, "")?;
    let none = |k: &str| c[k].as_array().is_none_or(|a| a.is_empty());
    let next = c["next"].as_str().is_some_and(|n| !n.is_empty());
    Ok(none("objects") && none("rooms") && c["roomsMore"] != true && !next)
}

fn get_kind(host: &dyn Host, id: &str, t: &str, param: &str) -> Result<Value, String> {
    let view = host.get(id)?;
    if !carries(&view, t) {
        return Err(error(
            "projects.wrong_type",
            "the object is not of the expected type",
            json!({ "param": param, "id": id, "type": t }),
            "pass the ID of an object of this type",
        ));
    }
    Ok(view)
}

// ---------- schedule rules ----------

/// A step's own rules: start not after finish, milestones on one day, progress 0 to 100.
fn check_own(step: &Value, id: &str) -> Result<(), String> {
    let (start, finish) = (date(step, "start"), date(step, "finish"));
    if let (Some(s), Some(f)) = (start, finish) {
        if s > f {
            return Err(violation(
                id,
                "order",
                None,
                None,
                "set the finish on or after the start",
            ));
        }
        if attr(step, STEP, "milestone").and_then(Value::as_bool) == Some(true) && s != f {
            return Err(violation(
                id,
                "milestone",
                None,
                None,
                "a milestone starts and finishes on the same day",
            ));
        }
    }
    if let Some(p) = attr(step, STEP, "progress").and_then(Value::as_i64) {
        if !(0..=100).contains(&p) {
            return Err(violation(
                id,
                "progress",
                None,
                None,
                "give the progress in percent, from 0 to 100",
            ));
        }
    }
    Ok(())
}

fn violation(
    step: &str,
    rule: &str,
    dependency: Option<&str>,
    earliest: Option<NaiveDate>,
    hint: &str,
) -> String {
    let mut p = json!({ "step": step, "rule": rule });
    if let Some(d) = dependency {
        p["dependency"] = json!(d);
    }
    if let Some(e) = earliest {
        p["earliestStart"] = json!(e.format("%Y-%m-%d").to_string());
    }
    error(
        "projects.schedule_violated",
        "the step's dates break a scheduling rule",
        p,
        hint,
    )
}

fn cancelled(step: &Value) -> bool {
    attr_str(step, STEP, "status") == Some("cancelled")
}

/// The earliest start of a successor: the day after the predecessor finishes, plus the lag.
fn earliest_start(pred: &Value, lag: i64) -> Option<NaiveDate> {
    Some(date(pred, "finish")? + Duration::days(1 + lag))
}

/// Check one dependency between two step views: both steps in the same project, and, unless one of
/// them is cancelled, the successor not before its earliest start. Errors name `step_id`.
fn check_pair(
    pred: &Value,
    succ: &Value,
    lag: i64,
    step_id: &str,
    dep_id: &str,
) -> Result<(), String> {
    if one_ref(pred, "stepProject") != one_ref(succ, "stepProject") {
        return Err(violation(
            step_id,
            "project",
            Some(dep_id),
            None,
            "a dependency links two steps of the same project",
        ));
    }
    if cancelled(pred) || cancelled(succ) {
        return Ok(());
    }
    if let (Some(e), Some(s)) = (earliest_start(pred, lag), date(succ, "start")) {
        if s < e {
            return Err(violation(
                step_id,
                "dependency",
                Some(dep_id),
                Some(e),
                "start the successor on or after the earliest start, or change the lag",
            ));
        }
    }
    Ok(())
}

fn lag_of(dep: &Value) -> i64 {
    attr(dep, DEPENDENCY, "lag")
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

/// The rules of a dependency between two steps apart from dates: two different steps, no second
/// dependency between the same pair (`existing` is the dependency itself, if it exists), no cycle.
fn check_dependency(
    sys: &dyn Host,
    pred_id: &str,
    succ_id: &str,
    existing: Option<&str>,
) -> Result<(), String> {
    if pred_id == succ_id {
        return Err(error(
            "projects.dependency_cycle",
            "a step cannot depend on itself",
            json!({ "predecessor": pred_id, "successor": succ_id }),
            "choose two different steps",
        ));
    }
    for dep_id in all_ends(sys, succ_id, "predecessorLinks")? {
        if Some(dep_id.as_str()) != existing
            && one_ref(&sys.get(&dep_id)?, "predecessor").as_deref() == Some(pred_id)
        {
            return Err(error(
                "projects.dependency_exists",
                "the two steps are already linked",
                json!({ "dependency": dep_id }),
                "change the lag of the existing dependency instead",
            ));
        }
    }
    if reaches(sys, pred_id, succ_id)? {
        return Err(error(
            "projects.dependency_cycle",
            "the dependency would close a cycle",
            json!({ "predecessor": pred_id, "successor": succ_id }),
            "remove the dependency that leads back, or swap the steps",
        ));
    }
    Ok(())
}

/// The schedule check of one step, reading with `sys` (the carrier sees all steps): its own rules,
/// then every dependency to a predecessor and to a successor (for a cancelled step only the
/// same-project rule). A step that no longer exists passes.
fn check_step(sys: &dyn Host, id: &str) -> Result<(), String> {
    let step = match sys.get(id) {
        Ok(v) => v,
        Err(e) if is_not_found(&e) => return Ok(()),
        Err(e) => return Err(e),
    };
    check_own(&step, id)?;
    // also for a cancelled step: `check_pair` then skips only the date rule
    let too_many = || {
        error(
            "projects.too_many_dependencies",
            "the step has more dependencies than one check reads",
            json!({ "step": id, "max": MAX_DEPENDENCIES }),
            "split the step or remove dependencies",
        )
    };
    for dep_id in ends_at_most(sys, id, "predecessorLinks", MAX_DEPENDENCIES, too_many)? {
        let dep = sys.get(&dep_id)?;
        let Some(pred_id) = one_ref(&dep, "predecessor") else {
            continue;
        };
        let pred = sys.get(&pred_id)?;
        check_pair(&pred, &step, lag_of(&dep), id, &dep_id)?;
    }
    for dep_id in ends_at_most(sys, id, "successorLinks", MAX_DEPENDENCIES, too_many)? {
        let dep = sys.get(&dep_id)?;
        let Some(succ_id) = one_ref(&dep, "successor") else {
            continue;
        };
        let succ = sys.get(&succ_id)?;
        check_pair(&step, &succ, lag_of(&dep), id, &dep_id)?;
    }
    Ok(())
}

// ---------- operations ----------

/// Room (`base:Room`) below `parent`, created by the carrier, linked from each `(reference, holder)`
/// in the same order; returns its ID.
fn create_room(
    sys: &dyn Host,
    name: &str,
    parent: &str,
    holders: &[(&str, &str)],
) -> Result<String, String> {
    let mut ops = vec![
        json!({ "op": "create", "ref": "r", "room": parent, "types": { "base:Room": { "name": name } } }),
        json!({ "op": "link", "reference": "base:Room.parent", "from": "r", "to": parent }),
    ];
    for (reference, holder) in holders {
        ops.push(json!({ "op": "link", "reference": reference, "from": holder, "to": "r" }));
    }
    let out = sys.order(&Value::Array(ops))?;
    out["r"]
        .as_str()
        .map(String::from)
        .ok_or_else(|| "order returned no room".to_string())
}

/// The project a step room is linked to through `Project.stepRooms`, if any.
fn step_room_project(sys: &dyn Host, room: &str) -> Result<Option<String>, String> {
    Ok(sys.ends(room, "stepRoomProject", 0, 1)?.into_iter().next())
}

/// Operations that link a step room to `project` through `Project.stepRooms`, first ending a link to
/// another project; none if it is linked to `project` already.
fn link_step_room_ops(sys: &dyn Host, room: &str, project: &str) -> Result<Vec<Value>, String> {
    match step_room_project(sys, room)? {
        Some(p) if p == project => Ok(vec![]),
        Some(other) => Ok(vec![
            json!({ "op": "unlink", "id": other, "end": "stepRooms", "target": room }),
            json!({ "op": "link", "reference": STEP_ROOMS, "from": project, "to": room }),
        ]),
        None => Ok(vec![
            json!({ "op": "link", "reference": STEP_ROOMS, "from": project, "to": room }),
        ]),
    }
}

/// A step was linked to or unlinked from a project: its room follows, so that the rights over
/// `stepRooms` name the step's current project. A step without a room, or one that is gone, changes
/// nothing; so does a room that already points where it should.
fn follow_step_room(
    sys: &dyn Host,
    step_id: &str,
    project: &str,
    linked: bool,
) -> Result<(), String> {
    let step = match sys.get(step_id) {
        Ok(v) => v,
        Err(e) if is_not_found(&e) => return Ok(()),
        Err(e) => return Err(e),
    };
    let Some(room) = one_ref(&step, "room") else {
        return Ok(());
    };
    let ops = if linked {
        link_step_room_ops(sys, &room, project)?
    } else if step_room_project(sys, &room)?.as_deref() == Some(project) {
        vec![json!({ "op": "unlink", "id": project, "end": "stepRooms", "target": room })]
    } else {
        vec![]
    };
    if !ops.is_empty() {
        sys.order(&Value::Array(ops))?;
    }
    Ok(())
}

/// `createProject`: `name`, `projectManager`, optional `status` (default `planned`) and
/// `projectMembers` (one ID or a list). Creates the project as the caller, then its room below the
/// module room as the carrier, and moves the project into it. Returns `{project, room}`.
pub fn create_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let name =
        param_str(params, "name").ok_or_else(|| bad_params("name", "give the project a name"))?;
    let manager = param_str(params, "projectManager").ok_or_else(|| {
        bad_params(
            "projectManager",
            "give the account or group that manages the project",
        )
    })?;
    let status = param_str(params, "status").unwrap_or("planned");
    let mut ops = vec![
        json!({ "op": "create", "ref": "p", "room": "projects", "types": { PROJECT: { "name": name, "status": status } } }),
        json!({ "op": "link", "reference": "projects:Project.projectManager", "from": "p", "to": manager }),
    ];
    for m in ids_param(params, "projectMembers")? {
        ops.push(json!({ "op": "link", "reference": "projects:Project.projectMembers", "from": "p", "to": m }));
    }
    let out = host.order(&Value::Array(ops))?;
    let project = out["p"]
        .as_str()
        .ok_or("order returned no project")?
        .to_string();
    let sys = host.system()?;
    let module_room = sys.rooms()?["projects"]
        .as_str()
        .ok_or("module room projects is missing")?
        .to_string();
    let room = create_room(
        sys.as_ref(),
        name,
        &module_room,
        &[("projects:Project.room", &project)],
    )?;
    sys.order(&json!([{ "op": "move", "id": project, "room": room }]))?;
    Ok(json!({ "project": project, "room": room }))
}

/// `addStep`: `project`, `name`, `start`, `finish`, optional `status` (default `planned`),
/// `milestone` and `stepLead`. The caller needs write on the project. Creates the step in the
/// project's room and a room for it below the project room, linked to the project through
/// `stepRooms`. Returns `{step, room}`.
pub fn add_step(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let project_id = param_str(params, "project")
        .ok_or_else(|| bad_params("project", "give the ID of the project"))?;
    let name =
        param_str(params, "name").ok_or_else(|| bad_params("name", "give the step a name"))?;
    let start = param_str(params, "start")
        .ok_or_else(|| bad_params("start", "give the start as YYYY-MM-DD"))?;
    let finish = param_str(params, "finish")
        .ok_or_else(|| bad_params("finish", "give the finish as YYYY-MM-DD"))?;
    let status = param_str(params, "status").unwrap_or("planned");
    let mut values = json!({ "name": name, "start": start, "finish": finish, "status": status });
    if let Some(m) = params["milestone"].as_bool() {
        values["milestone"] = json!(m);
    }
    // check the step's own rules first, with a clear message
    check_own(
        &json!({ "parts": [{ "type": STEP, "attributes": values.clone() }] }),
        "new",
    )?;
    let expect = expected(params, &[project_id])?;
    let project = get_kind(host, project_id, PROJECT, "project")?;
    require(
        host,
        project_id,
        "write",
        "ask the project's manager to add the step",
    )?;
    let here = room_of(&project).ok_or("project has no room")?;
    let mut ops = vec![
        json!({ "op": "create", "ref": "s", "room": here, "types": { STEP: values } }),
        json!({ "op": "link", "reference": "projects:Step.stepProject", "from": "s", "to": project_id }),
    ];
    if let Some(lead) = param_str(params, "stepLead") {
        ops.push(
            json!({ "op": "link", "reference": "projects:Step.stepLead", "from": "s", "to": lead }),
        );
    }
    let out = host.order(&with_versions(Value::Array(ops), expect))?;
    let step = out["s"]
        .as_str()
        .ok_or("order returned no step")?
        .to_string();
    let sys = host.system()?;
    let project_room =
        one_ref(&sys.get(project_id)?, "room").ok_or("project has no project room")?;
    let room = create_room(
        sys.as_ref(),
        name,
        &project_room,
        &[("projects:Step.room", &step), (STEP_ROOMS, project_id)],
    )?;
    Ok(json!({ "step": step, "room": room }))
}

/// `addDependency`: `predecessor`, `successor`, optional `kind` (default `finish_start`) and `lag`
/// (default 0). The caller needs write on the successor's project. Returns `{dependency}`.
pub fn add_dependency(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let pred_id = param_str(params, "predecessor")
        .ok_or_else(|| bad_params("predecessor", "give the ID of the step that comes first"))?;
    let succ_id = param_str(params, "successor")
        .ok_or_else(|| bad_params("successor", "give the ID of the step that follows"))?;
    let kind = param_str(params, "kind").unwrap_or("finish_start");
    let lag = params["lag"].as_i64().unwrap_or(0);
    if pred_id == succ_id {
        return Err(error(
            "projects.dependency_cycle",
            "a step cannot depend on itself",
            json!({ "predecessor": pred_id, "successor": succ_id }),
            "choose two different steps",
        ));
    }
    let expect = expected(params, &[pred_id, succ_id])?;
    let succ = get_kind(host, succ_id, STEP, "successor")?;
    let project_id = one_ref(&succ, "stepProject").ok_or("successor has no project")?;
    require(
        host,
        &project_id,
        "write",
        "ask the project's manager to add the dependency",
    )?;
    let sys = host.system()?;
    let pred = get_kind(sys.as_ref(), pred_id, STEP, "predecessor")?;
    let succ_sys = sys.get(succ_id)?;
    if one_ref(&pred, "stepProject") != one_ref(&succ_sys, "stepProject") {
        return Err(violation(
            succ_id,
            "project",
            None,
            None,
            "a dependency links two steps of the same project",
        ));
    }
    // the same checks run again on the end state of the order (checkSchedule); here they give the
    // clearer message before anything is written
    check_dependency(sys.as_ref(), pred_id, succ_id, None)?;
    check_pair(&pred, &succ_sys, lag, succ_id, "new")?;
    let here = room_of(&succ).ok_or("successor has no room")?;
    let ops = json!([
        { "op": "create", "ref": "d", "room": here, "types": { DEPENDENCY: { "kind": kind, "lag": lag } } },
        { "op": "link", "reference": "projects:Dependency.successor", "from": "d", "to": succ_id },
        { "op": "link", "reference": "projects:Dependency.predecessor", "from": "d", "to": pred_id },
    ]);
    let out = host.order(&with_versions(ops, expect))?;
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
            let Some(pred) = one_ref(&sys.get(&dep_id)?, "predecessor") else {
                continue;
            };
            if seen.insert(pred.clone()) {
                if seen.len() > MAX_STEPS {
                    return Err(error(
                        "projects.too_many_steps",
                        "the project has more steps than the cycle check visits",
                        json!({ "max": MAX_STEPS }),
                        "split the project",
                    ));
                }
                queue.push_back(pred);
            }
        }
    }
    Ok(false)
}

/// `removeStep`: `id`. The caller needs write on the project and delete on the step. Deletes the
/// step with its dependencies, moves the attached items that lie in the step room and may be moved
/// into the project room, and deletes the step room if it is then empty. Returns
/// `{deletedRoom, keptRoom}`.
pub fn remove_step(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param_str(params, "id").ok_or_else(|| bad_params("id", "give the ID of the step"))?;
    let step = get_kind(host, id, STEP, "id")?;
    let project_id = one_ref(&step, "stepProject").ok_or("step has no project")?;
    require(
        host,
        &project_id,
        "write",
        "ask the project's manager to remove the step",
    )?;
    require(
        host,
        id,
        "delete",
        "ask the project's manager to remove the step",
    )?;
    let outgoing = all_ends(host, id, "successorLinks")?;
    let incoming = all_ends(host, id, "predecessorLinks")?;
    let mut checked: Vec<&str> = vec![id];
    checked.extend(outgoing.iter().map(String::as_str));
    checked.extend(incoming.iter().map(String::as_str));
    let expect = expected(params, &checked)?;
    let mut items = all_ends(host, id, "documents")?;
    items.extend(all_ends(host, id, "relatedTasks")?);
    let mut ops: Vec<Value> = outgoing
        .iter()
        .map(|d| json!({ "op": "delete", "id": d }))
        .collect();
    // the incoming dependencies are parts of the step and go with it
    ops.push(json!({ "op": "delete", "id": id }));
    let sys = host.system()?;
    let step_room = one_ref(&sys.get(id)?, "room");
    let project_room =
        one_ref(&sys.get(&project_id)?, "room").ok_or("project has no project room")?;
    host.order(&with_versions(Value::Array(ops), expect))?;
    // the project's status follows from the filter hooks of the deleted step
    let Some(room) = step_room else {
        return Ok(json!({ "deletedRoom": null, "keptRoom": null }));
    };
    let mut moves = vec![];
    for item in items {
        let view = sys.get(&item)?;
        if room_of(&view).as_deref() == Some(room.as_str()) && movable(&view) {
            moves.push(json!({ "op": "move", "id": item, "room": project_room }));
        }
    }
    if !moves.is_empty() {
        sys.order(&Value::Array(moves))?;
    }
    if room_empty(sys.as_ref(), &room)? {
        sys.order(&json!([{ "op": "delete", "id": room }]))?;
        return Ok(json!({ "deletedRoom": room, "keptRoom": null }));
    }
    Ok(json!({ "deletedRoom": null, "keptRoom": room }))
}

/// `removeProject`: `id`. The caller needs delete on the project. Deletes the project with its
/// steps and dependencies, then every step room and the project room that is empty; rooms that
/// still hold something are kept. Returns `{deletedRooms, keptRooms}`.
pub fn remove_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id =
        param_str(params, "id").ok_or_else(|| bad_params("id", "give the ID of the project"))?;
    get_kind(host, id, PROJECT, "id")?;
    require(
        host,
        id,
        "delete",
        "ask the project's manager or an administrator to remove the project",
    )?;
    let expect = expected(params, &[id])?;
    let sys = host.system()?;
    let project_room = one_ref(&sys.get(id)?, "room");
    let mut step_rooms = vec![];
    for step in all_ends(sys.as_ref(), id, "steps")? {
        step_rooms.extend(one_ref(&sys.get(&step)?, "room"));
    }
    // steps and their dependencies are parts of the project and go with it
    host.order(&with_versions(
        json!([{ "op": "delete", "id": id }]),
        expect,
    ))?;
    let (mut deleted, mut kept) = (vec![], vec![]);
    for room in step_rooms {
        if room_empty(sys.as_ref(), &room)? {
            deleted.push(room);
        } else {
            kept.push(room);
        }
    }
    if !deleted.is_empty() {
        sys.order(&Value::Array(
            deleted
                .iter()
                .map(|r| json!({ "op": "delete", "id": r }))
                .collect(),
        ))?;
    }
    // only now does the project room no longer list the deleted step rooms
    if let Some(room) = project_room {
        if room_empty(sys.as_ref(), &room)? {
            sys.order(&json!([{ "op": "delete", "id": room }]))?;
            deleted.push(room);
        } else {
            kept.push(room);
        }
    }
    Ok(json!({ "deletedRooms": deleted, "keptRooms": kept }))
}

/// `fileItem`: `item` (a document or task) and `target` (a project or step). The caller needs write
/// on the target and on the item's document or task part. Links the item's `concerns` to the
/// target unless it is linked already, then moves the item into the target's room (a step without
/// a room: the project room). An item with another explicit type (`reason: "subtype"`) or that is
/// a part of another object (`"part"`) is linked but stays where it is; `"already"` means it lies
/// in the room. Returns `{linked, moved, room}` or `{linked, moved: false, reason}`.
pub fn file_item(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let item_id = param_str(params, "item")
        .ok_or_else(|| bad_params("item", "give the ID of a document or task"))?;
    let target_id = param_str(params, "target")
        .ok_or_else(|| bad_params("target", "give the ID of a project or step"))?;
    let target = host.get(target_id)?;
    if !carries(&target, STEP) && !carries(&target, PROJECT) {
        return Err(error(
            "projects.wrong_type",
            "the target is neither a project nor a step",
            json!({ "param": "target", "id": target_id }),
            "pass the ID of a project or a step",
        ));
    }
    let item = host.get(item_id)?;
    let (reference, item_type) = if carries(&item, DOCUMENT) {
        ("dms:Document.concerns", DOCUMENT)
    } else if carries(&item, TASK) {
        ("tasks:Task.concerns", TASK)
    } else {
        return Err(error(
            "projects.wrong_type",
            "the item is neither a document nor a task",
            json!({ "param": "item", "id": item_id }),
            "pass the ID of a document or a task",
        ));
    };
    require(
        host,
        target_id,
        "write",
        "only who may change the project or step files items to it",
    )?;
    require(
        host,
        item_id,
        &format!("write@{item_type}"),
        "only who may change the item files it; attaching does not make it writable",
    )?;
    let already = item["references"]["concerns"]
        .as_array()
        .is_some_and(|a| a.iter().any(|x| x == target_id));
    let (room, must_move) = if movable(&item) {
        let sys = host.system()?;
        let target_sys = sys.get(target_id)?;
        let room = match one_ref(&target_sys, "room") {
            Some(r) => r,
            None => {
                let project = one_ref(&target_sys, "stepProject").ok_or("step has no project")?;
                one_ref(&sys.get(&project)?, "room").ok_or("project has no project room")?
            }
        };
        let here = room_of(&sys.get(item_id)?).as_deref() == Some(room.as_str());
        (Some(room), !here)
    } else {
        (None, false)
    };
    // the versions the kernel can check: those of the objects this call writes
    let checked: Vec<&str> = match (already, must_move) {
        (false, _) => vec![item_id, target_id],
        (true, true) => vec![item_id],
        (true, false) => vec![],
    };
    let mut expect = expected(params, &checked)?;
    if !already {
        host.order(&with_versions(
            json!([{ "op": "link", "reference": reference, "from": item_id, "to": target_id }]),
            expect.take(),
        ))?;
    }
    if room.is_none() {
        let reason = if explicit_types(&item)
            .iter()
            .all(|t| MOVABLE.contains(&t.as_str()))
        {
            "part"
        } else {
            "subtype"
        };
        return Ok(json!({ "linked": !already, "moved": false, "reason": reason }));
    }
    let room = room.unwrap();
    if !must_move {
        return Ok(json!({ "linked": !already, "moved": false, "reason": "already" }));
    }
    host.system()?.order(&with_versions(
        json!([{ "op": "move", "id": item_id, "room": room }]),
        expect,
    ))?;
    Ok(json!({ "linked": !already, "moved": true, "room": room }))
}

/// `linkStepRooms`: `project`. The caller needs write on the project. Links the rooms of the
/// project's steps that are not linked to it through `stepRooms` yet (steps created before the
/// reference existed, or a room still linked to another project). Returns `{linked}`, the number of
/// rooms linked now; a second call links none.
pub fn link_step_rooms(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param_str(params, "project")
        .ok_or_else(|| bad_params("project", "give the ID of the project"))?;
    get_kind(host, id, PROJECT, "project")?;
    require(
        host,
        id,
        "write",
        "ask the project's manager to link the step rooms",
    )?;
    let expect = expected(params, &[id])?;
    let sys = host.system()?;
    let (mut ops, mut linked) = (vec![], 0);
    for step in all_ends(sys.as_ref(), id, "steps")? {
        let Some(room) = one_ref(&sys.get(&step)?, "room") else {
            continue;
        };
        let more = link_step_room_ops(sys.as_ref(), &room, id)?;
        if !more.is_empty() {
            linked += 1;
            ops.extend(more);
        }
    }
    if !ops.is_empty() {
        sys.order(&with_versions(Value::Array(ops), expect))?;
    }
    Ok(json!({ "linked": linked }))
}

// ---------- hooks ----------

fn hook_id(params: &Value) -> Result<&str, String> {
    param_str(params, "id")
        .ok_or_else(|| bad_params("id", "hooks are called by the kernel with the object's ID"))
}

// ---------- rooms the rights run over ----------
//
// The rights over `_room.roomProject`, `_room.stepRoomProject` and `_room.roomStep` give the
// project's people access to what lies in a room. Linking needs write on one end and read on the
// other, so a manager or lead could otherwise link a room they can merely read. These checks run
// on the end state of the order (phase `commit`) and never trust the hook's `other`: the kernel
// calls a commit hook once per object and lists every event of the order in `triggers`.

fn foreign_room(holder: &str, room: &str, hint: &str) -> String {
    error(
        "projects.foreign_room",
        "the room does not belong here",
        json!({ "holder": holder, "room": room }),
        hint,
    )
}

/// The object's view, or `None` if it is gone by the end of the order.
fn get_live(sys: &dyn Host, id: &str) -> Result<Option<Value>, String> {
    match sys.get(id) {
        Ok(v) => Ok(Some(v)),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Every event that called a commit hook: `triggers`, or the parameters themselves for a caller
/// that sends one event.
fn triggers(params: &Value) -> Vec<Value> {
    match params["triggers"].as_array() {
        Some(t) if !t.is_empty() => t.clone(),
        _ => vec![params.clone()],
    }
}

/// The objects at the other end of the events `on` at `end`.
fn others(triggers: &[Value], on: &str, end: &str) -> Vec<String> {
    triggers
        .iter()
        .filter(|t| t["on"] == on && t["end"] == end)
        .filter_map(|t| param_str(t, "other").map(String::from))
        .collect()
}

/// A room newly linked to a project's `stepRooms` must be the room of one of that project's steps.
/// A link that is gone again by the end of the order needs no check.
fn check_step_room(sys: &dyn Host, project: &str, room: &str) -> Result<(), String> {
    let linked = match step_room_project(sys, room) {
        Ok(p) => p,
        Err(e) if is_not_found(&e) => None,
        Err(e) => return Err(e),
    };
    if linked.as_deref() != Some(project) {
        return Ok(());
    }
    let own = match sys.ends(room, "roomStep", 0, 1)?.first() {
        Some(step) => get_live(sys, step)?
            .is_some_and(|v| one_ref(&v, "stepProject").as_deref() == Some(project)),
        None => false,
    };
    if own {
        Ok(())
    } else {
        Err(foreign_room(
            project,
            room,
            "step rooms are linked by addStep and linkStepRooms; do not link other rooms to stepRooms",
        ))
    }
}

/// A project's room lies directly below the module room and is no step room.
fn check_project_room(sys: &dyn Host, project: &str) -> Result<(), String> {
    let Some(p) = get_live(sys, project)? else {
        return Ok(());
    };
    let Some(room) = one_ref(&p, "room") else {
        return Ok(());
    };
    let r = get_live(sys, &room)?
        .ok_or_else(|| foreign_room(project, &room, "the project's room is gone"))?;
    let module_room = sys.rooms()?["projects"].as_str().map(String::from);
    let ok = module_room.is_some()
        && one_ref(&r, "parent") == module_room
        && one_ref(&r, "roomStep").is_none()
        && one_ref(&r, "stepRoomProject").is_none();
    if ok {
        Ok(())
    } else {
        Err(foreign_room(
            project,
            &room,
            "project rooms are created by createProject; do not link other rooms as a project's room",
        ))
    }
}

/// A step's room is no project room, and belongs to the step's project: linked to it through
/// `stepRooms`, or, for a room made before 0.4 and not linked yet, directly below its room.
fn check_step_room_place(sys: &dyn Host, step_id: &str) -> Result<(), String> {
    let Some(step) = get_live(sys, step_id)? else {
        return Ok(());
    };
    let (Some(room), Some(project)) = (one_ref(&step, "room"), one_ref(&step, "stepProject"))
    else {
        return Ok(());
    };
    let r = get_live(sys, &room)?
        .ok_or_else(|| foreign_room(step_id, &room, "the step's room is gone"))?;
    let ok = one_ref(&r, "roomProject").is_none()
        && match one_ref(&r, "stepRoomProject") {
            Some(p) => p == project,
            None => match one_ref(&r, "parent") {
                Some(parent) => {
                    get_live(sys, &parent)?
                        .and_then(|v| one_ref(&v, "roomProject"))
                        .as_deref()
                        == Some(project.as_str())
                }
                None => false,
            },
        };
    if ok {
        Ok(())
    } else {
        Err(foreign_room(
            step_id,
            &room,
            "step rooms are created by addStep; do not link other rooms as a step's room",
        ))
    }
}

/// Moving a step from one project to another needs write on both, as the caller: the step's room
/// moves along, and with it who reaches what lies there. A project that is gone needs nothing.
fn check_step_move(
    host: &dyn Host,
    sys: &dyn Host,
    step_id: &str,
    project: &str,
) -> Result<(), String> {
    if get_live(sys, step_id)?.is_none() || get_live(sys, project)?.is_none() {
        return Ok(());
    }
    if host.may(project, "write")? {
        Ok(())
    } else {
        Err(error(
            "projects.not_permitted",
            "the caller may not move the step to or from this project",
            json!({ "step": step_id, "project": project }),
            "moving a step to another project needs write on both projects",
        ))
    }
}

/// On the end state of an order (phase `commit`, read-only), once per object with every event in
/// `triggers`. A step: its schedule rules; on creation, a new room or a new project also its room
/// (`check_step_room_place`); on a new or ended project the caller's write on that project
/// (`check_step_move`). A dependency: its rules and those of its successor. A project: a new room
/// (`check_project_room`) and each newly linked step room (`check_step_room`).
pub fn check_schedule_hook(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let sys = host.system()?;
    let ts = triggers(params);
    match params["type"].as_str() {
        Some(DEPENDENCY) => {
            let Some(dep) = get_live(sys.as_ref(), id)? else {
                return Ok(json!({}));
            };
            let (Some(pred), Some(succ)) =
                (one_ref(&dep, "predecessor"), one_ref(&dep, "successor"))
            else {
                return Ok(json!({}));
            };
            check_dependency(sys.as_ref(), &pred, &succ, Some(id))?;
            check_step(sys.as_ref(), &succ)?;
        }
        Some(PROJECT) => {
            if !others(&ts, "link", "room").is_empty() {
                check_project_room(sys.as_ref(), id)?;
            }
            for room in others(&ts, "link", "stepRooms") {
                check_step_room(sys.as_ref(), id, &room)?;
            }
        }
        _ => {
            let created = ts.iter().any(|t| t["on"] == "create");
            let moved: Vec<String> = others(&ts, "link", "stepProject")
                .into_iter()
                .chain(others(&ts, "unlink", "stepProject"))
                .collect();
            if !created {
                for p in &moved {
                    check_step_move(host, sys.as_ref(), id, p)?;
                }
            }
            check_step(sys.as_ref(), id)?;
            if created || !moved.is_empty() || !others(&ts, "link", "room").is_empty() {
                check_step_room_place(sys.as_ref(), id)?;
            }
        }
    }
    Ok(json!({}))
}

/// A step entered the done steps: progress 100 unless it is already, then the project's status.
pub fn on_step_done(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let sys = host.system()?;
    let step = match sys.get(id) {
        Ok(v) => v,
        Err(e) if is_not_found(&e) => return Ok(json!({})),
        Err(e) => return Err(e),
    };
    if attr_str(&step, STEP, "status") == Some("done")
        && attr(&step, STEP, "progress").and_then(Value::as_i64) != Some(100)
    {
        sys.order(&json!([{ "op": "update", "id": id, "types": { STEP: { "progress": 100 } } }]))?;
    }
    if let Some(p) = one_ref(&step, "stepProject") {
        settle(sys.as_ref(), &p)?;
    }
    Ok(json!({}))
}

/// A step entered or left the open or the done steps, was deleted, or was linked to or unlinked
/// from a project: recompute the status of the project concerned. On a link or unlink the step's
/// room follows the step first (`follow_step_room`).
pub fn settle_project_hook(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let sys = host.system()?;
    let project = if params["on"] == "link" || params["on"] == "unlink" {
        let other = param_str(params, "other").map(String::from);
        if let Some(p) = &other {
            follow_step_room(sys.as_ref(), id, p, params["on"] == "link")?;
        }
        other
    } else if params["deleted"] == true {
        // as the deleting identity could read it; without it there is nothing to settle
        one_ref(&params["old"], "stepProject")
    } else {
        match sys.get(id) {
            Ok(step) => one_ref(&step, "stepProject"),
            Err(e) if is_not_found(&e) => None,
            Err(e) => return Err(e),
        }
    };
    if let Some(p) = project {
        settle(sys.as_ref(), &p)?;
    }
    Ok(json!({}))
}

/// Recompute a project's status from its steps; writes only on a change. A project that is
/// cancelled or on hold stays. It becomes `done` when every step is done or cancelled and at least
/// one is done; a `done` project for which that no longer holds becomes `active`.
pub fn settle(sys: &dyn Host, project_id: &str) -> Result<(), String> {
    let project = match sys.get(project_id) {
        Ok(v) => v,
        Err(e) if is_not_found(&e) => return Ok(()),
        Err(e) => return Err(e),
    };
    let current = attr_str(&project, PROJECT, "status")
        .unwrap_or("planned")
        .to_string();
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
