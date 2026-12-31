//! The state of a project: types attached to it (`OnHold`, `Cancelled`, `Archived`) over the
//! progress of its steps, which is computed and stored nowhere.
//!
//! A project of an earlier build may still carry its state in the deprecated attribute `status`;
//! until it is converted, `on_hold`, `cancelled` and `archived` there count as the state type of
//! that name, next to the types the project carries. The operations below take a legacy value off
//! where they end that state (`resumeProject`, `reopenProject`, `cancelProject` ending a hold).
//!
//! The operations attach or take off the type as the caller, as a client may do directly; the hook
//! `guardState` (phase `before`) checks every such change in the identity of whoever writes it
//! (manager of the project or administrator of projects), and the hook `settleAccess` links who
//! attached it. Only where the block of an archived project stops its manager (taking `Archived`
//! or `OnHold` off) does an operation check the caller itself and act as the module's carrier
//! `projects:clerk`, which holds no `grant`.
//!
//! Closing (`closeProject`) freezes an archived project for good, with its parts (parties, steps,
//! dependencies, the project folder with its folders, areas and their entries): the kernel binds its links to the state of that
//! moment, and nothing attaches a type to it, takes one off or writes it any more. Work goes on in a
//! copy. Freezing is done by the clerk only, after the operation checked the caller; the hook
//! `guardFreeze` refuses every other freeze of the module's types.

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

/// Whether the project is closed: frozen by `closeProject` (only an archived project is).
pub(crate) fn closed(project: &Value) -> bool {
    project["frozen"] == true
}

/// Refuses a change to a closed project before anything is written: the kernel would refuse it
/// too (`object.frozen`), but without saying what to do instead.
pub(crate) fn refuse_closed(id: &str, project: &Value) -> Result<(), String> {
    if closed(project) {
        return Err(error(
            "projects.closed",
            "a closed project stays as it was closed",
            json!({ "id": id }),
            "go on in a copy of the project",
        ));
    }
    Ok(())
}

/// The project of a state operation, read in the caller's identity.
fn begin(host: &dyn Host, params: &Value) -> Result<(String, Value), String> {
    let id = param_str(params, "project")
        .ok_or_else(|| bad_params("project", "give the ID of the project"))?;
    // its state only: the project's full view lists every step and party
    let p = peek_kind(host, id, PROJECT, "project")?;
    Ok((id.to_string(), p))
}

/// The module's carrier `projects:clerk` (no `grant`), for a change the block of an archived
/// project stops its manager from writing directly (taking `Archived` or `OnHold` off), once the
/// caller holds `delete` on Archived and OnHold through its profiles: projects:manager (through the
/// seat `manager`) or projects:admin, the only profiles of people that hold it
/// (`manager_or_admin`, read as the clerk, from the assignments). `may` cannot ask it: the block
/// of the archived project names `delete` and stops everyone taking part, the manager too, and
/// ending that block is what the clerk is for. An agent a person invited passes with a copy of
/// that person's projects:admin. `guardState` lets the clerk pass for that reason; nothing else
/// writes state types as the clerk.
fn clerk_for<'h>(
    host: &'h dyn Host,
    id: &str,
    what: &str,
    t: &str,
) -> Result<Box<dyn Host + 'h>, String> {
    let clerk = host.clerk()?;
    // the caller's role, read as the clerk (the block of an archived project stops the manager
    // from `may`); for an invited agent, whose account the module cannot read, `may`
    if !access::role_or_right(clerk.as_ref(), host, id, &format!("delete@{t}"), false)? {
        return Err(error(
            "projects.not_permitted",
            &format!("only the project's manager or an administrator of projects {what} it"),
            json!({ "id": id, "art": what }),
            "ask the project's manager or an administrator of projects",
        ));
    }
    Ok(clerk)
}

