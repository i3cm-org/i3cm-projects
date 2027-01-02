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
//! attached it. Where the protection of a completed project stops its manager (taking `Archived`
//! or `OnHold` off, archiving it for good) an operation checks the caller itself and acts as the module's
//! carrier `projects:clerk`, which holds no `grant`.
//!
//! Completing a project (`closeProject`, shown as "Complete") attaches `Archived`; the hook
//! `settleAccess` protects the project room and the rooms of its areas against writing in the same
//! order (the kernel's room protection, `completion_rooms`), so the project, its rooms and what
//! lies only there are read only for everyone, the module's carriers included; its read room stays
//! open. Reopening (`reopenProject`) lifts the protection and
//! takes `Archived` off in one order, and the hook puts the project into the repair queue for what
//! was left out meanwhile. An administrator who lifts the protection by hand reopens the project as
//! well: `Archived` without the protection counts as reopened (`Completion::Lifted`), and the
//! repair queue takes the type off.
//!
//! Archiving a project for good (`archiveProject`, shown as "Archive") freezes a completed project
//! with its parts (parties, steps, dependencies, the project folder with its folders, areas and
//! their entries) in two calls: the first lifts the protection, the second (or the repair queue)
//! freezes and sets the protection again; the kernel refuses a freeze under a protection and checks
//! the parts against the protection as a call began. Documents and tasks are not frozen; the
//! protection keeps them read only until an administrator lifts it. Work goes on in a copy.
//! Freezing is done by the module's accounts only (the clerk after the operation checked the
//! caller, `system` in the repair queue); the hook `guardFreeze` refuses every other freeze of the
//! module's types.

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

/// The protected room that keeps the viewed object from being written (`protectedBy` of the
/// kernel's view, feature `object-protected-by`), the same for every caller; `None` while it is
/// writable.
pub(crate) fn protected_by(view: &Value) -> Option<&str> {
    view["protectedBy"].as_str().filter(|r| !r.is_empty())
}

/// The order operation that protects `room` against writing.
pub(crate) fn protect_op(room: &str) -> Value {
    json!({ "op": "protect", "room": room })
}

/// The order operation that lifts the protection of `room` (nothing for a room not protected).
pub(crate) fn unprotect_op(room: &str) -> Value {
    json!({ "op": "unprotect", "room": room })
}

/// The rooms a completed project protects: its project room (with "General" and the step rooms
/// below it) and the room of each of its areas, which lie side by side below `projects/folders`
/// (`areas`). Its read room below `projects/attached` stays open. Read as `sys`.
pub(crate) fn completion_rooms(sys: &dyn Host, id: &str) -> Result<Vec<String>, String> {
    let mut rooms = vec![];
    if let Some(r) = one_end(sys, id, "room")? {
        rooms.push(r);
    }
    for a in super::areas::area_ids(sys, id)? {
        if let Some(r) = one_end(sys, &a, "room")? {
            rooms.push(r);
        }
    }
    Ok(rooms)
}

/// `protect` for each room of `rooms`.
pub(crate) fn protect_ops(rooms: &[String]) -> Vec<Value> {
    rooms.iter().map(|r| protect_op(r)).collect()
}

/// `unprotect` for each room of `rooms`.
pub(crate) fn unprotect_ops(rooms: &[String]) -> Vec<Value> {
    rooms.iter().map(|r| unprotect_op(r)).collect()
}

/// The attribute of `Archived` the module sets in the order that first protects the project's
/// rooms (`completing_ops`): with it, an archived project that nothing protects had its protection
/// lifted (`Completion::Lifted`); without it, the project was never protected by the module (an
/// earlier version archived it, or the protection has not been set yet) and still needs it.
pub(crate) const PROTECTED_AT: &str = "protectedAt";

/// The attribute of `Archived` the module sets when it begins to archive a completed project for
/// good (`archiveProject`): the protection is lifted for the freeze, which the next call of
/// `archiveProject` or the repair queue finishes (`Completion::Freezing`). The kernel freezes at the
/// end of an operation's run and checks the parts against the protection as the run's caller read
/// it when the run began, so the run that lifts the protection cannot freeze yet.
pub(crate) const FREEZING_SINCE: &str = "freezingSince";

