//! The folders of a project: the project folder (`projects:ProjectFolder`, a folder type of the
//! kernel's `base:Folder` and a part of the project) and the folders in it (`projects:Folder`,
//! sub-folders over `base:Folder.parent`, each a part of its parent folder).
//!
//! A folder orders documents, mails and tasks without giving rights: filing is a link in
//! `base:Folder.items` (`@weak`), which needs write on the folder and read on the object; the
//! object stays in its rooms. The folders lie where the project lies, in the project room, as
//! parts of the project. A folder that names an area at `defaultArea` lies in the area's room as
//! well, through the placement rule `folderInArea`; its sub-folders go along as its parts.
//!
//! The module creates the project folder with the project (hook `settleAccess` on the project's
//! create), moves a cloned folder into the copy's project room, and keeps folders below the
//! project folder of their project (hook `guardFolder`). Who files into which folder follows from
//! the profiles: the manager writes every folder of the project, a role with access write the
//! folders in its areas.

use super::*;

/// The folder type of the module: one per project, a part of it.
pub const PROJECT_FOLDER: &str = "projects:ProjectFolder";
/// A folder in the folder of a project.
pub const FOLDER: &str = "projects:Folder";
/// The kernel's folder type, which holds `parent` and `items`.
pub(crate) const BASE_FOLDER: &str = "base:Folder";

/// Most levels the module walks up a chain of folders to find its project folder.
const MAX_LEVELS: usize = 256;
/// Most sub-folders (at every level below it) a folder may bring along when it is hung into a
/// project or moved within one or into another (`moveFolder`): the walk reads each one and its
/// ends, and the kernel moves the placements of each (a move of 200 took 4 to 5.7 s and 6 900 to
/// 8 400 statements).
pub(crate) const MAX_SUB_FOLDERS: usize = 200;
/// Most sub-folders (at every level below it) `removeFolder` deletes with a folder: the kernel
/// deletes each with its checks and the delete hook of each, which passes after one read when its
/// folder is deleted with it. That took about 69 statements and 0.04 s per sub-folder (200 in 8.0
/// to 8.3 s at moderate load, too near the kernel's limit of 10 s for one call), so the bound is
/// lower than that of a move: 150, about 6 s.
pub(crate) const MAX_REMOVED_FOLDERS: usize = 150;

/// The live project folder of `project`, if it has one.
pub(crate) fn project_folder(sys: &dyn Host, project: &str) -> Result<Option<String>, String> {
    for x in all_ends(sys, project, "projectFolder")? {
        if bare(sys, &x)?.is_some() {
            return Ok(Some(x));
        }
    }
    Ok(None)
}

/// The project folder of a new project, in the project room and linked to the project, named as
/// the project. Created with its folder type only (the kernel adds `base:Folder` as the supertype),
/// so that `projects:ProjectFolder` is the type it was created with. Nothing while the project has
/// one or has no room yet.
pub(crate) fn ensure_project_folder(sys: &dyn Host, project: &str) -> Result<(), String> {
    let Some(p) = live_with(sys, project, &["room"])? else {
        return Ok(());
    };
    if project_folder(sys, project)?.is_some() {
        return Ok(());
    }
    let Some(room) = one_ref(&p, "room") else {
        return Ok(());
    };
    let name = attr_str(&p, PROJECT, "name").unwrap_or(project).to_string();
    let x = local("projectFolder", project);
    sys.order(&json!([
        { "op": "create", "ref": x, "room": room, "types": { PROJECT_FOLDER: { "name": name } } },
        { "op": "link", "reference": "projects:ProjectFolder.project", "from": x, "to": project },
    ]))?;
    Ok(())
}

/// The project folder at the top of the chain of folders `id` lies in (`id` itself when it is
/// one), as `sys` reads it; `None` for a folder that is not below the folder of a project.
pub(crate) fn top_of(sys: &dyn Host, id: &str) -> Result<Option<String>, String> {
    let mut seen: Vec<String> = vec![];
    let mut next = Some(id.to_string());
    while let Some(x) = next {
        if seen.contains(&x) || seen.len() >= MAX_LEVELS {
            return Ok(None);
        }
        // the end `parent` only: a folder's full view lists its sub-folders and what it files,
        // each checked for read
        let Some(v) = live_with(sys, &x, &["parent"])? else {
            return Ok(None);
        };
        if carries(&v, PROJECT_FOLDER) {
            return Ok(Some(x));
        }
        seen.push(x);
        next = one_ref(&v, "parent");
    }
    Ok(None)
}

/// The project of a folder of projects (or of the project folder), if it lies below one.
pub(crate) fn project_of_folder(sys: &dyn Host, id: &str) -> Result<Option<String>, String> {
    let Some(top) = top_of(sys, id)? else {
        return Ok(None);
    };
    Ok(live_with(sys, &top, &["project"])?.and_then(|v| one_ref(&v, "project")))
}

