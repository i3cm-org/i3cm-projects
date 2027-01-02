//! Operations and hooks of the projects module, written against a small `Host` trait so that they
//! can be tested without the kernel. The component (`projects-ops`) implements `Host` on the
//! kernel's connection.
//!
//! Rights come from the profiles and rooms. The operations are comfort: they write in the caller's
//! identity what the caller may write directly, and the hooks check those writes as they check any
//! order. The module's carrier `projects:system`, which grants, writes only in hooks (rooms,
//! groups, memberships, assignments, placements in read rooms), in the schedule `repairQueue` and in
//! four operations, after asking the caller's right of its profiles (`removeStep`, `removeArea`,
//! `repairAccess`, `retryRepair`); no operation asks whether the caller is a person. The carrier `projects:clerk`, which
//! never grants, does in some operations, after they checked the caller, what the kernel offers
//! the caller no right for: placing filed items and moved steps, taking a state type off an
//! archived project, freezing an archived project for good (`archiveProject`), and reading what a
//! check needs. Each call runs in one order: all or nothing. Removing a step or a project and
//! the full reconciliation (`repairAccess`, the lifecycle hook `upgradeAccess`) work in sections
//! within a write budget: each call does what fits and answers whether it is done, and every state
//! between two calls is a valid one. The hooks read as the carrier and write the rooms, groups,
//! assignments and placements a change needs as the carrier. The state of a project is a set of
//! types attached to it; its progress is computed from its steps and stored nowhere (`state`).
//!
//! Rights are asked with `may` before anything is written; `createProject` asks nothing, there the
//! kernel decides on the creation in the caller's identity. A failed `order` aborts the whole order
//! even if the code catches the error, so nothing here tries a write to find out whether it works.
//! Schedule and room rules are checked once on the end state of an order (phase `transaction`,
//! hook `checkPlan`), as the carrier. The rules about who changes the plan ask the rights of the
//! writer, so they run before each write (phase `before`, hook `guardPlan`).

use chrono::{Duration, NaiveDate};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, VecDeque};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

mod access;
mod areas;
mod copy;
mod ends;
mod folders;
mod memo;
mod parties;
mod remove;
mod repair;
mod seats;
mod state;
#[cfg(test)]
mod tests;

use access::{ACCESS_TYPES, own_rooms};
pub use access::{guard_delete, settle_access};
pub use areas::{AREA, AREA_ACCESS, guard_area, remove_area};
pub use copy::clone_project;
pub use folders::{FOLDER, PROJECT_FOLDER, guard_folder, move_folder, remove_folder};
pub use parties::{
    KEY_CONTRIBUTOR, KEY_MANAGER, KEY_MEMBER, PARTY, ROLE_KIND, check_parties, guard_party,
    guard_role, hand_over_project, setup_roles,
};
pub use remove::{DEPENDENCY_COST, READ_BUDGET, remove_step};
pub use repair::{
    ATTEMPT_MINUTE_SECS, BUDGET, FAILURE_LIMIT, repair_access, repair_queue, retry_repair,
    upgrade_access,
};
use state::archived;
pub use state::{
    ARCHIVED, CANCELLED, NEEDS_REPAIR, ON_HOLD, archive_project, cancel_project, close_project,
    guard_freeze, guard_state, hold_project, project_state, reopen_project, resume_project,
};

pub const CARRIER: &str = "projects:system";
/// The module's carrier without `grant`, for what operations do on the caller's behalf that the
/// kernel offers no direct right for (see `clerk` in `module.ts`).
pub const CLERK: &str = "projects:clerk";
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
/// Types `tasks` attaches to a task later (its marker of an open task and the record of an
/// escalation, both requiring `tasks:Task`): from kernel 0.13.0-beta.3 on moving needs the right on
/// one type the object was created with, and such types go along without a right of their own, so
/// they do not keep an item from being placed.
const GOES_ALONG: [&str; 2] = ["tasks:Open", "tasks:Escalation"];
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

/// A local name for an object that an `order` creates (`"ref"`), unique in the whole order. The
/// kernel keeps local names for the whole order, across every `order` call of the operation, of
/// each hook that runs in it and of a caller that called the operation, so a fixed name such as
/// `"r"` clashes as soon as two calls create something (`order.duplicate_ref`). The name carries
/// the module, what is created (`kind`) and the object it is created for (`anchor`), a number drawn
/// once per instance of the component (each call of an operation or hook runs in an instance of
/// its own, also when the same hook runs twice in one order) and a count within the instance.
pub(crate) fn local(kind: &str, anchor: &str) -> String {
    static NONCE: OnceLock<u64> = OnceLock::new();
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let nonce = *NONCE.get_or_init(|| {
        use std::hash::BuildHasher;
        std::hash::RandomState::new().hash_one(0u8)
    });
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    format!("projects:{kind}:{anchor}:{nonce:016x}:{n}")
}

/// What the operations need from the kernel. Every call is checked against the rights of the
/// handle's identity.
pub trait Host {
    /// The account the handle acts as.
    fn me(&self) -> String;
    /// One object: `room`, `types` (`[{type, implied}]`), `parts` (`[{type, attributes}]`),
    /// `references` (`{end: [id, …]}`, at most 100 per end) and `referencesTruncated`.
    fn get(&self, id: &str) -> Result<Value, String>;
    /// One object as `get`, with `references` for the ends named in `ends` only (none for an
    /// empty list; the kernel's `get-with`). `get` checks read on every target of every end, which
    /// for an object many others point at (an account, a group, a folder with many sub-folders)
    /// costs hundreds of statements; naming the ends needed reads only those. A handle without
    /// `get-with` answers the full view, which holds the ends named as well.
    fn get_with(&self, id: &str, ends: &[&str]) -> Result<Value, String> {
        let _ = ends;
        self.get(id)
    }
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
    /// What stands in the way of deleting `ids` if the open order deleted them now (`blockers`,
    /// i3cm:module 0.13.0): `{blockers: [{object, type, field, target, transaction?}], total,
    /// more_hidden, hidden_settings?, total_capped?}`, at most 100 blockers the handle's identity
    /// may read, `total` counted up to 1000 (`total_capped` then). For an id this order deleted
    /// already, what still points at it (no read right needed); any other id is deleted on trial
    /// without hooks and undone, and one the identity cannot read answers `object.not_found`. An
    /// empty list answers what the order's own deletes so far leave in the way. A trial refused for
    /// another reason answers that error (`object.frozen`, `room.not_empty`, …), or
    /// `blockers.unavailable` where it would name what the identity cannot read. Read-only: never
    /// aborts the order.
    fn blockers(&self, ids: &[String]) -> Result<Value, String>;
    /// The seats of a room with their direct holders (`seat-holders`, kernel feature `seats`):
    /// `{"seats": [{"name", "holders": [{"id", "type"}]}]}`, `type` `account` or `group`; a room
    /// without a kind answers no seats, one the handle's identity does not read
    /// `object.not_found`.
    fn seat_holders(&self, room: &str) -> Result<Value, String>;
    /// The seats `carrier` (an account or a group) holds (`seats-of`, kernel feature `seats`),
    /// itself or through groups it belongs to: `{"seats": [{"room", "seat", "kind", "via"?}]}`,
    /// `via` the group of its own it holds the seat through; rooms the handle's identity reads
    /// only.
    fn seats_of(&self, carrier: &str) -> Result<Value, String>;
    /// A room's protection against writing (`room-protection`, kernel feature
    /// `host-room-protection`): `{"id", "protected", "protectedAt", "protectedBy", "_may":
    /// {"protect"}}`, `protected` whether the room is protected, itself or through a room above it,
    /// `protectedBy` the nearest protected room on its path (the room itself first; `null` when
    /// none): the room protects itself where `protectedBy` names it. Read with the protection as
    /// this handle sees it: the kernel keeps it per handle, so a `protect` or `unprotect` of this
    /// handle counts at once, one of another handle only for handles made after it. A room the handle's identity
    /// neither reads nor may protect is `room.unknown` (the module's carriers hold `protect` on
    /// the module's rooms).
    fn room_protection(&self, room: &str) -> Result<Value, String>;
    /// A handle acting as the module's carrier `projects:system`, which grants: only hooks use it
    /// (and removeStep, removeArea and repairAccess, after checking the caller's right).
    fn system(&self) -> Result<Box<dyn Host + '_>, String>;
    /// A handle acting as the module's carrier `projects:clerk`, which reads, places items and
    /// steps, and takes state types off an archived project, and never grants.
    fn clerk(&self) -> Result<Box<dyn Host + '_>, String>;
    /// Now, RFC 3339 in UTC to the second, from the clock of the runtime.
    fn now(&self) -> String {
        chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    }
}

