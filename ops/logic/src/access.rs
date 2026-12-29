//! Who reaches a project: its rooms, each with its kind, and the seats of those rooms (hook
//! `settleAccess`, filling the seats through `seats`); who counts as the manager of a project or as
//! an administrator of the module; and the guard against deleting a project or step past the
//! module's operations (hook `guardDelete`).
//!
//! Everything here is written by the module's carrier. The hooks write only the difference their
//! trigger asks for (the seats of one account, the rooms of one step) and leave alone what exists
//! already, so that two orders running side by side take nothing from each other. The one group
//! the module keeps itself, the group `archived` of an archived project (`seats`), is found by
//! name: the kernel keeps group names unique in the tenant, so its name carries the ID of the
//! project (`projects:<id>:archived`).

use super::memo::Memo;
use super::seats::{
    self, KIND_ATTACHED, KIND_GENERAL, KIND_PROJECT, KIND_STEP, KIND_STEP_ATTACHED, SEAT_LEAD,
    SEAT_MANAGER, SEAT_MEMBERS, SEAT_READERS,
};
use super::*;

pub(crate) const GROUP: &str = "base:Group";
pub(crate) const ASSIGNMENT: &str = "base:Assignment";
const MEMBERSHIP: &str = "base:GroupMembership";
/// The types that make up access; they are structure, not content of a room.
pub(crate) const ACCESS_TYPES: [&str; 3] = [GROUP, MEMBERSHIP, ASSIGNMENT];
/// Supertypes the kernel may list beside an access type (a group is a `base:Carrier`): they make
/// no object content.
pub(crate) const ACCESS_SUPERTYPES: [&str; 1] = ["base:Carrier"];

/// The name of a project's room for content without an area.
pub(crate) const GENERAL: &str = "General";

pub(crate) const PROFILE_MEMBER: &str = "projects:member";
pub(crate) const PROFILE_CONTRIBUTOR: &str = "projects:contributor";
pub(crate) const PROFILE_MANAGER: &str = "projects:manager";
pub(crate) const PROFILE_LEAD: &str = "projects:lead";
pub(crate) const PROFILE_PLAN_READER: &str = "projects:planReader";
pub(crate) const PROFILE_ATTACHED_READER: &str = "projects:attachedReader";
pub(crate) const PROFILE_ARCHIVED: &str = "projects:archived";
pub(crate) const PROFILE_ADMIN: &str = "projects:admin";

/// Most groups a search through an account's memberships visits.
const MAX_GROUPS: usize = 500;

/// The name of the group `role` of the project `owner` (the module keeps one: `archived`).
pub(crate) fn group_name(owner: &str, role: &str) -> String {
    format!("projects:{owner}:{role}")
}

/// The group `role` of the project `owner`, if there is one.
pub(crate) fn find_group(
    sys: &dyn Host,
    owner: &str,
    role: &str,
) -> Result<Option<String>, String> {
    // only a group in the owner's own room counts: a group of that name elsewhere was made by
    // someone else and must not receive the module's assignments. The room is read as one end,
    // not with the owner's view (a project's view holds every step and party)
    let Some(room) = one_end(sys, owner, "room")? else {
        return Ok(None);
    };
    let found = sys.query(
        GROUP,
        &json!({ "equals": { "name": group_name(owner, role) } }),
    )?;
    let mut ids: Vec<&str> = found
        .as_array()
        .map(|a| a.iter().filter_map(|g| g["id"].as_str()).collect())
        .unwrap_or_default();
    ids.sort_unstable();
    for g in ids {
        if own_rooms(&sys.get(g)?).contains(&room) {
            return Ok(Some(g.to_string()));
        }
    }
    Ok(None)
}

/// The group `role` of `owner` in `room`: the one there is, or a new one.
pub(crate) fn ensure_group(
    sys: &dyn Host,
    owner: &str,
    role: &str,
    room: &str,
) -> Result<(String, bool), String> {
    if let Some(g) = find_group(sys, owner, role)? {
        return Ok((g, false));
    }
    let g = local("group", owner);
    let out = sys.order(&json!([
        { "op": "create", "ref": g, "room": room, "types": { GROUP: { "name": group_name(owner, role) } } },
    ]))?;
    let g = out[g.as_str()]
        .as_str()
        .ok_or("order returned no group")?
        .to_string();
    Ok((g, true))
}

/// The memberships of a group as `(membership, member)`.
pub(crate) fn memberships(sys: &dyn Host, group: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = vec![];
    for m in all_ends(sys, group, "memberships")? {
        if let Some(member) = get_live(sys, &m)?.and_then(|v| one_ref(&v, "member")) {
            out.push((m, member));
        }
    }
    Ok(out)
}

/// Operations that make `member` a member of `group`, the membership lying in `room`.
pub(crate) fn membership_ops(group: &str, member: &str, room: &str) -> Vec<Value> {
    let local = local("membership", group);
    vec![
        json!({ "op": "create", "ref": local, "room": room, "types": { MEMBERSHIP: {} } }),
        json!({ "op": "link", "reference": "base:GroupMembership.group", "from": local, "to": group }),
        json!({ "op": "link", "reference": "base:GroupMembership.member", "from": local, "to": member }),
    ]
}

