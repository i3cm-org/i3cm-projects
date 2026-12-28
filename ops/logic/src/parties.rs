//! Who takes part in a project, and in which role: the parties of a project (`projects:Party`, part
//! of the project) and the catalog of roles (`projects:RoleKind`, in the room `projects/roles`).
//!
//! A role with access has one group in the project room; its members are the filled parties of
//! that role without a folder. The module's roles map to the groups of earlier builds:
//! `projects:manager` to `manager`, `projects:member` to `members`; `projects:contributor` has
//! `contributors`, every other role `role-<id>`. Each such group gets its profile at the project
//! room (`manager` for the manager, `member` for every other role), `contributor` at the room
//! "General" for access write, `attachedReader` at the read room, and is a member of
//! `participants`, so the block of an archived project reaches it. A person in two roles is in both
//! groups: the widest access wins. A role without access that a folder entry opens has a group as
//! well, with assignments at folder rooms only (`folders`). Parties named for a folder count in
//! their folder only (`folders`).
//!
//! The deprecated ends `projectManager` and `projectMembers` count as parties of the manager and the
//! member role while a project still has them.

use super::access::{
    GROUP, MANAGER, MEMBERS, PARTICIPANTS, PROFILE_ATTACHED_READER, PROFILE_CONTRIBUTOR,
    PROFILE_MANAGER, PROFILE_MEMBER, check_appoint, end_member, ensure_group, ensure_member,
    find_group, membership_ops, memberships, missing_assignments,
};
use super::folders;
use super::*;

pub const PARTY: &str = "projects:Party";
pub const ROLE_KIND: &str = "projects:RoleKind";
pub(crate) const ROOM_ROLES: &str = "projects/roles";

pub const KEY_MANAGER: &str = "projects:manager";
pub const KEY_MEMBER: &str = "projects:member";
pub const KEY_CONTRIBUTOR: &str = "projects:contributor";

/// The module's own roles: key, label, access, cardinality, minimum.
const MODULE_ROLES: [(&str, &str, &str, &str, i64); 3] = [
    (KEY_MANAGER, "Manager", "write", "one", 1),
    (KEY_MEMBER, "Member", "read", "many", 0),
    (KEY_CONTRIBUTOR, "Contributor", "write", "many", 0),
];

const CONTRIBUTORS: &str = "contributors";

/// Most roles with a minimum `checkParties` looks at.
const MAX_REQUIRED_ROLES: u32 = 100;

/// A role as the module reads it.
#[derive(Clone)]
pub(crate) struct Role {
    pub id: String,
    pub key: String,
    pub access: String,
    pub one: bool,
    pub minimum: u64,
}

impl Role {
    /// Whether a filled party of this role reaches the project; the manager always does.
    pub fn gives_access(&self) -> bool {
        self.key == KEY_MANAGER || self.access == "read" || self.access == "write"
    }
}

pub(crate) fn read_role(sys: &dyn Host, id: &str) -> Result<Option<Role>, String> {
    let Some(v) = get_live(sys, id)? else {
        return Ok(None);
    };
    Ok(Some(Role {
        id: id.to_string(),
        key: attr_str(&v, ROLE_KIND, "key").unwrap_or("").to_string(),
        access: attr_str(&v, ROLE_KIND, "access")
            .unwrap_or("none")
            .to_string(),
        one: attr_str(&v, ROLE_KIND, "cardinality") == Some("one"),
        minimum: attr(&v, ROLE_KIND, "minimum")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    }))
}

/// The role with `key`, if the catalog has it.
pub(crate) fn find_role(sys: &dyn Host, key: &str) -> Result<Option<String>, String> {
    let found = sys.query(ROLE_KIND, &json!({ "equals": { "key": key } }))?;
    let mut ids: Vec<&str> = found
        .as_array()
        .map(|a| a.iter().filter_map(|r| r["id"].as_str()).collect())
        .unwrap_or_default();
    ids.sort_unstable();
    Ok(ids.first().map(|s| s.to_string()))
}

/// Puts the module's roles into the catalog where their key is missing; a role that exists stays
/// as it is. Returns how many it created.
pub(crate) fn ensure_roles(sys: &dyn Host) -> Result<usize, String> {
    let mut ops = vec![];
    for (key, label, access, cardinality, minimum) in MODULE_ROLES {
        if find_role(sys, key)?.is_some() {
            continue;
        }
        let mut values =
            json!({ "key": key, "label": label, "access": access, "cardinality": cardinality });
        if minimum > 0 {
            values["minimum"] = json!(minimum);
        }
        ops.push(json!({ "op": "create", "ref": local("role", key), "room": ROOM_ROLES, "types": { ROLE_KIND: values } }));
    }
    let n = ops.len();
    if n > 0 {
        sys.order(&Value::Array(ops))?;
    }
    Ok(n)
}

/// The module's roles for the upgrade, which must never send an order the kernel could refuse:
/// creates the missing ones only where the module's account may create roles in `projects/roles`
/// (`may`), else leaves them out. Answers `{created, missing, outside}`: the keys still missing,
/// and the keys whose role lies outside `projects/roles` (found and used all the same; a key is
/// unique in the tenant, so the module cannot put a second one there).
pub(crate) fn ensure_roles_reported(sys: &dyn Host) -> Result<Value, String> {
    let room = crate::module_room(sys, ROOM_ROLES)?;
    let (mut missing, mut outside) = (vec![], vec![]);
    for (key, ..) in MODULE_ROLES {
        match find_role(sys, key)? {
            None => missing.push(key),
            Some(id) => {
                let inside = room.as_ref().is_some_and(|r| {
                    crate::get_live(sys, &id)
                        .ok()
                        .flatten()
                        .is_some_and(|v| crate::rooms_of(&v).contains(r))
                });
                if !inside {
                    outside.push(key);
                }
            }
        }
    }
    let may = match &room {
        Some(r) => sys.may(r, &format!("create@{ROLE_KIND}"))?,
        None => false,
    };
    if missing.is_empty() || !may {
        return Ok(json!({ "created": 0, "missing": missing, "outside": outside }));
    }
    let created = ensure_roles(sys)?;
    Ok(json!({ "created": created, "missing": [], "outside": outside }))
}

