//! What may happen at each reference end of the module's types (the "reference policies").
//!
//! The kernel checks the maximum of an end at each link (`cardinality.violated`), so an end of one
//! target never names two after a link; a change is an unlink and then a link in one order, or a
//! `link` with `replace: true`, which ends the current target in the same step and runs its unlink
//! hooks first. Hooks run after each operation, so within one order such an end can name none for
//! a while, and kernels before that check let a link add a second target. Every end the module
//! reads access from therefore has a policy, and its guard refuses a second target whatever else
//! the object says:
//!
//! - `Module`: linked and unlinked by the module's account only (rooms, the project folder).
//! - `Once`: linked once; a second link is refused for everyone, the module's account included,
//!   also with `replace`, and only the module's account unlinks it. The object goes with a delete.
//! - `OnceDetach`: as `Once`, but unlinked as the step before a delete (an area entry); the unlink
//!   and any later link are role assignments, checked in `settleAccess`.
//! - `Replace`: one target; a plain link while one is linked is refused for everyone, so a change
//!   is an unlink and a link, or a link with `replace`, each part checked by the guard or
//!   `settleAccess` named in the table.
//! - `Handover`: `Party.who`. A change is an unlink and a link, or a link with `replace`, each an
//!   role assignment. Where a kernel still lets a second `who` be linked beside the first, that link
//!   is checked as a role assignment and then the module's account unlinks the earlier `who`.
//! - `Within`: a folder's parent: who manages the project moves the folder within it, and who
//!   manages both projects moves it into another, with a link with `replace` (the folder ends the
//!   order below a folder of projects).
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
/// that guards in phase `before` pass; so does everything but a link or unlink. `replace`: the
/// link is a `link` with `replace: true` (`replacing`), which ends the current target in the same
/// step; its unlink hooks guard that as an explicit unlink, so a `replace` end takes it. An end
/// set once (`once`) is not replaced either.
pub(crate) fn check(
    host: &dyn Host,
    sys: &dyn Host,
    t: &str,
    on: &str,
    end: &str,
    id: &str,
    replace: bool,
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
        (Policy::Replace, "link") if replace => Ok(()),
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
    check(host, sys.as_ref(), t, on, end, id, replacing(params))?;
    Ok(json!({}))
}

// ---------- types and part ends of other modules on the module's objects ----------

/// The module's types an object carries alone: at most one of them per object. Another of them,
/// attached beside it, would make the object a part of a second whole (an entry's `accessArea` at
/// a party) or let one guard judge what another type keeps.
pub(crate) const OWN_MAIN: [&str; 9] = [
    PROJECT,
    STEP,
    DEPENDENCY,
    parties::PARTY,
    parties::ROLE_KIND,
    folders::PROJECT_FOLDER,
    folders::FOLDER,
    areas::AREA,
    areas::AREA_ACCESS,
];

/// The module's types attached to a project only (its state and the repair mark).
const PROJECT_ONLY: [&str; 4] = [
    state::ON_HOLD,
    state::CANCELLED,
    state::ARCHIVED,
    state::NEEDS_REPAIR,
];

/// The supertypes of the module's folder types, which a folder carries along.
const FOLDER_SUPERTYPES: [&str; 2] = [folders::BASE_FOLDER, "base:Structure"];

/// Types of other modules a module object may carry: a task attached to a step, a party, a
/// folder, an area or a dependency (and the module's own finding on a project), with the types
/// `tasks` attaches to a task (its deadline, its marker of an open task, its escalation record).
/// Every other type of another module is refused: many of them bring an end `@partOf`, which would
/// make the module object a part of another module's object, deleted with it without the
/// module's delete guards.
pub(crate) const FOREIGN_ALLOWED: [&str; 4] = [
    "tasks:Task",
    "tasks:Deadline",
    "tasks:Open",
    "tasks:Escalation",
];

