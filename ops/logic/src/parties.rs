//! Who takes part in a project, and in which role: the parties of a project (`projects:Party`, part
//! of the project) and the catalog of roles (`projects:RoleKind`, in the room `projects/roles`).
//!
//! A role with access has one group in the project room; its members are the filled parties of
//! that role. The module's roles map to the groups of earlier builds: `projects:manager` to
//! `manager`, `projects:member` to `members`; `projects:contributor` has `contributors`, every
//! other role `role-<id>`. Each such group gets its profile (`manager`, `member` for access read,
//! `contributor` for access write) at the project room, `attachedReader` at the read room, and is a
//! member of `participants`, so the block of an archived project reaches it. A person in two roles
//! is in both groups: the widest access wins.
//!
//! The deprecated ends `projectManager` and `projectMembers` count as parties of the manager and the
//! member role while a project still has them.

use super::access::{
    GROUP, MANAGER, MEMBERS, PARTICIPANTS, PROFILE_ATTACHED_READER, PROFILE_CONTRIBUTOR,
    PROFILE_MANAGER, PROFILE_MEMBER, check_appoint, ensure_group, ensure_member, find_group,
    membership_ops, memberships, missing_assignments,
};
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

/// The module's role `key`, created with the others if the catalog lacks it.
pub(crate) fn module_role(sys: &dyn Host, key: &str) -> Result<String, String> {
    if let Some(r) = find_role(sys, key)? {
        return Ok(r);
    }
    ensure_roles(sys)?;
    find_role(sys, key)?.ok_or_else(|| format!("the role {key} is missing from the catalog"))
}

/// Lifecycle hook `setupRoles` (activate): the module's roles in the catalog.
pub fn setup_roles(host: &dyn Host, _params: &Value) -> Result<Value, String> {
    let boxed;
    let sys: &dyn Host = if host.me() == CARRIER {
        host
    } else {
        boxed = host.system()?;
        boxed.as_ref()
    };
    let created = ensure_roles(sys)?;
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

fn role_profile(role: &Role) -> &'static str {
    match (role.key.as_str(), role.access.as_str()) {
        (KEY_MANAGER, _) => PROFILE_MANAGER,
        (_, "write") => PROFILE_CONTRIBUTOR,
        _ => PROFILE_MEMBER,
    }
}

/// A party as `(id, role, who)`.
pub(crate) type PartyRow = (String, Option<String>, Option<String>);