/// The module's role `key`, created with the others if the catalog lacks it.
pub(crate) fn module_role(sys: &dyn Host, key: &str) -> Result<String, String> {
    if let Some(r) = find_role(sys, key)? {
        return Ok(r);
    }
    ensure_roles(sys)?;
    find_role(sys, key)?.ok_or_else(|| format!("the role {key} is missing from the catalog"))
}

/// The role of the catalog with `key`, read in `host`'s identity, without writing: operations that
/// act as the caller use it (the lifecycle hooks put the module's roles into the catalog).
pub(crate) fn known_role(host: &dyn Host, key: &str) -> Result<String, String> {
    find_role(host, key)?.ok_or_else(|| {
        format!("the role {key} is missing from the catalog, or the caller may not read it")
    })
}

/// Lifecycle hook `setupRoles` (activate): the module's roles in the catalog.
pub fn setup_roles(host: &dyn Host, _params: &Value) -> Result<Value, String> {
    let sys = host.system()?;
    let created = ensure_roles(sys.as_ref())?;
    Ok(json!({ "created": created }))
}

/// The name part of the group of `role` in a project.
pub(crate) fn role_group(role: &Role) -> String {
    match role.key.as_str() {
        KEY_MANAGER => MANAGER.to_string(),
        KEY_MEMBER => MEMBERS.to_string(),
        KEY_CONTRIBUTOR => CONTRIBUTORS.to_string(),
        _ => format!("role-{}", role.id),
    }
}

/// The profile of a role's group at the project room: content is written in "General", not here.
fn role_profile(role: &Role) -> &'static str {
    match role.key.as_str() {
        KEY_MANAGER => PROFILE_MANAGER,
        _ => PROFILE_MEMBER,
    }
}

/// The profile of a role's group at the room "General", beyond what reaches it from the project
/// room: `contributor` for access write. The manager writes there through the project room.
fn general_profile(role: &Role) -> Option<&'static str> {
    (role.key != KEY_MANAGER && role.access == "write").then_some(PROFILE_CONTRIBUTOR)
}

/// A party as `(id, role, who)`.
pub(crate) type PartyRow = (String, Option<String>, Option<String>);

/// The live parties of a project, without those named for a folder (`folders::folder_parties`).
pub(crate) fn parties(sys: &dyn Host, project: &str) -> Result<Vec<PartyRow>, String> {
    Ok(split_parties(sys, project)?.0)
}

/// All parties of the project in one pass: those of the project, and those named for a folder.
pub(crate) fn split_parties(
    sys: &dyn Host,
    project: &str,
) -> Result<(Vec<PartyRow>, Vec<folders::FolderParty>), String> {
    let (mut own, mut named) = (vec![], vec![]);
    for id in all_ends(sys, project, "parties")? {
        if let Some(v) = get_live(sys, &id)? {
            let (role, who) = (one_ref(&v, "role"), one_ref(&v, "who"));
            match one_ref(&v, "folder") {
                None => own.push((id, role, who)),
                Some(f) => named.push((id, role, who, f)),
            }
        }
    }
    Ok((own, named))
}

/// The deprecated end that counts as parties of the role, if any.
fn legacy_end(role: &Role) -> Option<&'static str> {
    match role.key.as_str() {
        KEY_MANAGER => Some("projectManager"),
        KEY_MEMBER => Some("projectMembers"),
        _ => None,
    }
}

/// Who fills `role` in the project: the `who` of its filled parties of that role and, for the
/// manager and member roles, what the deprecated ends still name. Each once.
pub(crate) fn whos(sys: &dyn Host, project: &str, role: &Role) -> Result<Vec<String>, String> {
    whos_of(sys, project, role, &parties(sys, project)?)
}

/// `whos` from the parties of the project read already.
fn whos_of(
    sys: &dyn Host,
    project: &str,
    role: &Role,
    rows: &[PartyRow],
) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = vec![];
    for (_, r, who) in rows {
        if r.as_deref() == Some(role.id.as_str())
            && let Some(w) = who
            && !out.contains(w)
        {
            out.push(w.clone());
        }
    }
    if let Some(end) = legacy_end(role) {
        for w in all_ends(sys, project, end)? {
            if !out.contains(&w) {
                out.push(w);
            }
        }
    }
    Ok(out)
}

/// Who manages the project: the manager parties and the deprecated `projectManager`.
pub(crate) fn manager_whos(sys: &dyn Host, project: &str) -> Result<Vec<String>, String> {
    match find_role(sys, KEY_MANAGER)?
        .map(|id| read_role(sys, &id))
        .transpose()?
        .flatten()
    {
        Some(role) => whos(sys, project, &role),
        None => all_ends(sys, project, "projectManager"),
    }
}

