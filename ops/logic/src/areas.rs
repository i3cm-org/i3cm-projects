//! Areas of a project (`projects:Area`, part of the project) and the access a role has in an
//! area (`projects:AreaAccess`, part of the area).
//!
//! Each area has a room of its own below the module room `projects/folders`, not below the
//! project room: rights flow down the room tree and the kernel grants only plus rights, so a room
//! below the project room would give every role that reads the project room the area's content
//! as well, and no entry could narrow it. The rooms of all areas lie side by side, and an area
//! inherits nothing from another one. Content without an area lies in the project's room
//! "General" below the project room. Folders order content and give no rights (`folders`); a
//! folder that names an area at `defaultArea` lies in that area's room as well.
//!
//! An area room has the kind `projects:area` with the seats `manager`, `informed` and `editors`,
//! which the module fills on each change (`seats::settle_project`). A seat is a role at the room,
//! not a right, and carries every profile its role needs; each person sits on the one seat of
//! their role:
//! - `manager`: whoever holds the project room's `manager` (the manager reaches every area);
//! - `informed`: whoever fills a role of the project with access read there, `editors`: those
//!   with access write (only there: `contributor` reads everything in the room as well): the
//!   access is the area's entry for the role, else the role's own access; nothing for none. A
//!   change between read and write unseats from the one seat and seats on the other, unseats
//!   first;
//! - the parties named for an area in a role the same, in that area only.
//!
//! While the project is completed, every area room is protected against writing as well
//! (`state::completion_rooms`).

use super::access::{ACCESS_SUPERTYPES, GROUP, new_room};
use super::folders;
use super::parties::{self, KEY_MANAGER, Role, read_role};
use super::*;
use std::collections::BTreeMap;

pub const AREA: &str = "projects:Area";
pub const AREA_ACCESS: &str = "projects:AreaAccess";
pub(crate) const ROOM_AREAS: &str = "projects/folders";

/// Most areas of one project the module keeps in step in one go.
const MAX_AREAS: usize = 200;

/// An area as the module reads it.
#[derive(Clone)]
pub(crate) struct AreaRow {
    pub id: String,
    pub room: Option<String>,
    /// `(role, access)` of its entries.
    pub entries: Vec<(String, String)>,
    /// whether `removeArea` takes its room's seats off in parts (`Area.removing`)
    pub removing: bool,
}

/// Whether `removeArea` has begun to take the area's seats off in parts.
pub(crate) fn removing(view: &Value) -> bool {
    attr(view, AREA, "removing").and_then(Value::as_bool) == Some(true)
}

/// Refuses with `projects.area_removing` (409) a link into area `area` while `removeArea` takes it
/// apart (`Area.removing`): a new entry, a party named for it, a folder's `defaultArea`, an item
/// filed into it. Its seats go in parts; whatever joined now would be seated nowhere and go with
/// the area. `removeArea` with `cancel: true` takes the mark back.
pub(crate) fn refuse_removing(sys: &dyn Host, area: &str) -> Result<(), String> {
    if !get_live(sys, area)?.is_some_and(|v| removing(&v)) {
        return Ok(());
    }
    Err(error(
        "projects.area_removing",
        "the area is being removed",
        json!({ "area": area }),
        "link into another area; to keep this one, call removeArea with cancel true first",
    ))
}

/// The live areas of a project, with their entries.
pub(crate) fn areas(sys: &dyn Host, project: &str) -> Result<Vec<AreaRow>, String> {
    let mut out = vec![];
    for id in area_ids(sys, project)? {
        if let Some(row) = area_row(sys, &id)? {
            out.push(row);
        }
    }
    Ok(out)
}

/// The IDs of a project's areas, in the order of its end `areas`; refused with
/// `projects.too_many_areas` past `MAX_AREAS`.
pub(crate) fn area_ids(sys: &dyn Host, project: &str) -> Result<Vec<String>, String> {
    let ids = all_ends(sys, project, "areas")?;
    if ids.len() > MAX_AREAS {
        return Err(error(
            "projects.too_many_areas",
            "the project has more areas than the module keeps in step",
            json!({ "project": project, "max": MAX_AREAS }),
            "merge areas, or split the project",
        ));
    }
    Ok(ids)
}