/// `repairReason` of a project being archived for good (`Completion::Freezing`): the repair queue
/// freezes it and sets the protection again (`repair::archive_run`).
pub(crate) const REASON_ARCHIVE: &str = "archiving";

/// Whether archiving the project for good began (`FREEZING_SINCE`).
pub(crate) fn freezing(view: &Value) -> bool {
    attr(view, ARCHIVED, FREEZING_SINCE).is_some_and(|v| !v.is_null())
}

/// Whether the module protected the archived project (`PROTECTED_AT`).
pub(crate) fn marked(view: &Value) -> bool {
    attr(view, ARCHIVED, PROTECTED_AT).is_some_and(|v| !v.is_null())
}

/// The order operations that protect the rooms of the archived project `id` (`completion_rooms`),
/// led by setting `PROTECTED_AT` where the viewed project does not carry it yet (the same order,
/// before the protection). Empty for a project without rooms.
pub(crate) fn completing_ops(sys: &dyn Host, id: &str, view: &Value) -> Result<Vec<Value>, String> {
    let rooms = completion_rooms(sys, id)?;
    if rooms.is_empty() {
        return Ok(vec![]);
    }
    let mut ops = vec![];
    if !marked(view) {
        ops.push(
            json!({ "op": "update", "id": id, "types": { ARCHIVED: { PROTECTED_AT: sys.now() } } }),
        );
    }
    ops.extend(protect_ops(&rooms));
    Ok(ops)
}

/// How an archived project stands to the protection of its project room.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Completion {
    /// Not archived.
    Open,
    /// Archived and protected against writing: completed.
    Completed,
    /// Archived, not protected and never protected by the module (no `PROTECTED_AT`): in the
    /// form of an earlier version (the group `archived` of 0.8 with its block, a deprecated
    /// `status`, a removal begun) or not protected yet. It counts as completed; the repair queue
    /// converts it and sets the protection (`repair::convert`), it never reopens it.
    Unconverted,
    /// Archived and protected by the module once (`PROTECTED_AT`), but the project room is not
    /// protected any more: someone who may protect it (a tenant administrator) lifted the
    /// protection. It counts as reopened, and the repair queue takes `Archived` off. Only the
    /// project room counts: an area room lifted alone is protected again.
    Lifted,
    /// Archived, being archived for good (`FREEZING_SINCE`), its protection lifted for the freeze:
    /// the next call of `archiveProject` or the repair queue freezes it and protects it again.
    /// It counts as completed; `closeProject` takes the archiving back.
    Freezing,
}

/// The completion of the viewed project (`view` read by the handle that asks: `protectedBy` is
/// the protection as that handle sees it).
pub(crate) fn completion(view: &Value) -> Completion {
    if !archived(view) {
        return Completion::Open;
    }
    if protected_by(view).is_some() {
        return Completion::Completed;
    }
    if freezing(view) && !closed(view) {
        return Completion::Freezing;
    }
    if marked(view)
        && attr_str(view, PROJECT, "status") != Some("archived")
        && attr(view, PROJECT, "removal").is_none()
    {
        return Completion::Lifted;
    }
    Completion::Unconverted
}

/// The project room of a completed project when the module set its protection: the project is
/// archived and its project room itself is protected, with no protected room above it. Lifting
/// that protection, writing and setting it again in one order then writes the project; a
/// protection from above (someone protected `projects`, say) belongs to someone else and stays.
/// `None` otherwise. Read as `sys`, a carrier of the module (it holds `protect` on the module's
/// rooms, so `room-protection` answers it).
pub(crate) fn own_protection(
    sys: &dyn Host,
    id: &str,
    view: &Value,
) -> Result<Option<String>, String> {
    if !archived(view) || protected_by(view).is_none() {
        return Ok(None);
    }
    let Some(room) = one_end(sys, id, "room")? else {
        return Ok(None);
    };
    // protected itself, not only through a room above it
    if sys.room_protection(&room)?["protectedBy"] != json!(room) {
        return Ok(None);
    }
    if let Some(parent) = one_end(sys, &room, "parent")?
        && !sys.room_protection(&parent)?["protectedBy"].is_null()
    {
        return Ok(None);
    }
    Ok(Some(room))
}