/// The check of `resumeProject` and `reopenProject` with nothing to take off: as `clerk_for`, the
/// project's manager or an administrator of projects, read as the clerk. For an invited agent,
/// whose account the module cannot read, `may` with `write` on the project: the right to take off
/// a state type the project does not carry would not say whose agent it is, so an
/// administrator's agent answers as its person does. A manager's agent holds no `write` on the
/// project (the manager's profile comes from a group, which is never copied): refused.
fn may_change(host: &dyn Host, id: &str, what: &str) -> Result<(), String> {
    let clerk = host.clerk()?;
    if !access::role_or_right(clerk.as_ref(), host, id, &format!("write@{PROJECT}"), false)? {
        return Err(error(
            "projects.not_permitted",
            &format!("only the project's manager or an administrator of projects {what} it"),
            json!({ "id": id, "art": what }),
            "ask the project's manager or an administrator of projects",
        ));
    }
    Ok(())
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

/// Attaching state type `t` with when and why; who (`heldBy`, `cancelledBy`, `archivedBy`) the
/// hook `settleAccess` links to the account that attached it.
pub(crate) fn attach_ops(t: &str, id: &str, now: &str, why: Option<String>) -> Vec<Value> {
    let (at, why_key) = match t {
        ON_HOLD => ("heldSince", "holdReason"),
        CANCELLED => ("cancelledAt", "cancelReason"),
        _ => ("archivedAt", "archiveReason"),
    };
    let mut values = json!({ at: now });
    if let Some(w) = why {
        values[why_key] = json!(w);
    }
    vec![json!({ "op": "attach", "id": id, "type": t, "values": values })]
}

/// Taking state type `t` off: the link at its `by` end goes first, in the same order. The kernel
/// refuses an end state in which an object keeps a link of a type it no longer carries
/// (`reference.type_lost`). Unlinking needs `write` on the type, which the module's carriers hold.
pub(crate) fn detach_ops(t: &str, id: &str) -> Vec<Value> {
    let mut ops = vec![];
    if let Some(end) = by_end(t) {
        ops.push(json!({ "op": "unlink", "id": id, "end": end }));
    }
    ops.push(json!({ "op": "detach", "id": id, "type": t }));
    ops
}

/// The end at a project that names who attached state type `t`.
pub(crate) fn by_end(t: &str) -> Option<&'static str> {
    match t {
        ON_HOLD => Some("heldBy"),
        CANCELLED => Some("cancelledBy"),
        ARCHIVED => Some("archivedBy"),
        _ => None,
    }
}

/// After a state type was attached (hook `settleAccess`, phase `after`): its `by` names the account
/// that attached it, linked by the module's account. A change the module's carriers wrote names
/// nobody: their operations and hooks act on someone's behalf, and the clerk never attaches.
/// A `by` linked already stays. An account the module's account does not read (an invited agent's,
/// in the park room of `base`) is not linked: linking a lookup end needs read on its target, so the
/// kernel would refuse the link and with it the agent's whole order; the version of the project
/// names its author all the same.
pub(crate) fn settle_by(host: &dyn Host, sys: &dyn Host, t: &str, id: &str) -> Result<(), String> {
    let Some(end) = by_end(t) else {
        return Ok(());
    };
    let writer = host.me();
    if writer == sys.me() || writer == host.clerk()?.me() {
        return Ok(());
    }
    let Some(p) = peek(sys, id, PROJECT)? else {
        return Ok(());
    };
    if !carries(&p, t) || !all_ends(sys, id, end)?.is_empty() {
        return Ok(());
    }
    if !reads(sys, &writer)? {
        return Ok(());
    }
    sys.order(
        &json!([{ "op": "link", "reference": format!("{t}.{end}"), "from": id, "to": writer }]),
    )?;
    Ok(())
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

/// Runs `ops` in `writer`'s identity with the caller's `expectVersions` for the project.
fn apply(writer: &dyn Host, params: &Value, id: &str, ops: Vec<Value>) -> Result<(), String> {
    let expect = expected(params, &[id])?;
    writer.order(&with_versions(Value::Array(ops), expect))?;
    Ok(())
}

/// `holdProject`: `project`, optional `reason`, `expectVersions`. Attaches `OnHold` as the caller,
/// which `guardState` checks (the project's manager or an administrator of projects); refused for
/// a cancelled or archived project. A project on hold already stays as it is.
pub fn hold_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let why = reason(params)?;
    let (id, p) = begin(host, params)?;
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
        host,
        params,
        &id,
        attach_ops(ON_HOLD, &id, &host.now(), why),
    )?;
    st.insert(ON_HOLD);
    Ok(answer(&id, &st, true))
}