/// The IDs at `end_a` of `a` that are also at `end_b` of `b`, in the order of `a`'s end: the
/// objects that link the two (a membership of a member in a group, a party of a project naming an
/// account). Two reads of IDs, whatever the size of either side, and no object read.
pub(crate) fn linking(
    sys: &dyn Host,
    a: &str,
    end_a: &str,
    b: &str,
    end_b: &str,
) -> Result<Vec<String>, String> {
    let theirs: BTreeSet<String> = all_ends(sys, b, end_b)?.into_iter().collect();
    Ok(all_ends(sys, a, end_a)?
        .into_iter()
        .filter(|x| theirs.contains(x))
        .collect())
}

/// The memberships of `member` in `group`: those both sides name (`linking`), so that neither a
/// large group nor a member of many groups is read object by object. `by_member` is kept for the
/// callers; both sides are read the same way.
fn memberships_of(
    sys: &dyn Host,
    group: &str,
    member: &str,
    _by_member: bool,
) -> Result<Vec<String>, String> {
    linking(sys, group, "memberships", member, "groupMemberships")
}

/// Whether `account` is a member of `group` itself (not through another group).
pub(crate) fn direct_member(sys: &dyn Host, account: &str, group: &str) -> Result<bool, String> {
    Ok(!memberships_of(sys, group, account, true)?.is_empty())
}

/// The assignments of `holder` as `(assignment, profile, room)`.
pub(crate) fn assignments(
    sys: &dyn Host,
    holder: &str,
) -> Result<Vec<(String, String, String)>, String> {
    let mut out = vec![];
    for a in all_ends(sys, holder, "assignments")? {
        let Some(v) = get_live(sys, &a)? else {
            continue;
        };
        if let (Some(p), Some(r)) = (attr_str(&v, ASSIGNMENT, "profile"), room_of(&v)) {
            out.push((a, p.to_string(), r));
        }
    }
    Ok(out)
}

pub(crate) fn assignment_ops(profile: &str, room: &str, holder: &str) -> Vec<Value> {
    let local = local("assignment", holder);
    vec![
        json!({ "op": "create", "ref": local, "room": room, "types": { ASSIGNMENT: { "profile": profile } } }),
        json!({ "op": "link", "reference": "base:Assignment.holder", "from": local, "to": holder }),
    ]
}

/// A room of the kind `kind` below `parent` named `name`, linked from `holder` at `reference` (a
/// room end only the carrier links).
pub(crate) fn new_room(
    sys: &dyn Host,
    name: &str,
    kind: &str,
    parent: &str,
    reference: &str,
    holder: &str,
) -> Result<String, String> {
    let r = local("room", holder);
    let out = sys.order(&json!([
        { "op": "create", "ref": r, "room": parent, "types": { "base:Room": { "name": name, "kind": kind } } },
        { "op": "link", "reference": "base:Room.parent", "from": r, "to": parent },
        { "op": "link", "reference": reference, "from": holder, "to": r },
    ]))?;
    out[r.as_str()]
        .as_str()
        .map(String::from)
        .ok_or_else(|| "order returned no room".to_string())
}

/// The rooms an object lies in of its own (not through a whole or a placement rule). A view
/// without `placements` names its rooms only.
pub(crate) fn own_rooms(view: &Value) -> Vec<String> {
    match view["placements"].as_array() {
        Some(a) => a
            .iter()
            .filter(|p| p["origin"] == "own")
            .filter_map(|p| p["room"].as_str().map(String::from))
            .collect(),
        None => rooms_of(view),
    }
}

/// Everything a project needs to be reached: its project room below `projects` (kind `project`),
/// its room "General" below that (`general`) and its read room below `projects/attached`
/// (`attached`), the seats of these rooms and of its area rooms filled from its parties, and the
/// group `archived` while the project is archived (`seats::settle_project`). The project ends up
/// lying in its project room only. What exists already stays as it is. Returns how many rooms it
/// created.
pub(crate) fn build_project(sys: &dyn Host, id: &str) -> Result<usize, String> {
    let Some(p) = get_live(sys, id)? else {
        return Ok(0);
    };
    let name = attr_str(&p, PROJECT, "name").unwrap_or(id).to_string();
    let mut created = 0;
    let room = match one_ref(&p, "room") {
        Some(r) => r,
        None => {
            created += 1;
            let parent = need_module_room(sys, ROOM_PROJECTS)?;
            new_room(
                sys,
                &name,
                KIND_PROJECT,
                &parent,
                "projects:Project.room",
                id,
            )?
        }
    };
    if one_ref(&p, "attachedRoom").is_none() {
        created += 1;
        let parent = need_module_room(sys, ROOM_ATTACHED)?;
        new_room(
            sys,
            &name,
            KIND_ATTACHED,
            &parent,
            "projects:Project.attachedRoom",
            id,
        )?;
    }
    if one_ref(&p, "generalRoom").is_none() {
        created += 1;
        new_room(
            sys,
            GENERAL,
            KIND_GENERAL,
            &room,
            "projects:Project.generalRoom",
            id,
        )?;
    }
    seats::settle_project(sys, id, None)?;
    // the project lies in its project room, and only there of its own
    lie_only_in(sys, id, &room)?;
    Ok(created)
}

/// Places `id` in `room` and ends every other placement of its own there, in one order, `room`
/// first so that the object lies somewhere throughout. Placements through a rule or a whole stay.
pub(crate) fn lie_only_in(sys: &dyn Host, id: &str, room: &str) -> Result<(), String> {
    let own = own_rooms(&sys.get(id)?);
    let mut ops = vec![];
    if !own.iter().any(|r| r == room) {
        ops.push(json!({ "op": "place", "id": id, "room": room }));
    }
    ops.extend(
        own.iter()
            .filter(|r| *r != room)
            .map(|r| json!({ "op": "remove", "id": id, "room": r })),
    );
    if !ops.is_empty() {
        sys.order(&Value::Array(ops))?;
    }
    Ok(())
}