/// The ends `@partOf` that types of other modules (and the kernel's folder) bring to an object of
/// the module, with their policy: none of them is linked while the object carries one of the
/// module's types, for everyone, the module's account included. Linking one would make the module
/// object a part of another object, deleted with it; parts deleted with their whole run no delete
/// hook of their own, so a filled manager party, a step or an area would go past `guardDelete` and
/// `guardArea`. Each row is guarded by `guardTypes` on the link (phase `before`), and the object
/// gets no module type while one of them is linked (`guardTypes` on `attach`).
pub(crate) const FOREIGN_PART_ENDS: [(&str, &str); 3] = [
    ("tasks:Task", "parent"),
    (folders::BASE_FOLDER, "parent"),
    (folders::BASE_FOLDER, "of"),
];

fn foreign_type(id: &str, t: &str, types: &[String]) -> String {
    error(
        "projects.foreign_type",
        "an object of the module carries one type of the module, with the types of other modules the module allows beside it",
        json!({ "id": id, "type": t, "types": types }),
        "attach a task (tasks:Task) where you need one; keep other content in an object of its own and attach it to the project or step (attachments)",
    )
}

fn foreign_part(id: &str, end: &str) -> String {
    error(
        "projects.foreign_part",
        "an object of the module is a part of its own whole only",
        json!({ "id": id, "end": end }),
        "link the task or folder to the module object the other way round (as a subtask, a sub-folder), or keep it in an object of its own",
    )
}

/// The type of `types` that may not stand beside the others, if any: with one of the module's
/// main types (`OWN_MAIN`), only the module's state types on a project, the supertypes of its
/// folder types on a folder and the types of `FOREIGN_ALLOWED`. Objects without a main type of the
/// module are not judged.
pub(crate) fn misfit(types: &[String]) -> Option<String> {
    let mains: Vec<&String> = types
        .iter()
        .filter(|t| OWN_MAIN.contains(&t.as_str()))
        .collect();
    let main = mains.first()?.as_str();
    if let Some(second) = mains.get(1) {
        return Some((*second).clone());
    }
    let folder = main == folders::PROJECT_FOLDER || main == folders::FOLDER;
    types
        .iter()
        .find(|t| {
            let t = t.as_str();
            !(t == main
                || (main == PROJECT && PROJECT_ONLY.contains(&t))
                || (folder && FOLDER_SUPERTYPES.contains(&t))
                || FOREIGN_ALLOWED.contains(&t))
        })
        .cloned()
}

