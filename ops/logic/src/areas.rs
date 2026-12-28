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
//! The module assigns at every area room, from scratch on each change (`settle_areas`):
//! - the project's group `manager` the profile `manager` (the manager reaches every area);
//! - the group of every role of the project its access there (`member` for read, `contributor`
//!   for write, nothing for none): the area's entry for the role, else the role's own access;
//! - the group of the parties named for an area in a role (`projects:<area id>:role-<role id>`,
//!   in that area's room) the same access, in that area only;
//! - while the project is archived, the block `archived` to every group that gets access there.
//!
//! Next step: with the kernel's room kinds and seats, an area room gets the kind `projects:area`
//! with the seats `manager`, `readers` and `writers`, and the module fills seats instead of
//! keeping groups and assignments.

use super::access::{
    ACCESS_SUPERTYPES, GROUP, MANAGER, PROFILE_ARCHIVED, PROFILE_CONTRIBUTOR, PROFILE_MANAGER,
    PROFILE_MEMBER, assignment_ops, assignments, ensure_group, find_group, membership_ops,
    memberships, new_room,
};
use super::folders;
use super::parties::{self, KEY_MANAGER, Role, is_carrier, read_role, role_group};
use super::*;

pub const AREA: &str = "projects:Area";
pub const AREA_ACCESS: &str = "projects:AreaAccess";
pub(crate) const ROOM_AREAS: &str = "projects/folders";

/// The profiles the module assigns at area rooms.
const AREA_PROFILES: [&str; 4] = [
    PROFILE_MANAGER,
    PROFILE_MEMBER,
    PROFILE_CONTRIBUTOR,
    PROFILE_ARCHIVED,
];

/// Most areas of one project the module keeps in step in one go.
const MAX_AREAS: usize = 200;

/// An area as the module reads it.
#[derive(Clone)]
pub(crate) struct AreaRow {
    pub id: String,
    pub room: Option<String>,
    /// `(role, access)` of its entries.
    pub entries: Vec<(String, String)>,
}

/// The live areas of a project, with their entries.
pub(crate) fn areas(sys: &dyn Host, project: &str) -> Result<Vec<AreaRow>, String> {
    let ids = all_ends(sys, project, "areas")?;
    if ids.len() > MAX_AREAS {
        return Err(error(
            "projects.too_many_areas",
            "the project has more areas than the module keeps in step",
            json!({ "project": project, "max": MAX_AREAS }),
            "merge areas, or split the project",
        ));
    }
    let mut out = vec![];
    for id in ids {
        let Some(v) = get_live(sys, &id)? else {
            continue;
        };
        let mut entries = vec![];
        for e in all_ends(sys, &id, "accessEntries")? {
            if let Some(ev) = get_live(sys, &e)?
                && let Some(r) = one_ref(&ev, "accessRole")
            {
                let a = attr_str(&ev, AREA_ACCESS, "access").unwrap_or("none");
                entries.push((r, a.to_string()));
            }
        }
        out.push(AreaRow {
            id,
            room: one_ref(&v, "room"),
            entries,
        });
    }
    Ok(out)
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

/// The live parties of the project named for an area.
pub(crate) fn area_parties(sys: &dyn Host, project: &str) -> Result<Vec<AreaParty>, String> {
    Ok(parties::split_parties(sys, project)?.1)
}

fn profile_for(access: &str) -> Option<&'static str> {
    match access {
        "read" => Some(PROFILE_MEMBER),
        "write" => Some(PROFILE_CONTRIBUTOR),
        _ => None,
    }
}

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
    let room = new_room(sys, &name, &parent, "projects:Area.room", id)?;
    sys.order(&json!([{ "op": "place", "id": id, "room": room }]))?;
    Ok(())
}

