//! What may happen at each reference end of the module's types (the "reference policies").
//!
//! The kernel checks the cardinality of a reference only at the end of an order, and a link at an
//! end of one target adds a second row rather than replacing the first. Hooks run after each
//! operation, so within one order an end of one target can name two targets, or none, for a
//! while. Every end the module reads access from therefore has a policy, and its guard refuses a
//! second target whatever else the object says:
//!
//! - `Module`: linked and unlinked by the module's account only (rooms, the project folder).
//! - `Once`: linked once; a second link is refused for everyone, the module's account included,
//!   and only the module's account unlinks it. The object goes with a delete.
//! - `OnceDetach`: as `Once`, but unlinked as the step before a delete (an area entry); the unlink
//!   and any later link are appointments, checked in `settleAccess`.
//! - `Replace`: one target; a link while one is linked is refused for everyone, so a change is an
//!   unlink and a link, each checked by the guard or `settleAccess` named in the table.
//! - `Handover`: `Party.who`. A link while someone is named is checked as an appointment and then
//!   the module's account unlinks the earlier `who`, before anything reads the party again.
//! - `Within`: a folder's parent: every target lies in the same project, and only the module's
//!   account unlinks it; a second parent in the same project changes no access.
//! - `Free`: changes no access, with the reason in the table (`docs/developer/hooks.md`).
//! - `Derived`: written by the kernel from a seat; nobody links it.

use super::*;

/// What may happen at one reference end.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Policy {
    Module,
    Once,
    OnceDetach,
    Replace,
    Handover,
    Within,
    Free,
    Derived,
}

impl Policy {
    /// The name the developer documentation uses.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn name(self) -> &'static str {
        match self {
            Policy::Module => "module",
            Policy::Once => "once",
            Policy::OnceDetach => "once (detach to delete)",
            Policy::Replace => "replace",
            Policy::Handover => "handover",
            Policy::Within => "within",
            Policy::Free => "free",
            Policy::Derived => "derived",
        }
    }
}

/// Every reference end of the module's types, with its policy and the hook that guards it
/// (phase `before` unless it is `settleAccess`; empty where nothing guards it). The ends a folder
/// type inherits from `base:Folder` are listed under the module's folder type.
pub(crate) const POLICIES: [(&str, &str, Policy, &str); 32] = [
    ("projects:Project", "room", Policy::Module, "guardEnds"),
    (
        "projects:Project",
        "attachedRoom",
        Policy::Module,
        "guardEnds",
    ),
    (
        "projects:Project",
        "generalRoom",
        Policy::Module,
        "guardEnds",
    ),
    ("projects:Project", "projectManager", Policy::Derived, ""),
    ("projects:Project", "projectMembers", Policy::Derived, ""),
    (
        "projects:Project",
        "attachments",
        Policy::Free,
        "settleAttachments",
    ),
    ("projects:Step", "stepProject", Policy::Replace, "guardPlan"),
    ("projects:Step", "stepLead", Policy::Derived, ""),
    ("projects:Step", "room", Policy::Module, "guardEnds"),
    ("projects:Step", "attachedRoom", Policy::Module, "guardEnds"),
    (
        "projects:Step",
        "attachments",
        Policy::Free,
        "settleAttachments",
    ),
    (
        "projects:Dependency",
        "successor",
        Policy::Replace,
        "guardPlan",
    ),
    (
        "projects:Dependency",
        "predecessor",
        Policy::Replace,
        "guardPlan",
    ),
    ("projects:OnHold", "heldBy", Policy::Free, ""),
    ("projects:Cancelled", "cancelledBy", Policy::Free, ""),
    ("projects:Archived", "archivedBy", Policy::Free, ""),
    ("projects:Party", "partyProject", Policy::Once, "guardParty"),
    ("projects:Party", "role", Policy::Replace, "guardParty"),
    ("projects:Party", "who", Policy::Handover, "settleAccess"),
    ("projects:Party", "area", Policy::Replace, "guardParty"),
    (
        "projects:ProjectFolder",
        "project",
        Policy::Module,
        "guardFolder",
    ),
    (
        "projects:ProjectFolder",
        "parent",
        Policy::Module,
        "guardFolder",
    ),
    (
        "projects:ProjectFolder",
        "of",
        Policy::Module,
        "guardFolder",
    ),
    ("projects:ProjectFolder", "items", Policy::Free, ""),
    ("projects:Folder", "parent", Policy::Within, "guardFolder"),
    ("projects:Folder", "of", Policy::Module, "guardFolder"),
    ("projects:Folder", "items", Policy::Free, ""),
    (
        "projects:Folder",
        "defaultArea",
        Policy::Replace,
        "guardFolder",
    ),
    ("projects:Area", "areaProject", Policy::Once, "guardArea"),
    ("projects:Area", "room", Policy::Module, "guardEnds"),
    (
        "projects:AreaAccess",
        "accessArea",
        Policy::OnceDetach,
        "guardArea",
    ),
    (
        "projects:AreaAccess",
        "accessRole",
        Policy::Replace,
        "guardArea",
    ),
];