/// A cloned project folder or folder (hook `settleAccess` on create with `clonedFrom`): the
/// kernel creates every object of a clone in `projects`; the folder moves into the project room of
/// the copy it belongs to. Nothing for a folder of no project.
pub(crate) fn settle_cloned_folder(
    host: &dyn Host,
    sys: &dyn Host,
    id: &str,
    lone: bool,
) -> Result<(), String> {
    // a cloned project folder is the folder of the copied project, and its only one: a clone of
    // the folder alone (which hangs at the same project) or of one without a project is refused
    if let Some(v) = live_with(sys, id, &["project"])?
        && carries(&v, PROJECT_FOLDER)
    {
        // refused where the copy has no project or a project folder besides this one
        let not_the_only_one = match one_ref(&v, "project") {
            Some(p) => all_ends(sys, &p, "projectFolder")?.len() > 1,
            None => true,
        };
        if not_the_only_one {
            return Err(made_by_module("clone"));
        }
    }
    let Some(project) = project_of_folder(sys, id)? else {
        return Ok(());
    };
    // a copy of a folder alone hangs below its source's parent without a link event: hanging a
    // folder into a project is the manager's (a folder copied with its project lands in the copy)
    if lone && host.me() != sys.me() {
        manages(host, sys, &project, id, "create")?;
    }
    if let Some(room) = one_end(sys, &project, "room")? {
        access::lie_only_in(sys, id, &room)?;
    }
    Ok(())
}

/// `settleAccess` for a folder of projects created other than as a copy. A plain create links
/// nothing; a create with `sameWholeAs` hangs the folder below the model's parent (or makes it a
/// part of the model's whole over `of`) inside the create, and the kernel runs no link hook for
/// that. The rules of `guardFolder` for hanging a new folder in run here, as the writer: `of` is
/// the module's (`projects.end_fixed`), a folder below a project is hung in by its manager or an
/// administrator of projects, lying of its own only in rooms its parent lies in.
pub(crate) fn settle_new_folder(host: &dyn Host, sys: &dyn Host, id: &str) -> Result<(), String> {
    if host.me() == sys.me() {
        return Ok(());
    }
    let Some(v) = live_with(sys, id, &["of", "parent"])? else {
        return Ok(());
    };
    if !refs_of(&v, "of").is_empty() {
        return Err(error(
            "projects.end_fixed",
            "this reference is kept by the module",
            json!({ "type": FOLDER, "id": id, "end": "of" }),
            "create the folder below a folder of the project (parent) instead",
        ));
    }
    let Some(parent) = sole_ref(&v, "parent")? else {
        return Ok(());
    };
    let Some(project) = project_of_folder(sys, &parent)? else {
        return Err(moves(id, "parent"));
    };
    manages(host, sys, &project, id, "create")?;
    in_parent_rooms(sys, id, &v, &parent)
}

/// Refused (`projects.folder_room`) where the folder lies of its own in a room its parent does not
/// lie in, of any origin.
fn in_parent_rooms(sys: &dyn Host, id: &str, v: &Value, parent: &str) -> Result<(), String> {
    let allowed = bare(sys, parent)?
        .map(|t| rooms_any(&t))
        .unwrap_or_default();
    let own = access::own_rooms(v);
    if own.iter().any(|r| !allowed.contains(r)) {
        return Err(error(
            "projects.folder_room",
            "a folder hung into a project lies of its own only in rooms its parent folder lies in",
            json!({ "id": id, "rooms": own, "allowed": allowed }),
            "create it in the project room, or in another room its parent folder lies in; name a default area to have it lie in an area's room as well",
        ));
    }
    Ok(())
}

/// Hook `checkFolders` (phase `transaction`, on the module's folder types for `part`, as the
/// module's first carrier): every folder below a folder of projects is a `projects:Folder`
/// (`projects.folder_plain`). A folder created with `sameWholeAs` a folder of projects hangs below
/// that folder's parent inside the create, without the link event the hook on linking `parent`
/// (`guardFolder`) sees; the kernel notes the whole as changed (`part`), and this check reads its
/// sub-folders on the end state. It runs on the module's own folder types only, so it stops no
/// other module's folders.
pub fn check_folders(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let list = params["changed"].as_array().ok_or_else(|| {
        bad_params(
            "changed",
            "transaction hooks are called by the kernel with the changed objects",
        )
    })?;
    for c in list {
        if c["deleted"] == true {
            continue;
        }
        let Some(id) = c["id"].as_str() else {
            continue;
        };
        // a folder of projects unlinked from its parent (moved within its project) ends the order
        // below a new one. A folder that hung nowhere before (created, not hung in yet) has an
        // `unlink` here only when an item is unfiled from it in the same order; such an order
        // hangs it in first
        let unlinked = c["kinds"]
            .as_array()
            .is_some_and(|k| k.iter().any(|x| x == "unlink"));
        if unlinked
            && let Some(v) = live_with(host, id, &["parent"])?
            && carries(&v, FOLDER)
            && refs_of(&v, "parent").is_empty()
        {
            return Err(error(
                "projects.folder_moves",
                "a folder stays below the folder of its project",
                json!({ "id": id, "end": "parent" }),
                "move a folder with a link of its new parent with replace: true",
            ));
        }
        for child in all_ends(host, id, "children")? {
            if let Some(v) = bare(host, &child)?
                && !carries(&v, FOLDER)
            {
                return Err(plain(&child, id));
            }
        }
    }
    Ok(json!({}))
}