/// Brings every area room of the project in step (see the module comment): the groups of the
/// area parties and their members, and the module's assignments at each area room. What is
/// not wanted any more ends; assignments of other profiles stay. At a closed project nothing that
/// gives access is created again (no group, membership or assignment but the block): access there
/// ends through the groups the administrator keeps, and what was ended by hand stays ended.
pub(crate) fn settle_areas(sys: &dyn Host, project: &str) -> Result<(), String> {
    let Some(p) = get_live(sys, project)? else {
        return Ok(());
    };
    let grow = !state::closed(&p);
    let all = areas(sys, project)?;
    // without areas there is no area room to keep in step (every write below is per area
    // room); this keeps a change of one party from reading all parties of a large project
    if all.is_empty() {
        return Ok(());
    }
    let named = area_parties(sys, project)?;
    let is_archived = archived(&p);
    // the groups of the project's roles
    let mut role_groups: Vec<(Role, String)> = vec![];
    let mut role_ids: Vec<String> = vec![];
    for (_, r, _) in parties::parties(sys, project)? {
        if let Some(r) = r
            && !role_ids.contains(&r)
        {
            role_ids.push(r);
        }
    }
    for key in [parties::KEY_MANAGER, parties::KEY_MEMBER] {
        if let Some(r) = parties::find_role(sys, key)?
            && !role_ids.contains(&r)
        {
            role_ids.push(r);
        }
    }
    for r in &role_ids {
        if let Some(role) = read_role(sys, r)?
            && let Some(g) = find_group(sys, project, &role_group(&role))?
        {
            role_groups.push((role, g));
        }
    }
    let manager = find_group(sys, project, MANAGER)?;
    // the groups of the area parties, one per area and role, with their members: those the
    // parties name and those already in the area room (a party unlinked from the area, moved
    // to another area or given another role leaves its old group behind, which ends empty)
    let mut party_groups: Vec<(String, Option<Role>, String)> = vec![];
    for f in &all {
        let Some(room) = &f.room else {
            continue;
        };
        let mut roles: Vec<String> = vec![];
        let prefix = format!("projects:{}:role-", f.id);
        for (oid, types) in room_objects(sys, room)? {
            if types.iter().any(|t| t == GROUP)
                && let Some(v) = get_live(sys, &oid)?
                && let Some(r) = attr_str(&v, GROUP, "name").and_then(|n| n.strip_prefix(&prefix))
                && !roles.contains(&r.to_string())
            {
                roles.push(r.to_string());
            }
        }
        for (_, r, _, pf) in &named {
            if *pf == f.id
                && let Some(r) = r
                && !roles.contains(r)
            {
                roles.push(r.clone());
            }
        }
        for r in roles {
            let role = read_role(sys, &r)?;
            let want: Vec<String> = named
                .iter()
                .filter(|(_, pr, _, pf)| *pf == f.id && pr.as_deref() == Some(r.as_str()))
                .filter_map(|(_, _, w, _)| w.clone())
                .collect();
            let name = format!("role-{r}");
            let group = match find_group(sys, &f.id, &name)? {
                Some(g) => g,
                None if want.is_empty() || !grow => continue,
                None => ensure_group(sys, &f.id, &name, room)?.0,
            };
            let current = memberships(sys, &group)?;
            let gone: Vec<Value> = current
                .iter()
                .filter(|(_, m)| !want.contains(m))
                .map(|(id, _)| json!({ "op": "delete", "id": id }))
                .collect();
            if !gone.is_empty() {
                sys.order(&Value::Array(gone))?;
            }
            for w in want.iter().filter(|_| grow) {
                if !current.iter().any(|(_, m)| m == w) {
                    sys.order(&Value::Array(membership_ops(&group, w, room)))?;
                }
            }
            party_groups.push((f.id.clone(), role, group));
        }
    }
    // every holder that may hold an assignment at an area room
    let mut holders: Vec<String> = vec![];
    for g in manager
        .iter()
        .chain(role_groups.iter().map(|(_, g)| g))
        .chain(party_groups.iter().map(|(_, _, g)| g))
    {
        if !holders.contains(g) {
            holders.push(g.clone());
        }
    }
    let rooms: Vec<String> = all.iter().filter_map(|f| f.room.clone()).collect();
    let mut current: Vec<(String, String, String, String)> = vec![];
    for h in &holders {
        for (a, profile, room) in assignments(sys, h)? {
            if rooms.contains(&room) && AREA_PROFILES.contains(&profile.as_str()) {
                current.push((a, h.clone(), profile, room));
            }
        }
    }
    let mut wanted: Vec<(String, &'static str, String)> = vec![];
    for f in &all {
        let Some(room) = &f.room else {
            continue;
        };
        let mut here: Vec<(String, &'static str)> = vec![];
        if let Some(m) = &manager {
            here.push((m.clone(), PROFILE_MANAGER));
        }
        for (role, g) in &role_groups {
            if Some(g) == manager.as_ref() {
                continue;
            }
            if let Some(profile) = profile_for(&access_in(&all, &f.id, role)) {
                here.push((g.clone(), profile));
            }
        }
        for (pf, role, g) in &party_groups {
            if *pf == f.id
                && let Some(role) = role
                && let Some(profile) = profile_for(&access_in(&all, &f.id, role))
            {
                here.push((g.clone(), profile));
            }
        }
        if is_archived {
            let reached: Vec<String> = here.iter().map(|(g, _)| g.clone()).collect();
            for g in reached {
                here.push((g, PROFILE_ARCHIVED));
            }
        }
        for (g, profile) in here {
            if !wanted
                .iter()
                .any(|(wg, wp, wr)| *wg == g && *wp == profile && wr == room)
            {
                wanted.push((g, profile, room.clone()));
            }
        }
    }
    let gone: Vec<Value> = current
        .iter()
        .filter(|(_, h, p, r)| {
            !wanted
                .iter()
                .any(|(wg, wp, wr)| wg == h && wp == p && wr == r)
        })
        .map(|(a, _, _, _)| json!({ "op": "delete", "id": a }))
        .collect();
    if !gone.is_empty() {
        sys.order(&Value::Array(gone))?;
    }
    for (g, profile, room) in &wanted {
        if (grow || *profile == PROFILE_ARCHIVED)
            && !current
                .iter()
                .any(|(_, h, p, r)| h == g && p == profile && r == room)
        {
            sys.order(&Value::Array(assignment_ops(profile, room, g)))?;
        }
    }
    Ok(())
}

/// The project of an area, if it has one.
pub(crate) fn project_of_area(sys: &dyn Host, area: &str) -> Result<Option<String>, String> {
    Ok(get_live(sys, area)?.and_then(|v| one_ref(&v, "areaProject")))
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
            && !get_live(sys, &w)?.is_some_and(|v| is_carrier(&v))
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
/// project gets its room; then the role groups and every area room of the project are brought in
/// step. Changing an entry, like naming someone in a role, needs the right to grant at the project.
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
                build_area(sys, id)?;
            }
            project_of_area(sys, id)?.or_else(|| from_other("areaProject"))
        }
        AREA_ACCESS => {
            let area = get_live(sys, id)?
                .and_then(|v| one_ref(&v, "accessArea"))
                .or_else(|| from_other("accessArea"));
            match area {
                Some(f) => project_of_area(sys, &f)?,
                None => None,
            }
        }
        _ => get_live(sys, id)?.and_then(|v| one_ref(&v, "partyProject")),
    };
    let Some(project) = project else {
        return Ok(());
    };
    let named =
        t == parties::PARTY && get_live(sys, id)?.is_some_and(|v| one_ref(&v, "who").is_some());
    if t == AREA_ACCESS || named {
        access::check_appoint(host, sys, &project, None, end)?;
    }
    if t != AREA {
        parties::settle_project_roles(sys, &project)?;
    }
    settle_areas(sys, &project)
}