/// The project room of `project`, read as the module's account; `None` while it has none. One end,
/// not the project's view (a project is never deleted, it is archived).
fn project_room(sys: &dyn Host, project: &str) -> Result<Option<String>, String> {
    one_end(sys, project, "room")
}

/// Everything a step needs: its step room below its project's room (kind `step`) and its read room
/// below the project's read room (`stepAttached`), and the seats that follow its lead
/// (`seats::settle_step`). Nothing while the step has no project or its project no rooms. Returns
/// how many rooms it created.
pub(crate) fn build_step(sys: &dyn Host, id: &str) -> Result<usize, String> {
    let Some(s) = get_live(sys, id)? else {
        return Ok(0);
    };
    let Some(project) = one_ref(&s, "stepProject") else {
        return Ok(0);
    };
    let Some(p) = project_view(sys, &project)? else {
        return Ok(0);
    };
    let (Some(project_room), Some(project_read)) =
        (one_ref(&p, "room"), one_ref(&p, "attachedRoom"))
    else {
        return Ok(0);
    };
    let name = attr_str(&s, STEP, "name").unwrap_or(id).to_string();
    let mut created = 0;
    if one_ref(&s, "room").is_none() {
        created += 1;
        new_room(
            sys,
            &name,
            KIND_STEP,
            &project_room,
            "projects:Step.room",
            id,
        )?;
    }
    if one_ref(&s, "attachedRoom").is_none() {
        created += 1;
        new_room(
            sys,
            &name,
            KIND_STEP_ATTACHED,
            &project_read,
            "projects:Step.attachedRoom",
            id,
        )?;
    }
    seats::settle_step(sys, id)?;
    Ok(created)
}

/// The project room hangs directly below `projects/archive` while the project is archived and
/// directly below `projects` otherwise; a project room that hangs elsewhere (moved there by hand)
/// is left to `repairAccess`. Nothing for a project without its room yet.
fn settle_archive_room(sys: &dyn Host, id: &str) -> Result<(), String> {
    let Some(p) = project_view(sys, id)? else {
        return Ok(());
    };
    let Some(room) = one_ref(&p, "room") else {
        return Ok(());
    };
    let projects = need_module_room(sys, ROOM_PROJECTS)?;
    let archive = need_module_room(sys, ROOM_ARCHIVE)?;
    let parent = get_live(sys, &room)?.and_then(|r| one_ref(&r, "parent"));
    let (from, to) = if archived(&p) {
        (&projects, &archive)
    } else {
        (&archive, &projects)
    };
    if parent.as_ref() == Some(from) {
        sys.order(&json!([{ "op": "move", "id": room, "room": to }]))?;
    }
    Ok(())
}

/// A project taken out of the archive in any way (also by a plain order) ends a removal under way:
/// its `removal` goes, so that no cursor of that removal goes on, also once the project is
/// archived again.
fn end_removal(sys: &dyn Host, id: &str) -> Result<(), String> {
    let Some(p) = peek(sys, id, PROJECT)? else {
        return Ok(());
    };
    if archived(&p) || attr(&p, PROJECT, "removal").is_none() {
        return Ok(());
    }
    sys.order(&json!([{ "op": "update", "id": id, "types": { PROJECT: { "removal": null } } }]))?;
    Ok(())
}

