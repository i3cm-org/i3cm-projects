//! Copying a project (`cloneProject`) with the kernel's `clone`: the module's create hooks build
//! the copy's rooms, groups and access, object by object, parent first, as the kernel runs them.

use super::*;

/// `cloneProject`: `project`, optional `name` (else the copy keeps the project's name) and
/// `expectVersions` (the project). The project's manager or an administrator of projects
/// (`projects.not_permitted` otherwise, also on an archived or closed project, where the block or
/// the freeze stops `may`) copies it: the module's account `system` clones it in `projects`, so
/// that the rights to create the parts in the copy's rooms, which the hooks build in the same
/// order, do not hang on the caller. The copy takes the values of the project, its steps with their
/// dependencies and its parties (the same people in the same roles); it is active, without state
/// types, `NeedsRepair`, attachments, folders and the parties named for a folder. The hook
/// `settleAccess` builds its rooms and groups when the copy is created, and each cloned step's
/// rooms and group `lead` and each cloned party's memberships when that part is created (the
/// kernel creates the whole before its parts). Refused for a project an earlier build left in its
/// old form (`projects.not_converted`) and while it carries its finding (`projects.open_finding`;
/// `settleFinding` takes it off). As every write of access, the kernel refuses it for an agent a
/// person invited (`grant.reserved`). Returns `{project, from, room}`.
pub fn clone_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param_str(params, "project")
        .ok_or_else(|| bad_params("project", "give the ID of the project to copy"))?;
    let name = match &params["name"] {
        Value::Null => None,
        Value::String(n) if !n.trim().is_empty() => Some(n.clone()),
        _ => {
            return Err(bad_params(
                "name",
                "give the copy a name, or leave it out to keep the project's name",
            ));
        }
    };
    get_kind(host, id, PROJECT, "project")?;
    let expect = expected(params, &[id])?;
    let boxed = host.system()?;
    let sys = boxed.as_ref();
    if !access::role_or_right(sys, host, id, "write@projects:Project", false)? {
        return Err(error(
            "projects.not_permitted",
            "only the project's manager or an administrator of projects copies it",
            json!({ "id": id, "art": "cloneProject" }),
            "ask the project's manager or an administrator of projects",
        ));
    }
    // the clone writes nothing of the project: its expected version is compared here
    remove::check_versions(host, sys, &expect)?;
    let p = sys.get(id)?;
    if repair::is_finding(&p) {
        return Err(error(
            "projects.open_finding",
            "a project with a finding is not copied: the copy would take the finding over",
            json!({ "id": id }),
            "look at the points of the finding, run settleFinding for the project, then copy it",
        ));
    }
    let legacy = attr_str(&p, PROJECT, "status").is_some_and(|v| !v.is_empty())
        || attr(&p, PROJECT, "removal").is_some()
        || !all_ends(sys, id, "projectManager")?.is_empty()
        || !all_ends(sys, id, "projectMembers")?.is_empty();
    if legacy {
        return Err(error(
            "projects.not_converted",
            "a project an earlier build left in its old form is not copied",
            json!({ "id": id }),
            "copy it once the module has converted it to parties and state types",
        ));
    }
    let c = local("copy", id);
    let mut op = json!({ "op": "clone", "id": id, "ref": c, "room": ROOM_PROJECTS });
    if let Some(n) = name {
        op["types"] = json!({ PROJECT: { "name": n } });
    }
    let out = sys.order(&json!([op]))?;
    let copy = out[c.as_str()]
        .as_str()
        .ok_or("order returned no copy")?
        .to_string();
    let room = get_live(sys, &copy)?.and_then(|v| one_ref(&v, "room"));
    Ok(json!({ "project": copy, "from": id, "room": room }))
}