/// A project folder created or attached other than by the module or as the folder of a copied
/// project (`how`: `create`, `attach` or `clone`).
fn made_by_module(how: &str) -> String {
    error(
        "projects.folder_fixed",
        "the folder of a project is created by the module with its project, or along with a copy of the project",
        json!({ "type": PROJECT_FOLDER, "op": how }),
        "create folders in the project folder as projects:Folder; copy the whole project to copy its folder",
    )
}

/// Hook `guardFolder` on the create of a project folder (phase `before`, also for an attach and
/// for each object of a clone): only the module's account creates one, and a clone (`clonedFrom`)
/// takes one along; `settleAccess` checks after the clone that it is the folder of the copied
/// project. Attaching the type to an object is refused to everyone else: the module would then
/// keep that object from being deleted.
fn guard_folder_create(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let sys = host.system()?;
    if host.me() == sys.me() {
        return Ok(json!({}));
    }
    if params["op"]["op"] == "attach" {
        return Err(made_by_module("attach"));
    }
    if params["clonedFrom"].is_string() {
        return Ok(json!({}));
    }
    Err(made_by_module("create"))
}

/// `linked`: whether the project folder is linked to a project already (an existing one hung
/// below another folder), or a new one (created as a sub-folder with that type named).
fn fixed(id: &str, end: &str, linked: bool) -> String {
    error(
        "projects.folder_fixed",
        "the folder of a project belongs to its project, is created and deleted with it, and hangs below no other folder",
        json!({ "id": id, "end": end }),
        match (end, linked) {
            ("parent", false) => {
                "create folders in it as projects:Folder (the route for sub-folders does so by default)"
            }
            ("parent", true) => {
                "the project folder stays at the top of its project's folders; move a projects:Folder instead"
            }
            _ => "file into the project folder, or create folders in it",
        },
    )
}

fn moves(id: &str, end: &str) -> String {
    error(
        "projects.folder_moves",
        "a folder stays below the folder of its project",
        json!({ "id": id, "end": end }),
        "link parent to the project folder or to another folder of the same project",
    )
}

/// Refused unless the writer manages the project or administers projects.
fn manages(
    host: &dyn Host,
    sys: &dyn Host,
    project: &str,
    id: &str,
    what: &str,
) -> Result<(), String> {
    if access::role_or_right(sys, host, project, &format!("write@{PROJECT}"), false)? {
        return Ok(());
    }
    Err(error(
        "projects.not_permitted",
        "only the project's manager or an administrator of projects renames, moves and deletes its folders",
        json!({ "id": id, "art": what }),
        "ask the project's manager or an administrator of projects",
    ))
}

fn plain(id: &str, target: &str) -> String {
    error(
        "projects.folder_plain",
        "only folders of projects (projects:Folder) hang below the module's folders",
        json!({ "id": id, "parent": target }),
        "create it as projects:Folder: the route for sub-folders does so by default below the module's folders",
    )
}

/// The rooms a viewed object lies in, of every origin (its own, by a rule, through a whole).
fn rooms_any(view: &Value) -> Vec<String> {
    let mut out = rooms_of(view);
    for p in view["placements"].as_array().into_iter().flatten() {
        if let Some(r) = p["room"].as_str()
            && !out.iter().any(|x| x == r)
        {
            out.push(r.to_string());
        }
    }
    out
}