/// Brings the group of `role` in the project in step with who fills the role: adds the missing
/// members and ends the memberships of those no longer named. A role without access has no group;
/// one that has a group from earlier keeps it empty. Nothing while the project has no rooms yet
/// (building it does the rest).
/// `settle_role` for a change at one account or group `who` only: whether `who` belongs in the
/// group of a role with access is read from `who`'s side (the parties naming it, the deprecated
/// ends it is named at), and only its membership is made or ended. This keeps a change of one
/// party from reading every party and membership of a large project (each hook of each party of
/// a conversion would otherwise). Falls back to `settle_role` where the group does not exist yet
/// or the role gives no access (its group then depends on the folders).
pub(crate) fn settle_role_for(
    sys: &dyn Host,
    project: &str,
    role: &Role,
    who: &str,
    linked: bool,
) -> Result<(), String> {
    if !role.gives_access() {
        return settle_role(sys, project, role);
    }
    let Some(p) = get_live(sys, project)? else {
        return Ok(());
    };
    let (Some(room), Some(read)) = (one_ref(&p, "room"), one_ref(&p, "attachedRoom")) else {
        return Ok(());
    };
    let Some(group) = find_group(sys, project, &role_group(role))? else {
        return settle_role(sys, project, role);
    };
    // an account or group the module does not read (gone, or in a park room): read from the
    // group's side instead. Its own membership is not settled from its side then; that changes
    // nothing, since the module could not link a membership to it anyway
    match get_live(sys, who)? {
        None => return settle_role(sys, project, role),
        // not an account or a group: it holds no membership, and `checkParties` refuses a role
        // with access filled so (`projects.party_needs_account`) at the end of the order
        Some(v) if !is_carrier(&v) => return Ok(()),
        Some(_) => {}
    }
    // the group's profiles follow its role, kept in step for a person's change (the module's own
    // repair sets them in the core of the project); an unlink changes none of them
    if linked {
        settle_profile(
            sys,
            &group,
            role,
            &room,
            &read,
            one_ref(&p, "generalRoom").as_deref(),
        )?;
    }
    if names(sys, project, role, who)? {
        access::ensure_member(sys, &group, who, &room, true)?;
    } else {
        end_member(sys, &group, who, true)?;
    }
    Ok(())
}

