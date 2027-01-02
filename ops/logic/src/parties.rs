//! Who takes part in a project, and in which role: the parties of a project (`projects:Party`, part
//! of the project) and the catalog of roles (`projects:RoleKind`, in the room `projects/roles`).
//!
//! The filled parties of a role with access sit on the seats of the project's rooms (`seats`): the
//! manager party on `manager`, every other role with access read or write on `members` (and with
//! access write on `editors` of the room "General"), all of them on `participants` and on the read
//! room's `informed`. A person in two roles sits for both: the widest access wins (in an area
//! room, one seat per person: `editors` or `informed`). A role without
//! access sits nowhere in the project; an area entry may open an area to it (`areas`). Parties
//! named for an area sit in their area only.

use super::access::{GROUP, check_assign_roles, check_assign_roles_at};
use super::areas;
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

/// Whether a filled party of `role` gives access: in the project (the role's own access, the
/// manager always), in the area it is named for (`for_area`), or in one of the project's areas
/// through an entry (`areas::reaches_area`, read only when the first two do not answer). Naming
/// someone in such a party, and taking them out of it, needs the right to assign roles; a filled party
/// of it does not leave its project and is emptied before it is deleted.
pub(crate) fn party_gives_access(
    sys: &dyn Host,
    project: Option<&str>,
    role: &Role,
    for_area: bool,
) -> Result<bool, String> {
    if role.gives_access() || for_area {
        return Ok(true);
    }
    match project {
        Some(p) => Ok(areas::reaches_area(&areas::areas(sys, p)?, &role.id)),
        None => Ok(false),
    }
}

