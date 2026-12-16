//! Operations and hooks of the projects module, written against a small `Host` trait so that they
//! can be tested without the kernel. The component (`projects-ops`) implements `Host` on the
//! kernel's connection.
//!
//! Every operation first acts in the caller's identity and checks the caller's rights there. Only
//! then does it switch to the module's carrier `projects:system`, and only for what the caller may
//! not do directly: create, move and delete rooms, place and remove items, delete steps, and read
//! what a check needs. Each call runs in one order: all or nothing. Removing a step or a project and
//! the full reconciliation (`repairAccess`, the lifecycle hook `upgradeAccess`) work in sections
//! within a write budget: each call does what fits and answers whether it is done, and every state
//! between two calls is a valid one. The hooks read as the carrier and write a done step's progress,
//! the project status and the placements of attached items as the carrier.
//!
//! Rights are asked with `may` before anything is written; `createProject` asks nothing, there the
//! kernel decides on the creation in the caller's identity. A failed `order` aborts the whole order
//! even if the code catches the error, so nothing here tries a write to find out whether it works.
//! Schedule and room rules are checked on the end state of an order (phase `commit`).

use chrono::{Duration, NaiveDate};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, VecDeque};

mod access;
mod repair;
#[cfg(test)]
mod tests;

use access::{ACCESS_TYPES, LEAD, PARTICIPANTS, find_group, own_rooms};
pub use access::{guard_delete, settle_access};
pub use repair::{BUDGET, repair_access, upgrade_access};

