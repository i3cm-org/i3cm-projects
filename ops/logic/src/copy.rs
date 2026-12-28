//! Copying a project (`cloneProject`) with the kernel's `clone`. The kernel creates every object of
//! the clone in the rooms of the operation (`projects`), parent first, each with its create hooks;
//! the module's hooks build the copy's rooms, groups and access and move each part into the copy's
//! project room.

use super::*;

/// `cloneProject`: `project`, optional `name` (else the copy keeps the project's name) and
/// `expectVersions` (the project). The project's manager or an administrator of projects
/// (`projects.not_permitted` otherwise, also on an archived or closed project, where the block or
/// the freeze stops `may`) who may also create a project in `projects` (the profile `planner` or
/// `admin`; copying creates a project) copies it. The module's account `system` clones it in
/// `projects`: the kernel creates every object of the clone there, which needs `create` on each of
/// its types in `projects`, and the hooks move the parts into the copy's project room, which needs
/// `place` and `remove`; the caller's profiles hold neither for steps and parties. So the clone
/// also takes over values the caller could not read; the caller reads the copy no further than its
/// roles reach. The copy takes the values of the project, its steps with their
/// dependencies, its parties (the same people in the same roles) and its project folder with the
/// folders in it, without what they file (`items` is `@noClone`) and without their `defaultArea`;
/// it is active, without state types, `NeedsRepair`, attachments, areas and the parties named for
/// an area. The hook
/// `settleAccess` builds its rooms and groups when the copy is created, and each cloned step's
/// rooms and group `lead` and each cloned party's memberships when that part is created (the
/// kernel creates the whole before its parts). Refused for a project an earlier build left in its
/// old form (`projects.not_converted`), while it carries its finding (`projects.open_finding`;
/// `settleFinding` takes it off) and while a step has subtasks (`projects.clone_has_subtasks`:
/// the clone could take them along; `tasks` refuses new ones under a step's task from 0.8.0-alpha.1
/// on, so only older ones reach it). Tasks are not copied: from `tasks` 0.8.0-alpha.4 on
/// `tasks:Task` is `@noClone`; with an older one a task the clone took over refuses the copy
/// (`projects.clone_refused`, `tasks:Task`), and so does a type of another module the kernel
/// refuses to clone (see `refused_clone`). As every write of
/// access, the kernel refuses it for an agent a person invited (`grant.reserved`). Returns
/// `{project, from, room}`.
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
    let top = need_module_room(sys, ROOM_PROJECTS)?;
    if !host.may(&top, &format!("create@{PROJECT}"))? {
        return Err(error(
            "projects.not_permitted",
            "copying creates a project: it needs the right to create projects",
            json!({ "id": id, "art": format!("create@{PROJECT}") }),
            "ask an administrator of projects for the profile planner, or to copy the project",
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
    // the clone takes the subtasks of a task at a part along, at every level, into `projects`;
    // only an object that carries a task has the end (`reference.unknown_end` otherwise)
    for x in clone_parts(sys, id)? {
        let carries_task = get_live(sys, &x)?.is_some_and(|v| carries(&v, TASK));
        if carries_task && !all_ends(sys, &x, "subtasks")?.is_empty() {
            return Err(error(
                "projects.clone_has_subtasks",
                "a part whose task has subtasks is not copied: the copy would take the subtasks along",
                json!({ "id": x, "project": id }),
                "finish or detach the subtasks of the task, then copy the project",
            ));
        }
    }
    let c = local("copy", id);
    let mut op = json!({ "op": "clone", "id": id, "ref": c, "room": ROOM_PROJECTS });
    if let Some(n) = name {
        op["types"] = json!({ PROJECT: { "name": n } });
    }
    let out = sys.order(&json!([op])).map_err(|e| refused_clone(id, e))?;
    let copy = out[c.as_str()]
        .as_str()
        .ok_or("order returned no copy")?
        .to_string();
    // the copy takes no task over (agreed with `tasks`, which marks `tasks:Task` `@noClone` from
    // 0.8.0-alpha.4 on); an older `tasks` lets the clone take a task at the project or a step
    // along: refused, and the call's order goes back
    let view = get_live(sys, &copy)?;
    for x in std::iter::once(copy.clone()).chain(clone_parts(sys, &copy)?) {
        if get_live(sys, &x)?.is_some_and(|v| carries(&v, TASK)) {
            return Err(error(
                "projects.clone_refused",
                "the copy would take a task over: the installed tasks lets a task be cloned",
                json!({ "id": id, "type": TASK }),
                "take the tasks off the project and its steps, or use a version of tasks that leaves them out of a clone (0.8.0-alpha.4 or later)",
            ));
        }
    }
    let room = view.and_then(|v| one_ref(&v, "room"));
    Ok(json!({ "project": copy, "from": id, "room": room }))
}

/// The parts of `project` a clone takes along that may carry a task: its steps with their
/// dependencies (`predecessorLinks`, parts of the successor) and its parties.
fn clone_parts(sys: &dyn Host, project: &str) -> Result<Vec<String>, String> {
    let mut out = vec![];
    for step in all_ends(sys, project, "steps")? {
        out.extend(all_ends(sys, &step, "predecessorLinks")?);
        out.push(step);
    }
    out.extend(all_ends(sys, project, "parties")?);
    Ok(out)
}

/// The kernel's refusals of the clone that come from a type of another module taken over from the
/// project or a step become `projects.clone_refused`, naming the type: `rights.denied` for
/// `create` (a type the module's account may not create in `projects`) and `integrity.violated`
/// with `type.precondition` (a type whose required type its module leaves out of a clone, such as
/// `tasks:Deadline` without `tasks:Task`). Every other error, those of the module's own hooks
/// included, passes as it is.
fn refused_clone(project: &str, e: String) -> String {
    let Ok(v) = serde_json::from_str::<Value>(&e) else {
        return e;
    };
    // only a type of another module; one of the module or of the kernel is a different fault
    let foreign = |t: &Value| {
        t.as_str()
            .is_some_and(|t| !t.starts_with("projects:") && !t.starts_with("base:"))
    };
    let p = &v["params"];
    let (t, why) =
        if v["error_id"] == "rights.denied" && p["art"] == "create" && foreign(&p["type"]) {
            (p["type"].clone(), "the module may not create it")
        } else if v["error_id"] == "integrity.violated"
            && let Some(x) = p["violations"].as_array().and_then(|a| {
                a.iter()
                    .find(|x| x["error_id"] == "type.precondition" && foreign(&x["type"]))
            })
        {
            (
                x["type"].clone(),
                "its module leaves a type it requires out of a clone",
            )
        } else {
            return e;
        };
    let mut params = json!({ "id": project, "type": t });
    // every violation the kernel named, not only the first of another module
    if !p["violations"].is_null() {
        params["violations"] = p["violations"].clone();
    }
    error(
        "projects.clone_refused",
        &format!(
            "the copy would take over a type of another module at the project or a step, and {why}"
        ),
        params,
        "take the type off the step or the project, or use a version of its module that leaves it out of a clone (@noClone)",
    )
}