pub(crate) fn read_role(sys: &dyn Host, id: &str) -> Result<Option<Role>, String> {
    // by type, not with `get`: a role's view lists its parties in every project
    let Some(v) = peek(sys, id, ROLE_KIND)? else {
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

/// A party as `(id, role, who)`.
pub(crate) type PartyRow = (String, Option<String>, Option<String>);

/// The live parties of a project, without those named for an area (`split_parties`).
pub(crate) fn parties(sys: &dyn Host, project: &str) -> Result<Vec<PartyRow>, String> {
    Ok(split_parties(sys, project)?.0)
}

/// All parties of the project in one pass: those of the project, and those named for an area.
pub(crate) fn split_parties(
    sys: &dyn Host,
    project: &str,
) -> Result<(Vec<PartyRow>, Vec<areas::AreaParty>), String> {
    let (mut own, mut named) = (vec![], vec![]);
    for id in all_ends(sys, project, "parties")? {
        if let Some(v) = get_live(sys, &id)?
            && of_project(&v, project)
        {
            push_party(&id, &v, &mut own, &mut named)?;
        }
    }
    Ok((own, named))
}

/// Whether a party counts for `project`: it names that project and no other. The project's
/// `parties` lists every party linked to it, also one that names a second project within the
/// open order; such a party counts for neither (its guard refuses the second link, this is the
/// second line).
pub(crate) fn of_project(view: &Value, project: &str) -> bool {
    refs_of(view, "partyProject") == [project]
}

/// The roles a party names, in the order they were linked. One at the end of every order (the
/// kernel checks the cardinality there) and after every operation (`settle_party` refuses a second
/// role); read in full all the same, so that access is never judged by one role of several.
pub(crate) fn roles_of(view: &Value) -> Vec<String> {
    view["references"]["role"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// One party as rows of `split_parties`: one row per role it names (a person in two roles sits
/// for both, the widest access wins), one row without a role where it names none. A party that
/// names two areas is refused (`projects.ambiguous`) rather than read by one of them. Of two `who`
/// the newest counts: linking another `who` hands the party over, and `settleAccess` unlinks the
/// earlier one in the same order (the policy `handover`).
pub(crate) fn push_party(
    id: &str,
    view: &Value,
    own: &mut Vec<PartyRow>,
    named: &mut Vec<areas::AreaParty>,
) -> Result<(), String> {
    let who = refs_of(view, "who").pop();
    let area = sole_ref(view, "area")?;
    let mut roles: Vec<Option<String>> = roles_of(view).into_iter().map(Some).collect();
    if roles.is_empty() {
        roles.push(None);
    }
    for role in roles {
        match &area {
            None => own.push((id.to_string(), role, who.clone())),
            Some(f) => named.push((id.to_string(), role, who.clone(), f.clone())),
        }
    }
    Ok(())
}

/// Whether a filled party with these roles gives access (`party_gives_access` for any of them).
fn any_gives_access(
    sys: &dyn Host,
    project: Option<&str>,
    roles: &[String],
    for_area: bool,
) -> Result<bool, String> {
    for r in roles {
        if let Some(role) = read_role(sys, r)?
            && party_gives_access(sys, project, &role, for_area)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Who fills `role` in the project: the `who` of its filled parties of that role, each once.
pub(crate) fn whos(sys: &dyn Host, project: &str, role: &Role) -> Result<Vec<String>, String> {
    Ok(whos_of(role, &parties(sys, project)?))
}

/// `whos` from the parties of the project read already.
fn whos_of(role: &Role, rows: &[PartyRow]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for (_, r, who) in rows {
        if r.as_deref() == Some(role.id.as_str())
            && let Some(w) = who
            && !out.contains(w)
        {
            out.push(w.clone());
        }
    }
    out
}

/// Who manages the project: the manager parties.
pub(crate) fn manager_whos(sys: &dyn Host, project: &str) -> Result<Vec<String>, String> {
    match find_role(sys, KEY_MANAGER)?
        .map(|id| read_role(sys, &id))
        .transpose()?
        .flatten()
    {
        Some(role) => whos(sys, project, &role),
        None => Ok(vec![]),
    }
}

/// A link or unlink at a party that a hook runs after: `check_assign_roles_at` reads the parties as
/// they were before it.
#[derive(Clone, Copy)]
pub(crate) struct Change<'a> {
    pub party: &'a str,
    pub on: &'a str,
    pub end: &'a str,
    pub other: &'a str,
    /// An unlink that a `link` with `replace: true` made: its `after` hook runs once the new link
    /// is in place, so before it the end held `other` alone.
    pub replace: bool,
}

/// Who manages the project for the check of who may assign roles, from its parties in the manager role
/// as they were before `change`: `(filled, whos)`. `filled` is read loosely: whether any party the
/// project lists in the manager role names anyone, also one that names a second project, a second
/// role or an area. `whos` is read strictly: the `who` of each manager party that names this
/// project alone, the manager role alone, no area and one `who`. A party in an ambiguous state
/// thus keeps the project from counting as without a manager, and gives nobody the right.
pub(crate) fn manager_authority(
    sys: &dyn Host,
    project: &str,
    change: Option<Change<'_>>,
) -> Result<(bool, Vec<String>), String> {
    let Some(manager) = find_role(sys, KEY_MANAGER)? else {
        return Ok((false, vec![]));
    };
    let mut ids = access::linking(sys, project, "parties", &manager, "roleParties")?;
    if let Some(c) = change
        && !ids.iter().any(|x| x == c.party)
    {
        ids.push(c.party.to_string());
    }
    let (mut filled, mut whos) = (false, vec![]);
    for id in ids {
        let Some(v) = get_live(sys, &id)? else {
            continue;
        };
        let mut projects = refs_of(&v, "partyProject");
        let mut roles = refs_of(&v, "role");
        let mut who = refs_of(&v, "who");
        let mut area = refs_of(&v, "area");
        if let Some(c) = change
            && c.party == id
        {
            let list = match c.end {
                "partyProject" => Some(&mut projects),
                "role" => Some(&mut roles),
                "who" => Some(&mut who),
                "area" => Some(&mut area),
                _ => None,
            };
            if let Some(l) = list {
                if c.on == "unlink" && c.replace {
                    *l = vec![c.other.to_string()];
                } else if c.on == "link" {
                    if let Some(i) = l.iter().position(|x| x == c.other) {
                        l.remove(i);
                    }
                } else if c.on == "unlink" && !l.iter().any(|x| x == c.other) {
                    l.push(c.other.to_string());
                }
            }
        }
        if !projects.iter().any(|p| p == project) || !roles.contains(&manager) || who.is_empty() {
            continue;
        }
        filled = true;
        if projects.len() == 1
            && roles.len() == 1
            && area.is_empty()
            && who.len() == 1
            && !whos.contains(&who[0])
        {
            whos.push(who[0].clone());
        }
    }
    Ok((filled, whos))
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

/// A manager named at the project other than through a default party (`keep`) replaces the default
/// party: its `who` is unlinked first, then it is deleted. Deleting the default party empties the
/// seat `manager`, so the caller needs the right to assign roles (`check_assign_roles`), checked once a
/// default party is found and before it goes, whether or not the new party names anyone yet: an
/// empty seat would let anyone name the next manager.
pub(crate) fn replace_default(
    host: &dyn Host,
    sys: &dyn Host,
    project: &str,
    manager: &str,
    keep: Option<&str>,
) -> Result<(), String> {
    let mut checked = false;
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
        if !checked {
            check_assign_roles(host, sys, project, None, "role")?;
            checked = true;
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
/// seats its `who` as its role gives, as linking `who` does; a copy of the party alone (`lone`,
/// in its source's project) needs the right to add a party there (`may_join`). A party named for an area is
/// not copied (areas are not cloned, so it would name the source's area): it is emptied and
/// deleted in the same order.
pub(crate) fn settle_cloned_party(
    host: &dyn Host,
    sys: &dyn Host,
    id: &str,
    lone: bool,
) -> Result<(), String> {
    let Some(v) = get_live(sys, id)? else {
        return Ok(());
    };
    let who = sole_ref(&v, "who")?;
    if sole_ref(&v, "area")?.is_some() {
        let mut ops = vec![];
        if let Some(w) = &who {
            ops.push(json!({ "op": "unlink", "id": id, "end": "who", "target": w }));
        }
        ops.extend(super::repair::task_off(sys, id)?);
        ops.push(json!({ "op": "delete", "id": id }));
        sys.order(&Value::Array(ops))?;
        return Ok(());
    }
    let project = sole_ref(&v, "partyProject")?;
    // a copy of the party alone carries its project over without a link event: the rules of
    // that link here (a party copied with its project lands in the copy, checked as a whole)
    if lone && let Some(p) = &project {
        may_join(host, sys, p)?;
    }
    if let Some(p) = &project
        && let Some(room) = one_end(sys, p, "room")?
    {
        super::access::lie_only_in(sys, id, &room)?;
    }
    match (who, project) {
        (Some(w), _) => settle_party(host, sys, id, "link", "who", &w, false),
        (None, Some(p)) => settle_party(host, sys, id, "link", "partyProject", &p, false),
        _ => Ok(()),
    }
}

/// `settleAccess` for a link or unlink at `partyProject`, `role` or `who` of a party: the seats of
/// the projects involved (the party's current one and, on unlink or relink, the one named at
/// `other`). A party has one role: linking a role while another one is still linked is refused
/// (`projects.one_role`); unlink the old role first, in the same order. Naming someone in a role
/// with access, giving a filled party a role or a project, and taking someone out of such a role
/// (unlinking `who`, unlinking the role) need the right to grant at the project
/// (`check_assign_roles`) whenever a role the party had before or has after the change gives access
/// (in the project or in an area), checked on the seats as they were before this change. Access is
/// read from every role the party names, never from the first one only. A party names one `who`:
/// a change is an unlink and a link, or a link with `replace: true` (`handOverProject`), whose
/// ended link (`replace`: an unlink event of such a link, which runs after the new link is in
/// place) is judged on the party as it was before the link. Where a kernel still lets a second
/// `who` be linked beside the first, that link replaces it, the module's account unlinking the
/// earlier one once the check passed. A manager party that is not the default replaces the
/// default party.
pub(crate) fn settle_party(
    host: &dyn Host,
    sys: &dyn Host,
    id: &str,
    on: &str,
    end: &str,
    other: &str,
    replace: bool,
) -> Result<(), String> {
    let mut view = get_live(sys, id)?;
    let role_ids = view.as_ref().map(roles_of).unwrap_or_default();
    // one role per party, after every operation: a second role linked beside the first one would
    // let the party be judged by either of them until the first is unlinked
    if on == "link" && end == "role" && role_ids.len() > 1 {
        return Err(error(
            "projects.one_role",
            "a party has one role",
            json!({ "id": id, "roles": role_ids }),
            "unlink the party's role first, in the same order, then link the new one",
        ));
    }
    let project = match &view {
        Some(v) => sole_ref(v, "partyProject")?,
        None => None,
    };
    let change = Change {
        party: id,
        on,
        end,
        other,
        replace: on == "unlink" && replace,
    };
    let mut roles: Vec<Role> = vec![];
    for r in &role_ids {
        if let Some(x) = read_role(sys, r)? {
            roles.push(x);
        }
    }
    let manager_role = roles.iter().find(|r| r.key == KEY_MANAGER).cloned();
    let for_area = match &view {
        Some(v) => sole_ref(v, "area")?.is_some(),
        None => false,
    };
    // the project the party's access is read in: its own, or the one it was just unlinked from
    let scope = project
        .clone()
        .or_else(|| (on == "unlink" && end == "partyProject").then(|| other.to_string()));
    let mut gives_access = false;
    for r in &roles {
        if party_gives_access(sys, scope.as_deref(), r, for_area)? {
            gives_access = true;
            break;
        }
    }
    // Taking someone out of a role with access ends a seating just as naming someone starts one:
    // unlinking `who` of a party of such a role, or changing the role of a filled party where a
    // role before or after gives access, needs the right to assign roles as well. Checked first, on the
    // seats as the order found them: the seats follow only below, so a seat `manager` this very
    // change empties does not let the caller through as an empty seat would.
    let mut assigned = false;
    if let Some(p) = &scope
        && view.is_some()
        && changes_access(
            sys,
            view.as_ref(),
            p,
            on,
            end,
            other,
            gives_access,
            for_area,
        )?
    {
        check_assign_roles_at(host, sys, p, None, end, Some(change))?;
        assigned = true;
    }
    if on == "link" && end == "who" && view.is_some() {
        let earlier: Vec<String> = all_ends(sys, id, "who")?
            .into_iter()
            .filter(|w| w != other)
            .collect();
        if !earlier.is_empty() {
            // the check first, while the caller still is who it was
            if let (Some(project), true, false) = (&project, gives_access, assigned) {
                check_assign_roles_at(host, sys, project, None, end, Some(change))?;
            }
            assigned = true;
            let ops: Vec<Value> = earlier
                .iter()
                .map(|w| json!({ "op": "unlink", "id": id, "end": "who", "target": w }))
                .collect();
            sys.order(&Value::Array(ops))?;
            view = get_live(sys, id)?;
        }
    }
    let who = match &view {
        Some(v) => sole_ref(v, "who")?,
        None => None,
    };
    if on == "link"
        && let Some(project) = &project
        && !roles.is_empty()
    {
        if who.is_some() && gives_access && !assigned {
            check_assign_roles_at(host, sys, project, None, end, Some(change))?;
        }
        let by_default = view
            .as_ref()
            .and_then(|v| attr(v, PARTY, "byDefault").and_then(Value::as_bool))
            == Some(true);
        if let Some(m) = &manager_role
            && !by_default
            && !for_area
        {
            replace_default(host, sys, project, &m.id, Some(id))?;
        }
    }
    // the projects whose seats change: the party's and, on unlink or relink, the earlier one
    let mut projects: Vec<String> = project.iter().cloned().collect();
    if end == "partyProject" && !projects.contains(&other.to_string()) {
        projects.push(other.to_string());
    }
    // a party that names nobody seats nobody: linking it to a project or a role changes no seat
    // (its `who`, linked later, settles it)
    if on == "link" && end != "who" && who.is_none() && !for_area {
        return Ok(());
    }
    // a change at `who` alone: only that account's or group's seats change, and the one the party
    // named before a relink. An unlink where the party names another already (a link with
    // `replace`, as a hand-over makes) is followed in the same order by the seats of whom it names
    // now (its link event): that settle bounds its area seats by its own clock and leaves the rest
    // to the repair queue, so this one keeps no time back for it
    if end == "who" {
        for p in &projects {
            if on == "link" {
                // the one linked only gains access: where the queue still has seats of the
                // project to settle, it seats this one's areas as well
                seats::settle_project_grow(sys, p, other)?;
            } else {
                seats::settle_project_after(sys, p, Some(other))?;
            }
            if on == "link"
                && let Some(w) = &who
                && w != other
            {
                seats::settle_project(sys, p, Some(w))?;
            }
        }
        return Ok(());
    }
    // a change at `role` or `partyProject`: whom the party names, in every project involved. A
    // party linked to its project only adds to the access of whom it names (a role linked may
    // replace another and take access away: settled in full)
    for p in &projects {
        match &who {
            Some(w) if on == "link" && end == "partyProject" => {
                seats::settle_project_grow(sys, p, w)?
            }
            Some(w) => seats::settle_project(sys, p, Some(w))?,
            None => seats::settle_project(sys, p, None)?,
        }
    }
    Ok(())
}

/// Whether a link or unlink at a party (`view`, read after it) changes who has access through it,
/// so that it needs the right to assign roles (`gives_access` and `for_area` for the party as it is now,
/// with every role it names, access read as `party_gives_access` in `project`): `who` unlinked from
/// a party of such a role; a role linked to or unlinked from a filled party where a role it had
/// before or has after gives access; a filled party of such a role unlinked from its project
/// (`guardParty` refuses that before, this is the second line). Linking `who` is checked where it
/// names someone.
#[allow(clippy::too_many_arguments)]
fn changes_access(
    sys: &dyn Host,
    view: Option<&Value>,
    project: &str,
    on: &str,
    end: &str,
    other: &str,
    gives_access: bool,
    for_area: bool,
) -> Result<bool, String> {
    let filled = view.is_some_and(|v| !refs_of(v, "who").is_empty());
    match (on, end) {
        ("unlink", "who") => Ok(gives_access),
        ("unlink", "partyProject") if filled => Ok(gives_access),
        // after the link the party names the new role (and any other one): `gives_access` covers
        // both the roles before and after
        ("link", "role") if filled => Ok(gives_access),
        // the unlinked role, and the roles left
        ("unlink", "role") if filled => {
            if gives_access {
                return Ok(true);
            }
            match read_role(sys, other)? {
                Some(x) => party_gives_access(sys, Some(project), &x, for_area),
                None => Ok(false),
            }
        }
        _ => Ok(false),
    }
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
    let all_areas = areas::areas(sys, project)?;
    let (rows, named) = match only {
        None => split_parties(sys, project)?,
        Some(changed) => touched_parties(sys, project, required, changed)?,
    };
    areas::check_area_parties(sys, project, &all_areas, named)?;
    // a transaction hook only reads: without the role in the catalog (a tenant that has not run
    // the module's setup since) no project has a manager party, and none is checked
    let Some(manager) = find_role(sys, KEY_MANAGER)? else {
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
        let filled = whos_of(&role, &rows);
        let count = mine.len();
        if role.gives_access() || areas::reaches_area(&all_areas, &r) {
            for (pid, _, who) in &mine {
                if only.is_some_and(|o| !o.contains(pid)) {
                    continue;
                }
                if let Some(w) = who
                    && !carrier(sys, w)?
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
        if r == manager {
            for (pid, _, who) in &mine {
                if only.is_some_and(|o| !o.contains(pid)) {
                    continue;
                }
                if let Some(w) = who {
                    refuse_deactivated_manager(sys, project, w)?;
                }
            }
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
) -> Result<(Vec<PartyRow>, Vec<areas::AreaParty>), String> {
    let (mut own, mut named): (Vec<PartyRow>, Vec<areas::AreaParty>) = (vec![], vec![]);
    let mut seen: Vec<String> = vec![];
    let mut add =
        |id: &str, v: &Value, own: &mut Vec<PartyRow>, named: &mut Vec<_>| -> Result<(), String> {
            if seen.iter().any(|x| x == id) {
                return Ok(());
            }
            seen.push(id.to_string());
            push_party(id, v, own, named)
        };
    let mut roles: Vec<String> = required.to_vec();
    if let Some(m) = find_role(sys, KEY_MANAGER)? {
        roles.push(m);
    }
    for id in changed {
        if let Some(v) = get_live(sys, id)?
            && of_project(&v, project)
        {
            for r in roles_of(&v) {
                if !roles.contains(&r) && read_role(sys, &r)?.is_some_and(|x| x.one) {
                    roles.push(r);
                }
            }
            add(id, &v, &mut own, &mut named)?;
        }
    }
    for r in &roles {
        for id in access::linking(sys, project, "parties", r, "roleParties")? {
            if let Some(v) = get_live(sys, &id)?
                && of_project(&v, project)
            {
                add(&id, &v, &mut own, &mut named)?;
            }
        }
    }
    Ok((own, named))
}

/// Refuses a deactivated account as the project's manager unless it holds the seat `manager` of
/// the project room already (it was deactivated after it became the manager): the module seats a
/// deactivated account nowhere new (`seats::skip_inactive`), so the project would be left without
/// a holder of `manager`. The same refusal as the kernel's `seat` for such an account
/// (`seat.holder_invalid`, `reason: deactivated`, 400), which `setStepLead` meets.
pub(crate) fn refuse_deactivated_manager(
    sys: &dyn Host,
    project: &str,
    who: &str,
) -> Result<(), String> {
    if !bare(sys, who)?.is_some_and(|v| deactivated(&v)) {
        return Ok(());
    }
    let room = get_live(sys, project)?.and_then(|p| one_ref(&p, "room"));
    if let Some(room) = room
        && seats::holders(sys, &room, seats::SEAT_MANAGER)?
            .iter()
            .any(|h| h == who)
    {
        return Ok(());
    }
    Err(deactivated_manager(project, who))
}

/// The refusal of `refuse_deactivated_manager`.
fn deactivated_manager(project: &str, who: &str) -> String {
    error(
        "seat.holder_invalid",
        "a deactivated account cannot become the project's manager",
        json!({ "holder": who, "reason": "deactivated", "project": project }),
        "switch the account on first, or name another account or group",
    )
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
    // each project with whether it is checked in full: a project created, an area changed. A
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
            PARTY => match get_live(host, id)? {
                Some(v) => sole_ref(&v, "partyProject")?,
                None => None,
            },
            areas::AREA => areas::project_of_area(host, id)?,
            areas::AREA_ACCESS => match get_live(host, id)? {
                Some(v) => match sole_ref(&v, "accessArea")? {
                    Some(f) => areas::project_of_area(host, &f)?,
                    None => None,
                },
                None => None,
            },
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
    // a value may stand under another type key of the operation (`op_value`)
    let changes = |k: &str| -> Result<bool, String> {
        Ok(op_value(params, ROLE_KIND, k, &[TASK])?
            .is_some_and(|n| Some(n) != attr(&v, ROLE_KIND, k).or(Some(&Value::Null))))
    };
    let mut changed = false;
    for k in ["key", "access", "cardinality", "minimum"] {
        changed = changes(k)? || changed;
    }
    if ours && !carrier && (on == "delete" || changed) {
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
    if on == "update" && changes("access")? && in_use {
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

/// Hook `guardParty` (phase `before`, a link or unlink at `partyProject` of a party, a link at its
/// `role` or `area`, or its update), in the writer's identity, read as the module's account.
///
/// The ends first, whatever else the party names: `partyProject` is set once (a second project
/// and every unlink but the module's are refused, `projects.end_set`; a party that names someone
/// in a role with access answers `projects.party_filled`, as before); `role` and `area` name one
/// target (`projects.one_role`, `projects.end_taken`): unlink the old one first, in the same
/// order, or link the new one with `replace: true` (the change is a role assignment where it touches
/// access, checked by `settleAccess` for the ended link and the new one). Linking a party to its
/// first project needs write on that project (`write@projects:Project`) or the right to assign roles
/// there (`check_assign_roles`): a party created in one's own room is not attached to a project one
/// only reads. The new party of a create with `sameWholeAs` or of a clone (the hook parameter
/// `new`) is judged without links; a link at another party the module's account does not read is
/// refused (`projects.not_permitted`, `params.art: "link"`).
///
/// On an update it guards the default mark: `byDefault` set on a party (a manager party marked so
/// is replaced, and so emptied, by the next manager party added to the project) needs the module's
/// account or the right to assign roles at the party's project (`check_assign_roles`); a party of no project
/// is marked by the module's account only. Clearing the mark is free.
pub fn guard_party(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let sys = host.system()?;
    let sys = sys.as_ref();
    let on = params["on"].as_str().unwrap_or("");
    let end = params["end"].as_str().unwrap_or("");
    let replace = replacing(params);
    // nobody is named for an area `removeArea` takes apart, also not a new party of a create
    if on == "link"
        && end == "area"
        && let Some(a) = param_str(params, "other")
    {
        areas::refuse_removing(sys, a)?;
    }
    // the new party of a create with `sameWholeAs` or of a clone (the kernel runs the link hooks
    // of those links before the object is made, naming it in `new`): judged as a party without
    // links, from the other end (`may_join` for its project). A link at any other party the
    // module's account does not read is refused; anything else on a gone object passes
    let v = match get_live(sys, id)? {
        Some(v) => v,
        None if on == "link" && new_end(params) == Some("id") => json!({}),
        None if on == "link" => return Err(unseen_link(id, end)),
        None => return Ok(json!({})),
    };
    if on == "update" {
        let marks = op_value(params, PARTY, "byDefault", &[TASK])? == Some(&json!(true))
            && attr(&v, PARTY, "byDefault").and_then(Value::as_bool) != Some(true);
        if !marks || host.me() == sys.me() {
            return Ok(json!({}));
        }
        return match sole_ref(&v, "partyProject")? {
            Some(p) => {
                check_assign_roles(host, sys, &p, None, "byDefault")?;
                Ok(json!({}))
            }
            None => Err(error(
                "projects.not_permitted",
                "only the module marks a party as the default manager",
                json!({ "id": id, "art": "assignRoles", "end": "byDefault" }),
                "leave byDefault out; the module sets it on the creator's manager party",
            )),
        };
    }
    // a link with `replace` ends the current role in the same step (its unlink settles as an
    // explicit one)
    if (on, end) == ("link", "role") && !replace {
        let roles = roles_of(&v);
        if !roles.is_empty() {
            return Err(error(
                "projects.one_role",
                "a party has one role",
                json!({ "id": id, "roles": roles }),
                "unlink the party's role first, in the same order, then link the new one",
            ));
        }
    }
    if end == "partyProject" && !refs_of(&v, "partyProject").is_empty() {
        // a filled party of a role with access, as before: unlink `who` first (and then the
        // party still stays in its project, below)
        if let Some(who) = refs_of(&v, "who").first() {
            let project = refs_of(&v, "partyProject").first().cloned();
            let for_area = !refs_of(&v, "area").is_empty();
            if any_gives_access(sys, project.as_deref(), &roles_of(&v), for_area)? {
                return Err(error(
                    "projects.party_filled",
                    "a party that gives access stays in its project",
                    json!({ "id": id, "who": who }),
                    "unlink who of the party first, in the same order, or add a new party in the other project",
                ));
            }
        }
    }
    super::ends::check(host, sys, PARTY, on, end, id, replace)?;
    // a project that a copy makes in the same step as the party (`new` names it) is the caller's
    // own copy, whose create the kernel checks. Only one that does not exist yet: a project the
    // module's account reads is no new one, whatever `new` says, and is judged as any other
    if (on, end) == ("link", "partyProject") {
        let project = param_str(params, "other")
            .ok_or_else(|| bad_params("other", "hooks on links are called with the other end"))?;
        if new_end(params) != Some("other") || get_live(sys, project)?.is_some() {
            may_join(host, sys, project)?;
        }
    }
    Ok(json!({}))
}

/// Whether the writer may add a party to `project`: the module's account, whoever writes the
/// project (`write@projects:Project`: its manager, an administrator of projects) or may assign roles
/// there (`check_assign_roles`). Asked for every way a party comes to a project: a link at
/// `partyProject` (`guardParty`), a create into the project's parties (`sameWholeAs`, which the
/// kernel links without a link event) and a copy (`settleAccess` on the create).
pub(crate) fn may_join(host: &dyn Host, sys: &dyn Host, project: &str) -> Result<(), String> {
    if host.me() == sys.me()
        || host.may(project, &format!("write@{PROJECT}"))?
        || check_assign_roles(host, sys, project, None, "partyProject").is_ok()
    {
        return Ok(());
    }
    Err(error(
        "projects.not_permitted",
        "only who writes the project or may assign roles there adds a party to it",
        json!({ "id": project, "art": "write", "end": "partyProject" }),
        "ask the project's manager to add the party",
    ))
}

/// A party created marked `byDefault` (other than as a copy): as for an update that marks it
/// (`guardParty`), only the module's account or whoever may assign roles at the party's project; a
/// party of no project is not created marked (`projects.not_permitted`).
pub(crate) fn check_new_default(host: &dyn Host, sys: &dyn Host, id: &str) -> Result<(), String> {
    if host.me() == sys.me() {
        return Ok(());
    }
    let Some(v) = get_live(sys, id)? else {
        return Ok(());
    };
    if attr(&v, PARTY, "byDefault").and_then(Value::as_bool) != Some(true) {
        return Ok(());
    }
    match sole_ref(&v, "partyProject")? {
        Some(p) => check_assign_roles(host, sys, &p, None, "byDefault"),
        None => Err(error(
            "projects.not_permitted",
            "only the module marks a party as the default manager",
            json!({ "id": id, "art": "assignRoles", "end": "byDefault" }),
            "leave byDefault out; the module sets it on the creator's manager party",
        )),
    }
}

/// `settleAccess` for a party created other than as a copy. A plain create links nothing, but a
/// create with `sameWholeAs` makes the party a part of the model's project inside the create,
/// and the kernel runs no link hook for that: the rules of linking `partyProject` run here (one
/// project, `may_join`), and the party is settled as after that link.
pub(crate) fn settle_new_party(host: &dyn Host, sys: &dyn Host, id: &str) -> Result<(), String> {
    let Some(v) = get_live(sys, id)? else {
        return Ok(());
    };
    let Some(project) = sole_ref(&v, "partyProject")? else {
        return Ok(());
    };
    may_join(host, sys, &project)?;
    settle_party(host, sys, id, "link", "partyProject", &project, false)
}

/// Part of hook `guardDelete`: a party that still names someone in a role with access
/// (`party_gives_access`) is not deleted directly; unlinking `who` first ends the membership
/// (`projects.party_filled`).
pub(crate) fn guard_party_delete(sys: &dyn Host, id: &str) -> Result<(), String> {
    let Some(v) = get_live(sys, id)? else {
        return Ok(());
    };
    let Some(who) = refs_of(&v, "who").first().cloned() else {
        return Ok(());
    };
    // every project and area it names: a party in an ambiguous state is judged by all of them
    let for_area = !refs_of(&v, "area").is_empty();
    let mut access = false;
    for project in refs_of(&v, "partyProject")
        .into_iter()
        .map(Some)
        .chain(std::iter::once(None))
    {
        if any_gives_access(sys, project.as_deref(), &roles_of(&v), for_area)? {
            access = true;
            break;
        }
    }
    if access {
        return Err(error(
            "projects.party_filled",
            "a party that gives access is emptied before it is deleted",
            json!({ "id": id, "who": who }),
            "unlink who of the party first, in the same order; that ends the access",
        ));
    }
    Ok(())
}

/// `removeParty`: `party`, optional `expectVersions` (the party only). Takes a party out of its
/// project in one order in the caller's identity, as the caller may directly: its `who` unlinked
/// (which ends the seats it gives, hook `settleAccess`), then the party deleted. The hooks check it
/// as any such write (who may change the roles, `settleAccess`; the rules of the roles,
/// `checkParties`). On a completed project, whose protection keeps every seat as it is, the clerk
/// checks that the caller manages the project or administers projects (the profiles with `delete`
/// on parties) and writes the same change itself, in one order that lifts the protection first and
/// sets it again last (`within_lifted`). A closed project is frozen (`projects.closed`). Returns `{party,
/// project}`.
pub fn remove_party(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param_str(params, "party")
        .ok_or_else(|| bad_params("party", "give the ID of the party"))?;
    let party = get_kind(host, id, PARTY, "party")?;
    let project = one_ref(&party, "partyProject").ok_or_else(|| {
        bad_params(
            "party",
            "the party belongs to no project you can read; delete it directly",
        )
    })?;
    let view = peek_kind(host, &project, PROJECT, "party")?;
    state::refuse_closed(&project, &view)?;
    let expect = expected(params, &[id])?;
    let clerk = host.clerk()?;
    let sys = clerk.as_ref();
    let completed = state::archived(&view) && state::protected_by(&view).is_some();
    if completed && !access::role_or_right(sys, host, &project, &format!("delete@{PARTY}"), false)?
    {
        return Err(error(
            "projects.not_permitted",
            "only the project's manager or an administrator of projects takes a party out of a completed project",
            json!({ "id": id, "art": "delete" }),
            "ask the project's manager or an administrator of projects",
        ));
    }
    let mut ops = vec![];
    for w in all_ends(host, id, "who")? {
        ops.push(json!({ "op": "unlink", "id": id, "end": "who", "target": w }));
    }
    ops.push(json!({ "op": "delete", "id": id }));
    let own = if completed {
        state::own_protection(sys, &project, &view)?
    } else {
        None
    };
    if own.is_some() {
        within_lifted(sys, &project, ops, expect)?;
    } else {
        host.order(&with_versions(Value::Array(ops), expect))?;
    }
    Ok(json!({ "party": id, "project": project }))
}

/// Writes `ops` on the completed project `project` as the clerk `sys`, in one order that lifts the
/// module's protection of the project's rooms first and sets it again last. The kernel lifts a
/// protection only for the handle that lifted it (each order starts from its handle's protection),
/// so the change goes in the order that lifts it: a later order of the caller would still meet the
/// protection. The hooks take the clerk's change of parties as checked (`check_assign_roles`).
fn within_lifted(
    sys: &dyn Host,
    project: &str,
    ops: Vec<Value>,
    expect: Option<Map<String, Value>>,
) -> Result<Value, String> {
    let rooms = state::completion_rooms(sys, project)?;
    let mut all = state::unprotect_ops(&rooms);
    all.extend(ops);
    all.extend(state::protect_ops(&rooms));
    sys.order(&with_versions(Value::Array(all), expect))
}

/// `handOverProject`: `project`, `to` (an account or group the caller reads), optional
/// `expectVersions` (the project only). The project's manager or an administrator of projects
/// hands the project over, in one order and in its own identity, as it may directly: the manager
/// party names `to` instead (a link of `who` with `replace: true`, which ends the earlier one in
/// the same step, so the party and its history stay), or gets created where the project has none. The default mark of the party ends. The hooks
/// check it as any such write (who may name the manager, `settleAccess`; exactly one manager,
/// `checkParties`) and hand the seat `manager` on. The module's carrier `projects:clerk` reads (the catalog of roles and
/// the parties, which the caller may not read in full). On a completed project, whose protection
/// keeps every seat as it is and answers `may` with `false` to everyone, the clerk checks that the
/// caller manages the project or administers projects and writes the same change itself, in one
/// order that lifts the protection first and sets it again last (`within_lifted`). Returns `{project, manager, party}`,
/// with `pending: true` where the earlier manager's seats are more than one order unseats (a
/// project of 68 areas or more): the rest of their area seats go in the next run of the repair
/// queue (`seats::settle_project`).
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
    if !reads(host, to)? {
        return Err(bad_params("to", "name an account or group you can read"));
    }
    let clerk = host.clerk()?;
    let sys = clerk.as_ref();
    let completed = state::archived(&view) && state::protected_by(&view).is_some();
    let allowed = if completed {
        access::role_or_right(sys, host, project, &format!("write@{PROJECT}"), false)?
    } else {
        host.may(project, &format!("write@{PROJECT}"))?
    };
    if !allowed {
        return Err(error(
            "projects.not_permitted",
            "only the project's manager or an administrator of projects hands it over",
            json!({ "id": project, "art": "handOver" }),
            "ask the project's manager or an administrator of projects",
        ));
    }
    if !carrier(sys, to)? {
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
    // until the call ends, also after its own `who` goes. The next manager replaces the earlier
    // one with a link with `replace: true` (the kernel checks the maximum of an end at each link):
    // the earlier `who` ends in the same step, its unlink checked as a role assignment with the
    // manager party as it was, then the link names the next manager, before the end state's
    // manager rule.
    let mut pending = false;
    let current = parties(sys, project)?
        .into_iter()
        .find(|(_, r, _)| r.as_deref() == Some(role.as_str()));
    // a deactivated account takes no seat (`seats::skip_inactive`): the project would be left
    // without a holder of `manager`. The hook `checkParties` refuses the same for a direct relink
    if current.as_ref().and_then(|(_, _, w)| w.as_deref()) != Some(to)
        && bare(sys, to)?.is_some_and(|v| deactivated(&v))
    {
        return Err(deactivated_manager(project, to));
    }
    let party = match current {
        Some((id, _, who)) => {
            // the earlier manager holds the project room's `manager` and `participants`, the read
            // room's `informed` and `manager` of every area room: past what one order takes beside
            // the next manager's seats, the hook leaves the rest of the area seats to the repair
            // queue (`seats::settle_project`); the answer says so where it did
            pending = who.as_deref().is_some_and(|w| w != to);
            ops.push(
                json!({ "op": "update", "id": id, "types": { PARTY: { "byDefault": null } } }),
            );
            if who.as_deref() != Some(to) {
                ops.push(json!({ "op": "link", "reference": "projects:Party.who", "from": id, "to": to, "replace": true }));
            }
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
            ops.push(
                json!({ "op": "link", "reference": "projects:Party.who", "from": x, "to": to }),
            );
            x
        }
    };
    // seats do not change under the protection: the clerk writes the change in the order that
    // lifts it and sets it again
    let own = if completed {
        state::own_protection(sys, project, &view)?
    } else {
        None
    };
    let out = if own.is_some() {
        within_lifted(sys, project, ops, expect)?
    } else {
        host.order(&with_versions(Value::Array(ops), expect))?
    };
    let party = out[party.as_str()]
        .as_str()
        .map(String::from)
        .unwrap_or(party);
    let mut answer = json!({ "project": project, "manager": to, "party": party });
    if pending
        && sys
            .get(project)
            .is_ok_and(|v| super::repair::seats_queued(&v))
    {
        answer["pending"] = json!(true);
    }
    Ok(answer)
}
