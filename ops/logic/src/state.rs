//! The state of a project: types attached to it (`OnHold`, `Cancelled`, `Archived`) over the
//! progress of its steps, which is computed and stored nowhere.
//!
//! A project of an earlier build may still carry its state in the deprecated attribute `status`;
//! until it is converted, `on_hold`, `cancelled` and `archived` there count as the state type of
//! that name, next to the types the project carries. The operations below take a legacy value off
//! where they end that state (`resumeProject`, `reopenProject`, `cancelProject` ending a hold).
//!
//! The operations check the caller first (manager of the project or administrator of projects,
//! also while the project is archived and the block stops the manager's own writes) and then
//! attach or take off the type as the module's account. A manager may also attach or take off a
//! state type directly; the hook `guardState` (phase `before`) checks every such change, in the
//! identity of whoever writes it.

use super::*;

pub const ON_HOLD: &str = "projects:OnHold";
pub const CANCELLED: &str = "projects:Cancelled";
pub const ARCHIVED: &str = "projects:Archived";
pub const NEEDS_REPAIR: &str = "projects:NeedsRepair";

/// The state types in rank order: a later one wins in `state()`.
pub const STATE_TYPES: [&str; 3] = [ON_HOLD, CANCELLED, ARCHIVED];

/// The legacy value of `status` that stands for each state type.
fn legacy_value(t: &str) -> &'static str {
    match t {
        ON_HOLD => "on_hold",
        CANCELLED => "cancelled",
        _ => "archived",
    }
}

/// The name of a state type in answers (`on_hold`, `cancelled`, `archived`).
fn state_name(t: &str) -> &'static str {
    legacy_value(t)
}

/// The state types that count for the project: those it carries, and the one its deprecated
/// `status` names.
pub(crate) fn states(project: &Value) -> BTreeSet<&'static str> {
    let legacy = attr_str(project, PROJECT, "status");
    STATE_TYPES
        .into_iter()
        .filter(|t| carries(project, t) || legacy == Some(legacy_value(t)))
        .collect()
}

/// Whether the project counts as archived (the type, or the deprecated `status`).
pub(crate) fn archived(project: &Value) -> bool {
    states(project).contains(ARCHIVED)
}

/// `progress()`: `none` without steps, `planned` while no step is active or done, `active` once
/// one is and another one is still planned or active, `done` when none is planned or active any
/// more (so at least one is done). Asks the named filters for this one project (one query each),
/// so that the cost does not grow with the number of steps; reads the steps only for an ID the
/// filters cannot be asked for.
pub(crate) fn progress(host: &dyn Host, project: &str) -> Result<&'static str, String> {
    let (any, started, open) = match in_filter(host, "withSteps", project)? {
        Some(false) => return Ok("none"),
        Some(true) => (
            true,
            in_filter(host, "withStartedSteps", project)?.unwrap_or(false),
            in_filter(host, "withOpenSteps", project)?.unwrap_or(false),
        ),
        None => steps_by_reading(host, project)?,
    };
    Ok(if !any {
        "none"
    } else if !started {
        "planned"
    } else if open {
        "active"
    } else {
        "done"
    })
}