pub const CARRIER: &str = "projects:system";
pub const PROJECT: &str = "projects:Project";
pub const STEP: &str = "projects:Step";
pub const DEPENDENCY: &str = "projects:Dependency";
/// The module's rooms, by the names `rooms()` answers.
const ROOM_PROJECTS: &str = "projects";
const ROOM_ARCHIVE: &str = "projects/archive";
const ROOM_ATTACHED: &str = "projects/attached";
const DOCUMENT: &str = "dms:Document";
const TASK: &str = "tasks:Task";
/// Explicit types an item may carry and still be placed into a project or step room.
const PLACEABLE: [&str; 4] = [
    "dms:Document",
    "dms:Rendition",
    "tasks:Task",
    "tasks:Deadline",
];
/// The types the read rooms make readable.
const READABLE: [&str; 5] = [
    "dms:Document",
    "dms:Rendition",
    "dms:Image",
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
    /// The account the handle acts as.
    fn me(&self) -> String;
    /// One object: `room`, `types` (`[{type, implied}]`), `parts` (`[{type, attributes}]`),
    /// `references` (`{end: [id, …]}`, at most 100 per end) and `referencesTruncated`.
    fn get(&self, id: &str) -> Result<Value, String>;
    /// IDs at a reference end, from `offset`, at most `limit` (1 to 500).
    fn ends(&self, id: &str, end: &str, offset: u32, limit: u32) -> Result<Vec<String>, String>;
    /// Objects of a type; `{"equals": {attr: value}}` answers an array of at most 200.
    fn query(&self, t: &str, filter: &Value) -> Result<Value, String>;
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
        "projects.dependency_exists"
        | "projects.rooms_not_empty"
        | "projects.use_operation"
        | "projects.has_frozen_items"
        | "projects.group_missing"
        | "projects.no_read_room"
        | "projects.removal_interrupted"
        | "version.changed" => 409,
        "projects.schedule_violated"
        | "projects.dependency_cycle"
        | "projects.too_many_dependencies"
        | "projects.too_many_steps"
        | "projects.foreign_room"
        | "projects.too_many_groups" => 422,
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
        "moveStep" => move_step(host, params),
        "removeStep" => remove_step(host, params),
        "removeProject" => remove_project(host, params),
        "fileItem" => file_item(host, params),
        "reopenProject" => reopen_project(host, params),
        "repairAccess" => repair_access(host, params),
        "upgradeAccess" => upgrade_access(host, params),
        "settleAccess" => settle_access(host, params),
        "guardDelete" => guard_delete(host, params),
        "settleAttachments" => settle_attachments(host, params),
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

/// Whether an item may be placed into a project or step room by the carrier: only the types it may
/// place there (otherwise every member would read the other parts through `read *`), and not a part
/// of another object.
fn placeable(view: &Value) -> bool {
    only_placeable_types(view)
        && view["references"]["parent"]
            .as_array()
            .is_none_or(|a| a.is_empty())
}

fn only_placeable_types(view: &Value) -> bool {
    explicit_types(view)
        .iter()
        .all(|t| PLACEABLE.contains(&t.as_str()))
}

/// Whether the object is a group, membership or assignment: access the module keeps, not content.
fn is_access(view: &Value) -> bool {
    let types = explicit_types(view);
    !types.is_empty() && types.iter().all(|t| ACCESS_TYPES.contains(&t.as_str()))
}

fn room_of(view: &Value) -> Option<String> {
    view["room"].as_str().map(String::from)
}

/// The rooms an object lies in, as the handle sees them (`rooms`, else the first room).
fn rooms_of(view: &Value) -> Vec<String> {
    match view["rooms"].as_array() {
        Some(a) => a
            .iter()
            .filter_map(|r| r.as_str().map(String::from))
            .collect(),
        None => room_of(view).into_iter().collect(),
    }
}

/// How many placements an object has, of every origin (`placements`, else its rooms).
fn placement_count(view: &Value) -> usize {
    match view["placements"].as_array() {
        Some(a) => a.len(),
        None => rooms_of(view).len(),
    }
}

/// The ID of one of the module's rooms, if the tenant has it.
fn module_room(sys: &dyn Host, name: &str) -> Result<Option<String>, String> {
    Ok(sys.rooms()?[name].as_str().map(String::from))
}

fn need_module_room(sys: &dyn Host, name: &str) -> Result<String, String> {
    module_room(sys, name)?.ok_or_else(|| format!("module room {name} is missing"))
}

/// Everything that lies directly in a room as the handle sees it: the objects (page by page) and
/// the child rooms.
fn room_listing(sys: &dyn Host, room: &str) -> Result<(Vec<String>, Vec<String>), String> {
    let ids = |v: &Value, k: &str| -> Vec<String> {
        v[k].as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x["id"].as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    let first = sys.room_children(room, PAGE, "")?;
    let rooms = ids(&first, "rooms");
    let mut objects = ids(&first, "objects");
    let mut next = first["next"].as_str().map(String::from);
    while let Some(cursor) = next.filter(|c| !c.is_empty()) {
        let page = sys.room_children(room, PAGE, &cursor)?;
        objects.extend(ids(&page, "objects"));
        next = page["next"].as_str().map(String::from);
    }
    Ok((objects, rooms))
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
    if let Some(p) = attr(step, STEP, "progress").and_then(Value::as_i64)
        && !(0..=100).contains(&p)
    {
        return Err(violation(
            id,
            "progress",
            None,
            None,
            "give the progress in percent, from 0 to 100",
        ));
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
    if let (Some(e), Some(s)) = (earliest_start(pred, lag), date(succ, "start"))
        && s < e
    {
        return Err(violation(
            step_id,
            "dependency",
            Some(dep_id),
            Some(e),
            "start the successor on or after the earliest start, or change the lag",
        ));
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

/// Most members `createProject` links in its own order.
const MAX_NEW_MEMBERS: usize = 10;

/// `createProject`: `name`, `projectManager`, optional `status` (default `planned`, not `archived`),
/// `projectMembers` (one ID or a list of at most 10) and `leadMayHandOver` (a boolean). Creates the project in `projects` and links
/// manager and members as the caller; the hook `settleAccess` builds its rooms, groups and
/// assignments in the same order and moves it into its project room, and on the end state the
/// caller must manage it (the manager rule in `checkSchedule`). Returns `{project, room}`.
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
    if status == "archived" {
        return Err(bad_params(
            "status",
            "a new project cannot be archived; create it as planned or active",
        ));
    }
    let members = ids_param(params, "projectMembers")?;
    if members.len() > MAX_NEW_MEMBERS {
        return Err(bad_params(
            "projectMembers",
            "name at most 10 members here; link further members through projectMembers afterwards",
        ));
    }
    let mut attrs = json!({ "name": name, "status": status });
    match &params["leadMayHandOver"] {
        Value::Null => {}
        Value::Bool(b) => attrs["leadMayHandOver"] = json!(b),
        _ => {
            return Err(bad_params(
                "leadMayHandOver",
                "give true to let a step's lead hand the step over, or false",
            ));
        }
    }
    let mut ops = vec![
        json!({ "op": "create", "ref": "p", "room": ROOM_PROJECTS, "types": { PROJECT: attrs } }),
        json!({ "op": "link", "reference": "projects:Project.projectManager", "from": "p", "to": manager }),
    ];
    for m in members {
        ops.push(json!({ "op": "link", "reference": "projects:Project.projectMembers", "from": "p", "to": m }));
    }
    let out = host.order(&Value::Array(ops))?;
    let project = out["p"]
        .as_str()
        .ok_or("order returned no project")?
        .to_string();
    let sys = host.system()?;
    let room = one_ref(&sys.get(&project)?, "room");
    Ok(json!({ "project": project, "room": room }))
}

/// `addStep`: `project`, `name`, `start`, `finish`, optional `status` (default `planned`),
/// `milestone` and `stepLead`. The caller needs write on the project. Creates the step in the
/// project room and links it as the caller; the hook `settleAccess` builds its step room, read
/// room, group and assignments in the same order. Returns `{step, room}`.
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
    get_kind(host, project_id, PROJECT, "project")?;
    require(
        host,
        project_id,
        "write",
        "ask the project's manager to add the step",
    )?;
    let expect = expected(params, &[project_id])?;
    // the project room as the carrier sees it: a manager does not read the room object itself
    let sys = host.system()?;
    let here = one_ref(&sys.get(project_id)?, "room").ok_or("project has no project room")?;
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
    let room = one_ref(&sys.get(&step)?, "room");
    Ok(json!({ "step": step, "room": room }))
}

/// `addDependency`: `predecessor`, `successor`, optional `kind` (default `finish_start`) and `lag`
/// (default 0). The caller needs write on the successor's project. The dependency is created in
/// that project's room. Returns `{dependency}`.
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
    let succ = get_kind(host, succ_id, STEP, "successor")?;
    let project_id = one_ref(&succ, "stepProject").ok_or("successor has no project")?;
    require(
        host,
        &project_id,
        "write",
        "ask the project's manager to add the dependency",
    )?;
    let expect = expected(params, &[pred_id, succ_id])?;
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
    // in the project room, where the plan lies, whatever other rooms the successor lies in
    let here = one_ref(&sys.get(&project_id)?, "room").ok_or("project has no project room")?;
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

fn archived(project: &Value) -> bool {
    attr_str(project, PROJECT, "status") == Some("archived")
}

/// `moveStep`: `step`, `project` (the project it moves to), optional `expectVersions`. The caller
/// needs write on both projects; neither may be archived, and the step must have no dependency.
/// As the carrier: the step is placed in the new project room, its `stepProject` is relinked, its
/// own placement in the old project room ends, and its step room and read room are hung below the
/// new project's rooms with everything in them; the hook `settleAccess` moves the group `lead` from
/// the old project's `participants` to the new one's. Returns `{step, project, room}`.
pub fn move_step(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let step_id = param_str(params, "step")
        .ok_or_else(|| bad_params("step", "give the ID of the step to move"))?;
    let new_id = param_str(params, "project")
        .ok_or_else(|| bad_params("project", "give the ID of the project the step moves to"))?;
    let step = get_kind(host, step_id, STEP, "step")?;
    let old_id = one_ref(&step, "stepProject").ok_or("step has no project")?;
    let new_project = get_kind(host, new_id, PROJECT, "project")?;
    let hint = "moving a step to another project needs write on both projects";
    require(host, &old_id, "write", hint)?;
    require(host, new_id, "write", hint)?;
    let expect = expected(params, &[step_id, old_id.as_str(), new_id])?;
    let sys = host.system()?;
    let step_sys = sys.get(step_id)?;
    let room = one_ref(&step_sys, "room");
    if old_id == new_id {
        return Ok(json!({ "step": step_id, "project": new_id, "room": room }));
    }
    let old_project = sys.get(&old_id)?;
    for (id, p) in [(old_id.as_str(), &old_project), (new_id, &new_project)] {
        if archived(p) {
            return Err(error(
                "projects.not_permitted",
                "the project is archived",
                json!({ "id": id, "art": "write" }),
                "reopen the project first; nothing moves into or out of an archived project",
            ));
        }
    }
    if !sys.ends(step_id, "predecessorLinks", 0, 1)?.is_empty()
        || !sys.ends(step_id, "successorLinks", 0, 1)?.is_empty()
    {
        return Err(violation(
            step_id,
            "project",
            None,
            None,
            "remove the step's dependencies before moving it to another project",
        ));
    }
    let new_sys = sys.get(new_id)?;
    let old_room = one_ref(&old_project, "room").ok_or("project has no project room")?;
    let new_room = one_ref(&new_sys, "room").ok_or("project has no project room")?;
    let new_read = one_ref(&new_sys, "attachedRoom").ok_or("project has no read room")?;
    // first a placement of its own in the new project room, so that the step never lies in no
    // room; its own placement in the old project room ends only once it is no longer a part of the
    // old project there (a placement through the whole is not removed on its own), or the old
    // project's manager would still write it. A step lying there only through its project has no
    // placement of its own to end.
    let mut ops = vec![
        json!({ "op": "place", "id": step_id, "room": new_room }),
        json!({ "op": "unlink", "id": step_id, "end": "stepProject", "target": old_id }),
        json!({ "op": "link", "reference": "projects:Step.stepProject", "from": step_id, "to": new_id }),
    ];
    if own_rooms(&step_sys).contains(&old_room) {
        ops.push(json!({ "op": "remove", "id": step_id, "room": old_room }));
    }
    // room operations last
    if let Some(r) = &room {
        ops.push(json!({ "op": "move", "id": r, "room": new_room }));
    }
    if let Some(r) = one_ref(&step_sys, "attachedRoom") {
        ops.push(json!({ "op": "move", "id": r, "room": new_read }));
    }
    sys.order(&with_versions(Value::Array(ops), expect))?;
    Ok(json!({ "step": step_id, "project": new_id, "room": room }))
}

/// What deleting one step costs in the write budget beyond its dependencies and `PER_MEMBER` for
/// each lead: the step, its group `lead` with its membership in `participants` and its
/// assignments, its two rooms and the placements that end with them. The kernel ends these with
/// what is deleted, and they count as writes all the same.
const STEP_COST: usize = 10;
/// What the last order of `removeProject` costs beyond `PER_MEMBER` for each member and manager:
/// the group `participants`, the groups `members` and `manager` with their memberships in it and
/// their assignments, the project and its two rooms.
const PROJECT_COST: usize = 16;
/// What one carrier named at `projectMembers`, `projectManager` or `stepLead` adds to the deletion
/// that ends its group: its membership there, and room for what else ends with it.
const PER_MEMBER: usize = 3;

/// The `cursor` the operations in sections answer while they are not done: a call with it goes on
/// where the earlier ones stopped and leaves `expectVersions` to the first call, whose writes
/// changed the versions named there.
const GO_ON: &str = "continue";

/// The first call of a removal checks every entry of `expectVersions` against the live objects
/// before it writes anything, also those it does not write itself (it may only move items, or find
/// the project archived): later calls leave the entries out. A mismatch is refused as the kernel
/// refuses it, with `version.changed`.
fn check_versions(sys: &dyn Host, expect: &Option<Map<String, Value>>) -> Result<(), String> {
    let Some(m) = expect else {
        return Ok(());
    };
    for (id, want) in m {
        let Some(v) = get_live(sys, id)? else {
            continue;
        };
        let Some(current) = v.get("_version").filter(|c| !c.is_null()) else {
            continue;
        };
        let as_text = |x: &Value| match x {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        if as_text(current) != as_text(want) {
            return Err(error(
                "version.changed",
                "the object changed since it was read",
                json!({ "id": id, "expected": as_text(want), "current": as_text(current) }),
                "read the object again and decide anew",
            ));
        }
    }
    Ok(())
}

/// Whether this call goes on with a removal (`cursor` given); any other value of `cursor` is
/// refused.
fn going_on(params: &Value) -> Result<bool, String> {
    match &params["cursor"] {
        Value::Null => Ok(false),
        Value::String(c) if c == GO_ON => Ok(true),
        _ => Err(bad_params(
            "cursor",
            "pass the cursor the previous call answered, or leave it out to start",
        )),
    }
}

/// Writes counted against `BUDGET` in one call. The first unit of a call is always taken, however
/// large, so that every call makes progress.
#[derive(Default)]
struct Spend {
    spent: usize,
}

impl Spend {
    fn take(&mut self, n: usize) -> bool {
        if self.spent > 0 && self.spent + n > BUDGET {
            return false;
        }
        self.spent += n;
        true
    }
}

/// The expected versions of the objects one call writes; the other entries wait for the call that
/// writes their object.
fn only_written(
    expect: &Option<Map<String, Value>>,
    written: &[String],
) -> Option<Map<String, Value>> {
    let m: Map<String, Value> = expect
        .as_ref()?
        .iter()
        .filter(|(k, _)| written.contains(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    (!m.is_empty()).then_some(m)
}

/// `params` without the expected versions of objects that no longer exist: an operation in
/// sections is called again with the same parameters after it deleted some of them.
fn without_gone(sys: &dyn Host, params: &Value) -> Result<Value, String> {
    let mut p = params.clone();
    if let Some(m) = p.get_mut("expectVersions").and_then(Value::as_object_mut) {
        let mut gone = vec![];
        for k in m.keys() {
            if get_live(sys, k)?.is_none() {
                gone.push(k.clone());
            }
        }
        for k in gone {
            m.remove(&k);
        }
    }
    Ok(p)
}

/// The pre-check before removing: no frozen item at `documents` or `relatedTasks` of any of
/// `holders` (the step, or the project and its steps). Items attached through `attachments` do not
/// count; that reference lies on the side of the project or step.
fn check_frozen(sys: &dyn Host, holders: &[String], hint: &str) -> Result<(), String> {
    let (mut items, mut total) = (vec![], 0usize);
    for holder in holders {
        for end in ["documents", "relatedTasks"] {
            for item in all_ends(sys, holder, end)? {
                if get_live(sys, &item)?.is_some_and(|v| v["frozen"] == true) {
                    total += 1;
                    if items.len() < MAX_LISTED {
                        items.push(json!({ "id": item, "holder": holder }));
                    }
                }
            }
        }
    }
    if total == 0 {
        return Ok(());
    }
    Err(error(
        "projects.has_frozen_items",
        "frozen items are attached, and they cannot be unlinked",
        json!({ "items": items, "total": total }),
        hint,
    ))
}

/// `removeStep`: `id`, optional `expectVersions` (the step and its dependencies) and `cursor`. The
/// caller needs write on the project. `expectVersions` is checked by the first call only (without
/// `cursor`): deleting a dependency changes the step's version, so later calls, which pass the
/// `cursor` of the answer, leave it out. Refuses with `projects.has_frozen_items` while a frozen item is attached
/// to the step through `concerns`. Works in sections within the write budget, as the carrier; each
/// call does what fits, in this order: (1) what lies only in the step room goes into the project
/// room, what lies only in the step's read room into the module room `projects/attached` (read by
/// the carrier only), and rooms below them are hung there as well; (2) the step's dependencies are
/// deleted, on both sides; (3) in the last call the step's group `lead`, the step, its read room and
/// its step room are deleted, and the memberships and assignments in the rooms end with them. Every
/// state between two calls is a valid step with less in its rooms and fewer dependencies. Returns
/// `{done, deletedRoom, moved, removedDependencies}`, the counts of this call; `done: false` asks
/// the caller to call again.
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
    let sys = host.system()?;
    let outgoing = all_ends(sys.as_ref(), id, "successorLinks")?;
    let incoming = all_ends(sys.as_ref(), id, "predecessorLinks")?;
    let mut checked: Vec<&str> = vec![id];
    checked.extend(outgoing.iter().map(String::as_str));
    checked.extend(incoming.iter().map(String::as_str));
    let expect = expected(&without_gone(sys.as_ref(), params)?, &checked)?;
    let expect = if going_on(params)? { None } else { expect };
    check_versions(sys.as_ref(), &expect)?;
    check_frozen(
        sys.as_ref(),
        &[id.to_string()],
        "set the step to cancelled instead of removing it",
    )?;
    let step_sys = sys.get(id)?;
    let project = sys.get(&project_id)?;
    let project_room = one_ref(&project, "room").ok_or("project has no project room")?;
    // what lies only in the step's read room goes where only the carrier reads it: in the
    // project's read room it would become a project attachment that nothing links any more
    let attached_root = module_room(sys.as_ref(), ROOM_ATTACHED)?;
    let own_rooms: Vec<(String, Option<String>)> = [
        (one_ref(&step_sys, "room"), Some(project_room)),
        (one_ref(&step_sys, "attachedRoom"), attached_root),
    ]
    .into_iter()
    .filter_map(|(r, to)| r.map(|r| (r, to)))
    .collect();
    let gone: BTreeSet<&str> = checked.iter().copied().collect();
    let own: BTreeSet<&str> = own_rooms.iter().map(|(r, _)| r.as_str()).collect();
    let mut spend = Spend::default();
    let (mut ops, mut written) = (vec![], vec![]);
    let mut complete = true;
    let mut moved = 0;
    let mut seen = BTreeSet::new();
    'rooms: for (room, to) in &own_rooms {
        let Some(to) = to else { continue };
        let (objects, rooms) = room_listing(sys.as_ref(), room)?;
        for obj in objects {
            if gone.contains(obj.as_str()) || !seen.insert(obj.clone()) {
                continue;
            }
            let view = sys.get(&obj)?;
            // the group `lead`, its memberships and the assignments end with the step's rooms
            if is_access(&view) || rooms_of(&view).iter().any(|r| !own.contains(r.as_str())) {
                continue;
            }
            if !spend.take(1) {
                complete = false;
                break 'rooms;
            }
            ops.push(json!({ "op": "place", "id": obj, "room": to }));
            moved += 1;
        }
        for child in rooms.iter().filter(|c| !own.contains(c.as_str())) {
            if !spend.take(1) {
                complete = false;
                break 'rooms;
            }
            ops.push(json!({ "op": "move", "id": child, "room": to }));
            moved += 1;
        }
    }
    let mut removed = 0;
    if complete {
        for d in outgoing.iter().chain(&incoming) {
            if written.contains(d) {
                continue;
            }
            if !spend.take(1) {
                complete = false;
                break;
            }
            ops.push(json!({ "op": "delete", "id": d }));
            written.push(d.clone());
            removed += 1;
        }
    }
    let leads = all_ends(sys.as_ref(), id, "stepLead")?.len();
    let last = complete && spend.take(STEP_COST + PER_MEMBER * leads);
    if last {
        // the group first: while it exists, the hook guardDelete refuses deleting the step
        if let Some(lead) = find_group(sys.as_ref(), id, LEAD)? {
            ops.push(json!({ "op": "delete", "id": lead }));
        }
        ops.push(json!({ "op": "delete", "id": id }));
        written.push(id.to_string());
        ops.extend(
            own_rooms
                .iter()
                .map(|(r, _)| json!({ "op": "delete", "id": r })),
        );
    }
    if !ops.is_empty() {
        sys.order(&with_versions(
            Value::Array(ops),
            only_written(&expect, &written),
        ))?;
    }
    // the project's status follows from the filter hooks of the deleted step
    Ok(json!({
        "done": last,
        "cursor": if last { None } else { Some(GO_ON) },
        "deletedRoom": if last { one_ref(&step_sys, "room") } else { None },
        "moved": moved,
        "removedDependencies": removed,
    }))
}

/// The statuses `reopenProject` sets.
const REOPEN_STATUSES: [&str; 5] = ["active", "planned", "on_hold", "done", "cancelled"];

/// `reopenProject`: `project`, optional `status` (`active` by default, or `planned`, `on_hold`,
/// `done`, `cancelled`) and `expectVersions`. The caller belongs to the project's group `manager`
/// or holds `projects:admin`; this is asked as the carrier, since in the archive the block stops
/// the manager's `write`. Sets the status as the carrier; the hook `settleAccess` ends the block and
/// the placement rule `archiveProject` hangs the project room back below `projects`. A project that
/// is not archived stays as it is. Returns `{project, status, reopened}`.
pub fn reopen_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param_str(params, "project")
        .ok_or_else(|| bad_params("project", "give the ID of the project"))?;
    let status = param_str(params, "status").unwrap_or("active");
    if !REOPEN_STATUSES.contains(&status) {
        return Err(bad_params(
            "status",
            "give active, planned, on_hold, done or cancelled",
        ));
    }
    get_kind(host, id, PROJECT, "project")?;
    let sys = host.system()?;
    if !access::manager_or_admin(sys.as_ref(), &host.me(), id)? {
        return Err(error(
            "projects.not_permitted",
            "only the project's manager or an administrator of projects reopens it",
            json!({ "id": id, "art": "reopen" }),
            "ask the project's manager or an administrator to reopen the project",
        ));
    }
    let project = sys.get(id)?;
    if !archived(&project) {
        expected(params, &[])?;
        let current = attr_str(&project, PROJECT, "status").unwrap_or("planned");
        return Ok(json!({ "project": id, "status": current, "reopened": false }));
    }
    let expect = expected(params, &[id])?;
    sys.order(&with_versions(
        json!([{ "op": "update", "id": id, "types": { PROJECT: { "status": status } } }]),
        expect,
    ))?;
    Ok(json!({ "project": id, "status": status, "reopened": true }))
}

/// Most entries a list in the parameters of an error names.
const MAX_LISTED: usize = 50;

/// `removeProject`: `id`, optional `expectVersions` (the project) and `cursor`. The caller belongs to the
/// project's group `manager` or holds `projects:admin`, also while the project is archived. Every
/// call first checks: no frozen item attached through `concerns` to the project or one of its steps
/// (`projects.has_frozen_items`), and nothing that is not part of the plan lying only in the
/// project's rooms (project room, read room, step rooms and their read rooms;
/// `projects.rooms_not_empty`). The first call then archives the project as the carrier, unless it
/// is archived already, so that nobody taking part writes while it is taken down, and answers
/// `done: false`. Each further call deletes as many steps as the write budget allows, each with its
/// dependencies, its group `lead` and its two rooms; the last deletes the group `participants`, the
/// project, its read room and its project room. Returns `{done, cursor, removedSteps, deletedRooms}`
/// for this call, with `archived: true` and `previousStatus` from the call that archived. While
/// `done` is `false`, call again with `cursor`. `expectVersions` is checked by the call that
/// archives (archiving changes the version); a call with `cursor` leaves it out, and so does every
/// call for a project archived before the removal began (nobody taking part changes it).
pub fn remove_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id =
        param_str(params, "id").ok_or_else(|| bad_params("id", "give the ID of the project"))?;
    get_kind(host, id, PROJECT, "id")?;
    let sys = host.system()?;
    // asked as the carrier: in an archived project the block stops the manager's `write`
    if !access::manager_or_admin(sys.as_ref(), &host.me(), id)? {
        return Err(error(
            "projects.not_permitted",
            "only the project's manager or an administrator of projects removes it",
            json!({ "id": id, "art": "remove" }),
            "ask the project's manager or an administrator to remove the project",
        ));
    }
    let expect = expected(params, &[id])?;
    let resumed = going_on(params)?;
    let project = sys.get(id)?;
    if resumed && !archived(&project) {
        // someone reopened the project between two calls: that stops the removal
        return Err(error(
            "projects.removal_interrupted",
            "the project was taken out of the archive while it was being removed",
            json!({ "id": id, "status": attr_str(&project, PROJECT, "status") }),
            "call removeProject again without cursor to start the removal anew",
        ));
    }
    let expect = if resumed { None } else { expect };
    check_versions(sys.as_ref(), &expect)?;
    let steps = all_ends(sys.as_ref(), id, "steps")?;
    let holders: Vec<String> = std::iter::once(id.to_string())
        .chain(steps.iter().cloned())
        .collect();
    check_frozen(
        sys.as_ref(),
        &holders,
        "archive the project instead of removing it",
    )?;
    // children before parents: the step read rooms, the step rooms, then the project's two rooms
    let mut step_views = vec![];
    let (mut step_reads, mut step_rooms) = (vec![], vec![]);
    for step in &steps {
        let v = sys.get(step)?;
        step_reads.extend(one_ref(&v, "attachedRoom"));
        step_rooms.extend(one_ref(&v, "room"));
        step_views.push((step.clone(), v));
    }
    let rooms: Vec<String> = step_reads
        .into_iter()
        .chain(step_rooms)
        .chain(one_ref(&project, "attachedRoom"))
        .chain(one_ref(&project, "room"))
        .collect();
    check_own_content(sys.as_ref(), &rooms)?;
    if !archived(&project) {
        sys.order(&with_versions(
            json!([{ "op": "update", "id": id, "types": { PROJECT: { "status": "archived" } } }]),
            expect,
        ))?;
        return Ok(json!({
            "done": false,
            "cursor": GO_ON,
            "archived": true,
            "previousStatus": attr_str(&project, PROJECT, "status"),
            "removedSteps": 0,
            "deletedRooms": [],
        }));
    }
    let mut spend = Spend::default();
    let (mut ops, mut deleted_rooms, mut deps_gone) = (vec![], vec![], BTreeSet::new());
    let mut removed = 0;
    let mut complete = true;
    for (step, v) in &step_views {
        let mut deps = all_ends(sys.as_ref(), step, "successorLinks")?;
        deps.extend(all_ends(sys.as_ref(), step, "predecessorLinks")?);
        for d in deps {
            if deps_gone.contains(&d) {
                continue;
            }
            if !spend.take(1) {
                complete = false;
                break;
            }
            ops.push(json!({ "op": "delete", "id": d }));
            deps_gone.insert(d);
        }
        let leads = all_ends(sys.as_ref(), step, "stepLead")?.len();
        if !complete || !spend.take(STEP_COST + PER_MEMBER * leads) {
            complete = false;
            break;
        }
        // the group first: while it exists, the hook guardDelete refuses deleting the step
        if let Some(lead) = find_group(sys.as_ref(), step, LEAD)? {
            ops.push(json!({ "op": "delete", "id": lead }));
        }
        ops.push(json!({ "op": "delete", "id": step }));
        for r in one_ref(v, "attachedRoom")
            .into_iter()
            .chain(one_ref(v, "room"))
        {
            ops.push(json!({ "op": "delete", "id": r }));
            deleted_rooms.push(r);
        }
        removed += 1;
    }
    let members = all_ends(sys.as_ref(), id, "projectMembers")?.len()
        + all_ends(sys.as_ref(), id, "projectManager")?.len();
    let last = complete && spend.take(PROJECT_COST + PER_MEMBER * members);
    if last {
        // the group first: while it exists, the hook guardDelete refuses deleting the project; the
        // other groups, memberships and assignments end with the rooms they lie in
        if let Some(g) = find_group(sys.as_ref(), id, PARTICIPANTS)? {
            ops.push(json!({ "op": "delete", "id": g }));
        }
        ops.push(json!({ "op": "delete", "id": id }));
        for r in one_ref(&project, "attachedRoom")
            .into_iter()
            .chain(one_ref(&project, "room"))
        {
            ops.push(json!({ "op": "delete", "id": r }));
            deleted_rooms.push(r);
        }
    }
    if !ops.is_empty() {
        sys.order(&Value::Array(ops))?;
    }
    Ok(json!({
        "done": last,
        "cursor": if last { None } else { Some(GO_ON) },
        "removedSteps": removed,
        "deletedRooms": deleted_rooms,
    }))
}

/// The pre-check on own content: nothing that is not part of the plan or of its access (groups,
/// memberships, assignments) may lie only in `rooms`, the project's rooms; a room below one of
/// them that is none of them counts as content too.
fn check_own_content(sys: &dyn Host, rooms: &[String]) -> Result<(), String> {
    let structure: BTreeSet<&str> = rooms.iter().map(String::as_str).collect();
    let (mut items, mut total) = (vec![], 0usize);
    for room in rooms {
        let (objects, children) = room_listing(sys, room)?;
        let mut own: Vec<String> = children
            .into_iter()
            .filter(|c| !structure.contains(c.as_str()))
            .collect();
        for obj in objects {
            let view = sys.get(&obj)?;
            if !is_plan_or_access(&view)
                && rooms_of(&view)
                    .iter()
                    .all(|r| structure.contains(r.as_str()))
            {
                own.push(obj);
            }
        }
        for obj in own {
            if !items.contains(&obj) {
                total += 1;
                if items.len() < MAX_LISTED {
                    items.push(obj);
                }
            }
        }
    }
    if total == 0 {
        return Ok(());
    }
    Err(error(
        "projects.rooms_not_empty",
        "something that is not part of the plan lies only in the project's rooms",
        json!({ "items": items, "total": total }),
        "move these items to rooms of their own first, or archive the project instead of removing it",
    ))
}

/// Whether the object is part of the plan (project, step, dependency) or of access.
fn is_plan_or_access(view: &Value) -> bool {
    let types = explicit_types(view);
    is_access(view)
        || !types.is_empty()
            && types
                .iter()
                .all(|t| [PROJECT, STEP, DEPENDENCY].contains(&t.as_str()))
}

/// The reference at `attachments` of a project or a step.
fn attachments_reference(target: &Value) -> &'static str {
    if carries(target, STEP) {
        "projects:Step.attachments"
    } else {
        "projects:Project.attachments"
    }
}

/// The end at an item that lists the projects or steps it is attached to.
fn attached_end(target: &Value) -> &'static str {
    if carries(target, STEP) {
        "attachedToSteps"
    } else {
        "attachedToProjects"
    }
}