/// The live parties of a project.
pub(crate) fn parties(sys: &dyn Host, project: &str) -> Result<Vec<PartyRow>, String> {
    let mut out = vec![];
    for id in all_ends(sys, project, "parties")? {
        if let Some(v) = get_live(sys, &id)? {
            out.push((id, one_ref(&v, "role"), one_ref(&v, "who")));
        }
    }
    Ok(out)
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
    let mut out: Vec<String> = vec![];
    for (_, r, who) in parties(sys, project)? {
        if r.as_deref() == Some(role.id.as_str())
            && let Some(w) = who
            && !out.contains(&w)
        {
            out.push(w);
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
pub(crate) fn settle_role(sys: &dyn Host, project: &str, role: &Role) -> Result<(), String> {
    let Some(p) = get_live(sys, project)? else {
        return Ok(());
    };
    let (Some(room), Some(read)) = (one_ref(&p, "room"), one_ref(&p, "attachedRoom")) else {
        return Ok(());
    };
    let name = role_group(role);
    let want = if role.gives_access() {
        whos(sys, project, role)?
    } else {
        vec![]
    };
    let group = match find_group(sys, project, &name)? {
        Some(g) => g,
        None if want.is_empty() => return Ok(()),
        None => {
            let (g, fresh) = ensure_group(sys, project, &name, &room)?;
            for o in missing_assignments(
                sys,
                &[
                    (role_profile(role), room.as_str(), g.as_str(), fresh),
                    (PROFILE_ATTACHED_READER, read.as_str(), g.as_str(), fresh),
                ],
            )? {
                sys.order(&o)?;
            }
            // the block of an archived project reaches the group through `participants`
            let participants = find_group(sys, project, PARTICIPANTS)?
                .ok_or_else(|| access::group_missing(project))?;
            ensure_member(sys, &participants, &g, &room, true)?;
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

/// A project created by a person who names no manager: the creator becomes its manager, as a party
/// marked `byDefault`. The module's own account creates projects only in operations, which name
/// the manager themselves.
pub(crate) fn give_creator(host: &dyn Host, sys: &dyn Host, project: &str) -> Result<(), String> {
    let creator = host.me();
    if creator == sys.me() || !manager_whos(sys, project)?.is_empty() {
        return Ok(());
    }
    let Some(room) = get_live(sys, project)?.and_then(|p| one_ref(&p, "room")) else {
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
        ops.push(json!({ "op": "delete", "id": id }));
        sys.order(&Value::Array(ops))?;
    }
    Ok(())
}

/// `settleAccess` for a link or unlink at `partyProject`, `role` or `who` of a party: the groups of
/// the roles and projects involved (the party's current ones and, on unlink or relink, the one
/// named at `other`). Naming someone in a role with access, or giving a filled party such a role or
/// project, needs the right to grant at the project (`check_appoint`). A manager party that is not
/// the default replaces the default party.
pub(crate) fn settle_party(
    host: &dyn Host,
    sys: &dyn Host,
    id: &str,
    on: &str,
    end: &str,
    other: &str,
) -> Result<(), String> {
    let view = get_live(sys, id)?;
    let project = view.as_ref().and_then(|v| one_ref(v, "partyProject"));
    let role_id = view.as_ref().and_then(|v| one_ref(v, "role"));
    let who = view.as_ref().and_then(|v| one_ref(v, "who"));
    let role = match &role_id {
        Some(r) => read_role(sys, r)?,
        None => None,
    };
    if on == "link"
        && let (Some(project), Some(role)) = (&project, &role)
    {
        if who.is_some() && role.gives_access() {
            check_appoint(host, sys, project, None, end)?;
        }
        let by_default = view
            .as_ref()
            .and_then(|v| attr(v, PARTY, "byDefault").and_then(Value::as_bool))
            == Some(true);
        if role.key == KEY_MANAGER && !by_default {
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
    for (p, r) in touched {
        if let Some(role) = read_role(sys, &r)? {
            settle_role(sys, &p, &role)?;
        }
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
        settle_role(sys, project, &role)?;
    }
    Ok(())
}

/// Whether the object is an account or a group: only these hold rights.
fn is_carrier(view: &Value) -> bool {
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
) -> Result<(), String> {
    let rows = parties(sys, project)?;
    let manager = module_role(sys, KEY_MANAGER)?;
    let mut roles: Vec<String> = vec![manager.clone()];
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
        let filled = whos(sys, project, &role)?;
        // the deprecated ends count as a party each, where no party names the same
        let legacy = filled
            .iter()
            .filter(|w| !mine.iter().any(|(_, _, pw)| pw.as_ref() == Some(*w)))
            .count();
        let count = mine.len() + legacy;
        if role.gives_access() {
            for (pid, _, who) in &mine {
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
            return Err(error(
                "projects.manager_count",
                "a project has exactly one manager",
                json!({ "project": project, "managers": filled.len(), "parties": count }),
                "change the manager in one order: unlink who of the old manager party, delete it and add the new one",
            ));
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

/// Hook `checkParties` (phase `transaction`, as the module's first carrier): the parties of every
/// project the order created, linked or changed a part of, on the end state.
pub fn check_parties(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let list = params["changed"].as_array().ok_or_else(|| {
        bad_params(
            "changed",
            "transaction hooks are called by the kernel with the changed objects",
        )
    })?;
    let required = required_roles(host)?;
    for c in list {
        if c["deleted"] == true {
            continue;
        }
        let Some(id) = c["id"].as_str() else {
            continue;
        };
        if get_live(host, id)?.is_some() {
            check_project_parties(host, id, &required)?;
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
    if on == "update" && changes("access") && !all_ends(sys.as_ref(), id, "roleParties")?.is_empty()
    {
        return Err(error(
            "projects.role_in_use",
            "the access of a role is fixed once a party has it",
            json!({ "id": id, "key": key }),
            "add a new role with the other access and move the parties to it",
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