/// Refused (`projects.folder_plain`) if a folder below `id`, at any depth, is not a
/// `projects:Folder`: a folder hung into a project brings only folders of projects along, also
/// one that got its type after its sub-folders hung below it. A folder with more than
/// [`MAX_SUB_FOLDERS`] sub-folders is refused (`projects.too_many_folders`), counted as
/// `more_below` counts (a sub-folder that cannot be read or was deleted in the open order
/// included). A folder below it
/// that names a default area names one of `project` (`projects.area_foreign`): a folder moved out
/// of one project and into another (`unlink parent`, then `link parent`) brings no area of the
/// first along.
fn only_folders_below(sys: &dyn Host, id: &str, project: &str) -> Result<(), String> {
    let mut seen: BTreeSet<String> = BTreeSet::from([id.to_string()]);
    let mut subs = 0usize;
    let mut level = vec![id.to_string()];
    while !level.is_empty() {
        let mut next = vec![];
        for x in &level {
            for c in all_ends(sys, x, "children")? {
                if !seen.insert(c.clone()) {
                    continue;
                }
                // counted as `more_below` counts: a sub-folder the module's account does not
                // read, or one deleted in the open order, counts against the bound as well, and
                // nothing below it is looked at
                subs += 1;
                if subs > MAX_SUB_FOLDERS {
                    return Err(too_many_folders(id));
                }
                let Some(cv) = live_with(sys, &c, &["defaultArea"])? else {
                    continue;
                };
                if !carries(&cv, FOLDER) {
                    return Err(plain(&c, x));
                }
                area_fits(sys, &c, &cv, project)?;
                next.push(c);
            }
        }
        level = next;
    }
    Ok(())
}

/// Refused (`projects.too_many_folders`) when more than [`MAX_SUB_FOLDERS`] folders hang below
/// `id`, at any depth: a folder moved within its project takes them along, as one hung in does.
fn count_below(sys: &dyn Host, id: &str) -> Result<(), String> {
    if more_below(sys, id, MAX_SUB_FOLDERS)? {
        return Err(too_many_folders(id));
    }
    Ok(())
}

/// Whether more than `max` folders hang below `id`, at any depth. Reads only the ends `children`
/// (every folder below a folder of a project is a `projects:Folder` already), and stops past the
/// bound.
fn more_below(sys: &dyn Host, id: &str, max: usize) -> Result<bool, String> {
    let mut seen: BTreeSet<String> = BTreeSet::from([id.to_string()]);
    let mut level = vec![id.to_string()];
    while !level.is_empty() {
        let mut next = vec![];
        for x in &level {
            for c in all_ends(sys, x, "children")? {
                if !seen.insert(c.clone()) {
                    continue;
                }
                if seen.len() - 1 > max {
                    return Ok(true);
                }
                next.push(c);
            }
        }
        level = next;
    }
    Ok(false)
}

fn too_many_folders(id: &str) -> String {
    error(
        "projects.too_many_folders",
        "the folder has more sub-folders than a folder hung into a project or moved within it may bring along",
        json!({ "id": id, "max": MAX_SUB_FOLDERS }),
        "move its sub-folders in smaller parts, or create the folders where they belong",
    )
}

/// Refused (`projects.area_foreign`) when the folder viewed as `v` names a default area that is
/// not one of `project`.
fn area_fits(sys: &dyn Host, id: &str, v: &Value, project: &str) -> Result<(), String> {
    let Some(area) = one_ref(v, "defaultArea") else {
        return Ok(());
    };
    if areas::project_of_area(sys, &area)?.as_deref() == Some(project) {
        return Ok(());
    }
    Err(error(
        "projects.area_foreign",
        "the area belongs to another project",
        json!({ "project": project, "id": id, "area": area }),
        "unlink the folder's defaultArea first, in the same order, or name an area of the same project",
    ))
}

fn other_end(params: &Value) -> Result<&str, String> {
    param_str(params, "other")
        .ok_or_else(|| bad_params("other", "hooks on links are called with the other end"))
}

/// Whether the hook runs on a folder of projects (`projects:Folder`, the hook on that type) deleted
/// along with the folder the order deletes (`deletedWith`, a delete, not a detach): a sub-folder of
/// a folder of projects (or of a project folder) is one of its parts, below it in the same
/// project, and `guardFolder` judged the delete of that folder already, in the same identity,
/// before the kernel runs the hooks of its parts. Judging every sub-folder again would walk the
/// chain above it and ask for the manager once per sub-folder (about 140 statements and 0.1 s
/// each, beyond the time of one call at 50 to 100 sub-folders). Reads the deleted folder alone; a
/// part deleted with anything else (a project, an object of another type) is judged as usual, and
/// so is the hook on `projects:ProjectFolder`: a project folder is deleted by the module's account
/// only, also when it hangs below another folder. This leans on `guardTypes`: a folder of
/// projects carries no other main type of the module and is a part of no object of another
/// module, so skipping this hook skips no judgement of a project, step or project folder carried
/// by the same object (their own hooks run for those types).
fn deleted_with_its_folder(sys: &dyn Host, params: &Value) -> Result<bool, String> {
    let Some(whole) = params["deletedWith"].as_str() else {
        return Ok(false);
    };
    if params["type"] != FOLDER
        || params["op"]["op"] != "delete"
        || params["id"].as_str() == Some(whole)
    {
        return Ok(false);
    }
    Ok(bare(sys, whole)?.is_some_and(|w| carries(&w, FOLDER) || carries(&w, PROJECT_FOLDER)))
}