/// Whether a party of the project with the role `role` (an ID) names `who`, not one of a folder;
/// only the parties both sides name are read (`linking`: two reads of IDs), so neither a large
/// project nor an account in many projects is read party by party.
pub(crate) fn party_of(
    sys: &dyn Host,
    project: &str,
    role: &str,
    who: &str,
) -> Result<bool, String> {
    for x in access::linking(sys, project, "parties", who, "partyIn")? {
        if let Some(v) = get_live(sys, &x)?
            && one_ref(&v, "partyProject").as_deref() == Some(project)
            && one_ref(&v, "role").as_deref() == Some(role)
            && one_ref(&v, "folder").is_none()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `who` fills `role` in the project, read from `who`'s side: a party of the project and
/// role naming it (not one of a folder), or for the manager and member roles a deprecated end.
fn names(sys: &dyn Host, project: &str, role: &Role, who: &str) -> Result<bool, String> {
    if party_of(sys, project, &role.id, who)? {
        return Ok(true);
    }
    let legacy = match role.key.as_str() {
        KEY_MANAGER => Some("managedProjects"),
        KEY_MEMBER => Some("projectMemberships"),
        _ => None,
    };
    if let Some(end) = legacy {
        return Ok(all_ends(sys, who, end)?.iter().any(|x| x == project));
    }
    Ok(false)
}

pub(crate) fn settle_role(sys: &dyn Host, project: &str, role: &Role) -> Result<(), String> {
    let Some(p) = get_live(sys, project)? else {
        return Ok(());
    };
    let (Some(room), Some(read)) = (one_ref(&p, "room"), one_ref(&p, "attachedRoom")) else {
        return Ok(());
    };
    let general = one_ref(&p, "generalRoom");
    let name = role_group(role);
    let in_project = role.gives_access();
    // a role without access that a folder entry opens has a group for the folder rooms only
    let want = if in_project || folders::reaches_folder(&folders::folders(sys, project)?, &role.id)
    {
        whos(sys, project, role)?
    } else {
        vec![]
    };
    let group = match find_group(sys, project, &name)? {
        Some(g) => {
            if in_project {
                settle_profile(sys, &g, role, &room, &read, general.as_deref())?;
            }
            g
        }
        None if want.is_empty() => return Ok(()),
        None => {
            let (g, fresh) = ensure_group(sys, project, &name, &room)?;
            if in_project {
                let mut wanted = vec![
                    (role_profile(role), room.as_str(), g.as_str(), fresh),
                    (PROFILE_ATTACHED_READER, read.as_str(), g.as_str(), fresh),
                ];
                if let (Some(gp), Some(gr)) = (general_profile(role), general.as_deref()) {
                    wanted.push((gp, gr, g.as_str(), fresh));
                }
                for o in missing_assignments(sys, &wanted)? {
                    sys.order(&o)?;
                }
                // the block of an archived project reaches the group through `participants`
                let participants = find_group(sys, project, PARTICIPANTS)?
                    .ok_or_else(|| access::group_missing(project))?;
                ensure_member(sys, &participants, &g, &room, true)?;
            }
            g
        }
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
    for w in &want {
        if !current.iter().any(|(_, m)| m == w) {
            sys.order(&Value::Array(membership_ops(&group, w, &room)))?;
        }
    }
    Ok(())
}

/// The profiles of an existing role group: the one of its role (`role_profile`) at the project
/// room, `contributor` at "General" for access write and `attachedReader` at the read room are
/// there; another of the role profiles at the project room or at "General" ends (a group of an
/// earlier build held `contributor` at the project room).
fn settle_profile(
    sys: &dyn Host,
    group: &str,
    role: &Role,
    room: &str,
    read: &str,
    general: Option<&str>,
) -> Result<(), String> {
    let want = role_profile(role);
    let want_general = general_profile(role);
    let mut wanted = vec![
        (want, room, group, false),
        (PROFILE_ATTACHED_READER, read, group, false),
    ];
    if let (Some(gp), Some(gr)) = (want_general, general) {
        wanted.push((gp, gr, group, false));
    }
    for o in missing_assignments(sys, &wanted)? {
        sys.order(&o)?;
    }
    let roles = [PROFILE_MANAGER, PROFILE_MEMBER, PROFILE_CONTRIBUTOR];
    let wrong: Vec<Value> = access::assignments(sys, group)?
        .into_iter()
        .filter(|(_, p, r)| {
            let p = p.as_str();
            roles.contains(&p)
                && ((r == room && p != want)
                    || (Some(r.as_str()) == general && Some(p) != want_general))
        })
        .map(|(a, _, _)| json!({ "op": "delete", "id": a }))
        .collect();
    if !wrong.is_empty() {
        sys.order(&Value::Array(wrong))?;
    }
    Ok(())
}

/// The roles whose groups a project has or should have: the manager and member roles, the role of
/// every party, and the role of every group of the project that is a member of its
/// `participants` (`manager`, `members`, `contributors`, `role-<id>`).
fn project_roles(sys: &dyn Host, project: &str) -> Result<Vec<Role>, String> {
    let mut ids: Vec<String> = vec![];
    let mut push = |id: Option<String>| {
        if let Some(id) = id
            && !ids.contains(&id)
        {
            ids.push(id);
        }
    };
    push(find_role(sys, KEY_MANAGER)?);
    push(find_role(sys, KEY_MEMBER)?);
    for (_, r, _) in parties(sys, project)? {
        push(r);
    }
    if let Some(participants) = find_group(sys, project, PARTICIPANTS)? {
        let prefix = format!("projects:{project}:");
        for (_, g) in memberships(sys, &participants)? {
            let Some(name) =
                get_live(sys, &g)?.and_then(|v| attr_str(&v, GROUP, "name").map(String::from))
            else {
                continue;
            };
            let Some(part) = name.strip_prefix(&prefix) else {
                continue;
            };
            match part {
                CONTRIBUTORS => push(find_role(sys, KEY_CONTRIBUTOR)?),
                _ => push(part.strip_prefix("role-").map(String::from)),
            }
        }
    }
    let mut out = vec![];
    for id in ids {
        if let Some(role) = read_role(sys, &id)? {
            out.push(role);
        }
    }
    Ok(out)
}

/// The groups of every role of the project (`project_roles`) brought in step.
pub(crate) fn settle_project_roles(sys: &dyn Host, project: &str) -> Result<(), String> {
    for role in project_roles(sys, project)? {
        settle_role(sys, project, &role)?;
    }
    Ok(())
}

/// A project created by a person who names no manager: the creator becomes its manager, as a party
/// marked `byDefault`. The module's own account creates projects only in operations, which name
/// the manager themselves.
pub(crate) fn give_creator(host: &dyn Host, sys: &dyn Host, project: &str) -> Result<(), String> {
    let creator = host.me();
    if creator == sys.me() || !manager_whos(sys, project)?.is_empty() {
        return Ok(());
    }
    // a project is never deleted (it is archived): one end, not the project with all its parts
    let Some(room) = one_end(sys, project, "room")? else {
        return Ok(());
    };
    let role = module_role(sys, KEY_MANAGER)?;
    let m = local("party", project);
    sys.order(&json!([
        { "op": "create", "ref": m, "room": room, "types": { PARTY: { "byDefault": true } } },
        { "op": "link", "reference": "projects:Party.partyProject", "from": m, "to": project },
        { "op": "link", "reference": "projects:Party.role", "from": m, "to": role },
        { "op": "link", "reference": "projects:Party.who", "from": m, "to": creator },
    ]))?;
    Ok(())
}

/// A manager named at the project other than through a default party (`keep`, or the deprecated
/// `projectManager`) replaces the default party: its `who` is unlinked first, then it is deleted.
pub(crate) fn replace_default(
    sys: &dyn Host,
    project: &str,
    manager: &str,
    keep: Option<&str>,
) -> Result<(), String> {
    for (id, r, who) in parties(sys, project)? {
        if Some(id.as_str()) == keep || r.as_deref() != Some(manager) {
            continue;
        }
        let by_default = get_live(sys, &id)?
            .and_then(|v| attr(&v, PARTY, "byDefault").and_then(Value::as_bool))
            == Some(true);
        if !by_default {
            continue;
        }
        let mut ops = vec![];
        if let Some(w) = who {
            ops.push(json!({ "op": "unlink", "id": id, "end": "who", "target": w }));
        }
        ops.extend(super::repair::task_off(sys, &id)?);
        ops.push(json!({ "op": "delete", "id": id }));
        sys.order(&Value::Array(ops))?;
    }
    Ok(())
}

/// `settleAccess` for a cloned party (`clonedFrom`), created after its project in the rooms of the
/// clone (`projects`): it moves into its project room, where every party of the project lies, and
/// gives its `who` the membership of its role, as linking `who` does. A party named for a folder is
/// not copied (folders are not cloned, so it would name the source's folder): it is emptied and
/// deleted in the same order.
pub(crate) fn settle_cloned_party(host: &dyn Host, sys: &dyn Host, id: &str) -> Result<(), String> {
    let Some(v) = get_live(sys, id)? else {
        return Ok(());
    };
    let who = one_ref(&v, "who");
    if one_ref(&v, "folder").is_some() {
        let mut ops = vec![];
        if let Some(w) = &who {
            ops.push(json!({ "op": "unlink", "id": id, "end": "who", "target": w }));
        }
        ops.extend(super::repair::task_off(sys, id)?);
        ops.push(json!({ "op": "delete", "id": id }));
        sys.order(&Value::Array(ops))?;
        return Ok(());
    }
    let project = one_ref(&v, "partyProject");
    if let Some(p) = &project
        && let Some(room) = one_end(sys, p, "room")?
    {
        super::access::lie_only_in(sys, id, &room)?;
    }
    match (who, project) {
        (Some(w), _) => settle_party(host, sys, id, "link", "who", &w),
        (None, Some(p)) => settle_party(host, sys, id, "link", "partyProject", &p),
        _ => Ok(()),
    }
}

/// `settleAccess` for a link or unlink at `partyProject`, `role` or `who` of a party: the groups of
/// the roles and projects involved (the party's current ones and, on unlink or relink, the one
/// named at `other`). Naming someone in a role with access, or giving a filled party such a role or
/// project, needs the right to grant at the project (`check_appoint`). A party names one `who`:
/// linking another one replaces it, the module's account unlinking the earlier one once the check
/// passed (so a manager hands over in its own order, `handOverProject`). A manager party that is
/// not the default replaces the default party.
pub(crate) fn settle_party(
    host: &dyn Host,
    sys: &dyn Host,
    id: &str,
    on: &str,
    end: &str,
    other: &str,
) -> Result<(), String> {
    let mut view = get_live(sys, id)?;
    let project = view.as_ref().and_then(|v| one_ref(v, "partyProject"));
    let role_id = view.as_ref().and_then(|v| one_ref(v, "role"));
    let role = match &role_id {
        Some(r) => read_role(sys, r)?,
        None => None,
    };
    let for_folder = view
        .as_ref()
        .is_some_and(|v| one_ref(v, "folder").is_some());
    let gives_access = role
        .as_ref()
        .is_some_and(|r| r.gives_access() || for_folder);
    let mut appointed = false;
    if on == "link" && end == "who" && view.is_some() {
        let earlier: Vec<String> = all_ends(sys, id, "who")?
            .into_iter()
            .filter(|w| w != other)
            .collect();
        if !earlier.is_empty() {
            // the check first, while the caller still is who it was
            if let (Some(project), true) = (&project, gives_access) {
                check_appoint(host, sys, project, None, end)?;
            }
            appointed = true;
            let ops: Vec<Value> = earlier
                .iter()
                .map(|w| json!({ "op": "unlink", "id": id, "end": "who", "target": w }))
                .collect();
            sys.order(&Value::Array(ops))?;
            view = get_live(sys, id)?;
        }
    }
    let who = view.as_ref().and_then(|v| one_ref(v, "who"));
    if on == "link"
        && let (Some(project), Some(role)) = (&project, &role)
    {
        if who.is_some() && gives_access && !appointed {
            check_appoint(host, sys, project, None, end)?;
        }
        let by_default = view
            .as_ref()
            .and_then(|v| attr(v, PARTY, "byDefault").and_then(Value::as_bool))
            == Some(true);
        if role.key == KEY_MANAGER && !by_default && !for_folder {
            replace_default(sys, project, &role.id, Some(id))?;
        }
    }
    // what was named before the change, where it differs from now
    let mut touched: Vec<(String, String)> = vec![];
    let mut add = |p: Option<&String>, r: Option<&String>| {
        if let (Some(p), Some(r)) = (p, r) {
            let pair = (p.clone(), r.clone());
            if !touched.contains(&pair) {
                touched.push(pair);
            }
        }
    };
    add(project.as_ref(), role_id.as_ref());
    let other = other.to_string();
    match end {
        "partyProject" => add(Some(&other), role_id.as_ref()),
        "role" => add(project.as_ref(), Some(&other)),
        _ => {}
    }
    // a party that names nobody gives nobody access: linking it to a project or a role changes
    // no group (its `who`, linked later, settles it)
    if on == "link" && end != "who" && who.is_none() && !for_folder {
        return Ok(());
    }
    // a link at `role` may replace the old role without an unlink: every role group of the
    // project is brought in step, so the old one loses whom the party named
    if end == "role"
        && on == "link"
        && let Some(p) = &project
    {
        settle_project_roles(sys, p)?;
        return folders::settle_folders(sys, p);
    }
    // a change at `who` alone: only that account's or group's membership changes
    if end == "who"
        && !for_folder
        && let (Some(p), Some(role)) = (&project, &role)
    {
        let by_person = host.me() != sys.me();
        settle_role_for(sys, p, role, &other, on == "link" && by_person)?;
        if on == "link"
            && let Some(w) = &who
            && *w != other
        {
            settle_role_for(sys, p, role, w, by_person)?;
        }
        return folders::settle_folders(sys, p);
    }
    let mut projects: Vec<String> = vec![];
    for (p, r) in touched {
        if let Some(role) = read_role(sys, &r)? {
            settle_role(sys, &p, &role)?;
        }
        if !projects.contains(&p) {
            projects.push(p);
        }
    }
    for p in projects {
        folders::settle_folders(sys, &p)?;
    }
    Ok(())
}

/// `settleAccess` for a link or unlink at a deprecated end: the group of the manager or member role.
/// A manager linked there replaces the default party.
pub(crate) fn settle_legacy(
    sys: &dyn Host,
    project: &str,
    end: &str,
    on: &str,
    who: Option<&str>,
) -> Result<(), String> {
    let key = if end == "projectManager" {
        KEY_MANAGER
    } else {
        KEY_MEMBER
    };
    let id = module_role(sys, key)?;
    if key == KEY_MANAGER && on == "link" {
        replace_default(sys, project, &id, None)?;
    }
    if let Some(role) = read_role(sys, &id)? {
        match who {
            // only the module's account changes the deprecated end (converting): the repair sets
            // the group's profiles in the core of the project
            Some(w) if key == KEY_MEMBER => settle_role_for(sys, project, &role, w, false)?,
            _ => settle_role(sys, project, &role)?,
        }
    }
    folders::settle_folders(sys, project)
}

/// Whether the object is an account or a group: only these hold rights.
pub(crate) fn is_carrier(view: &Value) -> bool {
    let named = |t: &str| {
        t == GROUP || t == "base:Carrier" || (t.starts_with("base:") && t.ends_with("Account"))
    };
    view["types"]
        .as_array()
        .is_some_and(|a| a.iter().any(|t| t["type"].as_str().is_some_and(named)))
        || view["parts"]
            .as_array()
            .is_some_and(|a| a.iter().any(|t| t["type"].as_str().is_some_and(named)))
}

/// The roles with a minimum, at most `MAX_REQUIRED_ROLES`.
fn required_roles(sys: &dyn Host) -> Result<Vec<String>, String> {
    let found = sys.query(
        ROLE_KIND,
        &json!({ "where": "@projects:rolesWithMinimum", "limit": MAX_REQUIRED_ROLES }),
    )?;
    let items = found["items"].as_array().or(found.as_array());
    Ok(items
        .map(|a| {
            a.iter()
                .filter_map(|r| r["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default())
}

/// The parties of one project against the catalog: exactly one manager, filled; at most one party
/// of a role with cardinality one; at least `minimum` filled parties of every role with a minimum;
/// an account or group at every filled party of a role with access.
pub(crate) fn check_project_parties(
    sys: &dyn Host,
    project: &str,
    required: &[String],
    only: Option<&[String]>,
) -> Result<(), String> {
    let all_folders = folders::folders(sys, project)?;
    let (rows, named) = match only {
        None => split_parties(sys, project)?,
        Some(changed) => touched_parties(sys, project, required, changed)?,
    };
    folders::check_folder_parties(sys, project, &all_folders, named)?;
    // a transaction hook only reads: without the role in the catalog (a tenant that has not run
    // the module's setup since), only the deprecated end names the manager
    let Some(manager) = find_role(sys, KEY_MANAGER)? else {
        let named = all_ends(sys, project, "projectManager")?;
        if named.len() != 1 {
            return Err(manager_count(project, named.len(), named.len()));
        }
        return Ok(());
    };
    let mut roles: Vec<String> = vec![manager.clone()];
    // the rows hold every party of the roles with a rule (`touched_parties`) or of all roles
    for r in required
        .iter()
        .cloned()
        .chain(rows.iter().filter_map(|(_, r, _)| r.clone()))
    {
        if !roles.contains(&r) {
            roles.push(r);
        }
    }
    for r in roles {
        let Some(role) = read_role(sys, &r)? else {
            continue;
        };
        let mine: Vec<&PartyRow> = rows
            .iter()
            .filter(|(_, pr, _)| pr.as_deref() == Some(r.as_str()))
            .collect();
        // from the parties read above: a large project's parties are read once per check
        let filled = whos_of(sys, project, &role, &rows)?;
        // the deprecated ends count as a party each, where no party names the same
        let legacy = filled
            .iter()
            .filter(|w| !mine.iter().any(|(_, _, pw)| pw.as_ref() == Some(*w)))
            .count();
        let count = mine.len() + legacy;
        if role.gives_access() || folders::reaches_folder(&all_folders, &r) {
            for (pid, _, who) in &mine {
                if only.is_some_and(|o| !o.contains(pid)) {
                    continue;
                }
                if let Some(w) = who
                    && !get_live(sys, w)?.is_some_and(|v| is_carrier(&v))
                {
                    return Err(error(
                        "projects.party_needs_account",
                        "a role with access is filled by an account or a group",
                        json!({ "project": project, "party": pid, "role": role.key, "who": w }),
                        "name an account or a group, or give the person a role without access",
                    ));
                }
            }
        }
        if r == manager && (count != 1 || filled.len() != 1) {
            return Err(manager_count(project, filled.len(), count));
        }
        if role.one && count > 1 {
            return Err(error(
                "projects.role_cardinality",
                "this role is taken by one party per project",
                json!({ "project": project, "role": role.key, "parties": count }),
                "delete the other party of the role first, in the same order",
            ));
        }
        if (filled.len() as u64) < role.minimum {
            return Err(error(
                "projects.role_minimum",
                "this role needs more filled parties",
                json!({ "project": project, "role": role.key, "filled": filled.len(), "minimum": role.minimum }),
                "name someone in the role, or name the successor in the same order",
            ));
        }
    }
    Ok(())
}

/// The parties a change of parties touches, split as `split_parties`: the changed parties of the
/// project, and every party of the project in the manager role, the roles with a minimum and the
/// roles of cardinality one among the changed (read through `linking`, so a role's parties in
/// other projects and the project's other parties are not read). A party deleted or moved away
/// leaves its role to the roles with a rule: an at-most-one rule cannot break by it.
fn touched_parties(
    sys: &dyn Host,
    project: &str,
    required: &[String],
    changed: &[String],
) -> Result<(Vec<PartyRow>, Vec<folders::FolderParty>), String> {
    let (mut own, mut named): (Vec<PartyRow>, Vec<folders::FolderParty>) = (vec![], vec![]);
    let mut seen: Vec<String> = vec![];
    let mut add = |id: &str, v: &Value, own: &mut Vec<PartyRow>, named: &mut Vec<_>| {
        if seen.iter().any(|x| x == id) {
            return;
        }
        seen.push(id.to_string());
        let (role, who) = (one_ref(v, "role"), one_ref(v, "who"));
        match one_ref(v, "folder") {
            None => own.push((id.to_string(), role, who)),
            Some(f) => named.push((id.to_string(), role, who, f)),
        }
    };
    let mut roles: Vec<String> = required.to_vec();
    if let Some(m) = find_role(sys, KEY_MANAGER)? {
        roles.push(m);
    }
    for id in changed {
        if let Some(v) = get_live(sys, id)?
            && one_ref(&v, "partyProject").as_deref() == Some(project)
        {
            if let Some(r) = one_ref(&v, "role")
                && !roles.contains(&r)
                && read_role(sys, &r)?.is_some_and(|x| x.one)
            {
                roles.push(r);
            }
            add(id, &v, &mut own, &mut named);
        }
    }
    for r in &roles {
        for id in access::linking(sys, project, "parties", r, "roleParties")? {
            if let Some(v) = get_live(sys, &id)? {
                add(&id, &v, &mut own, &mut named);
            }
        }
    }
    Ok((own, named))
}

fn manager_count(project: &str, managers: usize, parties: usize) -> String {
    error(
        "projects.manager_count",
        "a project has exactly one manager",
        json!({ "project": project, "managers": managers, "parties": parties }),
        "hand the project over with handOverProject; an administrator of projects may also relink who of the manager party in one order",
    )
}

/// Hook `checkParties` (phase `transaction`, as the module's first carrier): the parties of every
/// project the order created, linked or changed a party of, on the end state. Called for
/// `projects:Project` (the project) and for `projects:Party` (the project of each live party; a
/// deleted party reaches its project as `part`).
///
/// The hook reads through a memo (`memo::Memo`): the end state does not change while it runs.
pub fn check_parties(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let memo = super::memo::Memo::new(host);
    let host: &dyn Host = &memo;
    let list = params["changed"].as_array().ok_or_else(|| {
        bad_params(
            "changed",
            "transaction hooks are called by the kernel with the changed objects",
        )
    })?;
    let kind = params["type"].as_str().unwrap_or("");
    // each project with whether it is checked in full: a project created, a folder changed. A
    // change of parties (the parties themselves, or the project as their whole, `part`, or at one
    // of its ends: the kernel notes both ends of a link, so a party linked to it links the project
    // too) is checked for what it touches: the changed parties and the roles with a rule. The
    // deprecated ends of the project count toward the manager role, which is always checked, and
    // the member role, whose rules no one changes; the parties linked are checked by their own
    // entries
    let mut projects: Vec<(String, bool)> = vec![];
    let mut changed: Vec<String> = vec![];
    for c in list {
        if c["deleted"] == true {
            continue;
        }
        let Some(id) = c["id"].as_str() else {
            continue;
        };
        if kind == PARTY {
            changed.push(id.to_string());
        }
        let project = match kind {
            PARTY => get_live(host, id)?.and_then(|v| one_ref(&v, "partyProject")),
            folders::FOLDER => folders::project_of_folder(host, id)?,
            folders::FOLDER_ACCESS => {
                match get_live(host, id)?.and_then(|v| one_ref(&v, "accessFolder")) {
                    Some(f) => folders::project_of_folder(host, &f)?,
                    None => None,
                }
            }
            _ => Some(id.to_string()),
        };
        let full = match kind {
            PARTY => false,
            PROJECT => c["kinds"]
                .as_array()
                .is_none_or(|k| k.iter().any(|x| x == "create")),
            _ => true,
        };
        if let Some(p) = project {
            match projects.iter_mut().find(|(x, _)| *x == p) {
                Some(e) => e.1 |= full,
                None => projects.push((p, full)),
            }
        }
    }
    if projects.is_empty() {
        return Ok(json!({}));
    }
    let required = required_roles(host)?;
    for (p, full) in projects {
        if get_live(host, &p)?.is_some() {
            let only = (!full).then_some(changed.as_slice());
            check_project_parties(host, &p, &required, only)?;
        }
    }
    Ok(json!({}))
}

/// Hook `guardRole` (phase `before`, update or delete of a role). The access of a role is fixed
/// once a party has it (`projects.role_in_use`): a different access would change the rights in
/// every project at once. The module's own roles keep their key, access, cardinality and minimum
/// and are not deleted, except by the module's account (`projects.module_role`).
pub fn guard_role(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let sys = host.system()?;
    let carrier = host.me() == sys.me();
    let Some(v) = get_live(sys.as_ref(), id)? else {
        return Ok(json!({}));
    };
    let key = attr_str(&v, ROLE_KIND, "key").unwrap_or("");
    let ours = MODULE_ROLES.iter().any(|(k, ..)| *k == key);
    let on = params["on"].as_str().unwrap_or("");
    let values = &params["op"]["types"][ROLE_KIND];
    let changes = |k: &str| {
        values
            .get(k)
            .is_some_and(|n| Some(n) != attr(&v, ROLE_KIND, k).or(Some(&Value::Null)))
    };
    if ours
        && !carrier
        && (on == "delete"
            || ["key", "access", "cardinality", "minimum"]
                .iter()
                .any(|k| changes(k)))
    {
        return Err(error(
            "projects.module_role",
            "the module's own roles keep their key, access, cardinality and minimum",
            json!({ "id": id, "key": key }),
            "change the label only, or add a role of your own",
        ));
    }
    // deleted parties are not listed (a delete keeps their links, but the kernel lists no deleted
    // objects at an end); frozen parties of a closed project are, and keep the role
    let in_use = !all_ends(sys.as_ref(), id, "roleParties")?.is_empty();
    if on == "update" && changes("access") && in_use {
        return Err(error(
            "projects.role_in_use",
            "the access of a role is fixed once a party has it",
            json!({ "id": id, "key": key }),
            "add a new role with the other access and move the parties to it",
        ));
    }
    if on == "delete" && in_use {
        return Err(error(
            "projects.role_in_use",
            "a role that parties have is not deleted",
            json!({ "id": id, "key": key }),
            "give the parties another role, or delete them, first",
        ));
    }
    Ok(json!({}))
}

/// Hook `guardParty` (phase `before`, a link or unlink at `partyProject` of a party): a party that
/// names someone in a role with access does not leave its project, nor move to another one
/// (`projects.party_filled`); unlink `who` first. Linking a party to its first project is free.
pub fn guard_party(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let sys = host.system()?;
    let Some(v) = get_live(sys.as_ref(), id)? else {
        return Ok(json!({}));
    };
    if params["on"] == "link" && one_ref(&v, "partyProject").is_none() {
        return Ok(json!({}));
    }
    let (Some(r), Some(who)) = (one_ref(&v, "role"), one_ref(&v, "who")) else {
        return Ok(json!({}));
    };
    if read_role(sys.as_ref(), &r)?.is_some_and(|role| role.gives_access()) {
        return Err(error(
            "projects.party_filled",
            "a party that gives access stays in its project",
            json!({ "id": id, "who": who }),
            "unlink who of the party first, in the same order, or add a new party in the other project",
        ));
    }
    Ok(json!({}))
}

/// Part of hook `guardDelete`: a party that still names someone in a role with access is not
/// deleted directly; unlinking `who` first ends the membership (`projects.party_filled`).
pub(crate) fn guard_party_delete(sys: &dyn Host, id: &str) -> Result<(), String> {
    let Some(v) = get_live(sys, id)? else {
        return Ok(());
    };
    let (Some(r), Some(who)) = (one_ref(&v, "role"), one_ref(&v, "who")) else {
        return Ok(());
    };
    if read_role(sys, &r)?.is_some_and(|role| role.gives_access()) {
        return Err(error(
            "projects.party_filled",
            "a party that gives access is emptied before it is deleted",
            json!({ "id": id, "who": who }),
            "unlink who of the party first, in the same order; that ends the access",
        ));
    }
    Ok(())
}

/// `handOverProject`: `project`, `to` (an account or group the caller reads), optional
/// `expectVersions` (the project only). The project's manager or an administrator of projects
/// hands the project over, in one order and in its own identity, as it may directly: the manager
/// party names `to` instead (its `who` unlinked and linked again, so the party and its history
/// stay), or gets created where the project has none; the deprecated `projectManager` is
/// unlinked. The default mark of the party ends. The hooks check it as any such write (who may name
/// the manager, `settleAccess`; exactly one manager, `checkParties`) and move the membership of
/// the group `manager`. The module's carrier `projects:clerk` only reads (the catalog of roles and
/// the parties, which the caller may not read in full). On an archived project the block stops the
/// manager: there an administrator of projects hands it over. Returns `{project, manager, party}`.
pub fn hand_over_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let project = param_str(params, "project")
        .ok_or_else(|| bad_params("project", "give the ID of the project"))?;
    let to = param_str(params, "to").ok_or_else(|| {
        bad_params(
            "to",
            "give the account or group that takes the project over",
        )
    })?;
    // a closed project first, for a caller who reads it: frozen, it refuses every right below
    let view = get_kind(host, project, PROJECT, "project")?;
    state::refuse_closed(project, &view)?;
    let expect = expected(params, &[project])?;
    if get_live(host, to)?.is_none() {
        return Err(bad_params("to", "name an account or group you can read"));
    }
    if !host.may(project, &format!("write@{PROJECT}"))? {
        return Err(error(
            "projects.not_permitted",
            "only the project's manager or an administrator of projects hands it over",
            json!({ "id": project, "art": "handOver" }),
            "ask the project's manager or an administrator of projects; an archived project only an administrator of projects hands over",
        ));
    }
    let clerk = host.clerk()?;
    let sys = clerk.as_ref();
    if !get_live(sys, to)?.is_some_and(|v| is_carrier(&v)) {
        return Err(error(
            "projects.party_needs_account",
            "a role with access is filled by an account or a group",
            json!({ "project": project, "who": to }),
            "name an account or a group",
        ));
    }
    let role = known_role(sys, KEY_MANAGER)?;
    let mut ops = vec![];
    // The kernel fixes the caller's rights when the call starts: it writes as the manager it was
    // until the call ends, also after its own `who` goes. The order keeps the new `who` last all
    // the same, and `settleAccess` ends the old one as the module's account once it has checked
    // that the caller may name the manager (a party names one `who`; linking another replaces
    // it). The deprecated `projectManager`: entries that name someone else go before the new
    // `who` is linked; an entry naming the caller goes last.
    let me = host.me();
    let (mine, others): (Vec<String>, Vec<String>) = all_ends(sys, project, "projectManager")?
        .into_iter()
        .partition(|w| *w == me);
    let unlink_legacy = |ws: Vec<String>| -> Vec<Value> {
        ws.into_iter()
            .map(|w| json!({ "op": "unlink", "id": project, "end": "projectManager", "target": w }))
            .collect()
    };
    let (legacy_first, legacy_last) = (unlink_legacy(others), unlink_legacy(mine));
    let party = match parties(sys, project)?
        .into_iter()
        .find(|(_, r, _)| r.as_deref() == Some(role.as_str()))
    {
        Some((id, _, who)) => {
            ops.push(
                json!({ "op": "update", "id": id, "types": { PARTY: { "byDefault": null } } }),
            );
            ops.extend(legacy_first);
            if who.as_deref() != Some(to) {
                ops.push(json!({ "op": "link", "reference": "projects:Party.who", "from": id, "to": to }));
            }
            ops.extend(legacy_last);
            id
        }
        None => {
            let x = local("party", project);
            // in the project room, the one room the project lies in of its own
            ops.push(
                json!({ "op": "create", "ref": x, "sameRoomsAs": project, "types": { PARTY: {} } }),
            );
            ops.push(json!({ "op": "link", "reference": "projects:Party.partyProject", "from": x, "to": project }));
            ops.push(
                json!({ "op": "link", "reference": "projects:Party.role", "from": x, "to": role }),
            );
            ops.extend(legacy_first);
            ops.push(
                json!({ "op": "link", "reference": "projects:Party.who", "from": x, "to": to }),
            );
            ops.extend(legacy_last);
            x
        }
    };
    let out = host.order(&with_versions(Value::Array(ops), expect))?;
    let party = out[party.as_str()]
        .as_str()
        .map(String::from)
        .unwrap_or(party);
    Ok(json!({ "project": project, "manager": to, "party": party }))
}