/// `resumeProject`: `project`, optional `expectVersions`. Takes `OnHold` off (and a deprecated
/// `status` `on_hold`) as the module's carrier `projects:clerk`, after checking that the caller may
/// (its right to take `OnHold` off, or on an archived project, whose block stops its manager, that
/// it manages the project or administers projects). The clerk unlinks `heldBy` in the same order:
/// that needs `write` on `OnHold`, which no profile of people holds. A project not on hold stays as
/// it is.
pub fn resume_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let (id, p) = begin(host, params)?;
    let mut st = states(&p);
    if st.contains(ON_HOLD) {
        refuse_closed(&id, &p)?;
    }
    if !st.contains(ON_HOLD) {
        expected(params, &[])?;
        // nothing to take off, but only for whoever could: a participant is not told otherwise
        may_change(host, &id, "resumes")?;
        return Ok(answer(&id, &st, false));
    }
    let mut ops = vec![];
    if carries(&p, ON_HOLD) {
        ops.extend(detach_ops(ON_HOLD, &id));
    }
    if attr_str(&p, PROJECT, "status") == Some("on_hold") {
        ops.push(json!({ "op": "update", "id": id, "types": { PROJECT: { "status": null } } }));
    }
    let clerk = clerk_for(host, &id, "resumes", ON_HOLD)?;
    apply(clerk.as_ref(), params, &id, ops)?;
    st.remove(ON_HOLD);
    Ok(answer(&id, &st, true))
}

/// `cancelProject`: `project`, optional `reason`, `expectVersions`. Attaches `Cancelled` as the
/// caller; a hold ends first, taken off by the clerk as in `resumeProject` (`heldBy` unlinked in
/// the same order); refused for an archived project. Nothing takes `Cancelled` off again: work
/// goes on in a copy. A cancelled project stays as it is.
pub fn cancel_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let why = reason(params)?;
    let (id, p) = begin(host, params)?;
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
    let mut hold = vec![];
    if carries(&p, ON_HOLD) {
        hold.extend(detach_ops(ON_HOLD, &id));
    }
    if attr_str(&p, PROJECT, "status") == Some("on_hold") {
        hold.push(json!({ "op": "update", "id": id, "types": { PROJECT: { "status": null } } }));
    }
    let cancel = attach_ops(CANCELLED, &id, &host.now(), why);
    if hold.is_empty() {
        apply(host, params, &id, cancel)?;
    } else {
        // the versions expected hold for the first order; the second follows from it
        let clerk = clerk_for(host, &id, "cancels", ON_HOLD)?;
        apply(clerk.as_ref(), params, &id, hold)?;
        host.order(&Value::Array(cancel))?;
    }
    st.remove(ON_HOLD);
    st.insert(CANCELLED);
    Ok(answer(&id, &st, true))
}

/// `archiveProject`: `project`, optional `reason`, `expectVersions`. Attaches `Archived` as the
/// caller; the hook `settleAccess` then hangs the project room below `projects/archive` and sets the
/// block for everyone taking part. On hold and cancelled stay as they are. An archived project
/// stays as it is.
pub fn archive_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let why = reason(params)?;
    let (id, p) = begin(host, params)?;
    let mut st = states(&p);
    if st.contains(ARCHIVED) {
        expected(params, &[])?;
        return Ok(answer(&id, &st, false));
    }
    apply(
        host,
        params,
        &id,
        attach_ops(ARCHIVED, &id, &host.now(), why),
    )?;
    st.insert(ARCHIVED);
    Ok(answer(&id, &st, true))
}