/// Hook `settleAccess` (phase `after`, as the carrier), by trigger:
/// - a project created: it must be created directly in `projects`; then its rooms with their kinds
///   and seats (`build_project`);
/// - a project updated, or `Archived` attached to or taken off it: the group `archived` and the
///   place of the project room (below `projects/archive` or `projects`) follow whether it is
///   archived, and a project out of the archive loses its `removal`;
/// - a project created by a person who names no manager: its creator becomes the manager (a
///   default party);
/// - a link or unlink at `partyProject`, `role` or `who` of a party: the seats follow the parties
///   (`parties::settle_party`);
/// - a step linked to a project: on its first project the step's rooms (`build_step`), on a later
///   one its lead sits on the new project's `participants`;
/// - a step unlinked from a project: its lead leaves that project's `participants` unless it sits
///   there for another reason.
///
/// Nothing that gives access is written at a closed project.
pub fn settle_access(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    // reads through a memo, which forgets with every write
    let boxed = host.system()?;
    let memo = Memo::new(boxed.as_ref());
    let sys: &dyn Host = &memo;
    let on = params["on"].as_str().unwrap_or("");
    let end = params["end"].as_str().unwrap_or("");
    let other = param_str(params, "other");
    // the links the kernel makes for a new object (a create with `sameWholeAs`, an object of a
    // clone; `op` is that create) are settled by the object's create hook, which runs before them
    // and holds the same rules: settled once
    if on == "link" && params["op"]["op"] == "create" {
        return Ok(json!({}));
    }
    match (params["type"].as_str(), on, end, other) {
        (Some(PROJECT), "create", _, _) => {
            let Some(p) = get_live(sys, id)? else {
                return Ok(json!({}));
            };
            let projects = need_module_room(sys, ROOM_PROJECTS)?;
            if own_rooms(&p) != vec![projects.clone()] {
                return Err(foreign_room(
                    id,
                    own_rooms(&p).first().map(String::as_str).unwrap_or(""),
                    "create a project directly in the room projects, or use createProject",
                ));
            }
            check_attached_before(host, sys, id)?;
            build_project(sys, id)?;
            // a copy brings its parties and its project folder with it, created after the project
            // (the kernel clones the whole first): no default manager for the one who copies, no
            // second project folder
            if !params["clonedFrom"].is_string() {
                folders::ensure_project_folder(sys, id)?;
                parties::give_creator(host, sys, id)?;
            }
        }
        // A part of a copy. The kernel creates every object of a clone in the rooms of the
        // operation (`projects`), the whole before its parts: here the copy of the project has its
        // rooms already, and the part moves where a part of its type lies.
        // A cloned step: in its project room (its step room through the rule `stepInRoom`), its
        // rooms, as for a step linked to its first project, and the lead of its source: seats are
        // not cloned, so the copy seats whoever leads the source step, as the one who copies may.
        (Some(STEP), "create", _, _) if params["clonedFrom"].is_string() => {
            let Some(s) = get_live(sys, id)? else {
                return Ok(json!({}));
            };
            // a copy of the step alone lands in its source's project, without a link event: the
            // rules of that link (a step within a copied project lands in the copy)
            if lone_copy(sys, params, "stepProject")? {
                crate::check_new_part_of_plan(host, sys, STEP, id)?;
            }
            if let Some(project) = sole_ref(&s, "stepProject")?
                && let Some(room) = project_room(sys, &project)?
            {
                lie_only_in(sys, id, &room)?;
                if one_ref(&s, "room").is_none() {
                    build_step(sys, id)?;
                    let source = params["clonedFrom"].as_str().unwrap_or("");
                    let leads = match one_end(sys, source, "room") {
                        Ok(Some(r)) => seats::holders(sys, &r, SEAT_LEAD)?,
                        _ => vec![],
                    };
                    if let Some(lead) = leads.first() {
                        check_appoint(host, sys, &project, Some(id), "stepLead")?;
                        seats::set_lead(sys, id, Some(lead))?;
                    }
                }
            }
        }
        // a cloned party: in its project room, with the membership of its role
        (Some(PARTY), "create", _, _) if params["clonedFrom"].is_string() => {
            let lone = lone_copy(sys, params, "partyProject")?;
            parties::settle_cloned_party(host, sys, id, lone)?;
        }
        // a cloned dependency: in the project room of its successor, the step it is a part of
        // (the successor is created before its parts and is live: one end of it, not its view)
        (Some(DEPENDENCY), "create", _, _) if params["clonedFrom"].is_string() => {
            // a copy of the dependency alone keeps its source's successor (one read: the copy's
            // own view is read below anyway); within a copied step it names the copy
            let successor = match get_live(sys, id)? {
                Some(d) => sole_ref(&d, "successor")?,
                None => None,
            };
            let source = params["clonedFrom"].as_str().unwrap_or("");
            if successor.is_some() && successor == one_end(sys, source, "successor")? {
                crate::check_new_part_of_plan(host, sys, DEPENDENCY, id)?;
            }
            let project = match successor {
                Some(s) => one_end(sys, &s, "stepProject").ok().flatten(),
                None => None,
            };
            if let Some(p) = project
                && let Some(room) = project_room(sys, &p)?
            {
                lie_only_in(sys, id, &room)?;
            }
        }
        (Some(ON_HOLD | CANCELLED), "create", _, _) => {
            state::settle_by(host, sys, params["type"].as_str().unwrap_or(""), id)?;
        }
        (Some(PROJECT), "update", _, _) | (Some(ARCHIVED), "create" | "delete", _, _) => {
            if on == "create" {
                state::settle_by(host, sys, ARCHIVED, id)?;
            }
            settle_archive_room(sys, id)?;
            end_removal(sys, id)?;
            // the group `archived` with the block at the project room and every area room. An
            // update settles it only where it does not match whether the project is archived (a
            // project of an earlier build is archived by its status): its members follow the
            // seats in the hooks that change them
            let settle = on != "update" || {
                let is = peek(sys, id, PROJECT)?.is_some_and(|p| archived(&p));
                is != find_group(sys, id, seats::ARCHIVED_GROUP)?.is_some()
            };
            if settle {
                seats::settle_archive(sys, id, None)?;
            }
        }
        (Some(areas::AREA), "link" | "unlink", "areaProject", _)
        | (Some(areas::AREA_ACCESS), "link" | "unlink", "accessArea" | "accessRole", _)
        | (Some(areas::AREA_ACCESS), "update", _, _)
        | (Some(PARTY), "link" | "unlink", "area", _) => {
            let t = params["type"].as_str().unwrap_or("");
            areas::settle_area_change(host, sys, t, id, end, other)?;
        }
        // a cloned folder: in the copy's project room (it lies there as a part as well)
        (Some(folders::PROJECT_FOLDER | folders::FOLDER), "create", _, _)
            if params["clonedFrom"].is_string() =>
        {
            let lone = lone_copy(sys, params, "parent")?;
            folders::settle_cloned_folder(host, sys, id, lone)?;
        }
        // A part created into its whole with `sameWholeAs`: the kernel links the whole inside the
        // create, without a link event, so the rules of that link run here, as the writer. A
        // plain create links nothing, and nothing happens.
        (Some(PARTY), "create", _, _) => {
            parties::check_new_default(host, sys, id)?;
            parties::settle_new_party(host, sys, id)?
        }
        (Some(STEP), "create", _, _) => {
            if crate::check_new_part_of_plan(host, sys, STEP, id)?.is_some() {
                check_attached_before(host, sys, id)?;
                build_step(sys, id)?;
            }
        }
        (Some(DEPENDENCY), "create", _, _) => {
            if let Some(p) = crate::check_new_part_of_plan(host, sys, DEPENDENCY, id)?
                && let Some(room) = project_room(sys, &p)?
            {
                lie_only_in(sys, id, &room)?;
            }
        }
        (Some(areas::AREA), "create", _, _) => {
            if let Some(p) = one_end(sys, id, "areaProject")? {
                areas::settle_area_change(
                    host,
                    sys,
                    areas::AREA,
                    id,
                    "areaProject",
                    Some(p.as_str()),
                )?;
            }
        }
        (Some(areas::AREA_ACCESS), "create", _, _) => {
            if let Some(a) = one_end(sys, id, "accessArea")? {
                let t = areas::AREA_ACCESS;
                areas::settle_area_change(host, sys, t, id, "accessArea", Some(a.as_str()))?;
            }
        }
        (Some(folders::FOLDER), "create", _, _) => folders::settle_new_folder(host, sys, id)?,
        (Some(PARTY), "link" | "unlink", "partyProject" | "role" | "who", Some(other)) => {
            parties::settle_party(host, sys, id, on, end, other, replacing(params))?;
        }
        (Some(STEP), "link", "stepProject", Some(project)) => {
            let Some(s) = get_live(sys, id)? else {
                return Ok(json!({}));
            };
            if one_ref(&s, "room").is_none() {
                check_attached_before(host, sys, id)?;
                build_step(sys, id)?;
            } else {
                // a step moved here: its rooms hang below this project's rooms, and its lead sits
                // on this project's participants, an appointment in this project
                if carries_seats(sys, &s)? {
                    check_carry_lead(host, sys, project, id)?;
                }
                settle_moved_step(sys, id, &s, project)?;
                seats::settle_step(sys, id)?;
            }
        }
        (Some(STEP), "unlink", "stepProject", Some(project)) => {
            // the lead leaves the participants of the project the step left, unless it sits there
            // for another reason
            if let Some(room) = get_live(sys, id)?.and_then(|s| one_ref(&s, "room")) {
                for lead in seats::holders(sys, &room, SEAT_LEAD)? {
                    seats::settle_project(sys, project, Some(&lead))?;
                }
            }
        }
        _ => {}
    }
    Ok(json!({}))
}

