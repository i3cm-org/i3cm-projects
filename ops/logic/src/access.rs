//! Who reaches a project: its rooms, the groups in them, their memberships and the assignments of
//! the module's profiles (hook `settleAccess`); who counts as the manager of a project or as an
//! administrator of the module; and the guard against deleting a project or step past the module's
//! operations (hook `guardDelete`).
//!
//! Everything here is written by the module's carrier. The hooks write only the difference their
//! trigger asks for (one membership, the rooms of one step) and leave alone what exists already, so
//! that two orders running side by side take nothing from each other. Groups are found by name: the
//! kernel keeps group names unique in the tenant, so each name carries the ID of the project or
//! step the group belongs to (`projects:<id>:members`).

use super::*;

pub(crate) const GROUP: &str = "base:Group";
const ASSIGNMENT: &str = "base:Assignment";
const MEMBERSHIP: &str = "base:GroupMembership";
/// The types that make up access; they are structure, not content of a room.
pub(crate) const ACCESS_TYPES: [&str; 3] = [GROUP, MEMBERSHIP, ASSIGNMENT];
/// Supertypes the kernel may list beside an access type (a group is a `base:Carrier`): they make
/// no object content.
pub(crate) const ACCESS_SUPERTYPES: [&str; 1] = ["base:Carrier"];

pub(crate) const MEMBERS: &str = "members";
pub(crate) const MANAGER: &str = "manager";
pub(crate) const PARTICIPANTS: &str = "participants";
pub(crate) const LEAD: &str = "lead";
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
/// The profiles the module assigns to its groups.
pub(crate) const MODULE_PROFILES: [&str; 7] = [
    PROFILE_MEMBER,
    PROFILE_CONTRIBUTOR,
    PROFILE_MANAGER,
    PROFILE_LEAD,
    PROFILE_PLAN_READER,
    PROFILE_ATTACHED_READER,
    PROFILE_ARCHIVED,
];

/// Most groups a search through an account's memberships visits.
const MAX_GROUPS: usize = 500;

/// The name of the group `role` of the project or step `owner`.
pub(crate) fn group_name(owner: &str, role: &str) -> String {
    format!("projects:{owner}:{role}")
}