/// One area with its entries; `None` where it is gone.
pub(crate) fn area_row(sys: &dyn Host, id: &str) -> Result<Option<AreaRow>, String> {
    let Some(v) = get_live(sys, id)? else {
        return Ok(None);
    };
    let mut entries = vec![];
    for e in all_ends(sys, id, "accessEntries")? {
        if let Some(ev) = get_live(sys, &e)?
            && refs_of(&ev, "accessArea") == [id]
            && let Some(r) = sole_ref(&ev, "accessRole")?
        {
            let a = attr_str(&ev, AREA_ACCESS, "access").unwrap_or("none");
            entries.push((r, a.to_string()));
        }
    }
    Ok(Some(AreaRow {
        id: id.to_string(),
        room: one_ref(&v, "room"),
        entries,
        removing: removing(&v),
    }))
}

/// The access `role` has in area `id`: the area's entry for it, else its own. Areas inherit
/// nothing from each other.
pub(crate) fn access_in(all: &[AreaRow], id: &str, role: &Role) -> String {
    if let Some(f) = all.iter().find(|f| f.id == id)
        && let Some((_, a)) = f.entries.iter().find(|(r, _)| *r == role.id)
    {
        return a.clone();
    }
    if role.gives_access() {
        role.access.clone()
    } else {
        "none".to_string()
    }
}

/// Whether `role` reaches some area of the project through an entry.
pub(crate) fn reaches_area(all: &[AreaRow], role: &str) -> bool {
    all.iter()
        .any(|f| f.entries.iter().any(|(r, a)| r == role && a != "none"))
}

/// A party named for an area: `(id, role, who, area)`.
pub(crate) type AreaParty = (String, Option<String>, Option<String>, String);

/// The room of a new area below `projects/folders`, the area placed in it. Nothing while the
/// area has a room or no project.
pub(crate) fn build_area(sys: &dyn Host, id: &str) -> Result<(), String> {
    let Some(f) = get_live(sys, id)? else {
        return Ok(());
    };
    if one_ref(&f, "room").is_some() || one_ref(&f, "areaProject").is_none() {
        return Ok(());
    }
    let parent = need_module_room(sys, ROOM_AREAS)?;
    let name = attr_str(&f, AREA, "name").unwrap_or(id).to_string();
    let room = new_room(
        sys,
        &name,
        seats::KIND_AREA,
        &parent,
        "projects:Area.room",
        id,
    )?;
    sys.order(&json!([{ "op": "place", "id": id, "room": room }]))?;
    Ok(())
}

/// The project of an area, if it has one.
pub(crate) fn project_of_area(sys: &dyn Host, area: &str) -> Result<Option<String>, String> {
    match get_live(sys, area)? {
        Some(v) => sole_ref(&v, "areaProject"),
        None => Ok(None),
    }
}

/// The parties named for an area against the project: the area is one of this project's, the
/// role is not the manager's, and someone named where the role has access in the area is an
/// account or a group.
pub(crate) fn check_area_parties(
    sys: &dyn Host,
    project: &str,
    all: &[AreaRow],
    named: Vec<AreaParty>,
) -> Result<(), String> {
    let manager = parties::find_role(sys, KEY_MANAGER)?;
    for (pid, role, who, area) in named {
        if !all.iter().any(|f| f.id == area) {
            return Err(foreign_area(project, &pid, &area));
        }
        let Some(r) = role else {
            continue;
        };
        if manager.as_deref() == Some(r.as_str()) {
            return Err(error(
                "projects.area_manager",
                "the manager takes part in the whole project, never in an area only",
                json!({ "project": project, "party": pid, "area": area }),
                "unlink area of the party, or name the person in another role",
            ));
        }
        if let Some(w) = who
            && let Some(role) = read_role(sys, &r)?
            && access_in(all, &area, &role) != "none"
            && !carrier(sys, &w)?
        {
            return Err(error(
                "projects.party_needs_account",
                "a role with access is filled by an account or a group",
                json!({ "project": project, "party": pid, "role": role.key, "who": w, "area": area }),
                "name an account or a group, or give the person a role without access",
            ));
        }
    }
    Ok(())
}

fn foreign_area(project: &str, id: &str, area: &str) -> String {
    error(
        "projects.area_foreign",
        "the area belongs to another project",
        json!({ "project": project, "id": id, "area": area }),
        "name an area of the same project",
    )
}