/// `reopenProject`: `project`, optional `expectVersions`. Takes `Archived` off (and a deprecated
/// `status` `archived`, and a removal begun by an earlier build) as the module's carrier
/// `projects:clerk`, after checking that the caller manages the project or administers projects:
/// the block of the archived project stops its manager from doing it directly. The hook
/// `settleAccess` ends the block and hangs the project room back below `projects`. On hold and
/// cancelled stay. A project that is not archived stays as it is. Answers `{project, states,
/// changed, reopened}`.
pub fn reopen_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if params.get("status").is_some_and(|s| !s.is_null()) {
        return Err(bad_params(
            "status",
            "the state of a project follows from its steps and its state types; reopenProject takes no status",
        ));
    }
    let (id, p) = begin(host, params)?;
    let mut st = states(&p);
    if !st.contains(ARCHIVED) {
        expected(params, &[])?;
        // as `resumeProject`: nothing to take off, answered only to whoever could
        may_change(host, &id, "reopens")?;
        let mut out = answer(&id, &st, false);
        out["reopened"] = json!(false);
        return Ok(out);
    }
    refuse_closed(&id, &p)?;
    let clerk = clerk_for(host, &id, "reopens", ARCHIVED)?;
    // the clerk reads every part, also a removal the caller may not see
    let p = peek_kind(clerk.as_ref(), &id, PROJECT, "project")?;
    let mut ops = vec![];
    if carries(&p, ARCHIVED) {
        ops.extend(detach_ops(ARCHIVED, &id));
    }
    let legacy = attr_str(&p, PROJECT, "status") == Some("archived");
    if legacy || attr(&p, PROJECT, "removal").is_some() {
        let mut values = json!({ "removal": null });
        if legacy {
            values["status"] = Value::Null;
        }
        ops.push(json!({ "op": "update", "id": id, "types": { PROJECT: values } }));
    }
    apply(clerk.as_ref(), params, &id, ops)?;
    st.remove(ARCHIVED);
    let mut out = answer(&id, &st, true);
    out["reopened"] = json!(true);
    Ok(out)
}

/// `closeProject`: `project`, optional `expectVersions`. Freezes an archived project for good, with
/// its parts, as the module's carrier `projects:clerk` after checking that the caller holds
/// `freeze` on the project (projects:manager, projects:admin; the block of an archived project
/// names no `freeze`, so `may` sees the right there). The caller does not freeze it itself: the
/// hook `guardFreeze` lets only the clerk freeze a project, so there is one way for everyone.
/// Without the right `projects.not_permitted`. Refused for a project that is not archived
/// (`projects.state_conflict`) and for one an earlier build left in its old form, with a
/// deprecated `status`, manager or members, or a removal begun (`projects.not_converted`): frozen,
/// it would keep that form. The kernel refuses it while `NeedsRepair` or another type marking work
/// still to do hangs at the project or a part (`object.no_freeze`). A closed project stays as it
/// is. Answers `{project, states, changed, closed}`.
pub fn close_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let (id, p) = begin(host, params)?;
    let st = states(&p);
    if closed(&p) {
        expected(params, &[])?;
        let mut out = answer(&id, &st, false);
        out["closed"] = json!(true);
        return Ok(out);
    }
    let clerk = host.clerk()?;
    may_freeze(host, clerk.as_ref(), &id)?;
    // the clerk reads every part, also a removal or a deprecated end the caller may not see
    let p = clerk.get(&id)?;
    // as `archived(&p)`. The deprecated `status` is redundant here, since the check below refuses
    // any project that still carries one; it is kept so that a project archived only by its
    // `status` hears that it is not converted, rather than that it is not archived
    if !carries(&p, ARCHIVED) && attr_str(&p, PROJECT, "status") != Some("archived") {
        return Err(conflict(
            &id,
            "closed",
            "not archived",
            "archive the project first; only an archived project is closed",
        ));
    }
    let legacy = attr_str(&p, PROJECT, "status").is_some_and(|v| !v.is_empty())
        || attr(&p, PROJECT, "removal").is_some();
    // a finding still at the project: frozen with it, it could never be settled
    if repair::is_finding(&p) {
        return Err(error(
            "projects.open_finding",
            "a project with a finding is not closed: frozen, the finding could not be settled any more",
            json!({ "id": id }),
            "look at the points of the finding, then run settleFinding for the project and close it",
        ));
    }
    if legacy {
        return Err(error(
            "projects.not_converted",
            "a project an earlier build left in its old form is not closed: frozen, it would keep that form",
            json!({ "id": id }),
            "close it once the module has converted it to parties and state types",
        ));
    }
    apply(
        clerk.as_ref(),
        params,
        &id,
        vec![json!({ "op": "freeze", "id": id })],
    )?;
    let mut out = answer(&id, &st, true);
    out["closed"] = json!(true);
    Ok(out)
}