/// Hook `guardFolder` (phase `before`), in the writer's identity; the module's account passes.
/// It runs on `base:Folder` only for `link parent` (every folder of the tenant, the module's own
/// included), and on the module's folder types for their own ends, `parent`, updates and deletes:
/// - a folder of another type (a plain `base:Folder` included) is not hung below one of the
///   module's folders, in a project or not yet (`projects.folder_plain`); with a new parent that is
///   none of the module's folders it passes after one read. The kernel checks the parent itself
///   (writable, not frozen, no cycle), not this: it keeps every folder of a project a
///   `projects:Folder`, which the profiles' rights reach at every level, while the kernel carries
///   a right on a folder type through `parent` one level down only;
/// - the project folder (`projects:ProjectFolder`) is created and attached by the module only, or
///   taken along by a clone of its project (`projects.folder_fixed`); it is linked to its project and unlinked from it,
///   deleted and hung below another folder by the module only (`projects.folder_fixed`); renamed
///   by the project's manager or an administrator of projects;
/// - a folder (`projects:Folder`) hangs below the project folder of a project or below another
///   folder of it (`projects.folder_moves`). Only the project's
///   manager or an administrator of projects hangs a new folder in (one that lies of its own only
///   in rooms its new parent lies in, `projects.folder_room` otherwise, and has only
///   `projects:Folder`s below it, `projects.folder_plain` otherwise), moves it (with at most
///   `MAX_SUB_FOLDERS` below it, as hanging in: `projects.too_many_folders`), renames it, or links or
///   unlinks its `defaultArea` (`projects.not_permitted`), an area of the same project
///   (`projects.area_foreign`), one at a time (`projects.end_taken` while one is linked, for
///   everyone); `of` is linked and unlinked by the module's account only (`projects.end_fixed`);
///   a move is a link of the new parent with `replace: true` (the kernel refuses a second parent
///   with `cardinality.violated`, and unlinking the only parent of a folder that lies nowhere else
///   with `object.last_room`): its unlink of the old parent is asked of who manages the folder's
///   project, its link of who manages the new parent's project, so a move into another project
///   needs both and is judged as hanging a folder in (rooms, folders below, default areas: one of
///   the first project is `projects.area_foreign`); `checkFolders` refuses a folder left without
///   a parent at the end of an order;
///   the type is not detached (`projects.folder_type_fixed`); a plain delete passes.
pub fn guard_folder(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if params["on"] == "create" {
        return guard_folder_create(host, params);
    }
    let id = hook_id(params)?;
    let boxed = host.system()?;
    // the chain of folders above is read once per call, also where a move reads it for both ends
    let memo = super::memo::Memo::new(boxed.as_ref());
    let sys: &dyn Host = &memo;
    let on = params["on"].as_str().unwrap_or("");
    let end = params["end"].as_str().unwrap_or("");
    if on == "delete" && deleted_with_its_folder(sys, params)? {
        return Ok(json!({}));
    }
    // the policy of a folder's end first, the module's account included: `of` is the module's,
    // a second default area is refused whatever else the folder names (a project folder's ends
    // are all the module's: `projects.folder_fixed` below)
    let replace = replacing(params);
    if (on == "link" || on == "unlink") && params["type"] == FOLDER {
        super::ends::check(host, sys, FOLDER, on, end, id, replace)?;
    }
    if host.me() == sys.me() {
        return Ok(json!({}));
    }
    // the ends the rules below look at; a folder's full view lists its sub-folders and what it
    // files, each checked for read
    let Some(v) = live_with(sys, id, &["project", "defaultArea"])? else {
        if on != "link" {
            return Ok(json!({}));
        }
        // the new folder of a create with `sameWholeAs` or of a clone (the kernel runs the link
        // hooks of its links before the folder is made, naming it in `new`): judged by the types
        // of the operation. Hung below one of the module's folders only as a projects:Folder, and
        // only by who manages that folder's project; what hangs below it, and its rooms, are
        // checked again after the create (`checkFolders`, `settleAccess`). Any other folder the
        // module's account does not read: on `base:Folder.parent`, judged by its types as the
        // writer sees them (as `guardTypes` does): refused where nobody reads it or the writer
        // sees one of the module's folder types, otherwise a folder of another module (in a room
        // the module does not read, a parked one) that moves freely unless its new parent is one
        // of the module's folders. A link at any other end is refused
        if new_end(params) != Some("id") {
            if (on, end) != ("link", "parent") {
                return Err(super::unseen_link(id, end));
            }
            let seen = super::ends::types_seen(host, sys, id)?;
            if seen.is_empty() || seen.iter().any(|t| t.starts_with("projects:")) {
                return Err(super::unseen_link(id, end));
            }
            let target = other_end(params)?;
            if bare(sys, target)?
                .is_some_and(|t| carries(&t, PROJECT_FOLDER) || carries(&t, FOLDER))
            {
                return Err(plain(id, target));
            }
            return Ok(json!({}));
        }
        if (on, end) == ("link", "parent") {
            let target = other_end(params)?;
            let types = super::ends::op_types(params);
            let ours = |t: &str| types.iter().any(|x| x == t);
            let target_ours = bare(sys, target)?
                .is_some_and(|t| carries(&t, PROJECT_FOLDER) || carries(&t, FOLDER));
            if ours(FOLDER) {
                let Some(to) = project_of_folder(sys, target)? else {
                    return Err(moves(id, "parent"));
                };
                manages(host, sys, &to, id, "create")?;
            } else if target_ours {
                return Err(plain(id, target));
            }
        }
        return Ok(json!({}));
    };
    let detach = params["op"]["op"] == "detach";
    if !carries(&v, PROJECT_FOLDER) && !carries(&v, FOLDER) {
        // a folder of another type (the hook on `base:Folder` runs only for `link parent`): kept
        // out of the module's folders, also of one that is in no project yet (it could be hung
        // in later). The new parent decides: one that is none of the module's folders ends the
        // check after one read
        if (on, end) != ("link", "parent") {
            return Ok(json!({}));
        }
        let target = other_end(params)?;
        let ours =
            bare(sys, target)?.is_some_and(|t| carries(&t, PROJECT_FOLDER) || carries(&t, FOLDER));
        if ours {
            return Err(plain(id, target));
        }
        return Ok(json!({}));
    }
    if carries(&v, PROJECT_FOLDER) {
        return match (on, end) {
            ("update", _) => match one_ref(&v, "project") {
                Some(project) => manages(host, sys, &project, id, "rename").map(|_| json!({})),
                None => Ok(json!({})),
            },
            _ => Err(fixed(id, end, one_ref(&v, "project").is_some())),
        };
    }
    let current = project_of_folder(sys, id)?;
    match (on, end) {
        ("delete", _) if detach => Err(error(
            "projects.folder_type_fixed",
            "a folder of a project keeps its type projects:Folder",
            json!({ "id": id }),
            "delete the folder instead (removeFolder), or move it within the project",
        )),
        // a folder of a project goes by its manager or an administrator of projects (removeFolder
        // deletes as the caller), not by a profile given directly at the project room. The same
        // for a sub-folder deleted along with its parent: the kernel's `parent` is foreign to the
        // module, so its delete hooks run for every folder below (`deletedWith` the folder deleted)
        ("delete", _) => match current {
            Some(project) if host.me() != sys.me() => {
                manages(host, sys, &project, id, "delete").map(|_| json!({}))
            }
            _ => Ok(json!({})),
        },
        ("link", "parent") => {
            let target = other_end(params)?;
            let Some(to) = project_of_folder(sys, target)? else {
                return Err(moves(id, "parent"));
            };
            match current {
                // a folder that hangs in a project already: moved within it, by its manager. A
                // plain link beside its parent is refused by the kernel (`cardinality.violated`);
                // into another project only with `replace` (below)
                Some(from) if from != to && !replace => Err(moves(id, "parent")),
                Some(from) if from == to => {
                    manages(host, sys, &from, id, "move")?;
                    // a move takes the sub-folders along as hanging in does: the same bound
                    count_below(sys, id)?;
                    Ok(json!({}))
                }
                // a folder hung in (a new one, or one that was in no project), or moved into
                // another project with `replace` (the unlink of its old parent, guarded below,
                // runs first and asks who manages the old project): by the new project's manager,
                // lying of its own only where its new parent lies, with only folders of projects
                // below it and no default area of another project
                _ => {
                    manages(host, sys, &to, id, "create")?;
                    // the rooms the parent lies in, of every origin: the kernel ends the new
                    // folder's own placements there once `parent` is linked (it lies there through
                    // its parent then); one elsewhere would stay. The kernel's route for
                    // sub-folders creates it where the parent lies of its own, else through its
                    // whole (the project room)
                    area_fits(sys, id, &v, &to)?;
                    in_parent_rooms(sys, id, &v, target)?;
                    only_folders_below(sys, id, &to)?;
                    Ok(json!({}))
                }
            }
        }
        // moved: the unlink of a link with `replace` (the new parent is linked in the same step),
        // or an explicit unlink (the kernel refuses unlinking the only parent of a folder that lies
        // nowhere else); by who manages the project, and it ends the order below a folder of
        // projects (`checkFolders`)
        ("unlink", "parent") => match current {
            Some(from) => manages(host, sys, &from, id, "move").map(|_| json!({})),
            None => Err(moves(id, "parent")),
        },
        ("link", "defaultArea") => {
            let area = other_end(params)?;
            let Some(project) = current else {
                return Err(moves(id, "parent"));
            };
            if areas::project_of_area(sys, area)?.as_deref() != Some(project.as_str()) {
                return Err(error(
                    "projects.area_foreign",
                    "the area belongs to another project",
                    json!({ "project": project, "id": id, "area": area }),
                    "name an area of the same project",
                ));
            }
            areas::refuse_removing(sys, area)?;
            manages(host, sys, &project, id, "defaultArea").map(|_| json!({}))
        }
        ("unlink", "defaultArea") | ("update", _) => match current {
            Some(project) => manages(
                host,
                sys,
                &project,
                id,
                if on == "update" {
                    "rename"
                } else {
                    "defaultArea"
                },
            )
            .map(|_| json!({})),
            None => Ok(json!({})),
        },
        _ => Ok(json!({})),
    }
}