/// `state()`: the progress, overlaid by the state types in rank order (on hold, cancelled,
/// archived; the last one wins); `closed` for a frozen archived project.
pub(crate) fn state(project: &Value, progress: &'static str) -> &'static str {
    let st = states(project);
    if st.contains(ARCHIVED) {
        if project["frozen"] == true {
            "closed"
        } else {
            "archived"
        }
    } else if st.contains(CANCELLED) {
        "cancelled"
    } else if st.contains(ON_HOLD) {
        "on_hold"
    } else {
        progress
    }
}

fn names(st: &BTreeSet<&'static str>) -> Vec<&'static str> {
    STATE_TYPES
        .into_iter()
        .filter(|t| st.contains(t))
        .map(state_name)
        .collect()
}

/// `projectState` (data source): `project`. Answers `{project, progress, state, states,
/// needsRepair}`: `progress()` and `state()` as computed now, `states` the state types that count
/// (`on_hold`, `cancelled`, `archived`), `needsRepair` whether `NeedsRepair` is attached. Reads in
/// the caller's identity: whoever reads the project gets them.
pub fn project_state(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param_str(params, "project")
        .ok_or_else(|| bad_params("project", "give the ID of the project"))?;
    let p = get_kind(host, id, PROJECT, "project")?;
    let progress = progress(host, id)?;
    Ok(json!({
        "project": id,
        "progress": progress,
        "state": state(&p, progress),
        "states": names(&states(&p)),
        "needsRepair": carries(&p, NEEDS_REPAIR),
    }))
}

/// The project of a state operation, read in the caller's identity, and the module's account,
/// after the check that the caller manages the project or administers projects. `what` names the
/// change in the error.
fn begin<'h>(
    host: &'h dyn Host,
    params: &Value,
    what: &str,
) -> Result<(String, Box<dyn Host + 'h>, Value), String> {
    let id = param_str(params, "project")
        .ok_or_else(|| bad_params("project", "give the ID of the project"))?;
    get_kind(host, id, PROJECT, "project")?;
    let sys = host.system()?;
    if !access::manager_or_admin(sys.as_ref(), &host.me(), id)? {
        return Err(error(
            "projects.not_permitted",
            &format!("only the project's manager or an administrator of projects {what} it"),
            json!({ "id": id, "art": what }),
            "ask the project's manager or an administrator of projects",
        ));
    }
    let p = sys.get(id)?;
    Ok((id.to_string(), sys, p))
}

/// The optional `reason` as text.
fn reason(params: &Value) -> Result<Option<String>, String> {
    match params.get("reason") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(Some(s.clone())),
        Some(Value::String(_)) => Ok(None),
        Some(_) => Err(bad_params("reason", "give the reason as text")),
    }
}

/// Attaching state type `t` with when, who and why, linking who to the caller's account.
fn attach_ops(t: &str, id: &str, now: &str, by: &str, why: Option<String>) -> Vec<Value> {
    let (at, by_end, why_key) = match t {
        ON_HOLD => ("heldSince", "heldBy", "holdReason"),
        CANCELLED => ("cancelledAt", "cancelledBy", "cancelReason"),
        _ => ("archivedAt", "archivedBy", "archiveReason"),
    };
    let mut values = json!({ at: now });
    if let Some(w) = why {
        values[why_key] = json!(w);
    }
    vec![
        json!({ "op": "attach", "id": id, "type": t, "values": values }),
        json!({ "op": "link", "reference": format!("{t}.{by_end}"), "from": id, "to": by }),
    ]
}

fn conflict(id: &str, wanted: &str, present: &str, hint: &str) -> String {
    error(
        "projects.state_conflict",
        &format!("a project that is {present} cannot be {wanted}"),
        json!({ "id": id, "state": present, "wanted": wanted }),
        hint,
    )
}

/// Whether the project is to be changed; `false` answers that nothing changed.
fn answer(id: &str, p_after: &BTreeSet<&'static str>, changed: bool) -> Value {
    json!({ "project": id, "states": names(p_after), "changed": changed })
}

/// Runs `ops` as the module's account with the caller's `expectVersions` for the project.
fn apply(sys: &dyn Host, params: &Value, id: &str, ops: Vec<Value>) -> Result<(), String> {
    let expect = expected(params, &[id])?;
    sys.order(&with_versions(Value::Array(ops), expect))?;
    Ok(())
}