/// Refuses unless the caller holds `freeze` on the project (`projects.not_permitted`). `may` also
/// answers `false` when the project or a part cannot be frozen now (`NeedsRepair` or other work
/// still to do, a type the right does not cover); then the clerk may not freeze it either, and the
/// kernel names the reason when the clerk tries, but only for a caller who holds the right through
/// its profiles, as the project's manager or an administrator of projects (`manager_or_admin`,
/// read as the clerk). The freeze fails then all the same: that check chooses only the answer.
fn may_freeze(host: &dyn Host, clerk: &dyn Host, id: &str) -> Result<(), String> {
    if host.may(id, "freeze")?
        || (!clerk.may(id, "freeze")? && access::manager_or_admin(clerk, &host.me(), id)?)
    {
        return Ok(());
    }
    Err(error(
        "projects.not_permitted",
        "only who holds freeze on the project, its manager or an administrator of projects, closes it",
        json!({ "id": id, "art": "freeze" }),
        "ask the project's manager or an administrator of projects",
    ))
}

/// The module's types whose freezing `guardFreeze` sees: the project, its parts, the roles.
pub(crate) const FREEZE_GUARDED: [&str; 9] = [
    PROJECT,
    STEP,
    DEPENDENCY,
    PARTY,
    PROJECT_FOLDER,
    FOLDER,
    AREA,
    AREA_ACCESS,
    ROLE_KIND,
];