/// The HTTP status a module error answers with; 400 for `projects.bad_params`,
/// `projects.wrong_type` and `projects.unknown_operation`. `room.protected`, which the module
/// writes with the kernel's id, answers 403 as the kernel's own refusal does (from kernel
/// 0.13.0-beta.7 on the kernel keeps 403 for it).
fn status_of(id: &str) -> u16 {
    match id {
        "projects.not_permitted" => 404,
        "room.protected" => 403,
        "projects.not_deletable"
        | "projects.state_conflict"
        | "projects.cancel_final"
        | "projects.state_on_create"
        | "projects.status_deprecated"
        | "projects.manager_count"
        | "projects.role_cardinality"
        | "projects.role_minimum"
        | "projects.role_in_use"
        | "projects.module_role"
        | "projects.party_filled"
        | "projects.ambiguous"
        | "projects.end_fixed"
        | "projects.end_set"
        | "projects.end_taken"
        | "projects.area_manager"
        | "projects.area_foreign"
        | "projects.area_moves"
        | "projects.area_not_empty"
        | "projects.area_removing"
        | "projects.seats_changed"
        | "projects.entry_linked"
        | "projects.too_many_areas"
        | "projects.too_many_folders"
        | "projects.folder_foreign"
        | "projects.folder_moves"
        | "projects.folder_fixed"
        | "projects.folder_plain"
        | "projects.folder_room"
        | "projects.folder_cycle"
        | "projects.folder_type_fixed"
        | "projects.upgrade_unsupported"
        | "projects.area_room_missing"
        | "projects.general_missing"
        | "projects.dependency_exists"
        | "projects.rooms_not_empty"
        | "projects.use_operation"
        | "projects.has_frozen_items"
        | "projects.referenced"
        | "projects.task_linked"
        | "projects.frozen"
        | "projects.not_converted"
        | "projects.open_finding"
        | "projects.clone_has_subtasks"
        | "projects.clone_refused"
        | "projects.freeze_with_project"
        | "projects.role_frozen"
        | "projects.too_large"
        | "projects.no_read_room"
        | "projects.out_of_reach"
        | "projects.queue_refused"
        | "projects.completed"
        | "projects.not_freezable"
        | "version.changed" => 409,
        "projects.schedule_violated"
        | "projects.dependency_cycle"
        | "projects.too_many_dependencies"
        | "projects.too_many_steps"
        | "projects.foreign_room"
        | "projects.too_many_groups"
        | "projects.needs_repair_incomplete"
        | "projects.ambiguous_value"
        | "projects.party_needs_account" => 422,
        _ => 400,
    }
}

/// Refuses with `projects.referenced` (409) while live references from outside point at what the
/// open order deletes, as `blockers` reads them for `host`: asked with the caller's handle, it names
/// only what the caller may read (`more_hidden` for the rest). `ask` empty asks about the whole
/// order so far: every delete in it, the parts and records of rights that went along included,
/// which is what the kernel checks at the end of the order (`object.referenced`); otherwise the
/// kernel deletes the ids of `ask` on trial (or, for one the order deleted already, lists what
/// still points at it). `named` is what `params.ids` names: only the object the caller asked to
/// remove, never a room or group of the module. Blockers of `skip` (type, field) are passed over:
/// references the call releases itself later. A list that holds only those, with more beyond it,
/// passes too: the kernel's check at the end of the order still stands.
pub(crate) fn refuse_referenced(
    host: &dyn Host,
    ask: &[String],
    named: &[&str],
    skip: &[(&str, &str)],
    description: &str,
    hint: &str,
) -> Result<(), String> {
    refuse_referenced_except(host, ask, named, skip, &[], description, hint)
}