/// Whether `id` is linked at `end` to `target`, read through the ends (a view lists at most 100
/// per end).
fn linked_to(host: &dyn Host, id: &str, end: &str, target: &str) -> Result<bool, String> {
    Ok(all_ends(host, id, end)?.iter().any(|x| x == target))
}

/// `fileItem`: `item` (a document or task) and `target` (a project or step). The caller needs write
/// on the target and on the item's document or task part. Links the item's `concerns` to the
/// target unless it is linked already, then as the carrier also places it into the target's room
/// (the project or step room); it stays in its other rooms. An item with another explicit type
/// (`reason: "subtype"`) or that is a part of another object (`"part"`) is linked but not placed;
/// `"already"` means it lies in the room. A frozen item can no longer be linked through its own
/// `concerns`: it is linked at the target's `attachments` instead, which needs only read on it, and
/// shared for reading (`"frozen"`); one already linked through `concerns` is left as it is.
/// `linked` tells whether this call made the link. Returns `{linked, placed, room}` or
/// `{linked, placed: false, reason}`.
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
    if item["frozen"] == true {
        // linked through its own `concerns` before it was frozen: shared already
        if linked_to(host, item_id, "concerns", target_id)? {
            expected(params, &[])?;
            return Ok(json!({ "linked": false, "placed": false, "reason": "frozen" }));
        }
        let already = linked_to(host, item_id, attached_end(&target), target_id)?;
        let checked: Vec<&str> = if already { vec![] } else { vec![target_id] };
        let expect = expected(params, &checked)?;
        if !already {
            host.order(&with_versions(
                json!([{ "op": "link", "reference": attachments_reference(&target), "from": target_id, "to": item_id }]),
                expect,
            ))?;
        }
        return Ok(json!({ "linked": !already, "placed": false, "reason": "frozen" }));
    }
    require(
        host,
        item_id,
        &format!("write@{item_type}"),
        "only who may change the item files it; attaching does not make it writable",
    )?;
    let already = linked_to(host, item_id, "concerns", target_id)?;
    // Whether the item carries other types is decided on the carrier's view, not the caller's: a
    // view lists only the types its identity may read, so a caller who cannot read a mail part
    // would see a plain document. The carrier reads every type in the root room, so it sees them all.
    let sys = host.system()?;
    let item_sys = sys.get(item_id)?;
    let place_into = if placeable(&item_sys) {
        let room = one_ref(&sys.get(target_id)?, "room").ok_or("the target has no room")?;
        let here = rooms_of(&item_sys).contains(&room);
        Some((room, !here))
    } else {
        None
    };
    // the versions the kernel can check: those of the objects this call writes or places
    let checked: Vec<&str> = match (already, matches!(place_into, Some((_, true)))) {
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
    let Some((room, must_place)) = place_into else {
        let reason = if only_placeable_types(&item_sys) {
            "part"
        } else {
            "subtype"
        };
        return Ok(json!({ "linked": !already, "placed": false, "reason": reason }));
    };
    if !must_place {
        return Ok(json!({ "linked": !already, "placed": false, "reason": "already" }));
    }
    sys.order(&with_versions(
        json!([{ "op": "place", "id": item_id, "room": room }]),
        expect,
    ))?;
    Ok(json!({ "linked": !already, "placed": true, "room": room }))
}