/// `holdProject`: `project`, optional `reason`, `expectVersions`. Attaches `OnHold`; refused for a
/// cancelled or archived project. A project on hold already stays as it is.
pub fn hold_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let why = reason(params)?;
    let (id, sys, p) = begin(host, params, "puts on hold")?;
    let mut st = states(&p);
    for (t, name) in [(ARCHIVED, "archived"), (CANCELLED, "cancelled")] {
        if st.contains(t) {
            return Err(conflict(
                &id,
                "put on hold",
                name,
                "only an open project is put on hold",
            ));
        }
    }
    if st.contains(ON_HOLD) {
        expected(params, &[])?;
        return Ok(answer(&id, &st, false));
    }
    apply(
        sys.as_ref(),
        params,
        &id,
        attach_ops(ON_HOLD, &id, &host.now(), &host.me(), why),
    )?;
    st.insert(ON_HOLD);
    Ok(answer(&id, &st, true))
}

/// `resumeProject`: `project`, optional `expectVersions`. Takes `OnHold` off (and a deprecated
/// `status` `on_hold`). A project not on hold stays as it is.
pub fn resume_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let (id, sys, p) = begin(host, params, "resumes")?;
    let mut st = states(&p);
    if !st.contains(ON_HOLD) {
        expected(params, &[])?;
        return Ok(answer(&id, &st, false));
    }
    let mut ops = vec![];
    if carries(&p, ON_HOLD) {
        ops.push(json!({ "op": "detach", "id": id, "type": ON_HOLD }));
    }
    if attr_str(&p, PROJECT, "status") == Some("on_hold") {
        ops.push(json!({ "op": "update", "id": id, "types": { PROJECT: { "status": null } } }));
    }
    apply(sys.as_ref(), params, &id, ops)?;
    st.remove(ON_HOLD);
    Ok(answer(&id, &st, true))
}

/// `cancelProject`: `project`, optional `reason`, `expectVersions`. Attaches `Cancelled` and ends a
/// hold; refused for an archived project. Nothing takes `Cancelled` off again: work goes on in a
/// copy. A cancelled project stays as it is.
pub fn cancel_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let why = reason(params)?;
    let (id, sys, p) = begin(host, params, "cancels")?;
    let mut st = states(&p);
    if st.contains(ARCHIVED) {
        return Err(conflict(
            &id,
            "cancelled",
            "archived",
            "reopen the project first",
        ));
    }
    if st.contains(CANCELLED) {
        expected(params, &[])?;
        return Ok(answer(&id, &st, false));
    }
    // the hold ends first: `guardState` refuses `Cancelled` on a project on hold
    let mut ops = vec![];
    if carries(&p, ON_HOLD) {
        ops.push(json!({ "op": "detach", "id": id, "type": ON_HOLD }));
    }
    if attr_str(&p, PROJECT, "status") == Some("on_hold") {
        ops.push(json!({ "op": "update", "id": id, "types": { PROJECT: { "status": null } } }));
    }
    ops.extend(attach_ops(CANCELLED, &id, &host.now(), &host.me(), why));
    apply(sys.as_ref(), params, &id, ops)?;
    st.remove(ON_HOLD);
    st.insert(CANCELLED);
    Ok(answer(&id, &st, true))
}

/// `archiveProject`: `project`, optional `reason`, `expectVersions`. Attaches `Archived`; the hook
/// `settleAccess` then hangs the project room below `projects/archive` and sets the block for
/// everyone taking part. On hold and cancelled stay as they are. An archived project stays as it
/// is.
pub fn archive_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let why = reason(params)?;
    let (id, sys, p) = begin(host, params, "archives")?;
    let mut st = states(&p);
    if st.contains(ARCHIVED) {
        expected(params, &[])?;
        return Ok(answer(&id, &st, false));
    }
    apply(
        sys.as_ref(),
        params,
        &id,
        attach_ops(ARCHIVED, &id, &host.now(), &host.me(), why),
    )?;
    st.insert(ARCHIVED);
    Ok(answer(&id, &st, true))
}