/// The types of `id` as the writer and the module's account see them (each may be kept from a
/// type the other reads), implied supertypes included; empty for an object neither reads.
pub(crate) fn types_seen(host: &dyn Host, sys: &dyn Host, id: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = vec![];
    for h in [host, sys] {
        // the types only: without its references (an account or a folder lists many)
        let v = match h.get_with(id, &[]) {
            Ok(v) => v,
            Err(e) if is_not_found(&e) => continue,
            Err(e) => return Err(e),
        };
        let listed = v["types"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["type"].as_str().or_else(|| t.as_str()));
        let parts = v["parts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["type"].as_str());
        for t in listed.chain(parts) {
            if !out.iter().any(|x| x == t) {
                out.push(t.to_string());
            }
        }
    }
    Ok(out)
}

/// The types the operation of a hook creates the new object with (a create, or an object of a
/// clone, which hooks see as a create): the names under `types`.
pub(crate) fn op_types(params: &Value) -> Vec<String> {
    params["op"]["types"]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default()
}

/// Hook `guardTypes` (phase `before`), for everyone, the module's account included:
/// - on `attach` (on every type of the module; the kernel runs it for every type the object
///   carries and the type attached): the object's types after the attach fit (`misfit`,
///   `projects.foreign_type`), and an object that gets one of the module's main types has none of
///   the foreign part ends (`FOREIGN_PART_ENDS`) linked (`projects.foreign_part`);
/// - on `create` (of every type of the module; an attach comes as `create` as well and is judged
///   by the hook on `attach`): the types created fit; a module object created into the whole of
///   another object (`sameWholeAs`) carries no foreign type, whose part end that create could
///   link (kept beside the link hook below, which kernels after 0.13.0-beta.4.1 run for that link);
/// - on `link` of a foreign part end (`tasks:Task.parent`, `base:Folder.of`): refused while the
///   object at that end carries a main type of the module (the ends of a folder of projects are
///   `guardFolder`'s, which this leaves to it); and
///   `base:Folder.of` is not linked to an object of the module (`projects.end_fixed`) but by the
///   module's account: the folder would lie in the module object's rooms as its part.
///   The new object of a create or clone (the hook parameter `new`) is judged by the types of the
///   operation; any other object that neither the writer nor the module's account reads is
///   refused (`projects.not_permitted`, `params.art: "link"`).
pub fn guard_types(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let sys = host.system()?;
    let sys = sys.as_ref();
    let on = params["on"].as_str().unwrap_or("");
    match on {
        "attach" => {
            let id = hook_id(params)?;
            let named = params["typeName"].as_str().unwrap_or("");
            let mut types = types_seen(host, sys, id)?;
            if !named.is_empty() && !types.iter().any(|t| t == named) {
                types.push(named.to_string());
            }
            if let Some(t) = misfit(&types) {
                return Err(foreign_type(id, &t, &types));
            }
            if OWN_MAIN.contains(&named) {
                for (t, end) in FOREIGN_PART_ENDS {
                    if types.iter().any(|x| x == t) && !linked_ends(host, sys, id, end)?.is_empty()
                    {
                        return Err(foreign_part(id, end));
                    }
                }
            }
            Ok(json!({}))
        }
        "create" => {
            let op = &params["op"];
            if op["op"] == "attach" {
                return Ok(json!({}));
            }
            let types: Vec<String> = op["types"]
                .as_object()
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default();
            let id = params["id"].as_str().or(op["ref"].as_str()).unwrap_or("");
            if let Some(t) = misfit(&types) {
                return Err(foreign_type(id, &t, &types));
            }
            let own = types.iter().any(|t| OWN_MAIN.contains(&t.as_str()));
            let foreign = types.iter().find(|t| FOREIGN_ALLOWED.contains(&t.as_str()));
            if own
                && let Some(t) = foreign
                && !op["sameWholeAs"].is_null()
            {
                return Err(foreign_part(id, &format!("{t} (sameWholeAs)")));
            }
            Ok(json!({}))
        }
        "link" => {
            let id = hook_id(params)?;
            let end = params["end"].as_str().unwrap_or("");
            let t = params["type"].as_str().unwrap_or("");
            // the new object of a create or clone does not exist yet: its types are the
            // operation's; any other object neither the writer nor the module's account reads is
            // refused rather than judged as one without types
            let types = if new_end(params) == Some("id") {
                op_types(params)
            } else {
                let seen = types_seen(host, sys, id)?;
                if seen.is_empty() {
                    return Err(unseen_link(id, end));
                }
                seen
            };
            // the ends of `base:Folder` at a folder of projects are `guardFolder`'s (`within`,
            // `module`)
            let own_folder = t == folders::BASE_FOLDER
                && types
                    .iter()
                    .any(|x| x == folders::FOLDER || x == folders::PROJECT_FOLDER);
            if own_folder {
                return Ok(json!({}));
            }
            if types.iter().any(|x| OWN_MAIN.contains(&x.as_str())) {
                return Err(foreign_part(id, end));
            }
            if (t, end) == (folders::BASE_FOLDER, "of") && host.me() != sys.me() {
                let other = param_str(params, "other").unwrap_or("");
                let other_types = if new_end(params) == Some("other") {
                    op_types(params)
                } else if other.is_empty() {
                    vec![]
                } else {
                    types_seen(host, sys, other)?
                };
                if other_types.iter().any(|x| x.starts_with("projects:")) {
                    return Err(fixed(folders::BASE_FOLDER, id, end));
                }
            }
            Ok(json!({}))
        }
        _ => Ok(json!({})),
    }
}

/// The targets at `end` of `id`, as the module's account reads them, else as the writer does.
fn linked_ends(
    host: &dyn Host,
    sys: &dyn Host,
    id: &str,
    end: &str,
) -> Result<Vec<String>, String> {
    for h in [sys, host] {
        match all_ends(h, id, end) {
            Ok(x) => return Ok(x),
            Err(e) if is_not_found(&e) || e.contains("\"reference.unknown_end\"") => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(vec![])
}