// ---------- hooks ----------

fn hook_id(params: &Value) -> Result<&str, String> {
    param_str(params, "id")
        .ok_or_else(|| bad_params("id", "hooks are called by the kernel with the object's ID"))
}

/// The object's view, or `None` if it is gone by the end of the order.
fn get_live(sys: &dyn Host, id: &str) -> Result<Option<Value>, String> {
    match sys.get(id) {
        Ok(v) => Ok(Some(v)),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// An item was linked at or unlinked from `attachments` of a project or step (phase `after`): as
/// the carrier, the hook keeps a placement of its own (origin `own`) in the read room of the
/// project or step, also where the item lies there already through the placement rule of
/// `concerns` (origin `rule`); the two stand side by side and each ends on its own. On unlink it
/// ends only its own placement, and only once `attachments` of that project or step no longer names
/// the item; the rule's placement stays as long as `concerns` does, and the hook's own placement
/// keeps the item in the read room when `concerns` goes first. An own placement that is the item's
/// last placement anywhere stays (a stranded item). Only items with a document or task part can be
/// attached (`projects.wrong_type`), and only by an identity that reads every document and task
/// part of the item (`projects.not_permitted`).
pub fn settle_attachments(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let item_id = param_str(params, "other")
        .ok_or_else(|| bad_params("other", "hooks on links are called with the other end"))?;
    let linked = match params["on"].as_str() {
        Some("link") => true,
        Some("unlink") => false,
        _ => return Ok(json!({})),
    };
    let sys = host.system()?;
    let Some(holder) = get_live(sys.as_ref(), id)? else {
        return Ok(json!({}));
    };
    // the carrier reads documents and tasks wherever they lie, and anything in the module's rooms
    let item = get_live(sys.as_ref(), item_id)?;
    let attachable = item
        .as_ref()
        .is_some_and(|v| carries(v, DOCUMENT) || carries(v, TASK));
    if linked && !attachable {
        return Err(error(
            "projects.wrong_type",
            "only documents and tasks can be attached",
            json!({ "param": "attachments", "id": item_id }),
            "attach a document, a task or an object of a subtype of them, such as a mail",
        ));
    }
    let room = one_ref(&holder, "attachedRoom");
    if linked && room.is_none() {
        // nothing would check the link later: whatever places the item afterwards (the
        // reconciliation) trusts that every link at `attachments` passed the read check here
        let new_step = carries(&holder, STEP) && one_ref(&holder, "stepProject").is_none();
        return Err(error(
            "projects.no_read_room",
            "the project or step has no read room yet",
            json!({ "id": id, "param": "attachments" }),
            if new_step {
                "link the step to its project first; an earlier operation of the same order is \
                 enough"
            } else {
                "ask an administrator of projects to run repairAccess for the project, which \
                 creates the missing read room"
            },
        ));
    }
    let (Some(item), Some(room)) = (item, room) else {
        return Ok(json!({}));
    };
    if linked {
        check_reads_item(host, item_id, &item)?;
    }
    let own_here = own_rooms(&item).contains(&room);
    if linked && !own_here {
        sys.order(&json!([{ "op": "place", "id": item_id, "room": room }]))?;
    } else if !linked
        && own_here
        && placement_count(&item) > 1
        && !linked_to(sys.as_ref(), item_id, attached_end(&holder), id)?
    {
        sys.order(&json!([{ "op": "remove", "id": item_id, "room": room }]))?;
    }
    Ok(json!({}))
}

/// Who shares passes on only the reading he has: the identity of the order must read every part
/// of the item that a read room makes readable.
fn check_reads_item(host: &dyn Host, item_id: &str, item: &Value) -> Result<(), String> {
    for t in READABLE.iter().filter(|t| carries(item, t)) {
        if !host.may(item_id, &format!("read@{t}"))? {
            return Err(error(
                "projects.not_permitted",
                "the caller may not read the item it attaches",
                json!({ "id": item_id, "art": format!("read@{t}") }),
                "attach only items you can read in full",
            ));
        }
    }
    Ok(())
}

/// Whether an item may lie at `attachments` at all: it carries a document or task part.
fn attachable(item: &Value) -> bool {
    carries(item, DOCUMENT) || carries(item, TASK)
}

/// The items at `attachments` of a project or step that is being built: they were linked before
/// it had a read room, so `settleAttachments` did not check them; they must be documents or tasks
/// and the identity of the order must read them in full, before anything places them.
fn check_attached_before(host: &dyn Host, sys: &dyn Host, id: &str) -> Result<(), String> {
    for item_id in all_ends(sys, id, "attachments")? {
        let Some(item) = get_live(sys, &item_id)? else {
            continue;
        };
        if !attachable(&item) {
            return Err(error(
                "projects.wrong_type",
                "only documents and tasks can be attached",
                json!({ "param": "attachments", "id": item_id }),
                "attach a document, a task or an object of a subtype of them, such as a mail",
            ));
        }
        check_reads_item(host, &item_id, &item)?;
    }
    Ok(())
}

// ---------- rooms in their place ----------
//
// Only the module's carrier links the room ends, and the kernel protects them; these checks keep
// the rooms where the rights expect them, whoever writes. They run on the end state of the order
// (phase `commit`) and never trust the hook's `other`: the kernel calls a commit hook once per
// object and lists every event of the order in `triggers`.

/// The ends at a room that name what it is the room of.
const ROOM_ENDS: [&str; 4] = [
    "roomProject",
    "attachedOfProject",
    "roomStep",
    "attachedOfStep",
];

fn foreign_room(holder: &str, room: &str, hint: &str) -> String {
    error(
        "projects.foreign_room",
        "the room does not belong here",
        json!({ "holder": holder, "room": room }),
        hint,
    )
}

/// Whether `room` lies directly below `parent` and is the room (at `end`) of `holder` and nothing
/// else. A room that is gone does not.
fn room_in_place(
    sys: &dyn Host,
    room: &str,
    parent: Option<&str>,
    end: &str,
    holder: &str,
) -> Result<bool, String> {
    let Some(r) = get_live(sys, room)? else {
        return Ok(false);
    };
    let only_holder = ROOM_ENDS.iter().all(|e| {
        let ids = r["references"][*e].as_array().cloned().unwrap_or_default();
        if *e == end {
            ids.len() == 1 && ids[0] == holder
        } else {
            ids.is_empty()
        }
    });
    Ok(parent.is_some() && one_ref(&r, "parent").as_deref() == parent && only_holder)
}

/// A project's room lies directly below `projects`, or below `projects/archive` exactly while the
/// project is archived; its read room lies directly below `projects/attached`. Each is the room of
/// this project only, and the project lies of its own in its project room only.
fn check_project_rooms(sys: &dyn Host, project: &str) -> Result<(), String> {
    let Some(p) = get_live(sys, project)? else {
        return Ok(());
    };
    if let Some(room) = one_ref(&p, "room") {
        let (parent, hint) = if archived(&p) {
            (
                ROOM_ARCHIVE,
                "an archived project's room lies directly below projects/archive",
            )
        } else {
            (
                ROOM_PROJECTS,
                "a project's room lies directly below projects unless the project is archived; project rooms are created by createProject",
            )
        };
        let parent = module_room(sys, parent)?;
        if !room_in_place(sys, &room, parent.as_deref(), "roomProject", project)? {
            return Err(foreign_room(project, &room, hint));
        }
        if let Some(other) = own_rooms(&p).into_iter().find(|r| *r != room) {
            return Err(foreign_room(
                project,
                &other,
                "a project lies in its project room only; documents and tasks are attached to it, not the project placed elsewhere",
            ));
        }
    }
    if let Some(room) = one_ref(&p, "attachedRoom") {
        let parent = module_room(sys, ROOM_ATTACHED)?;
        if !room_in_place(sys, &room, parent.as_deref(), "attachedOfProject", project)? {
            return Err(foreign_room(
                project,
                &room,
                "a project's read room lies directly below projects/attached; it is created by createProject",
            ));
        }
    }
    Ok(())
}

/// A step lies of its own only in its project's room (in its step room it lies through the placement
/// rule `stepInRoom`). Its room lies directly below its project's room, its read room directly below
/// the project's read room; each is the room of this step only.
fn check_step_rooms(sys: &dyn Host, step_id: &str) -> Result<(), String> {
    let Some(step) = get_live(sys, step_id)? else {
        return Ok(());
    };
    let Some(project) = one_ref(&step, "stepProject") else {
        return Ok(());
    };
    let Some(p) = get_live(sys, &project)? else {
        return Ok(());
    };
    if let Some(project_room) = one_ref(&p, "room")
        && let Some(other) = own_rooms(&step).into_iter().find(|r| *r != project_room)
    {
        return Err(foreign_room(
            step_id,
            &other,
            "a step lies in its project's room of its own, and in its step room through the module's rule; use moveStep to move it",
        ));
    }
    if let Some(room) = one_ref(&step, "room")
        && !room_in_place(
            sys,
            &room,
            one_ref(&p, "room").as_deref(),
            "roomStep",
            step_id,
        )?
    {
        return Err(foreign_room(
            step_id,
            &room,
            "a step's room lies directly below its project's room; step rooms are created by addStep and moved by moveStep",
        ));
    }
    if let Some(room) = one_ref(&step, "attachedRoom")
        && !room_in_place(
            sys,
            &room,
            one_ref(&p, "attachedRoom").as_deref(),
            "attachedOfStep",
            step_id,
        )?
    {
        return Err(foreign_room(
            step_id,
            &room,
            "a step's read room lies directly below its project's read room; it is created by addStep and moved by moveStep",
        ));
    }
    Ok(())
}

/// A new dependency lies of its own only in the project room of its successor's project.
fn check_dependency_room(sys: &dyn Host, id: &str, dep: &Value, succ: &str) -> Result<(), String> {
    let Some(project) = get_live(sys, succ)?.and_then(|s| one_ref(&s, "stepProject")) else {
        return Ok(());
    };
    let room = get_live(sys, &project)?.and_then(|p| one_ref(&p, "room"));
    if let Some(room) = room
        && let Some(other) = own_rooms(dep).into_iter().find(|r| *r != room)
    {
        return Err(foreign_room(
            id,
            &other,
            "a dependency lies in its project's room; create it with addDependency",
        ));
    }
    Ok(())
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

/// Refuse unless the caller (`host`, the identity of the order) may write `project`. A project or
/// object that is gone needs nothing.
fn caller_writes(
    host: &dyn Host,
    sys: &dyn Host,
    project: &str,
    params: Value,
    description: &str,
    hint: &str,
) -> Result<(), String> {
    if get_live(sys, project)?.is_none() || host.may(project, "write")? {
        return Ok(());
    }
    Err(error("projects.not_permitted", description, params, hint))
}

/// On the end state of an order (phase `commit`, read-only), once per object with every event in
/// `triggers`. A dependency: the caller's write on the successor's project, on creation its room,
/// its rules and those of its successor. A project: on creation the manager rule, then its rooms
/// (`check_project_rooms`). A step: on a new or ended project
/// the caller's write on that project; its schedule rules; on creation, a new project or a new
/// room also its rooms (`check_step_rooms`).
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
            // the lead of a step writes it, and with it its dependencies (parts of it); the plan's
            // dependencies are changed only by who writes the project
            if let Some(project) =
                get_live(sys.as_ref(), &succ)?.and_then(|s| one_ref(&s, "stepProject"))
            {
                caller_writes(
                    host,
                    sys.as_ref(),
                    &project,
                    json!({ "id": project, "art": "write", "dependency": id }),
                    "the caller may not change the project's dependencies",
                    "ask the project's manager to change the dependency",
                )?;
            }
            if ts.iter().any(|t| t["on"] == "create") {
                check_dependency_room(sys.as_ref(), id, &dep, &succ)?;
            }
            check_dependency(sys.as_ref(), &pred, &succ, Some(id))?;
            check_step(sys.as_ref(), &succ)?;
        }
        Some(PROJECT) => {
            if ts.iter().any(|t| t["on"] == "create") {
                access::check_manager_rule(host, sys.as_ref(), id)?;
            }
            check_project_rooms(sys.as_ref(), id)?
        }
        _ => {
            let created = ts.iter().any(|t| t["on"] == "create");
            let moved: Vec<String> = others(&ts, "link", "stepProject")
                .into_iter()
                .chain(others(&ts, "unlink", "stepProject"))
                .collect();
            if !created && get_live(sys.as_ref(), id)?.is_some() {
                for p in &moved {
                    caller_writes(
                        host,
                        sys.as_ref(),
                        p,
                        json!({ "step": id, "project": p }),
                        "the caller may not move the step to or from this project",
                        "moving a step to another project needs write on both projects; use moveStep",
                    )?;
                }
            }
            check_step(sys.as_ref(), id)?;
            if created
                || !moved.is_empty()
                || !others(&ts, "link", "room").is_empty()
                || !others(&ts, "link", "attachedRoom").is_empty()
            {
                check_step_rooms(sys.as_ref(), id)?;
            }
        }
    }
    Ok(json!({}))
}