/// Hook `guardArea` (phase `before`): an area stays in its project and an entry at its area
/// (`projects.area_moves`); an area is deleted only through `removeArea`, also one without
/// its room (`projects.use_operation`; the manager and administrators of projects hold `delete` on
/// areas only for the operation's check); an entry is unlinked from its area before it is deleted, so that
/// the change reaches the rooms (`projects.entry_linked`). The module's account passes the last two.
pub fn guard_area(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let sys = host.system()?;
    let carrier = host.me() == sys.me();
    let Some(v) = get_live(sys.as_ref(), id)? else {
        return Ok(json!({}));
    };
    let on = params["on"].as_str().unwrap_or("");
    let t = params["type"].as_str().unwrap_or("");
    let moves = |end: &str| {
        error(
            "projects.area_moves",
            "an area stays in its project, and an entry at its area",
            json!({ "id": id, "end": end }),
            "create a new area or entry where you need it, and remove this one",
        )
    };
    match (t, on) {
        (AREA, "link") if one_ref(&v, "areaProject").is_some() => Err(moves("areaProject")),
        (AREA, "unlink") => Err(moves("areaProject")),
        (AREA_ACCESS, "link") if one_ref(&v, "accessArea").is_some() => Err(moves("accessArea")),
        (AREA, "delete") if !carrier => Err(error(
            "projects.use_operation",
            "areas are deleted through the module's operation",
            json!({ "id": id, "operation": "projects:removeArea" }),
            "call removeArea; it removes the area's room and groups as well",
        )),
        (AREA_ACCESS, "delete") if !carrier && one_ref(&v, "accessArea").is_some() => Err(error(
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
/// beside `base:Carrier`) is content. Groups are told apart by name (`own_group`).
fn structure(types: &[String]) -> bool {
    let own = |t: &String| ACCESS_TYPES.contains(&t.as_str()) || t.starts_with("projects:");
    types.iter().any(own)
        && types
            .iter()
            .all(|t| own(t) || ACCESS_SUPERTYPES.contains(&t.as_str()))
}

/// Whether `group` in the room of `area` is one the module made for it: its name starts with
/// `projects:<area>:` (group names are unique in a tenant).
fn own_group(sys: &dyn Host, area: &str, group: &str) -> Result<bool, String> {
    let prefix = format!("projects:{area}:");
    Ok(get_live(sys, group)?
        .is_some_and(|v| attr_str(&v, GROUP, "name").is_some_and(|n| n.starts_with(&prefix))))
}

/// Whether a viewed object lies through a whole (as a part of another object) in a room other
/// than `room`.
fn whole_elsewhere(view: &Value, room: Option<&str>) -> bool {
    view["placements"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|p| p["origin"] == "whole" && p["room"].as_str().is_some_and(|r| Some(r) != room))
}

/// `removeArea`: `id`, optional `moveContent` (boolean), `expectVersions` (the area). Whoever
/// holds `delete` on the area (projects:manager, projects:admin; the hook guardArea refuses
/// deleting it directly) removes it. Content in its room (documents, mails, tasks) is refused
/// (`projects.area_not_empty`), unless `moveContent` is true: then it moves to the project's room
/// "General" in the same order, where more roles may see it. Folders that lie there only because
/// they name the area at `defaultArea` (or are parts of such a folder) are no content: they lose
/// the link and stay in the project room. A folder placed there of its own that hangs in the
/// project below another folder (it lies elsewhere through its whole) is no content either: its
/// own placement in the area's room ends, it stays where its parent lies. A folder placed there
/// of its own that is a part of nothing, or whose parent lies outside the project, is content.
/// The parties named for the area are emptied and deleted, the groups and assignments in its room
/// end, then the area (with its entries) and its room are deleted, all in one order (memberships
/// end with their groups, assignments with the room). Not in an archived project. Refused with
/// `projects.referenced` (the order goes back) while a live reference from outside that protects
/// its target points at what it deletes, as `blockers` names it to the caller right after the
/// deletes; weak references (from `tasks` 0.8.0-alpha.8 and `dms` 0.7.0-alpha.22 on an item's
/// `concerns` and a task's assignees, and a folder's `defaultArea`) end with it instead. Tasks
/// assigned to one of the area's groups lose that assignee: counted first, as far as the module's
/// account reads them (as in removeStep: capped, `null` when the read fails). A group in the
/// area's room that the module did not make (not named for the area) is refused as
/// `projects.area_not_empty` with `params.groups`, also with `moveContent`: the kernel keeps a
/// group in its room. Returns `{area, project, moved, unassignedTasks}`.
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
    let sys = host.system()?;
    let sys = sys.as_ref();
    let Some(project) = project_of_area(sys, id)? else {
        return Err(bad_params("id", "the area belongs to no project"));
    };
    // the right of the caller's profiles; the block of an archived project names `delete`, so
    // nobody taking part in one holds it there
    if !host.may(id, "delete")? {
        return Err(error(
            "projects.not_permitted",
            "only who holds delete on the area, the project's manager or an administrator of projects, removes it",
            json!({ "id": id, "art": "delete" }),
            "ask the project's manager or an administrator of projects; in an archived project, reopen it first",
        ));
    }
    let p = sys.get(&project)?;
    if archived(&p) {
        return Err(error(
            "projects.not_permitted",
            "nothing is removed from an archived project",
            json!({ "id": id, "art": "removeArea" }),
            "reopen the project first",
        ));
    }
    let room = get_live(sys, id)?.and_then(|v| one_ref(&v, "room"));
    let inside = match &room {
        Some(r) => room_objects(sys, r)?,
        None => vec![],
    };
    // groups in the area room: the module's own (named for the area) are its structure,
    // whatever other modules attach to them (`tasks:Tray`); a group someone else made there is
    // content that cannot move (the kernel keeps a group in its room)
    let mut own_groups: Vec<String> = vec![];
    let mut foreign_groups: Vec<String> = vec![];
    for (oid, types) in &inside {
        if types.iter().any(|t| t == GROUP) {
            if own_group(sys, id, oid)? {
                own_groups.push(oid.clone());
            } else {
                foreign_groups.push(oid.clone());
            }
        }
    }
    // a folder that lies there only through its default area (the rule) or as a part of such a
    // folder is no content: it leaves with the link. A folder that lies there of its own as well
    // but hangs in this project as a part of another folder (it lies elsewhere through its whole,
    // and the chain of its parents ends in the project's folder) is no content either: its own
    // placement there ends in the same order, so that it lies only where its parent lies and such
    // a folder of the project moves nowhere (not to General, where more roles would write it).
    // A folder placed there of its own that is a part of nothing elsewhere, or whose parents lie
    // outside the project, is content
    let mut content: Vec<&String> = vec![];
    let mut released: Vec<&String> = vec![];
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
            if whole_elsewhere(&v, room.as_deref())
                && folders::project_of_folder(sys, oid)?.as_deref() == Some(project.as_str())
            {
                released.push(oid);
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
    for x in &released {
        ops.push(json!({ "op": "remove", "id": x, "room": room }));
    }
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
    // the folders naming the area lose it (and with it their placement there, the rule's)
    for x in all_ends(sys, id, "defaultFolders")? {
        if get_live(sys, &x)?.is_some() {
            ops.push(json!({ "op": "unlink", "id": x, "end": "defaultArea", "target": id }));
        }
    }
    // the parties named for the area go with it, emptied first
    for (pid, _, who, f) in area_parties(sys, &project)? {
        if f == id {
            if let Some(w) = who {
                ops.push(json!({ "op": "unlink", "id": pid, "end": "who", "target": w }));
            }
            ops.extend(super::repair::task_off(sys, &pid)?);
            ops.push(json!({ "op": "delete", "id": pid }));
        }
    }
    // the groups of the area's parties, their memberships with them; the assignments at the
    // room end with the room. Tasks assigned to a group lose that assignee with it (a weak
    // reference): counted for the answer
    let mut unassigned = Unassigned::default();
    for g in &own_groups {
        unassigned.count(sys, g);
        ops.push(json!({ "op": "delete", "id": g }));
    }
    ops.extend(super::repair::task_off(sys, id)?);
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
        "live references point at the area, its parties, groups or room: objects whose references protect them",
        "release or delete what points at the area or its groups first (the blockers name it)",
    )?;
    let mut out = json!({ "area": id, "project": project, "moved": moved });
    unassigned.answer(&mut out);
    Ok(out)
}