/// Hook `guardFreeze` (phase `before`, on `freeze` of the module's types; the kernel runs it for
/// the object named, not for the parts frozen with it, and only for a writer who may freeze it):
/// - a project is frozen only by `closeProject`, which acts as the clerk (`projects.use_operation`);
/// - a party, step, dependency, folder, area or area entry only with its project
///   (`projects.freeze_with_project`);
/// - a role of the catalog never (`projects.role_frozen`).
pub fn guard_freeze(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let t = params["type"].as_str().unwrap_or("");
    let id = hook_id(params)?;
    match t {
        PROJECT => {
            if host.me() == host.clerk()?.me() {
                return Ok(json!({}));
            }
            Err(error(
                "projects.use_operation",
                "a project is frozen only by closing it",
                json!({ "id": id, "operation": "projects:closeProject" }),
                "archive the project and close it with closeProject",
            ))
        }
        ROLE_KIND => Err(error(
            "projects.role_frozen",
            "a role of the catalog is never frozen",
            json!({ "id": id }),
            "leave the role as it is; closed projects keep their parties' roles",
        )),
        _ if FREEZE_GUARDED.contains(&t) => Err(error(
            "projects.freeze_with_project",
            "a part of a project is frozen only with its project",
            json!({ "id": id, "type": t }),
            "close the project with closeProject",
        )),
        _ => Ok(json!({})),
    }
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
///   one nor to one on hold (`projects.state_conflict`; `cancelProject` ends the hold first); the
///   module's account alone attaches `Cancelled` to an archived project, when it converts one an
///   earlier build left cancelled.
///
/// On `create` and `update` of `projects:Project` it guards the deprecated `status`
/// (`guard_status`). Deleting the object itself runs the `delete` hooks of every type it carries,
/// these state types included, whichever type gave the right (a detach only those of the detached
/// type); such a delete passes here and is left to `guardDelete`, which the kernel runs for
/// `projects:Project` as well and which refuses it.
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
    // a closed project is frozen: the kernel refuses the change; the answer says why, but only to
    // a writer who reads the project (read with the writer's own handle): to anyone else it would
    // tell whether the ID names a closed project, so the rights check below answers them
    if let Some(p) = peek(host, id, PROJECT)? {
        refuse_closed(id, &p)?;
    }
    // the module's carriers: `system`, and `clerk` in the operations that checked the caller
    // first (taking a state type off an archived project); the clerk holds no right on NeedsRepair
    if writer != sys.me() && writer != host.clerk()?.me() {
        let art = format!("{}@{t}", if on == "create" { "create" } else { "delete" });
        // NeedsRepair: an administrator of projects; besides, whoever keeps the catalog of roles
        // (the tenant administrator through base:admin) may take it off, so take a project out of
        // the queue, but not attach it. The rights of people are asked first: the common case
        // reads no module room
        let allowed = access::role_or_right(sys.as_ref(), host, id, &art, t == NEEDS_REPAIR)?
            || (t == NEEDS_REPAIR
                && on == "delete"
                && super::repair::keeps_roles(host, sys.as_ref())?);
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
        // the kernel brings back the values of a type attached before: a NeedsRepair attached by
        // hand names every attribute, so that no count or position of an earlier queue returns
        if t == NEEDS_REPAIR && on == "create" {
            // the kernel passes an attach as `{op: "attach", id, types: {T: values}}`; a value may
            // stand under another type key of the operation (`op_value`)
            let fresh = super::repair::fresh_needs_repair("");
            let mut missing: Vec<&String> = vec![];
            // `turns` and `yieldedAt` only share the runs of the queue out, and a cursor that
            // comes back with the type only moves where the queue's reading of areas starts: they
            // need not be named (`repair::NEEDS_REPAIR_OPTIONAL`)
            for k in fresh
                .as_object()
                .into_iter()
                .flat_map(|o| o.keys())
                .filter(|k| !super::repair::NEEDS_REPAIR_OPTIONAL.contains(&k.as_str()))
            {
                if op_value(params, NEEDS_REPAIR, k, &[TASK])?.is_none() {
                    missing.push(k);
                }
            }
            if !missing.is_empty() {
                return Err(error(
                    "projects.needs_repair_incomplete",
                    "NeedsRepair is attached with every attribute named",
                    json!({ "id": id, "missing": missing }),
                    "name repairReason and give failures, lastError, attemptAt, position and findingState as null",
                ));
            }
        }
    }
    if on == "create" {
        let Some(p) = peek(sys.as_ref(), id, PROJECT)? else {
            return Ok(json!({}));
        };
        let st = states(&p);
        // the module's account keeps the cancellation of a project an earlier build archived
        // (converting it): Cancelled beside Archived, never beside OnHold
        let carrier = writer == sys.me();
        let refused = match t {
            ON_HOLD => [ARCHIVED, CANCELLED].into_iter().find(|x| st.contains(x)),
            CANCELLED if carrier => [ON_HOLD].into_iter().find(|x| st.contains(x)),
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
    // `tasks:Task.status` (the finding attached to a project) is another attribute
    let Some(new) = op_value(params, PROJECT, "status", &[TASK])? else {
        return Ok(json!({}));
    };
    let sys = host.system()?;
    let writer = host.me();
    let carrier = writer == sys.me();
    // the clerk clears a value for a caller its operation checked: as the manager would
    let clerk = writer == host.clerk()?.me();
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
            if !carrier
                && !clerk
                && !access::role_or_right(
                    sys.as_ref(),
                    host,
                    id,
                    &format!("write@{PROJECT}"),
                    false,
                )? =>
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