/// `removeFolder`: `id` (a folder of a project), `expectVersions` (the folder). Deletes the folder
/// with its sub-folders as the caller, who needs `delete` on it (the project's manager, an
/// administrator of projects); what they file stays where it lies, only the filing ends. The
/// project folder goes only with its project (`projects.wrong_type`: it is no `projects:Folder`).
/// A folder with more than [`MAX_REMOVED_FOLDERS`] sub-folders is refused (`projects.too_large`).
/// Returns `{folder, project}`.
pub fn remove_folder(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id =
        param_str(params, "id").ok_or_else(|| bad_params("id", "give the ID of the folder"))?;
    // the folder alone: its full view lists its sub-folders and what it files, each checked for
    // read
    peek_kind(host, id, FOLDER, "id")?;
    let expect = expected(params, &[id])?;
    if !host.may(id, "delete")? {
        // a protected room (a completed project's) answers so, rather than a right missing
        crate::refuse_protected(host, id, "delete")?;
        return Err(error(
            "projects.not_permitted",
            "only who holds delete on the folder, the project's manager or an administrator of projects, removes it",
            json!({ "id": id, "art": "delete" }),
            "ask the project's manager or an administrator of projects",
        ));
    }
    // the kernel deletes the sub-folders with it, each with its checks, within the time of one
    // call: fewer than a move takes along, as a delete costs more per sub-folder
    if more_below(host, id, MAX_REMOVED_FOLDERS)? {
        return Err(error(
            "projects.too_large",
            "the folder has more sub-folders than one call deletes",
            json!({ "id": id, "max": MAX_REMOVED_FOLDERS }),
            "remove some of its sub-folders first (removeFolder on each), then the folder",
        ));
    }
    // as far as the caller reads the folders above
    let project = project_of_folder(host, id)?;
    host.order(&with_versions(
        json!([{ "op": "delete", "id": id }]),
        expect,
    ))?;
    Ok(json!({ "folder": id, "project": project }))
}