/// `settleAccess` for an area, an entry, or a party's `area`: an area linked to its first
/// project gets its room; then the seats of the project's rooms are brought in step. Changing an
/// entry, like naming someone in a role, needs the right to grant at the project; so does an area
/// coming to its project (a link at `areaProject`, or a create into the project's areas): the
/// entries it brings along, made while it was in no project, seat people in its room.
pub(crate) fn settle_area_change(
    host: &dyn Host,
    sys: &dyn Host,
    t: &str,
    id: &str,
    end: &str,
    other: Option<&str>,
) -> Result<(), String> {
    let from_other = |e: &str| (end == e).then(|| other.map(String::from)).flatten();
    let project = match t {
        AREA => {
            if end == "areaProject" {
                // the area joins its project: a role assignment there (the module's account, the
                // manager, an administrator of projects; anyone while the project is being created)
                if let Some(p) = from_other("areaProject") {
                    access::check_assign_roles(host, sys, &p, None, "areaProject")?;
                }
                build_area(sys, id)?;
            }
            project_of_area(sys, id)?.or_else(|| from_other("areaProject"))
        }
        AREA_ACCESS => {
            let area = match get_live(sys, id)? {
                Some(v) => sole_ref(&v, "accessArea")?,
                None => None,
            }
            .or_else(|| from_other("accessArea"));
            match area {
                Some(f) => project_of_area(sys, &f)?,
                None => None,
            }
        }
        _ => match get_live(sys, id)? {
            Some(v) => sole_ref(&v, "partyProject")?,
            None => None,
        },
    };
    let Some(project) = project else {
        return Ok(());
    };
    let named =
        t == parties::PARTY && get_live(sys, id)?.is_some_and(|v| !refs_of(&v, "who").is_empty());
    if t == AREA_ACCESS {
        access::check_assign_roles(host, sys, &project, None, end)?;
    } else if named && let Some(o) = other {
        // the parties as they were before this link or unlink of the party's area
        let linked = get_live(sys, id)?.is_some_and(|v| refs_of(&v, "area").iter().any(|a| a == o));
        let change = parties::Change {
            party: id,
            on: if linked { "link" } else { "unlink" },
            end: "area",
            other: o,
            // a party named for an area is never read as a manager: whether its area was
            // replaced changes nothing there
            replace: false,
        };
        access::check_assign_roles_at(host, sys, &project, None, end, Some(change))?;
    } else if named {
        access::check_assign_roles(host, sys, &project, None, end)?;
    }
    // an entry without a role seats nobody: one linked to its area before its role (as one order
    // creating both does) is settled by the link of its role. Unlinking the role settles nothing
    // either: an entry needs a role, so the order links another one (which settles the area rooms
    // once, for the old role and the new), or unlinks the entry from its area (which settles), or
    // the kernel refuses it at its end (`accessRole` min 1) before any seat was written
    if t == AREA_ACCESS
        && let Some(v) = get_live(sys, id)?
        && refs_of(&v, "accessRole").is_empty()
        && (end == "accessRole" || !refs_of(&v, "accessArea").is_empty())
    {
        return Ok(());
    }
    // an area or an entry changes the seats of the area rooms only; a party moving into or out of
    // an area changes its seats in the project's rooms as well
    if t == parties::PARTY {
        seats::settle_project(sys, &project, None)
    } else {
        seats::settle_areas(sys, &project)
    }
}