/// `reopenProject`: `project`, optional `expectVersions`. Takes `Archived` off (and a deprecated
/// `status` `archived`, and a removal begun by an earlier build); the hook `settleAccess` ends the
/// block and hangs the project room back below `projects`. On hold and cancelled stay. A project
/// that is not archived stays as it is. Answers `{project, states, changed, reopened}`.
pub fn reopen_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if params.get("status").is_some_and(|s| !s.is_null()) {
        return Err(bad_params(
            "status",
            "the state of a project follows from its steps and its state types; reopenProject takes no status",
        ));
    }
    let (id, sys, p) = begin(host, params, "reopens")?;
    let mut st = states(&p);
    if !st.contains(ARCHIVED) {
        expected(params, &[])?;
        let mut out = answer(&id, &st, false);
        out["reopened"] = json!(false);
        return Ok(out);
    }
    let mut ops = vec![];
    if carries(&p, ARCHIVED) {
        ops.push(json!({ "op": "detach", "id": id, "type": ARCHIVED }));
    }
    let legacy = attr_str(&p, PROJECT, "status") == Some("archived");
    if legacy || attr(&p, PROJECT, "removal").is_some() {
        let mut values = json!({ "removal": null });
        if legacy {
            values["status"] = Value::Null;
        }
        ops.push(json!({ "op": "update", "id": id, "types": { PROJECT: values } }));
    }
    apply(sys.as_ref(), params, &id, ops)?;
    st.remove(ARCHIVED);
    let mut out = answer(&id, &st, true);
    out["reopened"] = json!(true);
    Ok(out)
}

/// Hook `guardState` (phase `before`, on `create` and `delete` of `OnHold`, `Cancelled`,
/// `Archived` and `NeedsRepair`, so on attaching and taking off), in the identity of whoever writes:
/// - a state type or `NeedsRepair` is only attached to an existing project, never given with a new
///   object (`projects.state_on_create`);
/// - `Cancelled` is never taken off (`projects.cancel_final`), by nobody;
/// - `NeedsRepair` is attached and taken off by an administrator of projects or the module's
///   account; the state types by the project's manager, an administrator of projects or the
///   module's account (whose operations checked the caller first) (`projects.not_permitted`);
/// - `OnHold` is not attached to a cancelled or archived project, `Cancelled` not to an archived
///   one nor to one on hold (`projects.state_conflict`; `cancelProject` ends the hold first).
///
/// On `create` and `update` of `projects:Project` it guards the deprecated `status`
/// (`guard_status`). Deleting the object itself runs the `delete` hooks too; that is left to
/// `guardDelete`.
pub fn guard_state(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let t = params["type"].as_str().unwrap_or("");
    let on = params["on"].as_str().unwrap_or("");
    let kind = params["op"]["op"].as_str().unwrap_or("");
    if t == PROJECT {
        return guard_status(host, params, on);
    }
    if !STATE_TYPES.contains(&t) && t != NEEDS_REPAIR {
        return Ok(json!({}));
    }
    if on == "create" && kind != "attach" {
        return Err(error(
            "projects.state_on_create",
            "a new object starts without a state type",
            json!({ "type": t }),
            "create the project first and then attach the state type, or use the operations of the module",
        ));
    }
    if on == "delete" && kind != "detach" {
        return Ok(json!({}));
    }
    let id = hook_id(params)?;
    if t == CANCELLED && on == "delete" {
        return Err(error(
            "projects.cancel_final",
            "a cancelled project stays cancelled",
            json!({ "id": id }),
            "go on in a copy of the project",
        ));
    }
    let sys = host.system()?;
    let writer = host.me();
    if writer != sys.me() {
        let allowed = if t == NEEDS_REPAIR {
            access::administers(sys.as_ref(), &writer, id)?
        } else {
            access::manager_or_admin(sys.as_ref(), &writer, id)?
        };
        if !allowed {
            let who = if t == NEEDS_REPAIR {
                "an administrator of projects"
            } else {
                "the project's manager or an administrator of projects"
            };
            return Err(error(
                "projects.not_permitted",
                &format!("only {who} changes this state of a project"),
                json!({ "id": id, "art": if on == "create" { "attach" } else { "detach" }, "type": t }),
                &format!("ask {who}"),
            ));
        }
    }
    if on == "create" {
        let Some(p) = get_live(sys.as_ref(), id)? else {
            return Ok(json!({}));
        };
        let st = states(&p);
        let refused = match t {
            ON_HOLD => [ARCHIVED, CANCELLED].into_iter().find(|x| st.contains(x)),
            CANCELLED => [ARCHIVED, ON_HOLD].into_iter().find(|x| st.contains(x)),
            _ => None,
        };
        if let Some(present) = refused {
            let wanted = if t == ON_HOLD {
                "put on hold"
            } else {
                "cancelled"
            };
            return Err(conflict(
                id,
                wanted,
                state_name(present),
                match (t, present) {
                    (_, ARCHIVED) => "reopen the project first",
                    (CANCELLED, ON_HOLD) => {
                        "use cancelProject, which takes OnHold off in the same order, or take OnHold off first"
                    }
                    _ => "a cancelled project goes on in a copy",
                },
            ));
        }
    }
    Ok(json!({}))
}