/// `moveFolder`: `folder` (a `projects:Folder`), `parent` (the project folder or a folder of a
/// project, the new parent); optional `expectVersions` (the folder, the new parent). Moves the
/// folder with its
/// sub-folders below `parent`, within its project or into another one. No profile of people holds
/// `place`, which the kernel asks for in every room the new parent lies in that the folder does
/// not lie in yet (another project's room, an area's room): the operation checks the caller and
/// then links the new parent as the module's account `system` (a link with `replace: true`),
/// which `guardFolder` lets through. Checked as the caller: it reads the folder and the new
/// parent, manages the folder's project and the new parent's project (the seat `manager`, also
/// through groups, or an administrator of projects; `projects.not_permitted`), neither project
/// completed (`projects.completed`) or archived (`projects.frozen`); the folder does not come below itself
/// (`projects.folder_cycle`) and brings at most [`MAX_SUB_FOLDERS`] sub-folders along
/// (`projects.too_many_folders`, as `guardFolder`). Into another project, as hanging
/// a folder in: it lies of its own only in rooms its new parent lies in
/// (`projects.folder_room`), has only `projects:Folder`s below it (`projects.folder_plain`), and
/// neither it nor a folder below it names a default area of the old project
/// (`projects.area_foreign`). Returns `{folder, parent, project, moved}`; `moved` is false where
/// the folder hangs below `parent` already. The state of both projects is checked first: an archived
/// project answers `projects.frozen` (a completed one `projects.completed`) even where the folder
/// hangs below `parent` already and nothing would change.
pub fn move_folder(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param_str(params, "folder")
        .ok_or_else(|| bad_params("folder", "give the ID of the folder to move"))?;
    let parent = param_str(params, "parent").ok_or_else(|| {
        bad_params(
            "parent",
            "give the ID of the new parent: the project folder or a folder of a project",
        )
    })?;
    // the caller reads both, each without its references (a folder's full view lists its
    // sub-folders and what it files, each checked for read); the project folder is no
    // `projects:Folder` and never moves
    peek_kind(host, id, FOLDER, "folder")?;
    let target = match bare(host, parent)? {
        Some(v) => v,
        // as the kernel answers an object the caller does not read
        None => host.get(parent)?,
    };
    if !carries(&target, FOLDER) && !carries(&target, PROJECT_FOLDER) {
        return Err(error(
            "projects.wrong_type",
            "the object is not of the expected type",
            json!({ "param": "parent", "id": parent, "type": FOLDER }),
            "pass the ID of the project folder or of a folder of a project",
        ));
    }
    let expect = expected(params, &[id, parent])?;
    let boxed = host.system()?;
    let memo = super::memo::Memo::new(boxed.as_ref());
    let sys: &dyn Host = &memo;
    let Some(from) = project_of_folder(sys, id)? else {
        return Err(moves(id, "parent"));
    };
    let Some(to) = project_of_folder(sys, parent)? else {
        return Err(moves(id, "parent"));
    };
    manages(host, sys, &from, id, "move")?;
    if to != from {
        manages(host, sys, &to, id, "move")?;
    }
    // a closed project (frozen with its parts) answers so before the kernel would refuse the
    // link with `object.frozen`; an archived one keeps its folders where they are
    for p in [&from, &to] {
        if let Some(v) = bare(sys, p)? {
            state::refuse_closed(p, &v)?;
            if state::archived(&v) {
                return Err(moving_archived(p));
            }
        }
    }
    let Some(v) = live_with(sys, id, &["parent", "defaultArea"])? else {
        return Err(moves(id, "parent"));
    };
    if refs_of(&v, "parent").iter().any(|x| x == parent) {
        return Ok(json!({ "folder": id, "parent": parent, "project": to, "moved": false }));
    }
    if below_or_same(sys, parent, id)? {
        return Err(error(
            "projects.folder_cycle",
            "a folder does not move below itself or one of its sub-folders",
            json!({ "id": id, "parent": parent }),
            "name a parent that is not the folder and does not hang below it",
        ));
    }
    // at most `MAX_SUB_FOLDERS` sub-folders come along, as `guardFolder` bounds a move and a
    // folder hung in (`projects.too_many_folders`): within the project counted alone, into
    // another project while each sub-folder is judged as hung in
    if to == from {
        count_below(sys, id)?;
    } else {
        area_fits(sys, id, &v, &to)?;
        in_parent_rooms(sys, id, &v, parent)?;
        only_folders_below(sys, id, &to)?;
    }
    // as the module's account, which holds `place` in the module's rooms; `guardFolder` lets it
    // through, `checkFolders` still sees the folder below a parent at the end of the order
    boxed.order(&with_versions(
        json!([
            { "op": "link", "reference": "base:Folder.parent", "from": id, "to": parent, "replace": true },
        ]),
        expect,
    ))?;
    Ok(json!({ "folder": id, "parent": parent, "project": to, "moved": true }))
}