/// The policy of end `end` of type `t`.
pub(crate) fn policy(t: &str, end: &str) -> Option<Policy> {
    POLICIES
        .iter()
        .find(|(x, e, ..)| *x == t && *e == end)
        .map(|(_, _, p, _)| *p)
}

fn fixed(t: &str, id: &str, end: &str) -> String {
    error(
        "projects.end_fixed",
        "this reference is kept by the module",
        json!({ "type": t, "id": id, "end": end }),
        "leave it to the module; it links and unlinks this end itself",
    )
}

fn set_once(t: &str, id: &str, end: &str) -> String {
    error(
        "projects.end_set",
        "this reference is set once and stays",
        json!({ "type": t, "id": id, "end": end }),
        "create a new object where you need another target, and delete this one",
    )
}

fn taken(t: &str, id: &str, end: &str, current: &[String]) -> String {
    error(
        "projects.end_taken",
        "this reference names one target, and names one already",
        json!({ "type": t, "id": id, "end": end, "current": current }),
        "unlink the current target first, in the same order, then link the new one",
    )
}

/// The rule of the policy of end `end` of type `t` for a link or unlink (`on`) of object `id`, in
/// the writer's identity (`host`), read as the module's account (`sys`). Ends without a policy
/// that guards in phase `before` pass; so does everything but a link or unlink.
pub(crate) fn check(
    host: &dyn Host,
    sys: &dyn Host,
    t: &str,
    on: &str,
    end: &str,
    id: &str,
) -> Result<(), String> {
    let Some(p) = policy(t, end) else {
        return Ok(());
    };
    let module = host.me() == sys.me();
    let current = || -> Result<Vec<String>, String> {
        match all_ends(sys, id, end) {
            Ok(x) => Ok(x),
            Err(e) if is_not_found(&e) || e.contains("\"reference.unknown_end\"") => Ok(vec![]),
            Err(e) => Err(e),
        }
    };
    match (p, on) {
        (Policy::Module, "link" | "unlink") if !module => Err(fixed(t, id, end)),
        (Policy::Once | Policy::OnceDetach, "link") => {
            if current()?.is_empty() {
                Ok(())
            } else {
                Err(set_once(t, id, end))
            }
        }
        (Policy::Once, "unlink") if !module => Err(set_once(t, id, end)),
        (Policy::Replace, "link") => {
            let now = current()?;
            if now.is_empty() {
                Ok(())
            } else {
                Err(taken(t, id, end, &now))
            }
        }
        _ => Ok(()),
    }
}

/// Hook `guardEnds` (phase `before`, a link or unlink at an end of policy `Module` that no other
/// guard covers: the rooms of a project, a step and an area): refused for everyone but the
/// module's account (`projects.end_fixed`). A project, step or area without its room would let
/// checks that read the room pass, and a second room would seat people in a room that is not
/// the object's.
pub fn guard_ends(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let sys = host.system()?;
    let t = params["type"].as_str().unwrap_or("");
    let on = params["on"].as_str().unwrap_or("");
    let end = params["end"].as_str().unwrap_or("");
    check(host, sys.as_ref(), t, on, end, id)?;
    Ok(json!({}))
}