/// Hook `guardArea` (phase `before`): an area stays in its project and an entry at its area
/// (`projects.area_moves`); only the module's account sets or clears `removing` of an area, at its
/// create or an update (`projects.use_operation`); an area is deleted only through `removeArea`, also one without
/// its room (`projects.use_operation`; the manager and administrators of projects hold `delete` on
/// areas only for the operation's check); an entry is unlinked from its area before it is deleted, so that
/// the change reaches the rooms (`projects.entry_linked`). The module's account passes the last two.
/// An entry's role is changed by an unlink and a link, or a link with `replace: true`; either way
/// `settleAccess` checks the right to assign roles. These rules hold alike for an area or entry deleted
/// along with a whole of another module (`deletedWith`), whose delete hooks the kernel runs.
pub fn guard_area(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let on = params["on"].as_str().unwrap_or("");
    // the mark of an area `removeArea` takes apart is the module's: it stops the hooks from
    // seating anyone in the area's room, so nobody else sets or clears it
    if on == "create" || on == "update" {
        let sys = host.system()?;
        // under any type key: the kernel may list the attribute under a subtype's key
        let marks = op_value(params, AREA, "removing", &[TASK])?.is_some();
        if marks && host.me() != sys.me() {
            return Err(error(
                "projects.use_operation",
                "an area is marked for removal by the module's operation only",
                json!({ "id": params["id"], "operation": "projects:removeArea" }),
                "leave removing out; call removeArea, which marks the area while it takes its seats off in parts",
            ));
        }
        return Ok(json!({}));
    }
    let id = hook_id(params)?;
    let sys = host.system()?;
    let carrier = host.me() == sys.me();
    let end = params["end"].as_str().unwrap_or("");
    // no new entry at an area `removeArea` takes apart, also for a new entry of a create
    if on == "link"
        && end == "accessArea"
        && params["type"] == AREA_ACCESS
        && let Some(a) = param_str(params, "other")
    {
        refuse_removing(sys.as_ref(), a)?;
    }
    // the new object of a create with `sameWholeAs` (the kernel runs the link hooks of its links
    // before the object is made, naming it in `new`): judged as an object without links, from the
    // other end (the create hook `settleAccess` asks the right to assign roles). A link at any other
    // object the module's account does not read is refused; anything else on a gone object passes
    let v = match get_live(sys.as_ref(), id)? {
        Some(v) => v,
        None if on == "link" && new_end(params) == Some("id") => json!({}),
        None if on == "link" => return Err(unseen_link(id, end)),
        None => return Ok(json!({})),
    };
    let t = params["type"].as_str().unwrap_or("");
    let moves = |end: &str| {
        error(
            "projects.area_moves",
            "an area stays in its project, and an entry at its area",
            json!({ "id": id, "end": end }),
            "create a new area or entry where you need it, and remove this one",
        )
    };
    let linked = |e: &str| !refs_of(&v, e).is_empty();
    match (t, on, end) {
        (AREA, "link", "areaProject") if linked("areaProject") => {
            return Err(moves("areaProject"));
        }
        (AREA, "unlink", "areaProject") => return Err(moves("areaProject")),
        (AREA_ACCESS, "link", "accessArea") if linked("accessArea") => {
            return Err(moves("accessArea"));
        }
        _ => {}
    }
    // the policy of the end (a second role of an entry), whatever else the object names
    if on == "link" || on == "unlink" {
        super::ends::check(host, sys.as_ref(), t, on, end, id, replacing(params))?;
    }
    match (t, on) {
        (AREA, "delete") if !carrier => Err(error(
            "projects.use_operation",
            "areas are deleted through the module's operation",
            json!({ "id": id, "operation": "projects:removeArea" }),
            "call removeArea; it removes the area's room and its seats as well",
        )),
        (AREA_ACCESS, "delete") if !carrier && linked("accessArea") => Err(error(
            "projects.entry_linked",
            "an entry is unlinked from its area before it is deleted",
            json!({ "id": id }),
            "unlink accessArea of the entry first, in the same order",
        )),
        _ => Ok(json!({})),
    }
}