/// As `refuse_referenced`, passing over the blockers `objects` as well (objects the caller deletes
/// itself later, such as the parties named for an area).
#[allow(clippy::too_many_arguments)]
pub(crate) fn refuse_referenced_except(
    host: &dyn Host,
    ask: &[String],
    named: &[&str],
    skip: &[(&str, &str)],
    objects: &[String],
    description: &str,
    hint: &str,
) -> Result<(), String> {
    let answer = host.blockers(ask)?;
    let listed = answer["blockers"].as_array().cloned().unwrap_or_default();
    let n = listed.len();
    let kept: Vec<Value> = listed
        .into_iter()
        .filter(|b| {
            !skip
                .iter()
                .any(|(t, f)| b["type"] == *t && b["field"] == *f)
                && !b["object"]
                    .as_str()
                    .is_some_and(|o| objects.iter().any(|x| x == o))
        })
        .collect();
    let hidden = answer["more_hidden"] == true;
    if kept.is_empty() && !hidden {
        return Ok(());
    }
    let total = answer["total"].as_u64().unwrap_or(n as u64);
    let mut params = json!({
        "ids": named,
        "blockers": kept,
        "total": total.saturating_sub((n - kept.len()) as u64),
        "more_hidden": hidden,
    });
    for flag in ["hidden_settings", "total_capped"] {
        if answer[flag] == true {
            params[flag] = json!(true);
        }
    }
    Err(error("projects.referenced", description, params, hint))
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

/// Whether a view of `get` is of an object the open order deleted: the kernel answers such an
/// object (one that existed before the order) as it was, marked `"deleted": true`, where it once
/// answered `object.not_found`. Both mean "gone" to the module.
fn is_deleted(view: &Value) -> bool {
    view["deleted"] == true
}

/// Run an operation or hook by name.
pub fn dispatch(host: &dyn Host, op: &str, params: &Value) -> Result<Value, String> {
    // the time of the call counts from here (`seats::unseats_in_time`)
    let _clock = seats::CallClock::begin();
    match op {
        "createProject" => create_project(host, params),
        "cloneProject" => clone_project(host, params),
        "addStep" => add_step(host, params),
        "setStepLead" => set_step_lead(host, params),
        "addDependency" => add_dependency(host, params),
        "moveStep" => move_step(host, params),
        "removeStep" => remove_step(host, params),
        "fileItem" => file_item(host, params),
        "closeProject" => close_project(host, params),
        "holdProject" => hold_project(host, params),
        "resumeProject" => resume_project(host, params),
        "cancelProject" => cancel_project(host, params),
        "reopenProject" => reopen_project(host, params),
        "archiveProject" => archive_project(host, params),
        "projectState" => project_state(host, params),
        "repairAccess" => repair_access(host, params),
        "upgradeAccess" => upgrade_access(host, params),
        "repairQueue" => repair_queue(host, params),
        "retryRepair" => retry_repair(host, params),
        "settleFinding" => repair::settle_finding(host, params),
        "settleAccount" => seats::settle_account(host, params),
        "settleAccess" => settle_access(host, params),
        "guardDelete" => guard_delete(host, params),
        "settleAttachments" => settle_attachments(host, params),
        "checkPlan" => check_plan(host, params),
        "guardPlan" => guard_plan(host, params),
        "guardState" => guard_state(host, params),
        "guardFreeze" => guard_freeze(host, params),
        "checkParties" => check_parties(host, params),
        "guardRole" => guard_role(host, params),
        "guardParty" => guard_party(host, params),
        "handOverProject" => hand_over_project(host, params),
        "removeParty" => parties::remove_party(host, params),
        "removeFolder" => remove_folder(host, params),
        "moveFolder" => move_folder(host, params),
        "guardFolder" => guard_folder(host, params),
        "removeArea" => remove_area(host, params),
        "guardArea" => guard_area(host, params),
        "guardEnds" => ends::guard_ends(host, params),
        "guardTypes" => ends::guard_types(host, params),
        "checkFolders" => folders::check_folders(host, params),
        "setupRoles" => setup_roles(host, params),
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
    let types = explicit_types(view);
    types.iter().any(|t| PLACEABLE.contains(&t.as_str()))
        && types
            .iter()
            .all(|t| PLACEABLE.contains(&t.as_str()) || GOES_ALONG.contains(&t.as_str()))
}

/// Whether the object is a group, membership or assignment: access the module keeps, not content.
/// A group stays one whatever other modules attach to it (`tasks:Tray` on an assignee, say).
fn is_access(view: &Value) -> bool {
    let types = explicit_types(view);
    types.iter().any(|t| t == access::GROUP)
        || types.iter().any(|t| ACCESS_TYPES.contains(&t.as_str()))
            && types.iter().all(|t| {
                ACCESS_TYPES.contains(&t.as_str())
                    || access::ACCESS_SUPERTYPES.contains(&t.as_str())
            })
}

/// Page size and pages of the count of tasks assigned to a group the module deletes.
const ASSIGNED_PAGE: u32 = 100;
const ASSIGNED_PAGES: u32 = 2;

/// The tasks assigned to groups a removal deletes, which lose that assignee with them (a weak
/// reference): counted for the answer only, at most `ASSIGNED_PAGES` pages per group (`capped`
/// then), and never in the way of the delete: a read that fails makes the count unknown.
#[derive(Default)]
pub(crate) struct Unassigned {
    count: usize,
    capped: bool,
    unknown: bool,
}

impl Unassigned {
    /// Counts the tasks assigned to `group`, as far as `sys` reads them.
    pub(crate) fn count(&mut self, sys: &dyn Host, group: &str) {
        if self.unknown {
            return;
        }
        for page in 0..ASSIGNED_PAGES {
            match sys.ends(group, "assignedTasks", page * ASSIGNED_PAGE, ASSIGNED_PAGE) {
                Ok(v) => {
                    self.count += v.len();
                    if v.len() < ASSIGNED_PAGE as usize {
                        return;
                    }
                }
                Err(_) => {
                    self.unknown = true;
                    return;
                }
            }
        }
        self.capped = true;
    }

    /// Puts `unassignedTasks` (`null` when unknown) and, when capped, `unassignedTasksCapped`
    /// into `out`.
    pub(crate) fn answer(&self, out: &mut Value) {
        out["unassignedTasks"] = if self.unknown {
            Value::Null
        } else {
            json!(self.count)
        };
        if self.capped && !self.unknown {
            out["unassignedTasksCapped"] = json!(true);
        }
    }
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

/// The one ID at a reference end of an object (`stepProject`, `room`, …), read with `ends` rather
/// than `get`: the kernel's cost of `get` grows with every reference of the object, a project's
/// steps and a step's dependencies included. `None` for an object that is not found, for an end the
/// object's types lack, and for an empty end. Unlike `get_live`, an object the open order deleted
/// still answers its link (as the kernel lists it); callers use it where that cannot happen or
/// does not matter.
///
/// The ends read this way hold one target at the end of every order; within an order the kernel
/// adds a second row for a second link and checks the cardinality only at its end. Two targets
/// are refused here (`projects.ambiguous`) rather than one of them taken: a check that read the
/// first target only could be run on another object than the one that counts.
fn one_end(host: &dyn Host, id: &str, end: &str) -> Result<Option<String>, String> {
    match host.ends(id, end, 0, 2) {
        Ok(ids) if ids.len() > 1 && ids[0] != ids[1] => Err(ambiguous(id, end, &ids)),
        Ok(ids) => Ok(ids.into_iter().next()),
        Err(e) if is_not_found(&e) || e.contains("\"reference.unknown_end\"") => Ok(None),
        Err(e) => Err(e),
    }
}

/// An end of a single target that names more than one within the open order.
fn ambiguous(id: &str, end: &str, targets: &[String]) -> String {
    error(
        "projects.ambiguous",
        "a reference of one target names more than one",
        json!({ "id": id, "end": end, "targets": targets }),
        "unlink the current target first, in the same order, then link the new one",
    )
}

/// The one ID at an end of one target of a viewed object, for the ends access is read from
/// (`partyProject`, `who`, `area`, `accessArea`, `areaProject`, …): `None` for an empty end, and
/// `projects.ambiguous` for an end that names more than one target, as `one_end`.
fn sole_ref(view: &Value, end: &str) -> Result<Option<String>, String> {
    let Some(list) = view["references"][end].as_array() else {
        return Ok(None);
    };
    let mut ids: Vec<String> = vec![];
    for x in list.iter().filter_map(|x| x.as_str()) {
        if !ids.iter().any(|i| i == x) {
            ids.push(x.to_string());
        }
    }
    if ids.len() > 1 {
        return Err(ambiguous(view["id"].as_str().unwrap_or(""), end, &ids));
    }
    Ok(ids.into_iter().next())
}

/// Every ID at an end of a viewed object.
fn refs_of(view: &Value, end: &str) -> Vec<String> {
    view["references"][end]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// The first ID at a reference end of a viewed object (`stepProject`, `room`, …). For the ends
/// access is read from, `sole_ref` instead: it refuses an end that names two targets.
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
    let art = if art == "write" {
        write_art(host, id)?
    } else {
        art.to_string()
    };
    if host.may(id, &art)? {
        return Ok(());
    }
    refuse_protected(host, id, &art)?;
    Err(error(
        "projects.not_permitted",
        "the caller may not do this",
        json!({ "id": id, "art": art }),
        hint,
    ))
}

/// Where the kernel's protection of a room keeps the object `id` from being written (its
/// `protectedBy`): `projects.completed` for a completed project, or a step of one, else
/// `room.protected` naming the room (403, as the kernel's own refusal). A writable object passes.
pub(crate) fn refuse_protected(host: &dyn Host, id: &str, art: &str) -> Result<(), String> {
    let Some(v) = bare(host, id)? else {
        return Ok(());
    };
    let Some(room) = state::protected_by(&v).map(String::from) else {
        return Ok(());
    };
    let project = if carries(&v, PROJECT) {
        Some(v)
    } else {
        match one_end(host, id, "stepProject")? {
            Some(p) => peek(host, &p, PROJECT)?,
            None => None,
        }
    };
    if let Some(p) = project
        && archived(&p)
    {
        return Err(state::completed_error(id, &room));
    }
    Err(error(
        "room.protected",
        "a room of the object is protected against writing",
        json!({ "id": id, "room": room, "art": art }),
        "reading still works; someone who may protect that room (a tenant administrator) can lift the protection in the room's details",
    ))
}

/// The right to write a project's or a step's own data: `write@projects:Project` (or `Step`).
/// A plain `write` asks for each explicit type the object carries, and nobody but the module's
/// accounts writes the state types (`OnHold`, `Archived`), so it would refuse the manager of a
/// project on hold.
fn write_art(host: &dyn Host, id: &str) -> Result<String, String> {
    let view = get_live(host, id)?;
    Ok(match view {
        Some(v) if carries(&v, PROJECT) => format!("write@{PROJECT}"),
        Some(v) if carries(&v, STEP) => format!("write@{STEP}"),
        _ => "write".to_string(),
    })
}

/// A step whose project the caller does not read (its view names no `stepProject`): the caller
/// may not change the project's plan through it. A step always has a project.
fn project_unseen(step: &str, art: &str) -> String {
    error(
        "projects.not_permitted",
        "the caller does not read the step's project",
        json!({ "id": step, "art": art }),
        "ask the project's manager",
    )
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

/// As `get_kind`, without the references (`peek`), for a call that needs the object's attributes
/// and types only; an object the query does not answer is read with `get`, for its error.
fn peek_kind(host: &dyn Host, id: &str, t: &str, param: &str) -> Result<Value, String> {
    match peek(host, id, t)? {
        Some(v) => Ok(v),
        None => get_kind(host, id, t, param),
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
    // a dependency of the successor that is one of the predecessor as well links the two: both
    // lists of IDs, and no dependency read (the cost follows the two lists, not their objects)
    let from_pred: BTreeSet<String> = all_ends(sys, pred_id, "successorLinks")?
        .into_iter()
        .collect();
    for dep_id in all_ends(sys, succ_id, "predecessorLinks")? {
        if Some(dep_id.as_str()) != existing && from_pred.contains(&dep_id) {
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
        Ok(v) if is_deleted(&v) => return Ok(()),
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

/// `createProject`: `name`, optional `projectManager` (one ID), `projectMembers` (one ID or a list
/// of at most 10) and `leadMayHandOver` (a boolean). The project is written as the caller, with the
/// caller's rights, in `projects` (the profile `projects:planner`); the hook `settleAccess` builds
/// its rooms with their kinds in the same order, moves it into its project room and makes the
/// caller its manager (a default party, which seats it). The rights of a call are fixed when it
/// starts: the manager's seat the hook gave the caller acts only from the caller's next call. So the module's
/// account writes the parties for a `projectManager` other than the caller and for each member
/// (roles `projects:manager` and `projects:member`) in the project room, for the caller who has
/// just become the manager of the project it created; a manager named so replaces the default
/// party. The kernel refuses the grants this makes for an invited agent (`grant.reserved`), as it
/// refuses those of the hooks. The operation reads first, as the module's account, that the
/// caller manages the new project (`projects.not_permitted` otherwise). On the end state the parties must fit (`checkParties`) and the
/// manager rule of `checkPlan` holds. Returns `{project, room}`, the room read as the module's
/// account.
pub fn create_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let name =
        param_str(params, "name").ok_or_else(|| bad_params("name", "give the project a name"))?;
    let manager = match &params["projectManager"] {
        Value::Null => None,
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        _ => {
            return Err(bad_params(
                "projectManager",
                "give the account or group that manages the project, or leave it out to manage it yourself",
            ));
        }
    };
    if params.get("status").is_some_and(|s| !s.is_null()) {
        return Err(bad_params(
            "status",
            "a new project has no status: its progress follows from its steps, and holdProject, cancelProject and closeProject change its state",
        ));
    }
    let members = ids_param(params, "projectMembers")?;
    if members.len() > MAX_NEW_MEMBERS {
        return Err(bad_params(
            "projectMembers",
            "name at most 10 members here; add further members as parties afterwards",
        ));
    }
    let mut attrs = json!({ "name": name });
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
    // the caller names only accounts and groups it reads
    for (param, id) in manager
        .iter()
        .map(|m| ("projectManager", m))
        .chain(members.iter().map(|m| ("projectMembers", m)))
    {
        if get_live(host, id)?.is_none() {
            return Err(bad_params(param, "name accounts or groups you can read"));
        }
    }
    let p = local("project", "new");
    let out = host.order(&json!([
        { "op": "create", "ref": p, "room": ROOM_PROJECTS, "types": { PROJECT: attrs } },
    ]))?;
    let project = out[p.as_str()]
        .as_str()
        .ok_or("order returned no project")?
        .to_string();
    let mut named: Vec<(&str, String)> = vec![];
    if let Some(m) = manager.filter(|m| *m != host.me()) {
        named.push((KEY_MANAGER, m));
    }
    for m in members {
        named.push((KEY_MEMBER, m));
    }
    if !named.is_empty() {
        let mut ops = vec![];
        for (key, who) in named {
            // the catalog of roles: the planner reads it through `projects:directory`
            let role = parties::known_role(host, key)?;
            let x = local("party", &project);
            // in the project room, where the project lies of its own once settleAccess moved it
            ops.push(
                json!({ "op": "create", "ref": x, "sameRoomsAs": project, "types": { PARTY: {} } }),
            );
            ops.push(json!({ "op": "link", "reference": "projects:Party.partyProject", "from": x, "to": project }));
            ops.push(
                json!({ "op": "link", "reference": "projects:Party.role", "from": x, "to": role }),
            );
            ops.push(
                json!({ "op": "link", "reference": "projects:Party.who", "from": x, "to": who }),
            );
        }
        // the caller manages the project it has just created, through a seat its rights of this
        // call do not hold yet: the module's account writes the parties, once it has read that
        // the caller is the manager (the default party settleAccess gave it)
        let sys = host.system()?;
        if !access::manages(sys.as_ref(), &host.me(), &project)? {
            return Err(error(
                "projects.not_permitted",
                "only the manager of the new project assigns its roles",
                json!({ "project": project }),
                "create the project first, then add the parties as its manager",
            ));
        }
        sys.order(&Value::Array(ops))?;
    }
    let room = get_live(host.system()?.as_ref(), &project)?.and_then(|v| one_ref(&v, "room"));
    Ok(json!({ "project": project, "room": room }))
}

/// `addStep`: `project`, `name`, `start`, `finish`, optional `status` (default `planned`),
/// `milestone` and `stepLead` (an account or group). The caller needs write on the project.
/// Creates the step in the project room and links it to the project, as the caller; `settleAccess`
/// builds its rooms in the same order. A `stepLead` is then seated as in `setStepLead`, with the
/// same check of who may name a lead. Returns `{step, room}`.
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
    let lead = param_str(params, "stepLead");
    if let Some(l) = lead
        && !reads(host, l)?
    {
        return Err(bad_params(
            "stepLead",
            "name an account or group you can read",
        ));
    }
    let expect = expected(params, &[project_id])?;
    let s = local("step", project_id);
    // in the project room, the one room the project lies in of its own (checkPlan holds that)
    let ops = vec![
        json!({ "op": "create", "ref": s, "sameRoomsAs": project_id, "types": { STEP: values } }),
        json!({ "op": "link", "reference": "projects:Step.stepProject", "from": s, "to": project_id }),
    ];
    let out = host.order(&with_versions(Value::Array(ops), expect))?;
    let step = out[s.as_str()]
        .as_str()
        .ok_or("order returned no step")?
        .to_string();
    if let Some(l) = lead {
        let sys = host.system()?;
        access::check_assign_roles(host, sys.as_ref(), project_id, Some(&step), "stepLead")?;
        lead_writes(host, sys.as_ref(), project_id, &step)?;
        seat_lead(sys.as_ref(), &step, Some(l))?;
    }
    let room = get_live(host, &step)?.and_then(|v| one_ref(&v, "room"));
    Ok(json!({ "step": step, "room": room }))
}

/// Besides `access::check_assign_roles`, whoever names a step's lead must write the step, as linking
/// `stepLead` did before the seats; while no manager party of the project names anyone (where the
/// role assignment check lets anyone through) also the project. The module's account is not asked.
fn lead_writes(host: &dyn Host, sys: &dyn Host, project: &str, step: &str) -> Result<(), String> {
    if host.me() == sys.me() {
        return Ok(());
    }
    require(
        host,
        step,
        "write",
        "ask the project's manager or the step's lead to assign the lead",
    )?;
    if !parties::manager_authority(sys, project, None)?.0 {
        require(
            host,
            project,
            "write",
            "the project has no manager: ask an administrator of projects to name one",
        )?;
    }
    Ok(())
}

/// Seats `lead` (or nobody) on the step room's seat `lead`, as the module's carrier; refused with
/// `projects.party_needs_account` for anything but an account or a group the carrier reads.
fn seat_lead(sys: &dyn Host, step: &str, lead: Option<&str>) -> Result<(), String> {
    if let Some(l) = lead
        && !carrier(sys, l)?
    {
        return Err(error(
            "projects.party_needs_account",
            "a step's lead is an account or a group",
            json!({ "step": step, "who": l }),
            "name an account or a group",
        ));
    }
    seats::set_lead(sys, step, lead)
}

/// `setStepLead`: `step`, `lead` (an account or group; missing or `null`: nobody leads the step).
/// Sets the seat `lead` of the step's room, which the module alone fills; the kernel derives
/// `stepLead` from it. Who may: the module's account, the project's manager, an administrator of
/// projects, a member of the project and, where the project has `leadMayHandOver`, the step's
/// current lead (`access::check_assign_roles`); besides, the caller must write the step, and while the
/// project has no filled manager party the project as well. Refused at a closed project
/// (`projects.frozen`) and at a completed one, whose protection stops everyone (`projects.completed`). The
/// step's read room and the project's `participants` follow in the same call. Also takes what the
/// kernel passes for a seat's operation (`room`, `seat`, `holder`, `change` `seat` or `unseat`):
/// `seat` needs a `holder` (the operation picks nobody itself); an `unseat` of someone who is not
/// the step's lead changes nothing and checks nothing, one without `holder` clears the lead.
/// A caller who does not read the project is refused with the step's ID only
/// (`projects.not_permitted`, for every refusal after the lead is found readable), also at a
/// closed project; a caller who does not read the step named by `room` is answered as for a room
/// of no step. Returns `{step, lead}`.
pub fn set_step_lead(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let sys_box = host.system()?;
    let sys = sys_box.as_ref();
    // the step, from the parameters or from the seat's room
    let (step, lead) = match (param_str(params, "step"), param_str(params, "room")) {
        (Some(s), _) => (s.to_string(), param_str(params, "lead").map(String::from)),
        (None, Some(room)) => {
            let Some(s) = get_live(host, room)?
                .and_then(|r| one_ref(&r, "roomStep"))
                .or(one_end(sys, room, "roomStep").ok().flatten())
            else {
                return Err(bad_params("room", "name the room of a step"));
            };
            // the step was found as the module's account: a caller who does not read it is
            // answered as for a room of no step, before anything about the step or its lead
            if host.me() != sys.me() && peek(host, &s, STEP)?.is_none() {
                return Err(bad_params("room", "name the room of a step"));
            }
            let holder = param_str(params, "holder").map(String::from);
            let lead = match params["change"].as_str() {
                Some("unseat") => {
                    // removing someone who does not lead the step changes nothing
                    let current = seats::holders(sys, room, seats::SEAT_LEAD)?;
                    if let Some(h) = &holder
                        && !current.contains(h)
                    {
                        return Ok(json!({ "step": s, "lead": current.first() }));
                    }
                    None
                }
                Some("seat") => match holder {
                    Some(h) => Some(h),
                    None => {
                        return Err(bad_params(
                            "holder",
                            "name the account or group that leads the step",
                        ));
                    }
                },
                _ => return Err(bad_params("change", "give `seat` or `unseat`")),
            };
            (s, lead)
        }
        _ => return Err(bad_params("step", "give the ID of the step")),
    };
    if !params["lead"].is_null() && !params["lead"].is_string() {
        return Err(bad_params(
            "lead",
            "give the account or group that leads the step, or leave it out for nobody",
        ));
    }
    let view = get_kind(host, &step, STEP, "step")?;
    // read as the module's account: a caller who writes the step but does not read its project
    // sees no `stepProject`, and is answered by the check of who may name the lead below
    let project = match one_ref(&view, "stepProject") {
        Some(p) => p,
        None => one_end(sys, &step, "stepProject")?
            .ok_or_else(|| bad_params("step", "the step belongs to no project"))?,
    };
    // a caller who does not read the project learns neither its ID nor whether it is closed: the
    // refusals that name the project answer with the step alone
    let hidden = host.me() != sys.me() && peek(host, &project, PROJECT)?.is_none();
    // every refusal while hidden, the kernel's own included (a read or a right asked of the
    // project in `lead_writes`)
    let conceal = |r: Result<(), String>| -> Result<(), String> {
        match r {
            Err(_) if hidden => Err(error(
                "projects.not_permitted",
                "the caller may not assign this step's lead",
                json!({ "id": step, "art": "assignRoles", "end": "stepLead" }),
                "ask the project's manager to assign the step's lead",
            )),
            r => r,
        }
    };
    // the lead first: whether it is readable must not depend on the project's state, which a
    // hidden caller would learn from the order of the answers
    if let Some(l) = &lead
        && !reads(host, l)?
    {
        return Err(bad_params("lead", "name an account or group you can read"));
    }
    conceal(state::refuse_closed(&project, &view))?;
    if let Some(p) = peek(sys, &project, PROJECT)? {
        conceal(state::refuse_closed(&project, &p))?;
        if archived(&p) {
            conceal(require(
                host,
                &step,
                "write",
                "reopen the project first, or ask an administrator of projects",
            ))?;
        }
    }
    conceal(access::check_assign_roles(
        host,
        sys,
        &project,
        Some(&step),
        "stepLead",
    ))?;
    conceal(lead_writes(host, sys, &project, &step))?;
    // the lead's own refusals too (not an account or group): a hidden caller learns nothing more
    conceal(seat_lead(sys, &step, lead.as_deref()))?;
    Ok(json!({ "step": step, "lead": lead }))
}

/// `addDependency`: `predecessor`, `successor`, optional `kind` (default `finish_start`) and `lag`
/// (default 0). The caller needs write on the successor's project. The dependency is created in
/// that project's room, as the caller; the checks here read in the caller's identity and give a
/// clear message first, `guardPlan` and `checkPlan` hold the same rules for any direct write.
/// Returns `{dependency}`.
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
    let project_id =
        one_ref(&succ, "stepProject").ok_or_else(|| project_unseen(succ_id, "write"))?;
    require(
        host,
        &project_id,
        "write",
        "ask the project's manager to add the dependency",
    )?;
    let expect = expected(params, &[pred_id, succ_id])?;
    let pred = get_kind(host, pred_id, STEP, "predecessor")?;
    if one_ref(&pred, "stepProject") != one_ref(&succ, "stepProject") {
        return Err(violation(
            succ_id,
            "project",
            None,
            None,
            "a dependency links two steps of the same project",
        ));
    }
    // the same checks run again on the end state of the order (checkPlan); here they give the
    // clearer message before anything is written
    check_dependency(host, pred_id, succ_id, None)?;
    check_pair(&pred, &succ, lag, succ_id, "new")?;
    // in the project room, where the plan lies, whatever other rooms the successor lies in
    let d = local("dependency", succ_id);
    let ops = json!([
        { "op": "create", "ref": d, "sameRoomsAs": project_id, "types": { DEPENDENCY: { "kind": kind, "lag": lag } } },
        { "op": "link", "reference": "projects:Dependency.successor", "from": d, "to": succ_id },
        { "op": "link", "reference": "projects:Dependency.predecessor", "from": d, "to": pred_id },
    ]);
    let out = host.order(&with_versions(ops, expect))?;
    Ok(json!({ "dependency": out[d.as_str()] }))
}

/// Whether `target` is reached from `from` going back over predecessors: whether `from` depends on
/// `target`, so that a dependency of `target` on `from` would close a cycle. Searched from both
/// sides in turn, back from `from` over predecessors and forward from `target` over successors,
/// until the two meet or one side has nothing left: the cost follows the smaller side, so that
/// appending a step to a long chain looks at the new step only. Each step is visited once per side,
/// at most `MAX_STEPS` in all.
fn reaches(sys: &dyn Host, from: &str, target: &str) -> Result<bool, String> {
    if from == target {
        return Ok(true);
    }
    // (end to follow, end at the dependency that leads on, seen, queue)
    let side = |start: &str, end: &'static str, next: &'static str| {
        (
            end,
            next,
            BTreeSet::from([start.to_string()]),
            VecDeque::from([start.to_string()]),
        )
    };
    let mut sides = [
        side(from, "predecessorLinks", "predecessor"),
        side(target, "successorLinks", "successor"),
    ];
    loop {
        for i in 0..2 {
            let (end, next) = (sides[i].0, sides[i].1);
            let Some(step) = sides[i].3.pop_front() else {
                // one side is exhausted without meeting the other: no path
                return Ok(false);
            };
            for dep_id in all_ends(sys, &step, end)? {
                let Some(other) = one_ref(&sys.get(&dep_id)?, next) else {
                    continue;
                };
                if sides[1 - i].2.contains(&other) {
                    return Ok(true);
                }
                if sides[i].2.insert(other.clone()) {
                    if sides[0].2.len() + sides[1].2.len() > MAX_STEPS {
                        return Err(error(
                            "projects.too_many_steps",
                            "the project has more steps than the cycle check visits",
                            json!({ "max": MAX_STEPS }),
                            "split the project",
                        ));
                    }
                    sides[i].3.push_back(other);
                }
            }
        }
    }
}

/// `moveStep`: `step`, `project` (the project it moves to), optional `expectVersions`. The caller
/// needs write on both projects; neither may be archived, and the step must have no dependency.
/// A step with a lead carries the lead onto the new project's `participants`: the caller needs the
/// right to assign roles there as well, for the step's lead (`access::check_carry_lead`: the new project's
/// manager, a member, an administrator of projects), not the step's own lead.
/// The module's carrier `projects:clerk` (no `grant`) places the step in the new project room, the
/// one thing the caller has no right for: a step is a part of its project, and linking it to a
/// whole it does not lie with yet needs `place` there, which no profile of the module hands out
/// (a manager placing steps would open another project's plan to its own room). Then the caller
/// relinks `stepProject` in its own identity, which `guardPlan` checks (write on both projects,
/// none archived); the hook `settleAccess` ends the step's own placement in the old project room,
/// hangs its step room and read room below the new project's rooms with everything in them, and
/// moves the step's lead from the old project's seat `participants` to the new one's. Returns
/// `{step, project, room}`.
pub fn move_step(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let step_id = param_str(params, "step")
        .ok_or_else(|| bad_params("step", "give the ID of the step to move"))?;
    let new_id = param_str(params, "project")
        .ok_or_else(|| bad_params("project", "give the ID of the project the step moves to"))?;
    let step = get_kind(host, step_id, STEP, "step")?;
    let old_id = one_ref(&step, "stepProject").ok_or_else(|| project_unseen(step_id, "write"))?;
    let new_project = get_kind(host, new_id, PROJECT, "project")?;
    let hint = "moving a step to another project needs write on both projects";
    require(host, &old_id, "write", hint)?;
    require(host, new_id, "write", hint)?;
    let expect = expected(params, &[step_id, old_id.as_str(), new_id])?;
    let room = one_ref(&step, "room");
    if old_id == new_id {
        return Ok(json!({ "step": step_id, "project": new_id, "room": room }));
    }
    let old_project = host.get(&old_id)?;
    for (id, p) in [(old_id.as_str(), &old_project), (new_id, &new_project)] {
        if archived(p) {
            return Err(moving_archived(id));
        }
    }
    // the state before the plan: a cancelled project answers so before the step's dependencies
    for (id, p) in [(old_id.as_str(), &old_project), (new_id, &new_project)] {
        if state::states(p).contains(CANCELLED) {
            return Err(plan_kept(id));
        }
    }
    if !host.ends(step_id, "predecessorLinks", 0, 1)?.is_empty()
        || !host.ends(step_id, "successorLinks", 0, 1)?.is_empty()
    {
        return Err(violation(
            step_id,
            "project",
            None,
            None,
            "remove the step's dependencies before moving it to another project",
        ));
    }
    // the step's lead comes to sit on the new project's participants: a role assignment there, so
    // write on both projects is not enough (settleAccess checks the same after the link). The
    // clerk reads the seats, parties and assignments for the check, and the new project room
    // (the caller may not read the room object)
    let clerk = host.clerk()?;
    if access::carries_seats(clerk.as_ref(), &step)? {
        access::check_carry_lead(host, clerk.as_ref(), new_id, step_id)?;
    }
    let new_room = one_ref(&clerk.get(new_id)?, "room").ok_or("project has no project room")?;
    // first a placement of its own in the new project room, so that linking the step to its new
    // whole needs no `place` of the caller and the step never lies in no room
    clerk.order(&json!([{ "op": "place", "id": step_id, "room": new_room }]))?;
    // one link with `replace: true`: the kernel ends the link to the old project in the same step
    // (its unlink hooks run first, as for an explicit unlink)
    host.order(&with_versions(
        json!([
            { "op": "link", "reference": "projects:Step.stepProject", "from": step_id, "to": new_id, "replace": true },
        ]),
        expect,
    ))?;
    Ok(json!({ "step": step_id, "project": new_id, "room": room }))
}

/// Nothing moves into or out of an archived project: `moveStep` and `guardPlan` refuse it.
/// A cancelled project keeps its plan: no step comes or goes through `stepProject`, no dependency
/// changes (`projects.state_conflict`), for anyone but the module's account. A project on hold
/// keeps its plan open: the hold stops the work, not the planning.
fn refuse_cancelled_plan(host: &dyn Host, sys: &dyn Host, project: &str) -> Result<(), String> {
    if host.me() == sys.me() {
        return Ok(());
    }
    if get_live(sys, project)?.is_some_and(|p| state::states(&p).contains(CANCELLED)) {
        return Err(plan_kept(project));
    }
    Ok(())
}

fn plan_kept(project: &str) -> String {
    error(
        "projects.state_conflict",
        "a cancelled project keeps its plan",
        json!({ "id": project, "state": "cancelled" }),
        "plan the work in a copy of the project",
    )
}

fn moving_archived(project: &str) -> String {
    error(
        "projects.completed",
        "the project is completed",
        json!({ "id": project }),
        "reopen the project first; nothing moves into or out of a completed project",
    )
}

/// Most entries a list in the parameters of an error names.
const MAX_LISTED: usize = 50;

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
/// target as the caller unless it is linked already, then the module's carrier `projects:clerk`
/// (no `grant`) places it into the target's room (the project's room "General" or the step room);
/// it stays in its other rooms. The placement is the one step the caller has no right for: the
/// kernel has no check on placing into a module's rooms yet, and a `place` right there would let
/// anyone who writes in "General" put any item they only read into it, where every contributor
/// writes it. So this operation stays the rule for filing. An item with another explicit type
/// (`reason: "subtype"`; types known to go along, `GOES_ALONG`, do not count) or that is a part
/// of another object (`"part"`) is linked but not placed. The module cannot see which types an
/// item was created with: where the kernel still refuses the placement (`rights.denied`), that
/// error is the answer. It is not turned into a `reason`: link and placement are one order, and a
/// refused write aborts the whole order whatever the module answers, so answering success would
/// claim a link that goes back;
/// `"already"` means it lies in the room. A frozen item can no longer be linked through its own
/// `concerns`: it is linked at the target's `attachments` instead, which needs only read on it, and
/// shared for reading (`"frozen"`), also when it was linked through `concerns` before.
/// `linked` tells whether this call made the link.
///
/// Optional `folder`: the project folder of the target's project or a folder in it
/// (`projects.folder_foreign` otherwise). The caller needs write on the folder
/// (`projects.not_permitted`); the item is filed into it (`base:Folder.items`) as the caller, also a
/// frozen one; `filed` (only with `folder`) tells whether this call filed it. Optional `area`: an area of the target's
/// project (`projects.area_foreign`), for the project's manager or an administrator of projects
/// (`projects.not_permitted`). The item is placed in the area's room, else in the `defaultArea` of
/// the folder, else in "General" or the step room. Returns `{linked, placed, room, filed}` or
/// `{linked, placed: false, reason, filed}`.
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
    // a closed project and its steps are frozen: nothing is filed into them any more
    state::refuse_closed(target_id, &target)?;
    require(
        host,
        target_id,
        "write",
        "only who may change the project or step files items to it",
    )?;
    // the folder to file into and the room to place in, checked before anything is written
    let (folder, area_room) = file_targets(host, params, target_id)?;
    if item["frozen"] == true {
        // also where it was linked through its own `concerns` before it was frozen: that link
        // places nothing, the link at `attachments` shares it for reading
        let already = linked_to(host, item_id, attached_end(&target), target_id)?;
        let checked: Vec<&str> = if already { vec![] } else { vec![target_id] };
        let expect = expected(params, &checked)?;
        if !already {
            host.order(&with_versions(
                json!([{ "op": "link", "reference": attachments_reference(&target), "from": target_id, "to": item_id }]),
                expect,
            ))?;
        }
        let filed = file_into(host, folder.as_deref(), item_id)?;
        return Ok(with_filed(
            json!({ "linked": !already, "placed": false, "reason": "frozen" }),
            filed,
        ));
    }
    require(
        host,
        item_id,
        &format!("write@{item_type}"),
        "only who may change the item files it; attaching does not make it writable",
    )?;
    // an item that carries both a document and a task has two ends `concerns`, neither of the
    // module nor of the base: the kernel answers `path.ambiguous` for the bare name, so the link
    // is looked up from the target, at the end of the reference the item is filed through
    let already = match linked_to(host, item_id, "concerns", target_id) {
        Err(e) if repair::is_error(&e, "path.ambiguous") => {
            let back = if item_type == DOCUMENT {
                "documents"
            } else {
                "relatedTasks"
            };
            linked_to(host, target_id, back, item_id)?
        }
        other => other?,
    };
    // Whether the item carries other types is decided on the clerk's view, not the caller's: a
    // view lists only the types its identity may read, so a caller who cannot read a mail part
    // would see a plain document. The clerk reads every type in the root room, so it sees them all.
    let sys = host.clerk()?;
    let item_sys = sys.get(item_id)?;
    let place_into = if placeable(&item_sys) {
        // an area's content goes to its room; a project's content to its room "General", a step's
        // to its step room
        let target = sys.get(target_id)?;
        let room = match &area_room {
            Some(r) => r.clone(),
            None => one_ref(&target, "generalRoom")
                .or_else(|| one_ref(&target, "room"))
                .ok_or("the target has no room")?,
        };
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
    let filed = file_into(host, folder.as_deref(), item_id)?;
    let Some((room, must_place)) = place_into else {
        let reason = if only_placeable_types(&item_sys) {
            "part"
        } else {
            "subtype"
        };
        return Ok(with_filed(
            json!({ "linked": !already, "placed": false, "reason": reason }),
            filed,
        ));
    };
    if !must_place {
        return Ok(with_filed(
            json!({ "linked": !already, "placed": false, "reason": "already" }),
            filed,
        ));
    }
    sys.order(&with_versions(
        json!([{ "op": "place", "id": item_id, "room": room }]),
        expect,
    ))?;
    Ok(with_filed(
        json!({ "linked": !already, "placed": true, "room": room }),
        filed,
    ))
}

/// The folder `fileItem` files into (`folder`) and the area room it places in (`area`, else the
/// folder's `defaultArea`), checked against the target's project and the caller, read as the
/// clerk.
fn file_targets(
    host: &dyn Host,
    params: &Value,
    target_id: &str,
) -> Result<(Option<String>, Option<String>), String> {
    let folder = match &params["folder"] {
        Value::Null => None,
        Value::String(f) if !f.is_empty() => Some(f.clone()),
        _ => {
            return Err(bad_params(
                "folder",
                "give the ID of a folder of the project, or leave it out",
            ));
        }
    };
    let area = match &params["area"] {
        Value::Null => None,
        Value::String(a) if !a.is_empty() => Some(a.clone()),
        _ => {
            return Err(bad_params(
                "area",
                "give the ID of an area of the project, or leave it out",
            ));
        }
    };
    if folder.is_none() && area.is_none() {
        return Ok((None, None));
    }
    let clerk = host.clerk()?;
    let sys = clerk.as_ref();
    let target = sys.get(target_id)?;
    let project = if carries(&target, PROJECT) {
        target_id.to_string()
    } else {
        one_ref(&target, "stepProject")
            .ok_or_else(|| bad_params("target", "the step belongs to no project"))?
    };
    let default_area = match &folder {
        Some(f) => folders::check_target_folder(host, sys, f, &project)?,
        None => None,
    };
    let area = match area {
        Some(a) => {
            if areas::project_of_area(sys, &a)?.as_deref() != Some(project.as_str()) {
                return Err(error(
                    "projects.area_foreign",
                    "the area belongs to another project",
                    json!({ "project": project, "area": a }),
                    "name an area of the project or step the item is filed to",
                ));
            }
            if !access::role_or_right(sys, host, &project, &format!("write@{PROJECT}"), false)? {
                return Err(error(
                    "projects.not_permitted",
                    "only the project's manager or an administrator of projects files items into an area",
                    json!({ "id": a, "art": "fileItem" }),
                    "file into a folder that names the area, or ask the project's manager",
                ));
            }
            Some(a)
        }
        None => default_area,
    };
    // nothing goes into an area `removeArea` takes apart
    if let Some(a) = &area {
        areas::refuse_removing(sys, a)?;
    }
    let room = match &area {
        Some(a) => Some(
            get_live(sys, a)?
                .and_then(|v| one_ref(&v, "room"))
                .ok_or_else(|| {
                    error(
                        "projects.area_room_missing",
                        "the area has no room yet",
                        json!({ "area": a }),
                        "ask an administrator of projects to run repairAccess for the project",
                    )
                })?,
        ),
        None => None,
    };
    Ok((folder, room))
}

/// Files `item` into `folder` as the caller (write on the folder, read on the item), unless it is
/// filed there already; whether this call filed it, `None` without a folder.
fn file_into(host: &dyn Host, folder: Option<&str>, item: &str) -> Result<Option<bool>, String> {
    let Some(folder) = folder else {
        return Ok(None);
    };
    if linked_to(host, folder, "items", item)? {
        return Ok(Some(false));
    }
    host.order(
        &json!([{ "op": "link", "reference": "base:Folder.items", "from": folder, "to": item }]),
    )?;
    Ok(Some(true))
}

/// The answer of `fileItem`, with `filed` when a folder was given.
fn with_filed(mut answer: Value, filed: Option<bool>) -> Value {
    if let (Some(filed), Some(o)) = (filed, answer.as_object_mut()) {
        o.insert("filed".into(), json!(filed));
    }
    answer
}

// ---------- hooks ----------

fn hook_id(params: &Value) -> Result<&str, String> {
    param_str(params, "id")
        .ok_or_else(|| bad_params("id", "hooks are called by the kernel with the object's ID"))
}

/// In a `before` link hook for a link the kernel makes for a new object (a create with
/// `sameWholeAs`, an object of a clone), the end that does not exist yet: `"id"` (the object at the
/// hook's end) or `"other"`. `None` for explicit links and in the other phases.
pub(crate) fn new_end(params: &Value) -> Option<&str> {
    params["new"].as_str()
}

/// Whether the hook runs for a `link` with `replace: true`: its unlink events end the links at a
/// full end, its link event makes the new one in the same step. A `before` hook of the link still
/// sees the links it ends (nothing has changed yet); their unlink hooks run first, as for an
/// explicit unlink. In the `after` phase the new link is in place for the unlink events as well.
pub(crate) fn replacing(params: &Value) -> bool {
    params["op"]["op"] == "link" && params["op"]["replace"] == true
}

/// The value the operation of a `before` hook (`create`, `update`, `attach`) gives the attribute
/// `key` of the type `owner`: under `op.types[owner]`, or where the operation does not name the
/// owner, under any other type key of the operation but those in `skip`. The kernel may list the
/// attributes of a supertype under the key of the subtype the object carries, so a guard that read
/// the owner's key alone would miss a value written through a subtype. Where the owner's key gives
/// the attribute, its value applies, and an attribute of the same name under a type of another
/// module is that type's own; only another type of this module (`projects:`) that gives it a
/// different value is refused, as is a value given differently under several keys without the
/// owner's (`projects.ambiguous_value`): the kernel writes the one of the key it takes last, which
/// a guard cannot tell. `skip` names types of other modules that carry an attribute of the same
/// name (`tasks:Task.status` beside `projects:Project.status`).
pub(crate) fn op_value<'a>(
    params: &'a Value,
    owner: &str,
    key: &str,
    skip: &[&str],
) -> Result<Option<&'a Value>, String> {
    let Some(types) = params["op"]["types"].as_object() else {
        return Ok(None);
    };
    let owned = types.get(owner).and_then(|m| m.get(key));
    let mut found = owned;
    let mut keys: Vec<&str> = owned.map(|_| owner).into_iter().collect();
    for (t, m) in types {
        if t == owner || skip.contains(&t.as_str()) {
            continue;
        }
        // assumed: no other module declares a subtype of a type of this module, so a key outside
        // `projects:` never carries the owner's attribute; where the owner's key gives it, such a
        // key's attribute of the same name is that type's own and the owner's value wins
        if owned.is_some() && !t.starts_with("projects:") {
            continue;
        }
        let Some(v) = m.get(key) else {
            continue;
        };
        keys.push(t);
        match found {
            Some(f) if f != v => {
                return Err(error(
                    "projects.ambiguous_value",
                    "the operation gives the attribute different values under several type keys",
                    json!({ "attribute": key, "type": owner, "keys": keys }),
                    "give the attribute once, under the type that declares it",
                ));
            }
            _ => found = Some(v),
        }
    }
    Ok(found)
}

/// A link hook for an object the module's account does not read (gone, or never readable) that
/// is not the new object of a create or clone (`new_end`): refused rather than judged as an object
/// without links.
pub(crate) fn unseen_link(id: &str, end: &str) -> String {
    error(
        "projects.not_permitted",
        "the module does not read the object at this end",
        json!({ "id": id, "art": "link", "end": end }),
        "link objects that exist; a create or a copy links its new object itself",
    )
}

/// The object's view, or `None` if it is gone: not found, or deleted by the open order.
fn get_live(sys: &dyn Host, id: &str) -> Result<Option<Value>, String> {
    match sys.get(id) {
        Ok(v) if is_deleted(&v) => Ok(None),
        Ok(v) => Ok(Some(v)),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The view of `id` as an object of type `t` the handle reads, without its references; `None`
/// where the handle does not read it, it is not of that type, or it is gone. `get` lists every
/// reference end with up to 100 targets, each checked for read: for an object many others point
/// at (an account with its memberships and parties, a role with its parties in every project) that
/// costs hundreds of statements. `get-with` without ends reads the object alone. (A query by ID,
/// `after` the ID just below and one object, read the same, but the kernel pages it over every
/// readable object of the type in the rooms the handle reads: about 18 ms a call over the
/// accounts and groups of a tenant of 3 000.)
pub(crate) fn peek(host: &dyn Host, id: &str, t: &str) -> Result<Option<Value>, String> {
    Ok(bare(host, id)?.filter(|v| carries(v, t)))
}

/// The view of `id` without references (`get-with` without ends), `None` if the handle does not
/// read it or it is gone (deleted by the open order).
pub(crate) fn bare(host: &dyn Host, id: &str) -> Result<Option<Value>, String> {
    live_with(host, id, &[])
}

/// The view of `id` with the references of `ends` only (`get-with`), `None` if the handle does not
/// read it or it is gone (deleted by the open order).
pub(crate) fn live_with(host: &dyn Host, id: &str, ends: &[&str]) -> Result<Option<Value>, String> {
    match host.get_with(id, ends) {
        Ok(v) if is_deleted(&v) => Ok(None),
        Ok(v) => Ok(Some(v)),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The project's view for the hooks that keep its rooms and seats: its attributes, types and state,
/// and of its references only its rooms (`room`, `generalRoom`, `attachedRoom`), in one
/// `get-with`. A project's full view lists its steps, parties, areas and the holders of its
/// seats, each checked for read, and the hooks read it again after every write of theirs.
pub(crate) fn project_view(sys: &dyn Host, project: &str) -> Result<Option<Value>, String> {
    Ok(
        live_with(sys, project, &["room", "generalRoom", "attachedRoom"])?
            .filter(|v| carries(v, PROJECT)),
    )
}

/// Whether `id` is an account or a group the handle reads (`parties::is_carrier`), from its view
/// without references (`bare`).
pub(crate) fn carrier(host: &dyn Host, id: &str) -> Result<bool, String> {
    Ok(bare(host, id)?.is_some_and(|v| parties::is_carrier(&v)))
}

/// Whether the viewed account is deactivated (`deactivated: true`, which the kernel keeps in the
/// part `base:Account` whichever account type it was written through). From kernel 0.13.0-beta.6
/// on `seat` refuses such an account (`seat.holder_invalid`, `reason: deactivated`) unless it holds
/// the seat already; the module seats it nowhere new on any kernel, so that one deactivated person
/// never stops the seats of everyone else in an order or a run of the repair queue.
pub(crate) fn deactivated(view: &Value) -> bool {
    view["parts"].as_array().is_some_and(|a| {
        a.iter().any(|p| {
            p["type"]
                .as_str()
                .is_some_and(|t| t.starts_with("base:") && t.ends_with("Account"))
                && p["attributes"]["deactivated"] == true
        })
    })
}

/// Whether the handle reads `id` at all, from its view without references (`bare`).
pub(crate) fn reads(host: &dyn Host, id: &str) -> Result<bool, String> {
    Ok(bare(host, id)?.is_some())
}

/// An item was linked at or unlinked from `attachments` of a project or step (phase `after`): as
/// the carrier, the hook places the item in the read room of the project or step, a placement of
/// the module's own (origin `own`). On unlink it ends that placement, and only once `attachments`
/// of that project or step no longer names the item; other placements of the item, such as the
/// one `fileItem` made in the project or step room, stay. A link at `concerns` alone places
/// nothing in a read room. An own placement that is the item's last placement anywhere stays (a
/// stranded item). Only items with a document or task part can be attached
/// (`projects.wrong_type`), and only by an identity that reads every document and task part of the
/// item (`projects.not_permitted`).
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
// (phase `transaction`, `checkPlan`) and read the objects themselves: the kernel names what changed,
// not which link.

/// The ends at a room that name what it is the room of.
const ROOM_ENDS: [&str; 6] = [
    "roomProject",
    "attachedOfProject",
    "roomStep",
    "attachedOfStep",
    "generalOfProject",
    "roomArea",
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

/// A project's room lies directly below `projects`; that of a project an earlier version archived
/// may lie below `projects/archive` while the project stays archived (completed). Its read room lies
/// directly below `projects/attached`. Each is the room of this project only, and the project lies
/// of its own in its project room only.
fn check_project_rooms(sys: &dyn Host, project: &str) -> Result<(), String> {
    let Some(p) = project_view(sys, project)? else {
        return Ok(());
    };
    if let Some(room) = one_ref(&p, "room") {
        let projects = module_room(sys, ROOM_PROJECTS)?;
        let archive = module_room(sys, ROOM_ARCHIVE)?;
        let in_place = room_in_place(sys, &room, projects.as_deref(), "roomProject", project)?
            || (archived(&p)
                && room_in_place(sys, &room, archive.as_deref(), "roomProject", project)?);
        if !in_place {
            let hint = if archived(&p) {
                "a completed project's room lies directly below projects (below projects/archive where an earlier version archived it)"
            } else {
                "a project's room lies directly below projects; project rooms are created by createProject"
            };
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
    let Some(p) = project_view(sys, &project)? else {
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
/// The dependency is live at the end of the order, so its successor (its whole) and that step's
/// project are too: one end each is read, not the step with all its dependencies.
fn check_dependency_room(sys: &dyn Host, id: &str, dep: &Value, succ: &str) -> Result<(), String> {
    let Some(project) = one_end(sys, succ, "stepProject")? else {
        return Ok(());
    };
    let room = one_end(sys, &project, "room")?;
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

/// Refuse unless the identity of the order (`host`) may write `project`. A project that is gone
/// needs nothing.
fn caller_writes(
    host: &dyn Host,
    sys: &dyn Host,
    project: &str,
    params: Value,
    description: &str,
    hint: &str,
) -> Result<(), String> {
    if get_live(sys, project)?.is_none() || host.may(project, &format!("write@{PROJECT}"))? {
        return Ok(());
    }
    Err(error("projects.not_permitted", description, params, hint))
}

/// The project a step belongs to, read as the carrier through the end `stepProject`; `None` if
/// the step has no project. Unlike a read of the step's view, the end answers the project for a
/// step deleted in the order as well, so the guard is stricter there than with the view: the
/// caller still needs write on that project (`caller_writes` checks it; a project that is gone
/// passes). Only `removeStep` deletes a step, and it links no dependency in that order.
fn project_of(sys: &dyn Host, step: &str) -> Result<Option<String>, String> {
    one_end(sys, step, "stepProject")
}

/// Hook `guardPlan` (phase `before`), in the identity of the order: who changes the plan. A step
/// names one project and a dependency one successor and one predecessor: a link while one is
/// linked is refused for everyone (`projects.end_taken`). Linking a
/// step to a project or unlinking it from one needs write on that project, so moving a step needs
/// write on both (a step's lead writes the step, not the projects). Updating a dependency or
/// linking or unlinking one of its ends needs write on the project of its successor: a lead writes the step and
/// with it the dependencies that are its parts, but does not free the step from its predecessors.
/// A step that has its rooms never moves into or out of an archived project, for anyone but the
/// module's account: an administrator of projects included.
/// A transaction hook reads as the module's account and cannot ask the writer's rights, so these
/// rules run here, before each write. A link with `replace: true` takes the place of the unlink and
/// the link: its unlink hooks ask for the old project or step as an unlink does, and the one-target
/// rule lets it through. The links of a new step or dependency of a create with `sameWholeAs` or a
/// copy (the hook parameter `new`) are judged from the other end; a link to a project or step the
/// module's account does not read is refused (`projects.not_permitted`, `params.art: "link"`).
pub fn guard_plan(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let other = param_str(params, "other");
    let boxed = host.system()?;
    let memo = memo::Memo::new(boxed.as_ref());
    let sys: &dyn Host = &memo;
    match params["type"].as_str() {
        Some(STEP) => {
            if params["end"] != "stepProject" {
                return Ok(json!({}));
            }
            let Some(project) = other else {
                return Ok(json!({}));
            };
            // a step the module's account does not read: refused, unless it is the new step of a
            // create or copy (`new`), as the other end below
            if params["on"] == "link" && new_end(params) != Some("id") && bare(sys, id)?.is_none() {
                return Err(unseen_link(id, "stepProject"));
            }
            // a link to a project the module's account does not read: refused, unless it is the
            // project a copy makes in the same step (`new`), whose create the kernel checks
            if params["on"] == "link" && get_live(sys, project)?.is_none() {
                if new_end(params) == Some("other") {
                    return Ok(json!({}));
                }
                return Err(unseen_link(project, "stepProject"));
            }
            caller_writes(
                host,
                sys,
                project,
                json!({ "step": id, "project": project }),
                "the caller may not move the step to or from this project",
                "moving a step to another project needs write on both projects; use moveStep",
            )?;
            refuse_cancelled_plan(host, sys, project)?;
            // a step that has its rooms already moves: never into or out of an archived project,
            // also not for an administrator of projects (the protection stops everyone)
            if host.me() != sys.me()
                && get_live(sys, id)?.is_some_and(|s| one_ref(&s, "room").is_some())
                && get_live(sys, project)?.is_some_and(|p| archived(&p))
            {
                return Err(moving_archived(project));
            }
        }
        Some(DEPENDENCY) => {
            // the successor: the step linked now, else the one the dependency has; before its
            // successor is linked, the predecessor linked now stands in (checkPlan wants both in
            // the same project)
            let linked_successor = params["on"] == "link" && params["end"] == "successor";
            // a dependency the module's account does not read: refused, unless it is the new
            // dependency of a create or copy (`new`)
            if params["on"] == "link" && new_end(params) != Some("id") && bare(sys, id)?.is_none() {
                return Err(unseen_link(id, params["end"].as_str().unwrap_or("")));
            }
            // a link to a step the module's account does not read: refused (below, with the read
            // of its project), unless it is a step a copy makes in the same step (`new`), checked
            // with its own project
            let strict = (params["on"] == "link" && new_end(params) != Some("other"))
                .then_some(other)
                .flatten();
            let successor = if linked_successor {
                other.map(String::from)
            } else {
                get_live(sys, id)?.and_then(|d| one_ref(&d, "successor"))
            };
            let step = match successor {
                Some(s) => Some(s),
                None if params["on"] == "link" && params["end"] == "predecessor" => {
                    other.map(String::from)
                }
                None => None,
            };
            let project = match step {
                Some(s) if strict == Some(s.as_str()) => match sys.ends(&s, "stepProject", 0, 2) {
                    Ok(ids) if ids.len() > 1 && ids[0] != ids[1] => {
                        return Err(ambiguous(&s, "stepProject", &ids));
                    }
                    Ok(ids) => ids.into_iter().next(),
                    Err(e) if is_not_found(&e) => {
                        return Err(unseen_link(&s, params["end"].as_str().unwrap_or("")));
                    }
                    Err(e) => return Err(e),
                },
                Some(s) => project_of(sys, &s)?,
                None => None,
            };
            if let Some(project) = project {
                caller_writes(
                    host,
                    sys,
                    &project,
                    json!({ "id": project, "art": "write", "dependency": id }),
                    "the caller may not change the project's dependencies",
                    "ask the project's manager to change the dependency",
                )?;
                refuse_cancelled_plan(host, sys, &project)?;
            }
        }
        _ => {}
    }
    // one project per step, one successor and one predecessor per dependency, whoever links: a
    // change is an unlink and a link (`projects.end_taken`), after the writer's rights above
    if let (Some(t), Some(on @ ("link" | "unlink")), Some(end)) = (
        params["type"].as_str(),
        params["on"].as_str(),
        params["end"].as_str(),
    ) {
        ends::check(host, sys, t, on, end, id, replacing(params))?;
    }
    Ok(json!({}))
}

/// The rules `guardPlan` holds for linking a step's project or a dependency's successor, for a
/// step or dependency that has it from its create: a create with `sameWholeAs` and a copy link
/// their whole inside the create, without a link event, so no link hook runs for it. Write on the
/// project (`caller_writes`), the plan of a cancelled project kept, one target
/// (`projects.ambiguous`). Nothing for an object without its whole.
fn check_new_part_of_plan(
    host: &dyn Host,
    sys: &dyn Host,
    t: &str,
    id: &str,
) -> Result<Option<String>, String> {
    let project = match t {
        STEP => one_end(sys, id, "stepProject")?,
        DEPENDENCY => match one_end(sys, id, "successor")? {
            Some(s) => project_of(sys, &s)?,
            None => None,
        },
        _ => None,
    };
    let Some(project) = project else {
        return Ok(None);
    };
    if host.me() != sys.me() {
        caller_writes(
            host,
            sys,
            &project,
            json!({ "id": project, "art": "write", "created": id }),
            "the caller may not add to this project's plan",
            "ask the project's manager to add it",
        )?;
        refuse_cancelled_plan(host, sys, &project)?;
    }
    Ok(Some(project))
}

/// One entry of `changed` of a transaction hook: the object, what happened to it in the order, the
/// types attached to it, and the accounts that wrote it.
struct Changed {
    id: String,
    kinds: Vec<String>,
    attached: Vec<String>,
    detached: Vec<String>,
    deleted: bool,
    by: Vec<String>,
}

impl Changed {
    fn has(&self, kind: &str) -> bool {
        self.kinds.iter().any(|k| k == kind)
    }

    /// Whether the object became one of type `t` in the order: created, or `t` attached to an
    /// object that existed already.
    fn new_as(&self, t: &str) -> bool {
        self.has("create") || (self.has("attach") && self.attached.iter().any(|a| a == t))
    }
}

/// A string or a list of strings.
fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect(),
        _ => vec![],
    }
}

fn changed(params: &Value) -> Result<Vec<Changed>, String> {
    let hint = "transaction hooks are called by the kernel with the changed objects";
    let list = params["changed"]
        .as_array()
        .ok_or_else(|| bad_params("changed", hint))?;
    list.iter()
        .map(|c| {
            Ok(Changed {
                id: param_str(c, "id")
                    .ok_or_else(|| bad_params("changed", hint))?
                    .to_string(),
                kinds: strings(&c["kinds"]),
                attached: strings(&c["attached"]),
                detached: strings(&c["detached"]),
                deleted: c["deleted"].as_bool() == Some(true),
                by: strings(&c["by"]),
            })
        })
        .collect()
}

/// Hook `checkPlan` (phase `transaction`): once at the end of an order, per type, with every
/// project, step or dependency the order changed. It reads the end state as the module's first
/// carrier (`host`), only reads, and refuses the whole order with the first broken rule. Objects
/// deleted in the order pass.
///
/// "Created" below also means that the type was attached to an object that existed already.
///
/// - A project: when created, the manager rule for every account that wrote it other than the
///   module's own, unless the module's own account created it (a copy); a new project for which
///   the kernel names no account is refused. Then its rooms
///   (`check_project_rooms`), unless only the module's own account changed an existing project
///   under repair (`NeedsRepair` attached, taken off in the order, or carried): the repair writes
///   to projects whose rooms drifted, and must not fail on what it repairs.
/// - A step: its schedule rules with every dependency on either side, also when only a part of it
///   (a dependency) changed; when created, linked or unlinked, its rooms (`check_step_rooms`).
/// - A dependency: when created, its room; two different steps, no second dependency between them,
///   no cycle. The schedule rules of its successor run in the call on steps: the kernel gives the
///   successor `part` whenever a dependency of it is created, changed or linked to it, and the
///   step linked at either end `link`. Only for a dependency type attached to an object that existed
///   already (where the kernel's `part` is not certain) they run here, once per successor and
///   call.
///
/// The hook reads through a memo (`memo::Memo`): the end state does not change while it runs, and
/// the project, the steps and the dependencies are read once, not once per entry.
pub fn check_plan(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let memo = memo::Memo::new(host);
    let sys: &dyn Host = &memo;
    let own = sys.me();
    let entries = changed(params)?;
    let live = entries.iter().filter(|c| !c.deleted);
    match params["type"].as_str() {
        Some(PROJECT) => {
            for c in live {
                if c.new_as(PROJECT) {
                    if c.by.is_empty() {
                        return Err(error(
                            "projects.not_permitted",
                            "the kernel named no account that wrote the new project",
                            json!({ "id": c.id, "art": "manage" }),
                            "create the project through createProject or an order of your own account",
                        ));
                    }
                    // a project the module's own account created in this order (`cloneProject`,
                    // which checked the caller before) answers to no one else's manager rule:
                    // other accounts in `by` wrote parts of it in their hooks (the account of
                    // `tasks` on a copied task), they did not create it. Only a create counts:
                    // the module's account created many objects (parties, roles, parts of
                    // copies), and attaching `projects:Project` to one of them stays checked
                    let made_by_module = c.has("create")
                        && peek(sys, &c.id, PROJECT)?
                            .is_some_and(|v| v["created_by"].as_str() == Some(own.as_str()));
                    if !made_by_module {
                        for account in c.by.iter().filter(|a| **a != own) {
                            access::check_manager_rule(sys, account, &c.id)?;
                        }
                    }
                }
                // the module's account alone wrote a project under repair (NeedsRepair attached,
                // taken off in this order, or carried): the rooms are what the repair is there to
                // set right, so they do not stop it. Any other write is checked
                let only_module = !c.by.is_empty() && c.by.iter().all(|a| *a == own);
                let repairing = only_module
                    && !c.new_as(PROJECT)
                    && (c
                        .attached
                        .iter()
                        .chain(&c.detached)
                        .any(|t| t == NEEDS_REPAIR)
                        || peek(sys, &c.id, PROJECT)?.is_some_and(|v| carries(&v, NEEDS_REPAIR)));
                if !repairing {
                    check_project_rooms(sys, &c.id)?;
                }
            }
        }
        Some(STEP) => {
            for c in live {
                check_step(sys, &c.id)?;
                if c.new_as(STEP) || c.has("link") || c.has("unlink") {
                    check_step_rooms(sys, &c.id)?;
                }
            }
        }
        Some(DEPENDENCY) => {
            // several dependencies of one order may share their successor
            let mut successors: BTreeSet<String> = BTreeSet::new();
            for c in live {
                let Some(dep) = get_live(sys, &c.id)? else {
                    continue;
                };
                let (Some(pred), Some(succ)) =
                    (one_ref(&dep, "predecessor"), one_ref(&dep, "successor"))
                else {
                    continue;
                };
                if c.new_as(DEPENDENCY) {
                    check_dependency_room(sys, &c.id, &dep, &succ)?;
                }
                check_dependency(sys, &pred, &succ, Some(&c.id))?;
                // the dependency type attached to an object that existed already
                if c.has("attach")
                    && c.attached.iter().any(|a| a == DEPENDENCY)
                    && successors.insert(succ.clone())
                {
                    check_step(sys, &succ)?;
                }
            }
        }
        _ => {}
    }
    Ok(json!({}))
}

/// Whether the project `id` is among the projects of the module's named filter `filter`: the
/// query pages by ID, so asking for one object after the ID just below the project's answers the
/// project itself exactly when it matches. `None` for an ID that is no UUID.
fn in_filter(host: &dyn Host, filter: &str, id: &str) -> Result<Option<bool>, String> {
    let Some(before) = uuid_before(id) else {
        return Ok(None);
    };
    let found = host.query(
        PROJECT,
        &json!({ "where": format!("@projects:{filter}"), "after": before, "limit": 1 }),
    )?;
    // the kernel writes UUIDs in lower case; an ID passed in upper case is the same object
    Ok(Some(
        found["items"][0]["id"]
            .as_str()
            .is_some_and(|f| f.eq_ignore_ascii_case(id)),
    ))
}

/// The UUID just below `id` in the order the kernel pages by, `None` for an ID that is no UUID
/// (or the smallest one).
fn uuid_before(id: &str) -> Option<String> {
    let b = id.as_bytes();
    if b.len() != 36 || [8, 13, 18, 23].iter().any(|i| b[*i] != b'-') {
        return None;
    }
    let hex: String = id
        .chars()
        .filter(|c| *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u128::from_str_radix(&hex, 16).ok()?.checked_sub(1)?;
    let h = format!("{n:032x}");
    Some(format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    ))
}

/// Whether the project has a step, one that is active or done, and one that is planned or active,
/// by reading its steps; only for an ID the filters cannot be asked for.
fn steps_by_reading(host: &dyn Host, project_id: &str) -> Result<(bool, bool, bool), String> {
    let (mut any, mut started, mut open) = (false, false, false);
    for step in all_ends(host, project_id, "steps")? {
        let Some(view) = get_live(host, &step)? else {
            continue;
        };
        any = true;
        match attr_str(&view, STEP, "status") {
            Some("done") => started = true,
            Some("cancelled") => {}
            Some("active") => {
                started = true;
                open = true;
            }
            // planned, and a step without a status, as the status rule always counted it
            _ => open = true,
        }
    }
    Ok((any, started, open))
}