/// The deprecated `status` of a project, on `create` and `update` (phase `before`), in the
/// identity of whoever writes:
/// - a new value other than empty is written only by the module's account; the state is the types
///   attached (`projects.status_deprecated`);
/// - writing the value stored again changes nothing and passes;
/// - `cancelled` is never cleared (`projects.cancel_final`), except by the module's account once
///   `Cancelled` is attached (converting a project of an earlier build);
/// - `archived` and `on_hold` are cleared only by the project's manager, an administrator of
///   projects or the module's account (`projects.not_permitted`).
fn guard_status(host: &dyn Host, params: &Value, on: &str) -> Result<Value, String> {
    let values = &params["op"]["types"][PROJECT];
    let Some(new) = values.get("status") else {
        return Ok(json!({}));
    };
    let sys = host.system()?;
    let writer = host.me();
    let carrier = writer == sys.me();
    let empty = new.is_null() || new.as_str() == Some("");
    // the value stored now; an update that writes it again changes nothing
    let current = if on == "update" {
        match get_live(sys.as_ref(), hook_id(params)?)? {
            Some(p) => Some(p),
            None => return Ok(json!({})),
        }
    } else {
        None
    };
    let stored = current
        .as_ref()
        .and_then(|p| attr_str(p, PROJECT, "status"))
        .filter(|v| !v.is_empty());
    if (empty && stored.is_none()) || (!empty && new.as_str() == stored) {
        return Ok(json!({}));
    }
    if !empty {
        if carrier {
            return Ok(json!({}));
        }
        return Err(error(
            "projects.status_deprecated",
            "the status of a project is no longer written",
            json!({ "status": new }),
            "attach OnHold, Cancelled or Archived, or use holdProject, cancelProject or archiveProject; the progress follows from the steps",
        ));
    }
    let (Some(p), id) = (current, hook_id(params)?) else {
        return Ok(json!({}));
    };
    match attr_str(&p, PROJECT, "status") {
        // converting a project: the module's account clears the value once the type carries it
        Some("cancelled") if carrier && carries(&p, CANCELLED) => Ok(json!({})),
        Some("cancelled") => Err(error(
            "projects.cancel_final",
            "a cancelled project stays cancelled",
            json!({ "id": id }),
            "go on in a copy of the project",
        )),
        Some("archived" | "on_hold")
            if !carrier && !access::manager_or_admin(sys.as_ref(), &writer, id)? =>
        {
            Err(error(
                "projects.not_permitted",
                "only the project's manager or an administrator of projects changes this state of a project",
                json!({ "id": id, "art": "detach", "type": "status" }),
                "ask the project's manager or an administrator of projects, or use resumeProject or reopenProject",
            ))
        }
        _ => Ok(json!({})),
    }
}