/// What lies of its own in a room: `(id, types)`, all pages.
fn room_objects(sys: &dyn Host, room: &str) -> Result<Vec<(String, Vec<String>)>, String> {
    let mut out = vec![];
    let mut cursor = String::new();
    loop {
        let page = sys.room_children(room, PAGE, &cursor)?;
        for o in page["objects"].as_array().into_iter().flatten() {
            let Some(oid) = o["id"].as_str() else {
                continue;
            };
            // the kernel lists the types by name, supertypes included (a group with `base:Carrier`)
            let types: Vec<String> = o["types"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|t| t.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            out.push((oid.to_string(), types));
        }
        match page["next"].as_str() {
            Some(n) if !n.is_empty() => cursor = n.to_string(),
            _ => break,
        }
    }
    Ok(out)
}

/// Whether an object of these types, not a group, is the module's structure (memberships,
/// assignments, the module's own types) rather than content. An account (`base:PersonAccount`
/// beside `base:Carrier`) is content. Groups are told apart by their seat (`seat_group`).
fn structure(types: &[String]) -> bool {
    let own = |t: &String| ACCESS_TYPES.contains(&t.as_str()) || t.starts_with("projects:");
    types.iter().any(own)
        && types
            .iter()
            .all(|t| own(t) || ACCESS_SUPERTYPES.contains(&t.as_str()))
}

/// Whether `group` is a seat group of the kernel (`base:Group.seat`): the seats of the area's room
/// end with the room.
fn seat_group(sys: &dyn Host, group: &str) -> Result<bool, String> {
    Ok(get_live(sys, group)?
        .is_some_and(|v| attr_str(&v, GROUP, "seat").is_some_and(|n| !n.is_empty())))
}

/// Whether removing area `id` of `project` takes someone's access away: a filled party named for
/// the area, or a filled party of the project in a role without access of its own that an entry of
/// the area opens the area to.
fn takes_people_out(
    sys: &dyn Host,
    project: &str,
    id: &str,
    own: &[parties::PartyRow],
    named: &[AreaParty],
) -> Result<bool, String> {
    if named.iter().any(|(_, _, who, f)| f == id && who.is_some()) {
        return Ok(true);
    }
    let Some(row) = areas(sys, project)?.into_iter().find(|f| f.id == id) else {
        return Ok(false);
    };
    for (r, a) in &row.entries {
        if a == "none"
            || !own
                .iter()
                .any(|(_, pr, who)| pr.as_deref() == Some(r.as_str()) && who.is_some())
        {
            continue;
        }
        if read_role(sys, r)?.is_some_and(|x| !x.gives_access()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `removeArea`: `id`, optional `moveContent` (boolean), `expectVersions` (the area). Whoever
/// holds `delete` on the area (projects:manager, projects:admin; the hook guardArea refuses
/// deleting it directly) removes it; where the area is someone's only access (a filled party named
/// for it, or a filled party of a role without access in the project that an entry opens the area
/// to) removing it takes them out, which needs the right to assign roles at the project as well
/// (`check_assign_roles`: the seat `manager`, an administrator of projects). Content in its room (documents, mails, tasks) is refused
/// (`projects.area_not_empty`), unless `moveContent` is true: then it moves to the project's room
/// "General" in the same order, where more roles may see it. Folders that lie there only because
/// they name the area at `defaultArea` (or are parts of such a folder) are no content: they lose
/// the link and stay in the project room. A folder placed there of its own is content.
/// The parties named for the area are emptied and deleted, then the area (with its entries) and its
/// room are deleted, all in one order (the room's seats end with it, as the kernel ends them). Not in an archived project. Refused with
/// `projects.referenced` (the order goes back) while a live reference from outside that protects
/// its target points at what it deletes, as `blockers` names it to the caller right after the
/// deletes; weak references (from `tasks` 0.8.0-alpha.8 and `dms` 0.7.0-alpha.22 on an item's
/// `concerns` and a task's assignees, and a folder's `defaultArea`) end with it instead. Tasks
/// assigned to one of the area's groups lose that assignee: counted first, as far as the module's
/// account reads them (as in removeStep: capped, `null` when the read fails). A group in the
/// area's room other than a seat of the room is refused as
/// `projects.area_not_empty` with `params.groups`, also with `moveContent`: the kernel keeps a
/// group in its room. The whole order must fit into one call (`seats::RemoveAreaCost`: the
/// project's parties, the seats of the room, the content and folders and the parties named for
/// the area). Where only the seats are too many, the call takes some of them off instead, a part:
/// it marks the area `removing` (from then on the hooks seat nobody new in its room, and nothing
/// links into the area: `projects.area_removing`) and unseats as many holders as must go before
/// the rest fits, at most `seats::REMOVE_AREA_PART` and as many as end within 3.5 s of the call
/// (`seats::unseats_in_time`; at least one), editors first, in one order, and answers
/// `{area, project, done: false, unseated, seats}`; the caller calls again (`expectVersions`
/// belongs to the call that marks: the mark changes the area's version). A part asks the same
/// right of the caller as the whole removal in one call: the right to assign roles where the area
/// is someone's only access, `delete` on the area otherwise. Before a part writes anything, it refuses
/// what would stop the last call: a task on the area that other tasks link to
/// (`projects.task_linked`), and a live reference that protects the area (`projects.referenced`,
/// asked of `blockers` with the area deleted on trial; the room is not tried, see the comment at
/// the call). A part the kernel refuses because a holder left meanwhile answers
/// `projects.seats_changed`: call again. Where the content and the named parties alone are too
/// many, it is refused with `projects.too_large` before anything is written. Returns
/// `{area, project, done: true, moved, unassignedTasks}` once the area is gone. With `cancel:
/// true` it takes a removal begun back instead (`cancel_removal`).
pub fn remove_area(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param_str(params, "id").ok_or_else(|| bad_params("id", "give the ID of the area"))?;
    get_kind(host, id, AREA, "id")?;
    let expect = expected(params, &[id])?;
    let move_content = match &params["moveContent"] {
        Value::Null => false,
        Value::Bool(b) => *b,
        _ => {
            return Err(bad_params(
                "moveContent",
                "give true to move the area's content to General, or leave it out",
            ));
        }
    };
    let cancel = match &params["cancel"] {
        Value::Null => false,
        Value::Bool(b) => *b,
        _ => {
            return Err(bad_params(
                "cancel",
                "give true to take back a removal begun in parts, or leave it out",
            ));
        }
    };
    let sys = host.system()?;
    let sys = sys.as_ref();
    let Some(project) = project_of_area(sys, id)? else {
        return Err(bad_params("id", "the area belongs to no project"));
    };
    // the right of the caller's profiles first; on a completed project, where the protection
    // answers `may` with `false` to everyone, the role read past it (`role_or_right`)
    let p = sys.get(&project)?;
    let completed = archived(&p);
    let allowed = if completed {
        access::role_or_right(sys, host, &project, &format!("delete@{AREA}"), false)?
    } else {
        host.may(id, "delete")?
    };
    if !allowed {
        return Err(error(
            "projects.not_permitted",
            "only who holds delete on the area, the project's manager or an administrator of projects, removes it",
            json!({ "id": id, "art": "delete" }),
            "ask the project's manager or an administrator of projects",
        ));
    }
    // nothing is removed from a completed project: its rooms are protected, and the kernel would
    // refuse every write there
    if completed {
        return Err(error(
            "projects.completed",
            "nothing is removed from a completed project",
            json!({ "id": id, "project": project }),
            "reopen the project first",
        ));
    }
    if cancel {
        return cancel_removal(host, sys, id, &project, expect);
    }
    // the area as this call reads it, before its seats: a part expects this version, so that a
    // `cancel` that gave seats back meanwhile refuses the part instead of having them taken again
    let area_view = get_live(sys, id)?;
    let room = area_view.as_ref().and_then(|v| one_ref(v, "room"));
    // removing an area takes people out of it, as unlinking `who` would: a filled party named for
    // it, or a filled party of a role without access in the project that the area's entry opens
    // the area to (a party of a role with access keeps that access in "General", where the content
    // moves), needs the right to assign roles at the project (`check_assign_roles`), not `delete` on the area
    // alone
    // the project's parties, read once: for the right to assign roles, the parties named for the
    // area, and the estimate of the order
    let (own, named) = parties::split_parties(sys, &project)?;
    if takes_people_out(sys, &project, id, &own, &named)? {
        access::check_assign_roles(host, sys, &project, None, "area")?;
    }
    // a task on the area is taken off with it; one that other tasks link to stands in the way:
    // asked here, before any part is written
    let area_task = super::repair::task_off(sys, id)?;
    let inside = match &room {
        Some(r) => room_objects(sys, r)?,
        None => vec![],
    };
    // groups in the area room: the room's seats are its structure, whatever other modules attach
    // to them (`tasks:Tray`); a group someone else made there is content that cannot move (the
    // kernel keeps a group in its room)
    let mut own_groups: Vec<String> = vec![];
    let mut foreign_groups: Vec<String> = vec![];
    for (oid, types) in &inside {
        if types.iter().any(|t| t == GROUP) {
            if seat_group(sys, oid)? {
                own_groups.push(oid.clone());
            } else {
                foreign_groups.push(oid.clone());
            }
        }
    }
    // a folder that lies there only through its default area (the rule) or as a part of such a
    // folder is no content: it leaves with the link. A folder that lies there of its own is
    // content, as anything else placed there (hanging a folder below another ends its own
    // placements in the rooms it then lies in through its parent, so a sub-folder of the project
    // keeps none in the area's room)
    let mut content: Vec<&String> = vec![];
    for (oid, types) in &inside {
        if oid == id || types.iter().any(|t| t == GROUP) || structure(types) {
            continue;
        }
        if types.iter().any(|t| t == folders::BASE_FOLDER) {
            let Some(v) = get_live(sys, oid)? else {
                continue;
            };
            if !access::own_rooms(&v)
                .iter()
                .any(|r| Some(r) == room.as_ref())
            {
                continue;
            }
        }
        content.push(oid);
    }
    if !foreign_groups.is_empty() {
        return Err(error(
            "projects.area_not_empty",
            "a group the module did not make lies in the area's room",
            json!({ "id": id, "content": content.len(), "groups": foreign_groups }),
            "move or delete that group first: a group does not move with moveContent",
        ));
    }
    if !content.is_empty() && !move_content {
        return Err(error(
            "projects.area_not_empty",
            "the area holds content",
            json!({ "id": id, "content": content.len() }),
            "give moveContent true to move the content to General",
        ));
    }
    let mut ops: Vec<Value> = vec![];
    if !content.is_empty() {
        let general = one_ref(&p, "generalRoom").ok_or_else(|| {
            error(
                "projects.general_missing",
                "the project has no room General yet",
                json!({ "project": project }),
                "ask an administrator of projects to run repairAccess for the project",
            )
        })?;
        for c in &content {
            // what lies elsewhere as well only leaves the area; what lies only here moves
            let elsewhere = get_live(sys, c)?
                .is_some_and(|v| own_rooms(&v).iter().any(|r| Some(r) != room.as_ref()));
            if elsewhere {
                ops.push(json!({ "op": "remove", "id": c, "room": room }));
            } else {
                ops.push(json!({ "op": "move", "id": c, "room": general, "from": room }));
            }
        }
    }
    let mut items = content.len();
    // the folders naming the area lose it (and with it their placement there, the rule's)
    for x in all_ends(sys, id, "defaultFolders")? {
        if get_live(sys, &x)?.is_some() {
            ops.push(json!({ "op": "unlink", "id": x, "end": "defaultArea", "target": id }));
            items += 1;
        }
    }
    // the parties named for the area go with it, emptied first
    let mut gone_parties = 0;
    for (pid, _, who, f) in &named {
        if f == id {
            if let Some(w) = who {
                ops.push(json!({ "op": "unlink", "id": pid, "end": "who", "target": w }));
            }
            ops.extend(super::repair::task_off(sys, pid)?);
            ops.push(json!({ "op": "delete", "id": pid }));
            gone_parties += 1;
        }
    }
    // the whole order within one call: the kernel ends every seat of the room with it. Where
    // the seats are too many for that, this call takes some of them off instead (a part), and the
    // next call goes on
    let seated = match &room {
        Some(r) => seats::seats_at(sys, r)?,
        None => BTreeMap::new(),
    };
    let held: usize = seated.values().map(Vec::len).sum();
    let kept = seated.get(seats::SEAT_MANAGER).map_or(0, Vec::len);
    let work = seats::RemoveAreaCost {
        parties: own.len() + named.len(),
        seats: held,
        items,
        named: gone_parties,
    };
    seats::check_remove_area_cost(id, &project, &work, kept)?;
    let over = work.seats_over(kept).unwrap_or(0);
    if over > 0
        && let Some(r) = &room
    {
        // a part needs the right to assign roles where the whole removal does (checked
        // above): where the area is someone's only access. Otherwise it takes seats the
        // last call would end anyway, from people who keep their access to the project in
        // "General"; a small area removed in one call and a large one removed in parts ask the
        // same of the caller.
        // What stands in the way of the delete is asked before a part is written: the kernel
        // deletes the area (with its entries) on trial for the caller and names what protects
        // it; the parties named for the area point at it and go in the last call. The room is not
        // asked here: its trial would end every seat of the room, as costly as the removal the
        // parts are there to avoid. The last call asks about the whole order after its deletes,
        // and `cancel` takes a removal begun back
        let gone: Vec<String> = named
            .iter()
            .filter(|(_, _, _, f)| f == id)
            .map(|(pid, ..)| pid.clone())
            .collect();
        refuse_referenced_except(
            host,
            &[id.to_string()],
            &[id],
            &[],
            &gone,
            "live references point at the area: objects whose references protect it",
            "release or delete what points at the area first (the blockers name it); nothing was taken apart yet",
        )?;
        // at most `REMOVE_AREA_PART`, and only as many as end before `ORDER_SEAT_TIME_MS` of
        // this call (its reads and a wait for a hold it took included); at least one, so that every part
        // gets on
        let areas = all_ends(sys, &project, "areas")?.len();
        let timed = seats::unseats_in_time(areas, 0, 0).unwrap_or(usize::MAX);
        let take = over.min(seats::REMOVE_AREA_PART).min(timed).max(1);
        let mut part: Vec<Value> = vec![];
        // the mark first: from here on the hooks seat nobody new in the area's room. Every part
        // writes it (again), so that the version it expects is checked: the kernel compares an
        // expected version only for an object the order writes
        part.push(json!({ "op": "update", "id": id, "types": { AREA: { "removing": true } } }));
        let mut expect = expect.clone();
        if let Some(v) = area_view.as_ref().map(|v| &v["_version"])
            && !v.is_null()
        {
            expect
                .get_or_insert_with(Map::new)
                .entry(id.to_string())
                .or_insert_with(|| v.clone());
        }
        let caller_expects = params["expectVersions"].get(id).is_some();
        // editors before the informed: whoever writes there loses that first
        let mut unseated = 0;
        for seat in [seats::SEAT_EDITORS, seats::SEAT_INFORMED] {
            for h in seated.get(seat).into_iter().flatten() {
                if unseated < take {
                    part.push(json!({ "op": "unseat", "room": r, "seat": seat, "holder": h }));
                    unseated += 1;
                }
            }
        }
        // the seats were read before the order: someone who left the area meanwhile (a settle
        // of another order, a second call) is no holder any more, and the kernel refuses the
        // order. Nothing was written; the next call reads the seats again
        sys.order(&with_versions(Value::Array(part), expect))
            .map_err(|e| seats_changed(id, e, caller_expects))?;
        return Ok(json!({
            "area": id,
            "project": project,
            "done": false,
            "unseated": unseated,
            "seats": held - unseated,
        }));
    }
    // the seats of the room end with it, as the kernel ends them. Tasks assigned to a seat group
    // lose that assignee with it (a weak reference): counted for the answer
    let mut unassigned = Unassigned::default();
    for g in &own_groups {
        unassigned.count(sys, g);
    }
    ops.extend(area_task);
    ops.push(json!({ "op": "delete", "id": id }));
    if let Some(r) = &room {
        ops.push(json!({ "op": "delete", "id": r }));
    }
    let moved = ops.iter().filter(|o| o["op"] == "move").count();
    sys.order(&with_versions(Value::Array(ops), expect))?;
    // the kernel keeps the links of what is deleted and refuses the order at its end while a live
    // reference that protects (not `@weak`) points at it: asked right after the deletes about the whole order (the area's
    // entries and the memberships that went along included), by the caller's rights, so that the
    // answer says what is in the way
    refuse_referenced(
        host,
        &[],
        &[id],
        &[],
        "live references point at the area, its parties, seats or room: objects whose references protect them",
        "release or delete what points at the area or its groups first (the blockers name it)",
    )?;
    let mut out = json!({ "area": id, "project": project, "moved": moved, "done": true });
    unassigned.answer(&mut out);
    Ok(out)
}

/// `projects.seats_changed` (409) for an order of a part the kernel refused because a holder read
/// before it had left (`seat.not_holder`), or because the area changed since this call read it
/// (`version.changed` that names the area alone, on the version the part expects of its own, not
/// one the caller gave: `caller_expects`); any other error as it is.
pub(crate) fn seats_changed(id: &str, e: String, caller_expects: bool) -> String {
    let area_alone = serde_json::from_str::<Value>(&e).is_ok_and(|v| {
        let params = &v["params"];
        params["id"] == id
            && params["objects"]
                .as_array()
                .is_none_or(|o| o.iter().all(|x| x["id"] == id))
    });
    let moved = !caller_expects && area_alone && super::repair::is_error(&e, "version.changed");
    if !super::repair::is_error(&e, "seat.not_holder") && !moved {
        return e;
    }
    error(
        "projects.seats_changed",
        "the seats of the area's room changed while this call took them off",
        json!({ "id": id }),
        "call removeArea again: it reads the seats anew",
    )
}

/// `removeArea` with `cancel: true`: takes back a removal begun in parts. The caller's rights are
/// those of `removeArea` (checked before) and, where the area is someone's only access, the right
/// to assign roles at the project (`check_assign_roles`), as for the parts. As the module's account it clears the mark
/// `removing` (with `expectVersions`, the area), then gives the seats back as a settle of the
/// areas would, as many as one change takes (`seats::reseat_area`, 132 seats at most); the rest
/// go in the next run of the repair queue, which the same order puts the project into, or at
/// once with a further call with `cancel`. An area without the mark only gets its missing seats.
/// Answers `{area, project, cancelled, seated, pending}`: `cancelled` whether the mark was
/// taken back, `seated` the seats changed, `pending` those left for the queue.
fn cancel_removal(
    host: &dyn Host,
    sys: &dyn Host,
    id: &str,
    project: &str,
    expect: Option<Map<String, Value>>,
) -> Result<Value, String> {
    let (own, named) = parties::split_parties(sys, project)?;
    if takes_people_out(sys, project, id, &own, &named)? {
        access::check_assign_roles(host, sys, project, None, "area")?;
    }
    let marked = get_live(sys, id)?.is_some_and(|v| removing(&v));
    if marked {
        let clear = json!([{ "op": "update", "id": id, "types": { AREA: { "removing": null } } }]);
        sys.order(&with_versions(clear, expect))?;
    }
    let (seated, pending) = seats::reseat_area(sys, project, id)?;
    Ok(json!({
        "area": id,
        "project": project,
        "cancelled": marked,
        "seated": seated,
        "pending": pending,
    }))
}