/// The group `role` of the project or step `owner`, if there is one.
pub(crate) fn find_group(
    sys: &dyn Host,
    owner: &str,
    role: &str,
) -> Result<Option<String>, String> {
    // only a group in the owner's own room counts: a group of that name elsewhere was made by
    // someone else and must not receive the module's assignments
    let Some(view) = get_live(sys, owner)? else {
        return Ok(None);
    };
    let Some(room) = one_ref(&view, "room") else {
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

/// Make `member` a member of `group` unless it is one; the membership lies in the group's room.
/// `by_member` as for `memberships_of`. Returns whether it wrote.
pub(crate) fn ensure_member(
    sys: &dyn Host,
    group: &str,
    member: &str,
    room: &str,
    by_member: bool,
) -> Result<bool, String> {
    if !memberships_of(sys, group, member, by_member)?.is_empty() {
        return Ok(false);
    }
    sys.order(&Value::Array(membership_ops(group, member, room)))?;
    Ok(true)
}

/// End every membership of `member` in `group`; none is no error. Returns how many it ended.
pub(crate) fn end_member(
    sys: &dyn Host,
    group: &str,
    member: &str,
    by_member: bool,
) -> Result<usize, String> {
    let ops: Vec<Value> = memberships_of(sys, group, member, by_member)?
        .into_iter()
        .map(|id| json!({ "op": "delete", "id": id }))
        .collect();
    let n = ops.len();
    if n > 0 {
        sys.order(&Value::Array(ops))?;
    }
    Ok(n)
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

/// One order each for the assignments `(profile, room, holder)` the holder lacks; a holder that is
/// new in this run (`fresh`) has none yet, so it is not read.
pub(crate) fn missing_assignments(
    sys: &dyn Host,
    wanted: &[(&str, &str, &str, bool)],
) -> Result<Vec<Value>, String> {
    // the kernel takes an assignment only alone in its order, with its holder link
    let mut orders = vec![];
    for (profile, room, holder, fresh) in wanted {
        let has = !fresh
            && assignments(sys, holder)?
                .iter()
                .any(|(_, p, r)| p == profile && r == room);
        if !has {
            orders.push(Value::Array(assignment_ops(profile, room, holder)));
        }
    }
    Ok(orders)
}

/// A room below `parent` named `name`, linked from `holder` at `reference` (a room end only the
/// carrier links).
pub(crate) fn new_room(
    sys: &dyn Host,
    name: &str,
    parent: &str,
    reference: &str,
    holder: &str,
) -> Result<String, String> {
    let r = local("room", holder);
    let out = sys.order(&json!([
        { "op": "create", "ref": r, "room": parent, "types": { "base:Room": { "name": name } } },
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

/// Everything a project needs to be reached: its project room below `projects`, its room "General"
/// below that, and its read room below `projects/attached`, the groups `members`, `manager` and `participants` in the project
/// room (the first two members of the third), the memberships of what is linked at
/// `projectMembers` and `projectManager`, the assignments of `member`, `manager`, `planReader` and
/// `attachedReader`, and the block `archived` while the project is archived. The project ends up
/// lying in its project room only. What exists already stays as it is. Returns how many objects it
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
            new_room(sys, &name, &parent, "projects:Project.room", id)?
        }
    };
    let read = match one_ref(&p, "attachedRoom") {
        Some(r) => r,
        None => {
            created += 1;
            let parent = need_module_room(sys, ROOM_ATTACHED)?;
            new_room(sys, &name, &parent, "projects:Project.attachedRoom", id)?
        }
    };
    if one_ref(&p, "generalRoom").is_none() {
        created += 1;
        new_room(sys, GENERAL, &room, "projects:Project.generalRoom", id)?;
    }
    let (members, m_new) = ensure_group(sys, id, MEMBERS, &room)?;
    let (manager, g_new) = ensure_group(sys, id, MANAGER, &room)?;
    let (participants, p_new) = ensure_group(sys, id, PARTICIPANTS, &room)?;
    created += [m_new, g_new, p_new].iter().filter(|x| **x).count();
    for g in [&members, &manager] {
        if p_new {
            sys.order(&Value::Array(membership_ops(&participants, g, &room)))?;
            created += 1;
        } else if ensure_member(sys, &participants, g, &room, true)? {
            created += 1;
        }
    }
    let mut wanted = vec![
        (PROFILE_MEMBER, room.as_str(), members.as_str(), m_new),
        (PROFILE_MANAGER, room.as_str(), manager.as_str(), g_new),
        (
            PROFILE_PLAN_READER,
            room.as_str(),
            participants.as_str(),
            p_new,
        ),
        (
            PROFILE_ATTACHED_READER,
            read.as_str(),
            members.as_str(),
            m_new,
        ),
        (
            PROFILE_ATTACHED_READER,
            read.as_str(),
            manager.as_str(),
            g_new,
        ),
    ];
    if archived(&p) {
        wanted.push((
            PROFILE_ARCHIVED,
            room.as_str(),
            participants.as_str(),
            p_new,
        ));
    }
    let ops = missing_assignments(sys, &wanted)?;
    created += ops.len();
    for o in &ops {
        sys.order(o)?;
    }
    for (end, group) in [("projectMembers", &members), ("projectManager", &manager)] {
        for who in all_ends(sys, id, end)? {
            if ensure_member(sys, group, &who, &room, false)? {
                created += 1;
            }
        }
    }
    // the project lies in its project room, and only there of its own
    lie_only_in(sys, id, &room)?;
    Ok(created)
}

/// Places `id` in `room` and ends every other placement of its own there, `room` first so that the
/// object lies somewhere throughout. Placements through a rule or a whole stay.
pub(crate) fn lie_only_in(sys: &dyn Host, id: &str, room: &str) -> Result<(), String> {
    let own = own_rooms(&sys.get(id)?);
    if !own.iter().any(|r| r == room) {
        sys.order(&json!([{ "op": "place", "id": id, "room": room }]))?;
    }
    let others: Vec<Value> = own
        .iter()
        .filter(|r| *r != room)
        .map(|r| json!({ "op": "remove", "id": id, "room": r }))
        .collect();
    if !others.is_empty() {
        sys.order(&Value::Array(others))?;
    }
    Ok(())
}

/// The project room of `project`, read as the module's account; `None` while it has none.
fn project_room(sys: &dyn Host, project: &str) -> Result<Option<String>, String> {
    Ok(get_live(sys, project)?.and_then(|p| one_ref(&p, "room")))
}

/// Everything a step needs: its step room below its project's room and its read room below the
/// project's read room, the group `lead` in the step room with the assignments of `lead` and
/// `attachedReader`, `lead` as a member of the project's `participants`, and the membership of what
/// is linked at `stepLead`. Nothing while the step has no project or its project no rooms; refused
/// with `projects.group_missing` while the project lacks its group `participants`. Returns how many
/// objects it created.
pub(crate) fn build_step(sys: &dyn Host, id: &str) -> Result<usize, String> {
    let Some(s) = get_live(sys, id)? else {
        return Ok(0);
    };
    let Some(project) = one_ref(&s, "stepProject") else {
        return Ok(0);
    };
    let Some(p) = get_live(sys, &project)? else {
        return Ok(0);
    };
    let (Some(project_room), Some(project_read)) =
        (one_ref(&p, "room"), one_ref(&p, "attachedRoom"))
    else {
        return Ok(0);
    };
    // the lead joins the project's participants; without that group the step would be built
    // half, so the order is refused instead
    let participants =
        find_group(sys, &project, PARTICIPANTS)?.ok_or_else(|| group_missing(&project))?;
    let name = attr_str(&s, STEP, "name").unwrap_or(id).to_string();
    let mut created = 0;
    let room = match one_ref(&s, "room") {
        Some(r) => r,
        None => {
            created += 1;
            new_room(sys, &name, &project_room, "projects:Step.room", id)?
        }
    };
    let read = match one_ref(&s, "attachedRoom") {
        Some(r) => r,
        None => {
            created += 1;
            new_room(sys, &name, &project_read, "projects:Step.attachedRoom", id)?
        }
    };
    let (lead, fresh) = ensure_group(sys, id, LEAD, &room)?;
    if fresh {
        created += 1;
    }
    let ops = missing_assignments(
        sys,
        &[
            (PROFILE_LEAD, room.as_str(), lead.as_str(), fresh),
            (PROFILE_ATTACHED_READER, read.as_str(), lead.as_str(), fresh),
        ],
    )?;
    created += ops.len();
    for o in &ops {
        sys.order(o)?;
    }
    // the lead group is new, or a member of few groups: read from its side, not from the side of
    // `participants`, which holds one membership per step
    let joined = if fresh {
        sys.order(&Value::Array(membership_ops(
            &participants,
            &lead,
            &project_room,
        )))?;
        true
    } else {
        ensure_member(sys, &participants, &lead, &project_room, true)?
    };
    if joined {
        created += 1;
    }
    for who in all_ends(sys, id, "stepLead")? {
        if ensure_member(sys, &lead, &who, &room, false)? {
            created += 1;
        }
    }
    Ok(created)
}

/// The project's group `participants` is missing: a step would be built or moved there half.
pub(crate) fn group_missing(project: &str) -> String {
    error(
        "projects.group_missing",
        "the project's group participants is missing",
        json!({ "project": project, "group": group_name(project, PARTICIPANTS) }),
        "ask an administrator of projects to run repairAccess for the project; if it reports a \
         decoy group (a group of the same name elsewhere), the tenant administrator removes or \
         renames that group first, which repairAccess cannot do",
    )
}

/// The block `archived` at the project room for `participants` while the project is archived, and
/// none otherwise.
fn settle_archive_block(sys: &dyn Host, id: &str) -> Result<(), String> {
    let Some(p) = get_live(sys, id)? else {
        return Ok(());
    };
    let (Some(room), Some(participants)) =
        (one_ref(&p, "room"), find_group(sys, id, PARTICIPANTS)?)
    else {
        return Ok(());
    };
    let blocks: Vec<String> = assignments(sys, &participants)?
        .into_iter()
        .filter(|(_, profile, r)| profile == PROFILE_ARCHIVED && *r == room)
        .map(|(a, _, _)| a)
        .collect();
    if archived(&p) && blocks.is_empty() {
        sys.order(&Value::Array(assignment_ops(
            PROFILE_ARCHIVED,
            &room,
            &participants,
        )))?;
    } else if !archived(&p) && !blocks.is_empty() {
        sys.order(&Value::Array(
            blocks
                .iter()
                .map(|a| json!({ "op": "delete", "id": a }))
                .collect(),
        ))?;
    }
    Ok(())
}

/// The project room hangs directly below `projects/archive` while the project is archived and
/// directly below `projects` otherwise; a project room that hangs elsewhere (moved there by hand)
/// is left to `repairAccess`. Nothing for a project without its room yet.
fn settle_archive_room(sys: &dyn Host, id: &str) -> Result<(), String> {
    let Some(p) = get_live(sys, id)? else {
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
    let Some(p) = get_live(sys, id)? else {
        return Ok(());
    };
    if archived(&p) || attr(&p, PROJECT, "removal").is_none() {
        return Ok(());
    }
    sys.order(&json!([{ "op": "update", "id": id, "types": { PROJECT: { "removal": null } } }]))?;
    Ok(())
}

/// The membership of `other` in the group `role` of `owner` after a link (`true`) or an unlink at
/// the end that feeds the group. Nothing while the group does not exist (yet).
fn settle_member(
    sys: &dyn Host,
    owner: &str,
    role: &str,
    other: &str,
    linked: bool,
) -> Result<(), String> {
    let Some(group) = find_group(sys, owner, role)? else {
        return Ok(());
    };
    let by_member = role == PARTICIPANTS;
    if linked {
        // hooks run right after each operation: an unlink later in the same order ends it again
        let room = get_live(sys, &group)?
            .and_then(|g| room_of(&g))
            .ok_or("group has no room")?;
        ensure_member(sys, &group, other, &room, by_member)?;
        // a link may replace the target of a single end (`stepLead`) without an unlink of its
        // own: whoever the end no longer names leaves the group
        let end = match role {
            LEAD => "stepLead",
            _ => return Ok(()),
        };
        let named = all_ends(sys, owner, end)?;
        let gone: Vec<Value> = memberships(sys, &group)?
            .into_iter()
            .filter(|(_, m)| !named.contains(m))
            .map(|(id, _)| json!({ "op": "delete", "id": id }))
            .collect();
        if !gone.is_empty() {
            sys.order(&Value::Array(gone))?;
        }
    } else {
        end_member(sys, &group, other, by_member)?;
    }
    Ok(())
}

/// Hook `settleAccess` (phase `after`, as the carrier), by trigger:
/// - a project created: it must be created directly in `projects`; then its rooms, groups and
///   assignments (`build_project`);
/// - a project updated, or `Archived` attached to or taken off it: the block `archived` and the
///   place of the project room (below `projects/archive` or `projects`) follow whether it is
///   archived, and a project out of the archive loses its `removal`;
/// - a project created by a person who names no manager: its creator becomes the manager (a
///   default party);
/// - a link or unlink at `partyProject`, `role` or `who` of a party: the groups of the roles
///   involved follow the parties (`parties::settle_party`);
/// - a link or unlink at the deprecated `projectMembers` or `projectManager`: the group of the
///   member or manager role;
/// - a link or unlink at `stepLead`: one membership in the step's `lead`;
/// - a step linked to a project: on its first project the step's rooms, group and assignments
///   (`build_step`), on a later one `lead` joins the new project's `participants`;
/// - a step unlinked from a project: `lead` leaves that project's `participants`.
pub fn settle_access(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let sys = host.system()?;
    let on = params["on"].as_str().unwrap_or("");
    let end = params["end"].as_str().unwrap_or("");
    let other = param_str(params, "other");
    match (params["type"].as_str(), on, end, other) {
        (Some(PROJECT), "create", _, _) => {
            let Some(p) = get_live(sys.as_ref(), id)? else {
                return Ok(json!({}));
            };
            let projects = need_module_room(sys.as_ref(), ROOM_PROJECTS)?;
            if own_rooms(&p) != vec![projects.clone()] {
                return Err(foreign_room(
                    id,
                    own_rooms(&p).first().map(String::as_str).unwrap_or(""),
                    "create a project directly in the room projects, or use createProject",
                ));
            }
            check_attached_before(host, sys.as_ref(), id)?;
            build_project(sys.as_ref(), id)?;
            // a copy brings its parties and its project folder with it, created after the project
            // (the kernel clones the whole first): no default manager for the one who copies, no
            // second project folder
            if !params["clonedFrom"].is_string() {
                folders::ensure_project_folder(sys.as_ref(), id)?;
                parties::give_creator(host, sys.as_ref(), id)?;
            }
        }
        // A part of a copy. The kernel creates every object of a clone in the rooms of the
        // operation (`projects`), the whole before its parts: here the copy of the project has its
        // rooms already, and the part moves where a part of its type lies.
        // A cloned step: in its project room (its step room through the rule `stepInRoom`), its
        // rooms and group `lead`, as for a step linked to its first project.
        (Some(STEP), "create", _, _) if params["clonedFrom"].is_string() => {
            let Some(s) = get_live(sys.as_ref(), id)? else {
                return Ok(json!({}));
            };
            if let Some(project) = one_ref(&s, "stepProject")
                && let Some(room) = project_room(sys.as_ref(), &project)?
            {
                lie_only_in(sys.as_ref(), id, &room)?;
                if one_ref(&s, "room").is_none() {
                    if !all_ends(sys.as_ref(), id, "stepLead")?.is_empty() {
                        check_appoint(host, sys.as_ref(), &project, Some(id), "stepLead")?;
                    }
                    build_step(sys.as_ref(), id)?;
                }
            }
        }
        // a cloned party: in its project room, with the membership of its role
        (Some(PARTY), "create", _, _) if params["clonedFrom"].is_string() => {
            parties::settle_cloned_party(host, sys.as_ref(), id)?;
        }
        // a cloned dependency: in the project room of its successor, the step it is a part of
        (Some(DEPENDENCY), "create", _, _) if params["clonedFrom"].is_string() => {
            let project = get_live(sys.as_ref(), id)?
                .and_then(|d| one_ref(&d, "successor"))
                .and_then(|s| get_live(sys.as_ref(), &s).ok().flatten())
                .and_then(|s| one_ref(&s, "stepProject"));
            if let Some(p) = project
                && let Some(room) = project_room(sys.as_ref(), &p)?
            {
                lie_only_in(sys.as_ref(), id, &room)?;
            }
        }
        (Some(ON_HOLD | CANCELLED), "create", _, _) => {
            state::settle_by(
                host,
                sys.as_ref(),
                params["type"].as_str().unwrap_or(""),
                id,
            )?;
        }
        (Some(PROJECT), "update", _, _) | (Some(ARCHIVED), "create" | "delete", _, _) => {
            if on == "create" {
                state::settle_by(host, sys.as_ref(), ARCHIVED, id)?;
            }
            settle_archive_block(sys.as_ref(), id)?;
            settle_archive_room(sys.as_ref(), id)?;
            end_removal(sys.as_ref(), id)?;
            // the block reaches the area rooms, which lie outside the project room; an update
            // too, since a project of an earlier build is archived by its status
            areas::settle_areas(sys.as_ref(), id)?;
        }
        (Some(areas::AREA), "link" | "unlink", "areaProject", _)
        | (Some(areas::AREA_ACCESS), "link" | "unlink", "accessArea" | "accessRole", _)
        | (Some(areas::AREA_ACCESS), "update", _, _)
        | (Some(PARTY), "link" | "unlink", "area", _) => {
            let t = params["type"].as_str().unwrap_or("");
            areas::settle_area_change(host, sys.as_ref(), t, id, end, other)?;
        }
        // a cloned folder: in the copy's project room (it lies there as a part as well)
        (Some(folders::PROJECT_FOLDER | folders::FOLDER), "create", _, _)
            if params["clonedFrom"].is_string() =>
        {
            folders::settle_cloned_folder(sys.as_ref(), id)?;
        }
        (Some(PROJECT), "link" | "unlink", "projectMembers" | "projectManager", Some(_)) => {
            check_appoint(host, sys.as_ref(), id, None, end)?;
            parties::settle_legacy(sys.as_ref(), id, end, on, other)?;
        }
        (Some(PARTY), "link" | "unlink", "partyProject" | "role" | "who", Some(other)) => {
            parties::settle_party(host, sys.as_ref(), id, on, end, other)?;
        }
        (Some(STEP), "link" | "unlink", "stepLead", Some(other)) => {
            // a step without a project has no group yet; its first project checks the lead
            if let Some(project) =
                get_live(sys.as_ref(), id)?.and_then(|s| one_ref(&s, "stepProject"))
            {
                check_appoint(host, sys.as_ref(), &project, Some(id), end)?;
            }
            settle_member(sys.as_ref(), id, LEAD, other, on == "link")?;
        }
        (Some(STEP), "link", "stepProject", Some(project)) => {
            let Some(s) = get_live(sys.as_ref(), id)? else {
                return Ok(json!({}));
            };
            if one_ref(&s, "room").is_none() {
                if !all_ends(sys.as_ref(), id, "stepLead")?.is_empty() {
                    // the step has no group `lead` yet, so no current lead may hand over here
                    check_appoint(host, sys.as_ref(), project, Some(id), "stepLead")?;
                }
                check_attached_before(host, sys.as_ref(), id)?;
                build_step(sys.as_ref(), id)?;
            } else {
                // a step moved here: its lead joins this project's participants, which must exist
                if find_group(sys.as_ref(), project, PARTICIPANTS)?.is_none() {
                    return Err(group_missing(project));
                }
                if let Some(lead) = find_group(sys.as_ref(), id, LEAD)? {
                    settle_member(sys.as_ref(), project, PARTICIPANTS, &lead, true)?;
                }
                settle_moved_step(sys.as_ref(), id, &s, project)?;
            }
        }
        (Some(STEP), "unlink", "stepProject", Some(project)) => {
            if let Some(lead) = find_group(sys.as_ref(), id, LEAD)? {
                settle_member(sys.as_ref(), project, PARTICIPANTS, &lead, false)?;
            }
        }
        _ => {}
    }
    Ok(json!({}))
}

/// A step that was linked to another project (`moveStep`): its own placements in other project
/// rooms end, and its step room and read room hang below the new project's rooms, with everything
/// in them. Its own placement in the new project room was made before the link (linking a part to
/// a whole needs it there); a room that hangs in its place already stays.
fn settle_moved_step(sys: &dyn Host, id: &str, step: &Value, project: &str) -> Result<(), String> {
    let p = sys.get(project)?;
    let new_room = one_ref(&p, "room").ok_or_else(|| group_missing(project))?;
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

/// Whether the caller may change who is named at `end` of the project (or, with `step`, at
/// `stepLead` of that step): linking there grants through the module account, so plain `write` is
/// not enough. Allowed are the module account itself, a member of the project's `manager` group, a
/// holder of `projects:admin` at the project, for a step's lead also a member of `members` and,
/// while the project has `leadMayHandOver` set, the step's current lead (a member of its group
/// `lead`, also through groups), and anyone while the project has no `manager` group or an empty
/// one (a project being created; the manager rule at the end of the order then checks its creator). Hooks run in
/// the order's identity, right after each operation, so the check sees the groups as the earlier
/// operations of the order left them.
///
/// A handover by the current lead takes one order: the lead links the next one first and then
/// unlinks itself (the kernel counts the cardinality of `stepLead` on the end state of the order).
/// While it links, the lead still belongs to `lead`. Unlinking itself first ends that membership
/// at once, so a link that follows in the same order is refused.
pub(crate) fn check_appoint(
    host: &dyn Host,
    sys: &dyn Host,
    project: &str,
    step_id: Option<&str>,
    end: &str,
) -> Result<(), String> {
    let step = step_id.is_some();
    let me = host.me();
    if me == sys.me() {
        return Ok(());
    }
    // the cheap answers first: a project being built, a manager group without members
    match find_group(sys, project, MANAGER)? {
        // a project that is gone or not built yet has no group to grant through; a built one
        // without its manager group (moved or deleted by hand) does not open the door
        None if get_live(sys, project)?.is_none_or(|p| one_ref(&p, "room").is_none()) => {
            return Ok(());
        }
        Some(g) if sys.ends(&g, "memberships", 0, 1)?.is_empty() => return Ok(()),
        _ => {}
    }
    if manager_or_admin(sys, &me, project)? {
        return Ok(());
    }
    if step
        && let Some(members) = find_group(sys, project, MEMBERS)?
        && member_of(sys, &me, &members)?
    {
        return Ok(());
    }
    // the current lead hands the step over, where the project allows it
    if let Some(s) = step_id
        && get_live(sys, project)?.is_some_and(|p| {
            attr(&p, PROJECT, "leadMayHandOver").and_then(Value::as_bool) == Some(true)
        })
        && let Some(lead) = find_group(sys, s, LEAD)?
        && member_of(sys, &me, &lead)?
    {
        return Ok(());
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

/// Hook `guardDelete` (phase `before`, delete of a project or step). A project is never deleted:
/// it is archived instead, and the delete is refused for everyone, an administrator of projects and
/// the module's own account included (`projects.not_deletable`). A step is deleted only by the
/// module's account (in `removeStep`), and only once its group `lead` is gone: `removeStep` deletes
/// that group first. Anyone else deleting a step directly, also one that has no group (a project of
/// an earlier build, one that needs repair, a step between two calls of `removeStep`), would leave
/// rooms, groups, assignments and dependencies without their step; the manager and administrators
/// of projects hold `delete` on steps only for the operation's check.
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
            if host.me() != sys.me() || find_group(sys.as_ref(), id, LEAD)?.is_some() {
                return Err(error(
                    "projects.use_operation",
                    "steps are deleted through the module's operation",
                    json!({ "id": id, "operation": "projects:removeStep" }),
                    "call removeStep; it removes the rooms, groups and assignments as well",
                ));
            }
            Ok(json!({}))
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
    if get_live(sys, account)?.is_none() {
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
    if get_live(sys, account)?.is_none() {
        return Ok(false);
    }
    let is_group = |id: &str| -> Result<bool, String> {
        Ok(get_live(sys, id)?.is_some_and(|v| carries(&v, GROUP)))
    };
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

/// Whether `account` is the project's manager (a manager party or the deprecated `projectManager`),
/// belongs to a group named there (also through groups), or holds `projects:admin`. Read as the carrier on the state of the open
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
    if get_live(sys, &me)?.is_none() {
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
    let room = get_live(sys, project)?.and_then(|v| one_ref(&v, "room"));
    holds_profile(sys, account, PROFILE_ADMIN, room)
}

/// Whether `account` belongs to the project's group `manager` (also through groups), or holds
/// `projects:admin`. Unlike `may`, this holds in an archived project as well, where the block
/// stops every participant from writing.
pub(crate) fn manager_or_admin(
    sys: &dyn Host,
    account: &str,
    project: &str,
) -> Result<bool, String> {
    // read from the group's and the profile's side: the account's groups (one or more per
    // project it takes part in) are not read
    if let Some(g) = find_group(sys, project, MANAGER)?
        && member_of(sys, account, &g)?
    {
        return Ok(true);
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
    if get_live(sys, project)?.is_none() || manages(sys, account, project)? {
        return Ok(());
    }
    Err(error(
        "projects.not_permitted",
        "a new project names its creator, or a group of the creator, as its manager",
        json!({ "id": project, "art": "manage" }),
        "name yourself or one of your groups as the manager, or name no manager to become it; an administrator of projects may name anyone",
    ))
}