/// `projects.completed`: the project is completed, its rooms protected against writing.
pub(crate) fn completed_error(id: &str, room: &str) -> String {
    error(
        "projects.completed",
        "the project is completed: its rooms are protected against writing",
        json!({ "id": id, "room": room }),
        "reopen the project first (reopenProject), or go on in a copy",
    )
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

/// `state()`: the progress, overlaid by the state types that count (`st`) in rank order (on hold,
/// cancelled, archived; the last one wins); `closed` for a frozen archived project.
pub(crate) fn state(
    project: &Value,
    st: &BTreeSet<&'static str>,
    progress: &'static str,
) -> &'static str {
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
/// (`on_hold`, `cancelled`, `archived`; `archived` is what the surface calls completed),
/// `needsRepair` whether `NeedsRepair` is attached. A project that carries `Archived` but whose
/// protection someone lifted counts as reopened (`Completion::Lifted`): `archived` is left out and
/// the answer carries `protectionLifted: true` until the repair queue takes the type off. One being
/// archived for good between the two steps of `archiveProject` carries `archiving: true`. Reads the
/// project in the caller's identity, so whoever reads the project gets them.
pub fn project_state(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param_str(params, "project")
        .ok_or_else(|| bad_params("project", "give the ID of the project"))?;
    let p = get_kind(host, id, PROJECT, "project")?;
    let progress = progress(host, id)?;
    let mut st = states(&p);
    let lifted = !closed(&p) && completion(&p) == Completion::Lifted;
    if lifted {
        st.remove(ARCHIVED);
    }
    let mut out = json!({
        "project": id,
        "progress": progress,
        "state": state(&p, &st, progress),
        "states": names(&st),
        "needsRepair": carries(&p, NEEDS_REPAIR),
    });
    if lifted {
        out["protectionLifted"] = json!(true);
    }
    if !closed(&p) && completion(&p) == Completion::Freezing {
        out["archiving"] = json!(true);
    }
    Ok(out)
}

/// Whether the project is closed: frozen by `archiveProject` (only an archived project is).
pub(crate) fn closed(project: &Value) -> bool {
    project["frozen"] == true
}

/// Refuses a change to a closed project before anything is written: the kernel would refuse it
/// too (`object.frozen`), but without saying what to do instead.
pub(crate) fn refuse_closed(id: &str, project: &Value) -> Result<(), String> {
    if closed(project) {
        return Err(error(
            "projects.frozen",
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

/// The module's carrier `projects:clerk` (no `grant`), for a change the protection of a completed
/// project stops its manager from writing directly (taking `Archived` or `OnHold` off, which
/// needs the protection lifted first), once the caller holds `delete` on Archived and OnHold
/// through its profiles: projects:manager (through the seat `manager`) or projects:admin, the only
/// profiles of people that hold it (`manager_or_admin`, read as the clerk, from the assignments).
/// `may` cannot ask it: under the protection it answers `false` to everyone, the manager too, and
/// lifting the protection is what the clerk is for. An agent a person invited passes with a copy of
/// that person's projects:admin. `guardState` lets the clerk pass for that reason; nothing else
/// writes state types as the clerk.
fn clerk_for<'h>(
    host: &'h dyn Host,
    id: &str,
    what: &str,
    t: &str,
) -> Result<Box<dyn Host + 'h>, String> {
    let clerk = host.clerk()?;
    // the caller's role, read as the clerk (the protection of a completed project answers `may`
    // with `false`); for an invited agent, whose account the module cannot read, `may`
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
    // the kernel brings back the values of a type attached before: an earlier completion's mark
    // of the protection does not count for this one
    if t == ARCHIVED {
        values[PROTECTED_AT] = Value::Null;
        values[FREEZING_SINCE] = Value::Null;
    }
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
                "only an open project is put on hold; reopen a completed project first",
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
/// (its right to take `OnHold` off). The clerk unlinks `heldBy` in the same order: that needs
/// `write` on `OnHold`, which no profile of people holds. On a completed project it resumes out of
/// the completion: it reopens the project as `reopenProject` does (the protection lifted,
/// `Archived` off, the project queued for repair) and takes `OnHold` off in the same order, and
/// answers `reopened: true`. A project neither on hold nor completed stays as it is.
pub fn resume_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let (id, p) = begin(host, params)?;
    let mut st = states(&p);
    if st.contains(ON_HOLD) || st.contains(ARCHIVED) {
        refuse_closed(&id, &p)?;
    }
    // out of the completion: resuming reopens the project as well (`reopen`), in one order
    if st.contains(ARCHIVED) {
        return reopen(host, params, &id, true);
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

/// `closeProject` (the surface calls it "Complete"): `project`, optional `reason`,
/// `expectVersions`. Attaches `Archived` as the caller; the hook `settleAccess` then protects the
/// project room and its area rooms against writing in the same order, so the project, its rooms and what lies only
/// there are read only for everyone. On hold and cancelled stay as they are. A completed project
/// stays as it is, and so does one of an earlier version the repair queue still converts. One
/// whose protection was lifted (`Completion::Lifted`) is completed again: the clerk sets the
/// protection, after checking that the caller manages the project or administers projects.
pub fn close_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let why = reason(params)?;
    let (id, p) = begin(host, params)?;
    let mut st = states(&p);
    if st.contains(ARCHIVED) {
        let done = completion(&p);
        if closed(&p) || !matches!(done, Completion::Lifted | Completion::Freezing) {
            expected(params, &[])?;
            return Ok(answer(&id, &st, false));
        }
        expected(params, &[])?;
        let clerk = clerk_for(host, &id, "completes", ARCHIVED)?;
        // the clerk reads NeedsRepair, which the caller may not
        let p = peek_kind(clerk.as_ref(), &id, PROJECT, "project")?;
        let mut ops = vec![];
        if done == Completion::Freezing {
            // archiving for good is taken back: the project stays completed
            ops.extend(end_freezing(&p, &id));
        }
        ops.extend(completing_ops(clerk.as_ref(), &id, &p)?);
        clerk.order(&Value::Array(ops))?;
        return Ok(answer(&id, &st, true));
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

/// `reopenProject`: `project`, optional `expectVersions`. Lifts the protection of a completed
/// project and takes `Archived` off (and a deprecated `status` `archived`, and a removal begun by
/// an earlier build) in one order, as the module's carrier `projects:clerk`, after checking that
/// the caller manages the project or administers projects: the protection stops its manager from
/// doing it directly. The hook `settleAccess` then puts the project into the repair queue
/// (`NeedsRepair`, reason `after reopening`), which catches up with what the upgrade or a switched
/// on account left out meanwhile, and ends a group `archived` an earlier version left. On hold and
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
    let st = states(&p);
    if !st.contains(ARCHIVED) {
        expected(params, &[])?;
        // as `resumeProject`: nothing to take off, answered only to whoever could
        may_change(host, &id, "reopens")?;
        let mut out = answer(&id, &st, false);
        out["reopened"] = json!(false);
        return Ok(out);
    }
    refuse_closed(&id, &p)?;
    reopen(host, params, &id, false)
}

/// Reopens the archived project `id` as the clerk, after checking the caller (`clerk_for`):
/// `[unprotect its rooms, Archived off, legacy values cleared]` in one order; with `resume`
/// also `OnHold` off (`resumeProject` out of the completion). The protection of every room of the
/// completion (`completion_rooms`) is lifted whether or not the project room is still protected:
/// an administrator may have lifted only that one, and the area rooms would stay protected. Lifting
/// an unprotected room changes nothing, and a protection from a room above stays. An area room an
/// administrator protected on purpose is lifted as well.
fn reopen(host: &dyn Host, params: &Value, id: &str, resume: bool) -> Result<Value, String> {
    let what = if resume { "resumes" } else { "reopens" };
    let clerk = clerk_for(host, id, what, ARCHIVED)?;
    // the clerk reads every part, also a removal the caller may not see
    let p = peek_kind(clerk.as_ref(), id, PROJECT, "project")?;
    let mut st = states(&p);
    let mut ops = vec![];
    ops.extend(unprotect_ops(&completion_rooms(clerk.as_ref(), id)?));
    if carries(&p, ARCHIVED) {
        // the kernel brings the values back when `Archived` is attached again: an archiving for
        // good begun before must not count for a later completion
        if freezing(&p) {
            ops.push(json!({ "op": "update", "id": id, "types": { ARCHIVED: { FREEZING_SINCE: null } } }));
        }
        ops.extend(detach_ops(ARCHIVED, id));
    }
    if resume && carries(&p, ON_HOLD) {
        ops.extend(detach_ops(ON_HOLD, id));
    }
    let status = attr_str(&p, PROJECT, "status");
    let legacy = status == Some("archived") || (resume && status == Some("on_hold"));
    if legacy || attr(&p, PROJECT, "removal").is_some() {
        let mut values = json!({ "removal": null });
        if legacy {
            values["status"] = Value::Null;
        }
        ops.push(json!({ "op": "update", "id": id, "types": { PROJECT: values } }));
    }
    apply(clerk.as_ref(), params, id, ops)?;
    st.remove(ARCHIVED);
    if resume {
        st.remove(ON_HOLD);
    }
    let mut out = answer(id, &st, true);
    out["reopened"] = json!(true);
    Ok(out)
}

/// `archiveProject` (the surface calls it "Archive"): `project`, optional `expectVersions`. Freezes
/// a completed project for good, with its parts, as the module's carrier `projects:clerk`, after
/// checking that the caller holds `freeze` on the project (projects:manager, projects:admin; under
/// the protection `may` answers `false` to everyone, so the check reads the caller's role then).
/// The kernel freezes at the end of a call and checks each part against the protection as the
/// call's caller read it when the call began, so it takes two calls:
/// 1. on a completed project the clerk lifts the protection, asks whether the project freezes now
///    (`may`, for the handle that lifted it; `projects.not_freezable` otherwise, and the
///    protection stays), marks `freezingSince` at `Archived` and queues the freeze (`NeedsRepair`,
///    reason `archiving`): answers `closed: false, pending: true`;
/// 2. on a project being archived (`Completion::Freezing`) it takes that `NeedsRepair` off, freezes
///    the project and protects its rooms again, in one order: answers `closed: true`.
///
/// Call it again after `pending: true`; where nobody does, the repair queue finishes it within a
/// few minutes (`repair::archive_run`), and takes the archiving back if the freeze fails. Documents
/// and tasks in its rooms are not frozen; the protection keeps them read only. The caller does not
/// freeze it itself: the hook `guardFreeze` lets only the module's accounts freeze a project, so
/// there is one way for everyone. Without the right `projects.not_permitted`. Refused for a
/// project that is not completed (`projects.state_conflict`), also one whose protection was lifted
/// (it counts as reopened), and for one an earlier version left in its old form, with a deprecated
/// `status`, a removal begun or the group `archived` of 0.8 (`projects.not_converted`): frozen, it
/// would keep that form; and while `NeedsRepair` hangs at the project (`projects.not_freezable`).
/// An archived project (frozen) stays as it is. Answers `{project, states, changed, closed}`,
/// `closed` whether it is frozen now.
pub fn archive_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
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
            "complete the project first (closeProject); only a completed project is archived for good",
        ));
    }
    let legacy = attr_str(&p, PROJECT, "status").is_some_and(|v| !v.is_empty())
        || attr(&p, PROJECT, "removal").is_some();
    // a finding still at the project: frozen with it, it could never be settled
    if repair::is_finding(&p) {
        return Err(error(
            "projects.open_finding",
            "a project with a finding is not archived for good: frozen, the finding could not be settled any more",
            json!({ "id": id }),
            "look at the points of the finding, then run settleFinding for the project and archive it (archiveProject)",
        ));
    }
    let done = completion(&p);
    if legacy || done == Completion::Unconverted {
        return Err(error(
            "projects.not_converted",
            "a project an earlier version left in its old form is not archived for good: frozen, it would keep that form",
            json!({ "id": id }),
            "archive it once the repair queue has converted it (NeedsRepair gone)",
        ));
    }
    if done == Completion::Lifted {
        return Err(conflict(
            &id,
            "closed",
            "reopened",
            "the protection of the project was lifted, so it counts as reopened: complete it again (closeProject), then archive it",
        ));
    }
    let rooms = completion_rooms(clerk.as_ref(), &id)?;
    if done == Completion::Freezing {
        // the second step: this run began with the protection lifted, so the kernel freezes the
        // parts at its end; the protection is set again in the same run
        let mut ops = end_freezing(&p, &id);
        ops.push(json!({ "op": "freeze", "id": id }));
        ops.extend(protect_ops(&rooms));
        apply(clerk.as_ref(), params, &id, ops)?;
        let mut out = answer(&id, &st, true);
        out["closed"] = json!(true);
        return Ok(out);
    }
    if carries(&p, NEEDS_REPAIR) {
        return Err(not_freezable(&id));
    }
    // the first step: the protection lifted, then asked whether the project freezes now (`may`
    // answers for the handle that lifted it); otherwise the call fails and the protection stays
    clerk.order(&Value::Array(unprotect_ops(&rooms)))?;
    if !clerk.may(&id, "freeze")? {
        return Err(not_freezable(&id));
    }
    let expect = expected(params, &[id.as_str()])?;
    let ops = vec![
        json!({ "op": "update", "id": id, "types": { ARCHIVED: { FREEZING_SINCE: clerk.now() } } }),
        json!({ "op": "attach", "id": id, "type": NEEDS_REPAIR,
            "values": repair::fresh_needs_repair(REASON_ARCHIVE) }),
    ];
    clerk.order(&with_versions(Value::Array(ops), expect))?;
    let mut out = answer(&id, &st, true);
    out["closed"] = json!(false);
    out["pending"] = json!(true);
    Ok(out)
}

/// The operations that end archiving for good (`Completion::Freezing`): `FREEZING_SINCE` cleared
/// and the queue's `NeedsRepair` of it taken off.
pub(crate) fn end_freezing(p: &Value, id: &str) -> Vec<Value> {
    let mut ops =
        vec![json!({ "op": "update", "id": id, "types": { ARCHIVED: { FREEZING_SINCE: null } } })];
    if carries(p, NEEDS_REPAIR) && attr_str(p, NEEDS_REPAIR, "repairReason") == Some(REASON_ARCHIVE)
    {
        ops.push(json!({ "op": "detach", "id": id, "type": NEEDS_REPAIR }));
    }
    ops
}

/// `projects.not_freezable`: the project or a part cannot be frozen now.
fn not_freezable(id: &str) -> String {
    error(
        "projects.not_freezable",
        "the project or a part cannot be frozen now: work is still to do (NeedsRepair) or it carries a type the module may not freeze",
        json!({ "id": id }),
        "let the repair queue finish (NeedsRepair gone) or take off the type of the other module, then archive it again",
    )
}

/// Refuses unless the caller holds `freeze` on the project (`projects.not_permitted`). `may` also
/// answers `false` when the project or a part cannot be frozen now (`NeedsRepair` or other work
/// still to do, a type the right does not cover, the protection of a completed project); then the
/// clerk may not freeze it either, and the caller passes only where it holds the right through its
/// profiles, as the project's manager or an administrator of projects (`manager_or_admin`, read as
/// the clerk). Under the protection the clerk lifts it first and the freeze goes through; otherwise
/// the kernel names the reason when the clerk tries.
fn may_freeze(host: &dyn Host, clerk: &dyn Host, id: &str) -> Result<(), String> {
    if host.may(id, "freeze")?
        || (!clerk.may(id, "freeze")? && access::manager_or_admin(clerk, &host.me(), id)?)
    {
        return Ok(());
    }
    Err(error(
        "projects.not_permitted",
        "only who holds freeze on the project, its manager or an administrator of projects, archives it for good",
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
/// - a project is frozen only by `archiveProject`, which acts as the clerk (`projects.use_operation`);
/// - a party, step, dependency, folder, area or area entry only with its project
///   (`projects.freeze_with_project`);
/// - a role of the catalog never (`projects.role_frozen`).
pub fn guard_freeze(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let t = params["type"].as_str().unwrap_or("");
    let id = hook_id(params)?;
    match t {
        PROJECT => {
            // the clerk in `archiveProject`, the module's account in the repair queue finishing it
            if host.me() == host.clerk()?.me() || host.me() == host.system()?.me() {
                return Ok(json!({}));
            }
            Err(error(
                "projects.use_operation",
                "a project is frozen only by archiving it for good",
                json!({ "id": id, "operation": "projects:archiveProject" }),
                "complete the project (closeProject) and archive it for good with archiveProject",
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
            "archive the project for good with archiveProject",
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
    // first (taking a state type off a completed project, or `NeedsRepair` while archiving for good)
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
            "attach OnHold, Cancelled or Archived, or use holdProject, cancelProject or closeProject; the progress follows from the steps",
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
