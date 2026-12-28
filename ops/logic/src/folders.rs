//! Folders of a project (`projects:Folder`, part of the project) and the access a role has in a
//! folder (`projects:FolderAccess`, part of the folder).
//!
//! Each folder has a room of its own below the module room `projects/folders`, not below the
//! project room: rights flow down the room tree and the kernel grants only plus rights, so a room
//! below the project room would give every role that reads the project room the folder's content
//! as well, and no entry could narrow it. The rooms of all folders lie side by side; the order of
//! folders is `parentFolder`. Content without a folder lies in the project's room "General" below
//! the project room.
//!
//! The module assigns at every folder room, from scratch on each change (`settle_folders`):
//! - the project's group `manager` the profile `manager` (the manager reaches every folder);
//! - the group of every role of the project its access there (`member` for read, `contributor`
//!   for write, nothing for none): the folder's entry for the role, else the one of the folder
//!   above, up to the role's own access;
//! - the group of the parties named for a folder in a role (`projects:<folder id>:role-<role id>`,
//!   in that folder's room) the same access, in that folder and its subfolders only;
//! - while the project is archived, the block `archived` to every group that gets access there.

use super::access::{
    ACCESS_SUPERTYPES, GROUP, MANAGER, PROFILE_ARCHIVED, PROFILE_CONTRIBUTOR, PROFILE_MANAGER,
    PROFILE_MEMBER, assignment_ops, assignments, ensure_group, find_group, membership_ops,
    memberships, new_room,
};
use super::parties::{self, KEY_MANAGER, Role, is_carrier, read_role, role_group};
use super::*;

pub const FOLDER: &str = "projects:Folder";
pub const FOLDER_ACCESS: &str = "projects:FolderAccess";
pub(crate) const ROOM_FOLDERS: &str = "projects/folders";

/// The profiles the module assigns at folder rooms.
const FOLDER_PROFILES: [&str; 4] = [
    PROFILE_MANAGER,
    PROFILE_MEMBER,
    PROFILE_CONTRIBUTOR,
    PROFILE_ARCHIVED,
];

/// Most folders of one project the module keeps in step in one go.
const MAX_FOLDERS: usize = 200;

/// A folder as the module reads it.
#[derive(Clone)]
pub(crate) struct FolderRow {
    pub id: String,
    pub parent: Option<String>,
    pub room: Option<String>,
    /// `(role, access)` of its entries.
    pub entries: Vec<(String, String)>,
}

/// The live folders of a project, with their entries.
pub(crate) fn folders(sys: &dyn Host, project: &str) -> Result<Vec<FolderRow>, String> {
    let ids = all_ends(sys, project, "folders")?;
    if ids.len() > MAX_FOLDERS {
        return Err(error(
            "projects.too_many_folders",
            "the project has more folders than the module keeps in step",
            json!({ "project": project, "max": MAX_FOLDERS }),
            "merge folders, or split the project",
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
                let a = attr_str(&ev, FOLDER_ACCESS, "access").unwrap_or("none");
                entries.push((r, a.to_string()));
            }
        }
        out.push(FolderRow {
            id,
            parent: one_ref(&v, "parentFolder"),
            room: one_ref(&v, "room"),
            entries,
        });
    }
    Ok(out)
}

/// The folder and the folders above it, nearest first (a cycle ends the walk).
fn chain<'a>(all: &'a [FolderRow], id: &str) -> Vec<&'a FolderRow> {
    let mut out: Vec<&FolderRow> = vec![];
    let mut next = Some(id.to_string());
    while let Some(n) = next {
        let Some(f) = all.iter().find(|f| f.id == n) else {
            break;
        };
        if out.iter().any(|x| x.id == f.id) {
            break;
        }
        out.push(f);
        next = f.parent.clone();
    }
    out
}

/// The access `role` has in folder `id`: the nearest entry for it, up the folders, else its own.
pub(crate) fn access_in(all: &[FolderRow], id: &str, role: &Role) -> String {
    for f in chain(all, id) {
        if let Some((_, a)) = f.entries.iter().find(|(r, _)| *r == role.id) {
            return a.clone();
        }
    }
    if role.gives_access() {
        role.access.clone()
    } else {
        "none".to_string()
    }
}

/// Whether `role` reaches some folder of the project through an entry.
pub(crate) fn reaches_folder(all: &[FolderRow], role: &str) -> bool {
    all.iter()
        .any(|f| f.entries.iter().any(|(r, a)| r == role && a != "none"))
}

/// A party named for a folder: `(id, role, who, folder)`.
pub(crate) type FolderParty = (String, Option<String>, Option<String>, String);