/// A step entered the done steps: progress 100 unless it is already, then the project's status.
pub fn on_step_done(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let sys = host.system()?;
    let Some(step) = get_live(sys.as_ref(), id)? else {
        return Ok(json!({}));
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
/// from a project: recompute the status of the project concerned.
pub fn settle_project_hook(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let sys = host.system()?;
    let project = if params["on"] == "link" || params["on"] == "unlink" {
        param_str(params, "other").map(String::from)
    } else if params["deleted"] == true {
        // as the deleting identity could read it; without it there is nothing to settle
        one_ref(&params["old"], "stepProject")
    } else {
        get_live(sys.as_ref(), id)?.and_then(|step| one_ref(&step, "stepProject"))
    };
    if let Some(p) = project {
        settle(sys.as_ref(), &p)?;
    }
    Ok(json!({}))
}

/// Recompute a project's status from its steps; writes only on a change. A project that is
/// cancelled, on hold or archived stays. It becomes `done` when every step is done or cancelled and
/// at least one is done; a `done` project for which that no longer holds becomes `active`.
pub fn settle(sys: &dyn Host, project_id: &str) -> Result<(), String> {
    let Some(project) = get_live(sys, project_id)? else {
        return Ok(());
    };
    let current = attr_str(&project, PROJECT, "status")
        .unwrap_or("planned")
        .to_string();
    if ["cancelled", "on_hold", "archived"].contains(&current.as_str()) {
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