/// Whether `x` is `id` or hangs below it, at any depth, as `sys` reads the chain above `x`.
fn below_or_same(sys: &dyn Host, x: &str, id: &str) -> Result<bool, String> {
    let mut seen: Vec<String> = vec![];
    let mut next = Some(x.to_string());
    while let Some(c) = next {
        if c == id {
            return Ok(true);
        }
        if seen.contains(&c) || seen.len() >= MAX_LEVELS {
            return Ok(false);
        }
        let Some(v) = live_with(sys, &c, &["parent"])? else {
            return Ok(false);
        };
        seen.push(c);
        next = one_ref(&v, "parent");
    }
    Ok(false)
}

/// A folder `folder` that `fileItem` files into: a folder of `project` (`projects.folder_foreign`)
/// that the caller may write (`projects.not_permitted`). Returns its `defaultArea`, if it names one.
pub(crate) fn check_target_folder(
    host: &dyn Host,
    sys: &dyn Host,
    folder: &str,
    project: &str,
) -> Result<Option<String>, String> {
    if project_of_folder(sys, folder)?.as_deref() != Some(project) {
        return Err(error(
            "projects.folder_foreign",
            "the folder is not a folder of the project",
            json!({ "project": project, "folder": folder }),
            "name the project folder or a folder in it",
        ));
    }
    // filing needs write on the folder part (`base:Folder`), which the right on the module's
    // folder type covers
    if !host.may(folder, &format!("write@{BASE_FOLDER}"))? {
        return Err(error(
            "projects.not_permitted",
            "only who may write the folder files into it",
            json!({ "id": folder, "art": "write" }),
            "the project's manager files into every folder, a role with write access into the folders of its areas; file without folder, or ask the project's manager",
        ));
    }
    Ok(live_with(sys, folder, &["defaultArea"])?.and_then(|v| one_ref(&v, "defaultArea")))
}