/// Whether a copy (`clonedFrom`) names the same target at `end` as its source: a copy of the part
/// alone, which the kernel links to its source's whole (or parent) without a link event, rather
/// than a part copied along with its whole, which lands in the copy of the whole.
fn lone_copy(sys: &dyn Host, params: &Value, end: &str) -> Result<bool, String> {
    let (Some(id), Some(source)) = (param_str(params, "id"), param_str(params, "clonedFrom"))
    else {
        return Ok(false);
    };
    let mine = one_end(sys, id, end)?;
    Ok(mine.is_some() && mine == one_end(sys, source, end)?)
}

/// Whether a step's rooms seat anyone: the step room's `lead` or the read room's `readers`, who
/// a move would carry into the new project.
pub(crate) fn carries_seats(sys: &dyn Host, step: &Value) -> Result<bool, String> {
    if let Some(r) = one_ref(step, "room")
        && !seats::holders(sys, &r, SEAT_LEAD)?.is_empty()
    {
        return Ok(true);
    }
    if let Some(r) = one_ref(step, "attachedRoom")
        && !seats::holders(sys, &r, SEAT_READERS)?.is_empty()
    {
        return Ok(true);
    }
    Ok(false)
}

/// A step that was linked to another project (`moveStep`): its own placements in other project
/// rooms end, and its step room and read room hang below the new project's rooms, with everything
/// in them. Its own placement in the new project room was made before the link (linking a part to
/// a whole needs it there); a room that hangs in its place already stays.
fn settle_moved_step(sys: &dyn Host, id: &str, step: &Value, project: &str) -> Result<(), String> {
    let p = sys.get(project)?;
    let new_room = one_ref(&p, "room").ok_or("project has no project room")?;
    let new_read = one_ref(&p, "attachedRoom");
    let mut ops = vec![];
    for r in own_rooms(step) {
        if r == new_room {
            continue;
        }
        let other_project = get_live(sys, &r)?.is_some_and(|v| {
            v["references"]["roomProject"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        });
        if other_project {
            ops.push(json!({ "op": "remove", "id": id, "room": r }));
        }
    }
    // room operations last
    if let Some(r) = one_ref(step, "room")
        && get_live(sys, &r)?
            .and_then(|v| one_ref(&v, "parent"))
            .as_deref()
            != Some(new_room.as_str())
    {
        ops.push(json!({ "op": "move", "id": r, "room": new_room }));
    }
    if let (Some(r), Some(read)) = (one_ref(step, "attachedRoom"), new_read)
        && get_live(sys, &r)?
            .and_then(|v| one_ref(&v, "parent"))
            .as_deref()
            != Some(read.as_str())
    {
        ops.push(json!({ "op": "move", "id": r, "room": read }));
    }
    if !ops.is_empty() {
        sys.order(&Value::Array(ops))?;
    }
    Ok(())
}

/// Whether the caller may change who sits for the project: name someone in a party of a role with
/// access, or change an area entry (`end` names what changes), or, with `step`, set that step's
/// lead (`setStepLead`, a copied step's lead). Seating grants through the module's account, so
/// plain `write` is not enough. Allowed are the module account itself, whoever a manager party of
/// the project names (also through groups), a holder of `projects:admin` at the project, for a
/// step's lead also a holder of the seat `members` and, while the project has `leadMayHandOver`
/// set, the step's current lead (a holder of the step room's seat `lead`, also through groups),
/// and, while no party of the project in the manager role names anyone, anyone if the project
/// room's seat `manager` is empty as well (a project being created, or handed over: unlinking the
/// earlier `who` empties the seat; the manager rule at the end of the order then checks a creator),
/// else whoever holds that seat. Who manages is read from the parties first: every holder may
/// leave a seat, and a project's rooms are kept by the module, so neither an empty seat nor a
/// missing room opens a project whose manager party names someone; and a manager party gone
/// without its seat being emptied opens nothing either. Hooks run in the order's identity, right after each operation, so the check sees the
/// parties as the earlier operations of the order left them, and as they were before the link or
/// unlink at a party the hook runs for (`change`).
pub(crate) fn check_appoint(
    host: &dyn Host,
    sys: &dyn Host,
    project: &str,
    step_id: Option<&str>,
    end: &str,
) -> Result<(), String> {
    check_appoint_at(host, sys, project, step_id, end, None)
}

/// `check_appoint`, with the parties read as they were before `change`.
pub(crate) fn check_appoint_at(
    host: &dyn Host,
    sys: &dyn Host,
    project: &str,
    step_id: Option<&str>,
    end: &str,
    change: Option<parties::Change<'_>>,
) -> Result<(), String> {
    appoint(host, sys, project, step_id, end, change, true)
}

/// Whether the caller may carry a step's lead into `project` (a step moved there): seating the
/// lead on the project's `participants` is an appointment there, as `check_appoint` for a step's
/// lead, except that the step's own lead does not hand itself over into another project.
pub(crate) fn check_carry_lead(
    host: &dyn Host,
    sys: &dyn Host,
    project: &str,
    step_id: &str,
) -> Result<(), String> {
    appoint(host, sys, project, Some(step_id), "stepLead", None, false)
}

fn appoint(
    host: &dyn Host,
    sys: &dyn Host,
    project: &str,
    step_id: Option<&str>,
    end: &str,
    change: Option<parties::Change<'_>>,
    handover: bool,
) -> Result<(), String> {
    let step = step_id.is_some();
    let me = host.me();
    if me == sys.me() {
        return Ok(());
    }
    let (filled, managers) = parties::manager_authority(sys, project, change)?;
    if !filled {
        // no manager party names anyone: a project being created or handed over (its `who` was
        // unlinked first, which empties the seat). The seat `manager` must be empty as well: a
        // manager party that went without its seat being emptied (a part deleted with a whole
        // runs no hooks of its own) opens nothing; whoever still holds the seat may appoint.
        let seated = match one_end(sys, project, "room")? {
            Some(room) => seats::holders(sys, &room, SEAT_MANAGER)?,
            None => vec![],
        };
        if seated.is_empty() {
            return Ok(());
        }
        for h in &seated {
            if member_of(sys, &me, h)? {
                return Ok(());
            }
        }
    }
    for m in &managers {
        if member_of(sys, &me, m)? {
            return Ok(());
        }
    }
    if administers(sys, &me, project)? {
        return Ok(());
    }
    if step && let Some(room) = one_end(sys, project, "room")? {
        for m in seats::holders(sys, &room, SEAT_MEMBERS)? {
            if member_of(sys, &me, &m)? {
                return Ok(());
            }
        }
    }
    // the current lead hands the step over, where the project allows it
    if handover
        && let Some(s) = step_id
        && peek(sys, project, PROJECT)?.is_some_and(|p| {
            attr(&p, PROJECT, "leadMayHandOver").and_then(Value::as_bool) == Some(true)
        })
        && let Some(step_room) = one_end(sys, s, "room")?
    {
        for l in seats::holders(sys, &step_room, SEAT_LEAD)? {
            if member_of(sys, &me, &l)? {
                return Ok(());
            }
        }
    }
    Err(error(
        "projects.not_permitted",
        if step {
            "only a member or the manager of the project, or an administrator of projects, names a step's lead"
        } else {
            "only the project's manager or an administrator of projects names its members and manager"
        },
        json!({ "id": project, "art": "appoint", "end": end }),
        if step {
            "ask a member or the manager of the project to name the step's lead"
        } else {
            "ask the project's manager to change who takes part"
        },
    ))
}

/// Hook `guardDelete` (phase `before`, delete of a project, step, party or dependency). A
/// dependency is deleted by the manager of its successor's project, an administrator of projects
/// or the module's account, not by a profile given directly at the project room. A project is never deleted:
/// it is archived instead, and the delete is refused for everyone, an administrator of projects and
/// the module's own account included (`projects.not_deletable`). A step is deleted only by the
/// module's account (in `removeStep`). Anyone else deleting a step directly would leave rooms and
/// dependencies without their step; the manager and administrators of projects hold `delete` on
/// steps only for the operation's check.
///
/// The kernel runs the `delete` hooks of every type an object carries (and of their supertypes) when
/// the object is deleted, whichever type gave the right: a manager who holds `delete` on `OnHold`
/// or `Archived`, or an administrator on `NeedsRepair`, deletes the project whole, and this hook
/// runs for `projects:Project` all the same. Parts deleted along with a whole run no hooks of their
/// own; a detach runs only the hooks of the detached type.
pub fn guard_delete(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    match params["type"].as_str() {
        Some(PROJECT) => Err(error(
            "projects.not_deletable",
            "projects are not deleted",
            json!({ "id": id }),
            "archive the project instead (status archived); documents, mails and tasks in it are deleted on their own",
        )),
        Some(PARTY) => {
            let sys = host.system()?;
            parties::guard_party_delete(sys.as_ref(), id)?;
            Ok(json!({}))
        }
        Some(STEP) => {
            let sys = host.system()?;
            if host.me() != sys.me() {
                return Err(error(
                    "projects.use_operation",
                    "steps are deleted through the module's operation",
                    json!({ "id": id, "operation": "projects:removeStep" }),
                    "call removeStep; it removes the rooms as well",
                ));
            }
            Ok(json!({}))
        }
        Some(DEPENDENCY) => {
            let sys = host.system()?;
            let sys = sys.as_ref();
            if host.me() == sys.me() {
                return Ok(json!({}));
            }
            let Some(project) = one_end(sys, id, "successor")?
                .map(|s| one_end(sys, &s, "stepProject"))
                .transpose()?
                .flatten()
            else {
                return Ok(json!({}));
            };
            if role_or_right(sys, host, &project, &format!("write@{PROJECT}"), false)? {
                return Ok(json!({}));
            }
            Err(error(
                "projects.not_permitted",
                "only the project's manager or an administrator of projects deletes a dependency",
                json!({ "id": id, "art": "delete" }),
                "ask the project's manager or an administrator of projects",
            ))
        }
        _ => Ok(json!({})),
    }
}

/// The groups `account` belongs to, directly or through groups it belongs to (at most
/// `MAX_GROUPS`), the account itself first.
pub(crate) fn carriers_of(sys: &dyn Host, account: &str) -> Result<Vec<String>, String> {
    let mut seen = vec![account.to_string()];
    // an account the module's carriers cannot read (an invited agent's lies in the park room of
    // `base`): no group adds it (the kernel refuses that for a delegated account), and its
    // assignments are not read here; the callers ask `may` for it instead (`role_or_right`)
    if !reads(sys, account)? {
        return Ok(seen);
    }
    let mut queue = VecDeque::from([account.to_string()]);
    while let Some(c) = queue.pop_front() {
        for m in all_ends(sys, &c, "groupMemberships")? {
            let Some(g) = get_live(sys, &m)?.and_then(|v| one_ref(&v, "group")) else {
                continue;
            };
            if !seen.contains(&g) {
                if seen.len() > MAX_GROUPS {
                    return Err(error(
                        "projects.too_many_groups",
                        "the account belongs to more groups than the module looks through",
                        json!({ "max": MAX_GROUPS, "account": account }),
                        &format!(
                            "ask the tenant administrator to simplify the groups that account {account} belongs to"
                        ),
                    ));
                }
                seen.push(g.clone());
                queue.push_back(g);
            }
        }
    }
    Ok(seen)
}

/// A room and every room above it, up to the root.
fn rooms_above(sys: &dyn Host, room: Option<String>) -> Result<Vec<String>, String> {
    let mut out = vec![];
    let mut next = room;
    while let Some(r) = next {
        if out.contains(&r) || out.len() > 64 {
            break;
        }
        next = get_live(sys, &r)?.and_then(|v| one_ref(&v, "parent"));
        out.push(r);
    }
    Ok(out)
}

/// Whether `account` is `holder` or belongs to it, itself or through groups that are members of
/// it, at any depth (at most `MAX_GROUPS` groups looked through, as for `carriers_of`). Read from
/// the holder's side: the account's own groups (one or more per project it takes part in) are not
/// read, so the cost follows the group, not the account. A holder that is not a group (a person's
/// account, or anything else a party may name) has no members; an account the module's carriers
/// cannot read (an invited agent's) belongs to no group the module could see.
pub(crate) fn member_of(sys: &dyn Host, account: &str, holder: &str) -> Result<bool, String> {
    if account == holder {
        return Ok(true);
    }
    if !reads(sys, account)? {
        return Ok(false);
    }
    // by type, not with `get`: a group's or an account's view lists all its memberships
    let is_group = |id: &str| -> Result<bool, String> { Ok(peek(sys, id, GROUP)?.is_some()) };
    if !is_group(holder)? {
        return Ok(false);
    }
    let mut queue = VecDeque::from([holder.to_string()]);
    let mut seen: BTreeSet<String> = BTreeSet::from([holder.to_string()]);
    while let Some(g) = queue.pop_front() {
        if direct_member(sys, account, &g)? {
            return Ok(true);
        }
        // the groups among the members: a miss reads the group's memberships and their members
        for (_, m) in memberships(sys, &g)? {
            if seen.contains(&m) || !is_group(&m)? {
                continue;
            }
            if seen.len() >= MAX_GROUPS {
                return Err(error(
                    "projects.too_many_groups",
                    "the group holds more groups than the module looks through",
                    json!({ "max": MAX_GROUPS, "group": holder }),
                    &format!(
                        "ask the tenant administrator to simplify the group {holder}: fewer groups nested in it"
                    ),
                ));
            }
            seen.insert(m.clone());
            queue.push_back(m);
        }
    }
    Ok(false)
}

/// The most assignments of one profile the kernel's query by value answers; with as many, some
/// may be missing, and the check goes through the account's groups instead.
const QUERY_EQUALS_MAX: usize = 200;

/// Whether `account` holds `profile` without a mask at `room` or a room above it, itself or
/// through a group: read from the assignments of the profile (few: an administrator's), not from
/// the account's groups.
pub(crate) fn holds_profile(
    sys: &dyn Host,
    account: &str,
    profile: &str,
    room: Option<String>,
) -> Result<bool, String> {
    let found = sys.query(ASSIGNMENT, &json!({ "equals": { "profile": profile } }))?;
    let ids: Vec<String> = found
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    if ids.len() >= QUERY_EQUALS_MAX {
        return holds_at(sys, &carriers_of(sys, account)?, profile, room);
    }
    let above = rooms_above(sys, room)?;
    for a in ids {
        let Some(v) = get_live(sys, &a)? else {
            continue;
        };
        let masked = attr_str(&v, ASSIGNMENT, "mask").is_some_and(|m| !m.is_empty());
        if masked || !room_of(&v).is_some_and(|r| above.contains(&r)) {
            continue;
        }
        if let Some(h) = one_ref(&v, "holder")
            && member_of(sys, account, &h)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether one of `carriers` holds `profile` without a mask at `room` or a room above it.
pub(crate) fn holds_at(
    sys: &dyn Host,
    carriers: &[String],
    profile: &str,
    room: Option<String>,
) -> Result<bool, String> {
    let above = rooms_above(sys, room)?;
    for c in carriers {
        if get_live(sys, c)?.is_none() {
            continue;
        }
        for a in all_ends(sys, c, "assignments")? {
            let Some(v) = get_live(sys, &a)? else {
                continue;
            };
            let masked = attr_str(&v, ASSIGNMENT, "mask").is_some_and(|m| !m.is_empty());
            if attr_str(&v, ASSIGNMENT, "profile") == Some(profile)
                && !masked
                && room_of(&v).is_some_and(|r| above.contains(&r))
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether `account` is the project's manager (a manager party), belongs to a group named there
/// (also through groups), or holds `projects:admin`. Read as the carrier on the state of the open
/// order: rights the order itself grants do not count for the caller until it ends.
pub(crate) fn manages(sys: &dyn Host, account: &str, project: &str) -> Result<bool, String> {
    for m in parties::manager_whos(sys, project)? {
        if member_of(sys, account, &m)? {
            return Ok(true);
        }
    }
    administers(sys, account, project)
}

/// Whether the writer `host` may do `art` on the project as its role allows: the project's manager
/// or an administrator of projects (`admin_only`: an administrator), read as `sys`. For an account
/// the module's carriers cannot read, an invited agent's, the kernel's answer to `may` for the
/// writer itself stands in: its copied assignments give the right of the same profiles.
///
/// This rests on one premise: an account the module's carriers cannot read is an invited agent's
/// (the kernel keeps delegated accounts in the park room of `base`, which the module's profiles do
/// not reach). Any other account the module cannot read is answered the same way, by `may`; for an
/// archived project, whose block stops its manager's `may`, such an account then gets no clerk path.
pub(crate) fn role_or_right(
    sys: &dyn Host,
    host: &dyn Host,
    project: &str,
    art: &str,
    admin_only: bool,
) -> Result<bool, String> {
    let me = host.me();
    if !reads(sys, &me)? {
        return host.may(project, art);
    }
    if admin_only {
        administers(sys, &me, project)
    } else {
        manager_or_admin(sys, &me, project)
    }
}

/// Whether `account` holds `projects:admin` so that it acts at the project.
pub(crate) fn administers(sys: &dyn Host, account: &str, project: &str) -> Result<bool, String> {
    let room = one_end(sys, project, "room")?;
    holds_profile(sys, account, PROFILE_ADMIN, room)
}

/// Whether `account` holds the project room's seat `manager` (itself or through groups), or holds
/// `projects:admin`. Unlike `may`, this holds in an archived project as well, where the block
/// stops every participant from writing.
pub(crate) fn manager_or_admin(
    sys: &dyn Host,
    account: &str,
    project: &str,
) -> Result<bool, String> {
    // read from the seat's and the profile's side: the account's groups are not read
    if let Some(room) = one_end(sys, project, "room")? {
        for m in seats::holders(sys, &room, SEAT_MANAGER)? {
            if member_of(sys, account, &m)? {
                return Ok(true);
            }
        }
    }
    administers(sys, account, project)
}

/// The manager rule, on the end state of an order that created the project (phase `transaction`,
/// `checkPlan`): `account`, an account that wrote the project in that order, must manage it
/// (`manages`).
pub(crate) fn check_manager_rule(
    sys: &dyn Host,
    account: &str,
    project: &str,
) -> Result<(), String> {
    if peek(sys, project, PROJECT)?.is_none() || manages(sys, account, project)? {
        return Ok(());
    }
    Err(error(
        "projects.not_permitted",
        "a new project names its creator, or a group of the creator, as its manager",
        json!({ "id": project, "art": "manage" }),
        "name yourself or one of your groups as the manager, or name no manager to become it; an administrator of projects may name anyone",
    ))
}