/// The live parties of the project named for a folder.
pub(crate) fn folder_parties(sys: &dyn Host, project: &str) -> Result<Vec<FolderParty>, String> {
    Ok(parties::split_parties(sys, project)?.1)
}

fn profile_for(access: &str) -> Option<&'static str> {
    match access {
        "read" => Some(PROFILE_MEMBER),
        "write" => Some(PROFILE_CONTRIBUTOR),
        _ => None,
    }
}

/// The room of a new folder below `projects/folders`, the folder placed in it. Nothing while the
/// folder has a room or no project.
pub(crate) fn build_folder(sys: &dyn Host, id: &str) -> Result<(), String> {
    let Some(f) = get_live(sys, id)? else {
        return Ok(());
    };
    if one_ref(&f, "room").is_some() || one_ref(&f, "folderProject").is_none() {
        return Ok(());
    }
    let parent = need_module_room(sys, ROOM_FOLDERS)?;
    let name = attr_str(&f, FOLDER, "name").unwrap_or(id).to_string();
    let room = new_room(sys, &name, &parent, "projects:Folder.room", id)?;
    sys.order(&json!([{ "op": "place", "id": id, "room": room }]))?;
    Ok(())
}

/// Brings every folder room of the project in step (see the module comment): the groups of the
/// folder parties and their members, and the module's assignments at each folder room. What is
/// not wanted any more ends; assignments of other profiles stay. At a closed project nothing that
/// gives access is created again (no group, membership or assignment but the block): access there
/// ends through the groups the administrator keeps, and what was ended by hand stays ended.
pub(crate) fn settle_folders(sys: &dyn Host, project: &str) -> Result<(), String> {
    let Some(p) = get_live(sys, project)? else {
        return Ok(());
    };
    let grow = !state::closed(&p);
    let all = folders(sys, project)?;
    // without folders there is no folder room to keep in step (every write below is per folder
    // room); this keeps a change of one party from reading all parties of a large project
    if all.is_empty() {
        return Ok(());
    }
    let named = folder_parties(sys, project)?;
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
    // the groups of the folder parties, one per folder and role, with their members: those the
    // parties name and those already in the folder room (a party unlinked from the folder, moved
    // to another folder or given another role leaves its old group behind, which ends empty)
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
    // every holder that may hold an assignment at a folder room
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
            if rooms.contains(&room) && FOLDER_PROFILES.contains(&profile.as_str()) {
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
        let above: Vec<String> = chain(&all, &f.id).iter().map(|x| x.id.clone()).collect();
        for (pf, role, g) in &party_groups {
            if above.contains(pf)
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

/// The project of a folder, if it has one.
pub(crate) fn project_of_folder(sys: &dyn Host, folder: &str) -> Result<Option<String>, String> {
    Ok(get_live(sys, folder)?.and_then(|v| one_ref(&v, "folderProject")))
}

/// The parties named for a folder against the project: the folder is one of this project's, the
/// role is not the manager's, and someone named where the role has access in the folder is an
/// account or a group. A subfolder's parent is a folder of the same project.
pub(crate) fn check_folder_parties(
    sys: &dyn Host,
    project: &str,
    all: &[FolderRow],
    named: Vec<FolderParty>,
) -> Result<(), String> {
    for f in all {
        if let Some(parent) = &f.parent
            && !all.iter().any(|x| x.id == *parent)
        {
            return Err(foreign_folder(project, &f.id, parent));
        }
    }
    let manager = parties::find_role(sys, KEY_MANAGER)?;
    for (pid, role, who, folder) in named {
        if !all.iter().any(|f| f.id == folder) {
            return Err(foreign_folder(project, &pid, &folder));
        }
        let Some(r) = role else {
            continue;
        };
        if manager.as_deref() == Some(r.as_str()) {
            return Err(error(
                "projects.folder_manager",
                "the manager takes part in the whole project, never in a folder only",
                json!({ "project": project, "party": pid, "folder": folder }),
                "unlink folder of the party, or name the person in another role",
            ));
        }
        if let Some(w) = who
            && let Some(role) = read_role(sys, &r)?
            && access_in(all, &folder, &role) != "none"
            && !get_live(sys, &w)?.is_some_and(|v| is_carrier(&v))
        {
            return Err(error(
                "projects.party_needs_account",
                "a role with access is filled by an account or a group",
                json!({ "project": project, "party": pid, "role": role.key, "who": w, "folder": folder }),
                "name an account or a group, or give the person a role without access",
            ));
        }
    }
    Ok(())
}

fn foreign_folder(project: &str, id: &str, folder: &str) -> String {
    error(
        "projects.folder_foreign",
        "the folder belongs to another project",
        json!({ "project": project, "id": id, "folder": folder }),
        "name a folder of the same project",
    )
}

/// `settleAccess` for a folder, an entry, or a party's `folder`: a folder linked to its first
/// project gets its room; then the role groups and every folder room of the project are brought in
/// step. Changing an entry, like naming someone in a role, needs the right to grant at the project.
pub(crate) fn settle_folder_change(
    host: &dyn Host,
    sys: &dyn Host,
    t: &str,
    id: &str,
    end: &str,
    other: Option<&str>,
) -> Result<(), String> {
    let from_other = |e: &str| (end == e).then(|| other.map(String::from)).flatten();
    let project = match t {
        FOLDER => {
            if end == "folderProject" {
                build_folder(sys, id)?;
            }
            project_of_folder(sys, id)?.or_else(|| from_other("folderProject"))
        }
        FOLDER_ACCESS => {
            let folder = get_live(sys, id)?
                .and_then(|v| one_ref(&v, "accessFolder"))
                .or_else(|| from_other("accessFolder"));
            match folder {
                Some(f) => project_of_folder(sys, &f)?,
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
    if t == FOLDER_ACCESS || named {
        access::check_appoint(host, sys, &project, None, end)?;
    }
    if t != FOLDER {
        parties::settle_project_roles(sys, &project)?;
    }
    settle_folders(sys, &project)
}

/// Hook `guardFolder` (phase `before`): a folder stays in its project and an entry at its folder
/// (`projects.folder_moves`); a folder is deleted only through `removeFolder`, also one without
/// its room (`projects.use_operation`; the manager and administrators of projects hold `delete` on
/// folders only for the operation's check); an entry is unlinked from its folder before it is deleted, so that
/// the change reaches the rooms (`projects.entry_linked`). The module's account passes the last two.
pub fn guard_folder(host: &dyn Host, params: &Value) -> Result<Value, String> {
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
            "projects.folder_moves",
            "a folder stays in its project, and an entry at its folder",
            json!({ "id": id, "end": end }),
            "create a new folder or entry where you need it, and remove this one",
        )
    };
    match (t, on) {
        (FOLDER, "link") if one_ref(&v, "folderProject").is_some() => Err(moves("folderProject")),
        (FOLDER, "unlink") => Err(moves("folderProject")),
        (FOLDER_ACCESS, "link") if one_ref(&v, "accessFolder").is_some() => {
            Err(moves("accessFolder"))
        }
        (FOLDER, "delete") if !carrier => Err(error(
            "projects.use_operation",
            "folders are deleted through the module's operation",
            json!({ "id": id, "operation": "projects:removeFolder" }),
            "call removeFolder; it removes the folder's room and groups as well",
        )),
        (FOLDER_ACCESS, "delete") if !carrier && one_ref(&v, "accessFolder").is_some() => {
            Err(error(
                "projects.entry_linked",
                "an entry is unlinked from its folder before it is deleted",
                json!({ "id": id }),
                "unlink accessFolder of the entry first, in the same order",
            ))
        }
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

/// Whether `group` in the room of `folder` is one the module made for it: its name starts with
/// `projects:<folder>:` (group names are unique in a tenant).
fn own_group(sys: &dyn Host, folder: &str, group: &str) -> Result<bool, String> {
    let prefix = format!("projects:{folder}:");
    Ok(get_live(sys, group)?
        .is_some_and(|v| attr_str(&v, GROUP, "name").is_some_and(|n| n.starts_with(&prefix))))
}

/// `removeFolder`: `id`, optional `moveContent` (boolean), `expectVersions` (the folder). Whoever
/// holds `delete` on the folder (projects:manager, projects:admin; the hook guardFolder refuses
/// deleting it directly) removes a folder without subfolders
/// (`projects.folder_not_empty`); content in its room (documents, mails, tasks) is refused too,
/// unless `moveContent` is true: then it moves to the project's room "General" in the same order,
/// where more roles may see it. The parties named for the folder are emptied and deleted, the
/// groups and assignments in its room end, then the folder (with its entries) and its room are
/// deleted, all in one order (memberships end with their groups, assignments with the room). Not
/// in an archived project. Refused with `projects.referenced` (the order goes back) while a live
/// reference from outside that protects its target points at what it deletes, as `blockers`
/// names it to the caller right after the deletes; weak references (from `tasks` 0.8.0-alpha.8
/// and `dms` 0.7.0-alpha.22 on an item's `concerns` and a task's assignees) end with it instead.
/// Tasks assigned to one of the folder's groups lose that assignee: counted first, as far as the
/// module's account reads them (as in removeStep: capped, `null` when the read fails). A group in
/// the folder's room that the module did not make (not named for the folder) is refused as
/// `projects.folder_not_empty` with `params.groups`, also with `moveContent`: the kernel keeps a
/// group in its room. Returns `{folder, project, moved, unassignedTasks}`.
pub fn remove_folder(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id =
        param_str(params, "id").ok_or_else(|| bad_params("id", "give the ID of the folder"))?;
    get_kind(host, id, FOLDER, "id")?;
    let expect = expected(params, &[id])?;
    let move_content = match &params["moveContent"] {
        Value::Null => false,
        Value::Bool(b) => *b,
        _ => {
            return Err(bad_params(
                "moveContent",
                "give true to move the folder's content to General, or leave it out",
            ));
        }
    };
    let sys = host.system()?;
    let sys = sys.as_ref();
    let Some(project) = project_of_folder(sys, id)? else {
        return Err(bad_params("id", "the folder belongs to no project"));
    };
    // the right of the caller's profiles; the block of an archived project names `delete`, so
    // nobody taking part in one holds it there
    if !host.may(id, "delete")? {
        return Err(error(
            "projects.not_permitted",
            "only who holds delete on the folder, the project's manager or an administrator of projects, removes it",
            json!({ "id": id, "art": "delete" }),
            "ask the project's manager or an administrator of projects; in an archived project, reopen it first",
        ));
    }
    let p = sys.get(&project)?;
    if archived(&p) {
        return Err(error(
            "projects.not_permitted",
            "nothing is removed from an archived project",
            json!({ "id": id, "art": "removeFolder" }),
            "reopen the project first",
        ));
    }
    let mut subfolders = 0;
    for s in all_ends(sys, id, "subfolders")? {
        if get_live(sys, &s)?.is_some() {
            subfolders += 1;
        }
    }
    let room = get_live(sys, id)?.and_then(|v| one_ref(&v, "room"));
    let inside = match &room {
        Some(r) => room_objects(sys, r)?,
        None => vec![],
    };
    // groups in the folder room: the module's own (named for the folder) are its structure,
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
    let content: Vec<&String> = inside
        .iter()
        .filter(|(oid, types)| oid != id && !types.iter().any(|t| t == GROUP) && !structure(types))
        .map(|(oid, _)| oid)
        .collect();
    if !foreign_groups.is_empty() {
        return Err(error(
            "projects.folder_not_empty",
            "a group the module did not make lies in the folder's room",
            json!({ "id": id, "subfolders": subfolders, "content": content.len(), "groups": foreign_groups }),
            "move or delete that group first: a group does not move with moveContent",
        ));
    }
    if subfolders > 0 || (!content.is_empty() && !move_content) {
        return Err(error(
            "projects.folder_not_empty",
            "the folder holds subfolders or content",
            json!({ "id": id, "subfolders": subfolders, "content": content.len() }),
            "remove the subfolders first; give moveContent true to move the content to General",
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
            // what lies elsewhere as well only leaves the folder; what lies only here moves
            let elsewhere = get_live(sys, c)?
                .is_some_and(|v| own_rooms(&v).iter().any(|r| Some(r) != room.as_ref()));
            if elsewhere {
                ops.push(json!({ "op": "remove", "id": c, "room": room }));
            } else {
                ops.push(json!({ "op": "move", "id": c, "room": general, "from": room }));
            }
        }
    }
    // the parties named for the folder go with it, emptied first
    for (pid, _, who, f) in folder_parties(sys, &project)? {
        if f == id {
            if let Some(w) = who {
                ops.push(json!({ "op": "unlink", "id": pid, "end": "who", "target": w }));
            }
            ops.extend(super::repair::task_off(sys, &pid)?);
            ops.push(json!({ "op": "delete", "id": pid }));
        }
    }
    // the groups of the folder's parties, their memberships with them; the assignments at the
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
    // reference that protects (not `@weak`) points at it: asked right after the deletes about the whole order (the folder's
    // entries and the memberships that went along included), by the caller's rights, so that the
    // answer says what is in the way
    refuse_referenced(
        host,
        &[],
        &[id],
        &[],
        "live references point at the folder, its parties, groups or room: objects whose references protect them",
        "release or delete what points at the folder or its groups first (the blockers name it)",
    )?;
    let mut out = json!({ "folder": id, "project": project, "moved": moved });
    unassigned.answer(&mut out);
    Ok(out)
}
