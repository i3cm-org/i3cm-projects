//! The full reconciliation of a project: target state against actual state, creating what is
//! missing and ending what is too much (operation `repairAccess`, lifecycle hook `upgradeAccess`).
//!
//! The hooks write only the difference their trigger asks for; drift (a group deleted by hand, a
//! room hung elsewhere, data from 0.4.0) does not heal by itself. This module brings one project at
//! a time to the state the hooks would have built: its project room and read room in their place,
//! the project lying of its own in its project room only, the groups `members`, `manager` and
//! `participants` with exactly the memberships the project names, the module's assignments, and
//! every item at `attachments` with a placement of the module's own in the read room; then each
//! step the same way (step room, read room, group `lead`, its assignments and memberships, `lead`
//! in `participants`, the step and its dependencies lying of their own in the project room only).
//!
//! The work goes in units, the project first and then its steps by ID. Every unit is idempotent:
//! it finds what exists by the room ends and by the group name, so a unit cut short and run again
//! ends in the same state. A call stops before a write that would go past the write budget and
//! answers where to go on; every state between two calls is a valid one. Counting mode (`count:
//! true`) runs the same code and writes nothing.

use super::*;
use access::{
    GROUP, MANAGER, MEMBERS, MODULE_PROFILES, PROFILE_ADMIN, PROFILE_ARCHIVED,
    PROFILE_ATTACHED_READER, PROFILE_LEAD, PROFILE_MANAGER, PROFILE_MEMBER, PROFILE_PLAN_READER,
    assignment_ops, assignments, carriers_of, group_name, holds_at, membership_ops, memberships,
};

/// Most writes one call of `removeStep`, `removeProject`, `repairAccess` or one section of
/// `upgradeAccess` may cause (a starting value until measured on a kernel). Every project and step
/// the reconciliation looks at counts one besides its writes, so that a call that writes little
/// still ends in time.
pub const BUDGET: usize = 50;

/// The answer of a write that would go past the budget; never leaves this module.
const STOP: &str = "\u{1}projects.section_full";
/// The prefix of the IDs counting mode makes up for what it would create.
const DRY: &str = "dry:";
/// Projects the reconciliation of a tenant (no `project`) looks at per call.
const TENANT_PAGE: u32 = 100;

fn dry_id(id: &str) -> bool {
    id.starts_with(DRY)
}

/// What a run did and found. `created`, `ended` and `moved` count writes; the others count what was
/// read and are taken back when a unit is cut short, so that a unit run again counts once.
#[derive(Default, Clone, Copy)]
struct Counts {
    created: usize,
    ended: usize,
    moved: usize,
    duplicate_groups: usize,
    decoy_groups: usize,
    stranded: usize,
    orphan_rooms: usize,
    legacy_filed: usize,
    projects: usize,
    steps: usize,
}

const COUNT_KEYS: [&str; 10] = [
    "created",
    "ended",
    "moved",
    "duplicateGroups",
    "decoyGroups",
    "strandedItems",
    "orphanRooms",
    "legacyFiled",
    "projects",
    "steps",
];

impl Counts {
    fn fields(&mut self) -> [&mut usize; 10] {
        [
            &mut self.created,
            &mut self.ended,
            &mut self.moved,
            &mut self.duplicate_groups,
            &mut self.decoy_groups,
            &mut self.stranded,
            &mut self.orphan_rooms,
            &mut self.legacy_filed,
            &mut self.projects,
            &mut self.steps,
        ]
    }

    fn to_json(mut self) -> Map<String, Value> {
        COUNT_KEYS
            .iter()
            .zip(self.fields())
            .map(|(k, v)| (k.to_string(), json!(*v)))
            .collect()
    }

    fn from_json(v: &Value) -> Self {
        let mut c = Counts::default();
        for (k, f) in COUNT_KEYS.iter().zip(c.fields()) {
            *f = v[*k].as_u64().unwrap_or(0) as usize;
        }
        c
    }

    /// The write counts of `self` with the read counts of `before`.
    fn keep_writes(self, before: Counts) -> Counts {
        Counts {
            created: self.created,
            ended: self.ended,
            moved: self.moved,
            ..before
        }
    }

    /// The fields one answer names.
    fn pick(self, keys: &[&str]) -> Map<String, Value> {
        let all = self.to_json();
        keys.iter()
            .map(|k| (k.to_string(), all[*k].clone()))
            .collect()
    }
}

/// One run of the reconciliation: the carrier's handle, the budget and the counts.
struct Rec<'a> {
    sys: &'a dyn Host,
    /// Counting mode: nothing is written, and what would be created gets a made-up ID.
    dry: bool,
    limit: usize,
    /// Writes reserved by the unit in progress; it may go up to here even past `limit`.
    floor: usize,
    writes: usize,
    fresh: usize,
    n: Counts,
}

impl<'a> Rec<'a> {
    fn new(sys: &'a dyn Host, dry: bool) -> Self {
        Rec {
            sys,
            dry,
            limit: if dry { usize::MAX } else { BUDGET },
            floor: 0,
            writes: 0,
            fresh: 0,
            n: Counts::default(),
        }
    }

    fn fits(&self, n: usize) -> bool {
        self.writes == 0 || self.writes.saturating_add(n) <= self.limit.max(self.floor)
    }

    /// Make room for `n` writes that must land in the same call (a room end is checked on the end
    /// state of the order together with the placements it relies on), or stop here.
    fn reserve(&mut self, n: usize) -> Result<(), String> {
        if !self.fits(n) {
            return Err(STOP.into());
        }
        self.floor = self.floor.max(self.writes + n);
        Ok(())
    }

    /// One order, counted with one write per operation; stops before it if the budget is spent.
    fn write(&mut self, ops: Value) -> Result<Value, String> {
        let n = ops.as_array().map_or(1, Vec::len);
        if !self.fits(n) {
            return Err(STOP.into());
        }
        self.writes += n;
        if !self.dry {
            return self.sys.order(&ops);
        }
        let mut out = Map::new();
        for op in ops.as_array().into_iter().flatten() {
            if let (Some("create"), Some(r)) = (op["op"].as_str(), op["ref"].as_str()) {
                self.fresh += 1;
                out.insert(r.into(), json!(format!("{DRY}{}", self.fresh)));
            }
        }
        Ok(Value::Object(out))
    }

    /// Every project or step looked at counts one against the budget.
    fn tick(&mut self) -> Result<(), String> {
        if !self.fits(1) {
            return Err(STOP.into());
        }
        self.writes += 1;
        Ok(())
    }

    fn ends(&self, id: &str, end: &str) -> Result<Vec<String>, String> {
        if dry_id(id) {
            return Ok(vec![]);
        }
        all_ends(self.sys, id, end)
    }

    fn view(&self, id: &str) -> Result<Option<Value>, String> {
        if dry_id(id) {
            return Ok(None);
        }
        get_live(self.sys, id)
    }

    /// The parent of a room, `None` for one made up in counting mode.
    fn parent_of(&self, room: &str) -> Result<Option<String>, String> {
        Ok(self.view(room)?.and_then(|v| one_ref(&v, "parent")))
    }

    /// Run one unit; `false` if the budget cut it short (its read counts are taken back).
    fn unit(&mut self, f: impl FnOnce(&mut Self) -> Result<(), String>) -> Result<bool, String> {
        let before = self.n;
        let out = f(self);
        self.floor = 0;
        match out {
            Ok(()) => Ok(true),
            Err(e) if e == STOP => {
                self.n = self.n.keep_writes(before);
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }
}

/// The groups named after `role` of `owner`: those with a placement of their own in `room` (the
/// module's; more than one would be a duplicate), and how many lie elsewhere (decoys: someone
/// else made them, and their name keeps the module from creating its own).
fn groups_named(
    sys: &dyn Host,
    owner: &str,
    role: &str,
    room: Option<&str>,
) -> Result<(Vec<String>, usize), String> {
    let found = sys.query(
        GROUP,
        &json!({ "equals": { "name": group_name(owner, role) } }),
    )?;
    let mut ids: Vec<String> = found
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|g| g["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    ids.sort_unstable();
    let (mut real, mut decoys) = (vec![], 0);
    for g in ids {
        match room {
            Some(r) if !dry_id(r) && own_rooms(&sys.get(&g)?).iter().any(|x| x == r) => {
                real.push(g)
            }
            _ => decoys += 1,
        }
    }
    Ok((real, decoys))
}

/// The room at `end` of `holder` directly below `parent`: hung there if it hangs elsewhere, created
/// if there is none.
fn sync_room(
    rec: &mut Rec,
    holder: &str,
    view: &Value,
    end: &str,
    reference: &str,
    parent: &str,
) -> Result<String, String> {
    if let Some(r) = one_ref(view, end) {
        if !dry_id(parent) && rec.parent_of(&r)?.as_deref() != Some(parent) {
            rec.write(json!([{ "op": "move", "id": r, "room": parent }]))?;
            rec.n.moved += 1;
        }
        return Ok(r);
    }
    let name = attr_str(view, PROJECT, "name")
        .or_else(|| attr_str(view, STEP, "name"))
        .unwrap_or(holder)
        .to_string();
    let out = rec.write(json!([
        { "op": "create", "ref": "r", "room": parent, "types": { "base:Room": { "name": name } } },
        { "op": "link", "reference": "base:Room.parent", "from": "r", "to": parent },
        { "op": "link", "reference": reference, "from": holder, "to": "r" },
    ]))?;
    rec.n.created += 1;
    out["r"]
        .as_str()
        .map(String::from)
        .ok_or_else(|| "order returned no room".to_string())
}

/// How many writes `sync_room` needs at most for the room at `end` below `parent`.
fn room_writes(rec: &Rec, view: &Value, end: &str, parent: &str) -> Result<usize, String> {
    Ok(match one_ref(view, end) {
        None => 3,
        Some(_) if dry_id(parent) => 0,
        Some(r) => usize::from(rec.parent_of(&r)?.as_deref() != Some(parent)),
    })
}

/// The object lies of its own in `room`, and nowhere else of its own.
fn sync_own_placement(rec: &mut Rec, id: &str, own: &[String], room: &str) -> Result<(), String> {
    if !own.iter().any(|r| r == room) {
        rec.write(json!([{ "op": "place", "id": id, "room": room }]))?;
        rec.n.moved += 1;
    }
    let others: Vec<Value> = own
        .iter()
        .filter(|r| *r != room)
        .map(|r| json!({ "op": "remove", "id": id, "room": r }))
        .collect();
    if !others.is_empty() {
        let n = others.len();
        rec.write(Value::Array(others))?;
        rec.n.moved += n;
    }
    Ok(())
}

/// How many writes `sync_own_placement` needs.
fn placement_writes(own: &[String], room: &str) -> usize {
    usize::from(!own.iter().any(|r| r == room)) + own.iter().filter(|r| *r != room).count()
}

/// An item at `attachments` has a placement of the module's own in the read room.
fn ensure_placed(rec: &mut Rec, item: &str, room: &str) -> Result<(), String> {
    let Some(v) = rec.view(item)? else {
        return Ok(());
    };
    if !own_rooms(&v).iter().any(|r| r == room) {
        rec.write(json!([{ "op": "place", "id": item, "room": room }]))?;
        rec.n.moved += 1;
    }
    Ok(())
}

/// The module's group `role` of `owner` in `room`: the one there is, or a new one. `None` when a
/// decoy of the same name blocks it; that is counted, not attempted.
fn sync_group(
    rec: &mut Rec,
    owner: &str,
    role: &str,
    room: &str,
) -> Result<Option<String>, String> {
    let (real, decoys) = groups_named(rec.sys, owner, role, Some(room))?;
    rec.n.decoy_groups += decoys;
    rec.n.duplicate_groups += real.len().saturating_sub(1);
    if let Some(g) = real.into_iter().next() {
        return Ok(Some(g));
    }
    if decoys > 0 {
        return Ok(None);
    }
    let out = rec.write(json!([
        { "op": "create", "ref": "g", "room": room, "types": { GROUP: { "name": group_name(owner, role) } } },
    ]))?;
    rec.n.created += 1;
    Ok(out["g"].as_str().map(String::from))
}

/// The group's members are exactly `want`: missing memberships are created (in `room`), those of
/// anyone else and second ones of the same member end.
fn sync_members(rec: &mut Rec, group: &str, room: &str, want: &[String]) -> Result<(), String> {
    let current = if dry_id(group) {
        vec![]
    } else {
        memberships(rec.sys, group)?
    };
    let mut done = BTreeSet::new();
    for w in want {
        if done.insert(w.clone()) && !current.iter().any(|(_, m)| m == w) {
            rec.write(Value::Array(membership_ops("m", group, w, room)))?;
            rec.n.created += 1;
        }
    }
    let mut kept = BTreeSet::new();
    for (m, member) in &current {
        if !want.contains(member) || !kept.insert(member.clone()) {
            rec.write(json!([{ "op": "delete", "id": m }]))?;
            rec.n.ended += 1;
        }
    }
    Ok(())
}

/// The group holds exactly the module's assignments `want` (profile, room): missing ones are
/// created, each alone in its order; other assignments of the module's profiles and second ones
/// end. Assignments of other profiles stay.
fn sync_assignments(rec: &mut Rec, holder: &str, want: &[(&str, &str)]) -> Result<(), String> {
    let current = if dry_id(holder) {
        vec![]
    } else {
        assignments(rec.sys, holder)?
    };
    for (profile, room) in want {
        if !current.iter().any(|(_, p, r)| p == profile && r == room) {
            rec.write(Value::Array(assignment_ops("a", profile, room, holder)))?;
            rec.n.created += 1;
        }
    }
    let mut kept = BTreeSet::new();
    for (a, profile, room) in &current {
        if !MODULE_PROFILES.contains(&profile.as_str()) {
            continue;
        }
        let wanted = want.iter().any(|(p, r)| p == profile && r == room);
        if !wanted || !kept.insert((profile.clone(), room.clone())) {
            rec.write(json!([{ "op": "delete", "id": a }]))?;
            rec.n.ended += 1;
        }
    }
    Ok(())
}

/// What the steps of a project need of it.
struct Ctx {
    room: String,
    read: String,
    participants: Option<String>,
}

/// The project unit: rooms, its own placement, groups, memberships, assignments, attachments.
fn sync_project(rec: &mut Rec, id: &str) -> Result<Option<Ctx>, String> {
    rec.tick()?;
    let Some(p) = rec.view(id)? else {
        return Ok(None);
    };
    let parent = need_module_room(
        rec.sys,
        if archived(&p) {
            ROOM_ARCHIVE
        } else {
            ROOM_PROJECTS
        },
    )?;
    let attached = need_module_room(rec.sys, ROOM_ATTACHED)?;
    // linking a room end runs the room check on the end state of the order, which also wants the
    // project in its room: rooms and placement land in the same call
    let own = own_rooms(&p);
    let room_now = one_ref(&p, "room").unwrap_or_default();
    let need = room_writes(rec, &p, "room", &parent)?
        + room_writes(rec, &p, "attachedRoom", &attached)?
        + placement_writes(&own, &room_now).max(1);
    rec.reserve(need)?;
    let room = sync_room(rec, id, &p, "room", "projects:Project.room", &parent)?;
    let read = sync_room(
        rec,
        id,
        &p,
        "attachedRoom",
        "projects:Project.attachedRoom",
        &attached,
    )?;
    sync_own_placement(rec, id, &own, &room)?;
    let members = sync_group(rec, id, MEMBERS, &room)?;
    let manager = sync_group(rec, id, MANAGER, &room)?;
    let participants = sync_group(rec, id, PARTICIPANTS, &room)?;
    for (group, end) in [(&members, "projectMembers"), (&manager, "projectManager")] {
        if let Some(g) = group {
            let want = rec.ends(id, end)?;
            sync_members(rec, g, &room, &want)?;
        }
    }
    if let Some(g) = &participants {
        let mut want: Vec<String> = members.iter().chain(manager.iter()).cloned().collect();
        for s in rec.ends(id, "steps")? {
            let step_room = rec.view(&s)?.and_then(|v| one_ref(&v, "room"));
            if let (Some(_), Some(lead)) = (&step_room, find_group(rec.sys, &s, LEAD)?) {
                want.push(lead);
            }
        }
        sync_members(rec, g, &room, &want)?;
    }
    if let Some(g) = &members {
        sync_assignments(
            rec,
            g,
            &[(PROFILE_MEMBER, &room), (PROFILE_ATTACHED_READER, &read)],
        )?;
    }
    if let Some(g) = &manager {
        sync_assignments(
            rec,
            g,
            &[(PROFILE_MANAGER, &room), (PROFILE_ATTACHED_READER, &read)],
        )?;
    }
    if let Some(g) = &participants {
        let mut want = vec![(PROFILE_PLAN_READER, room.as_str())];
        if archived(&p) {
            want.push((PROFILE_ARCHIVED, room.as_str()));
        }
        sync_assignments(rec, g, &want)?;
    }
    for item in rec.ends(id, "attachments")? {
        ensure_placed(rec, &item, &read)?;
    }
    Ok(Some(Ctx {
        room,
        read,
        participants,
    }))
}

/// The context of a project whose unit ran in an earlier call.
fn project_ctx(rec: &Rec, id: &str) -> Result<Option<Ctx>, String> {
    let Some(p) = rec.view(id)? else {
        return Ok(None);
    };
    let (Some(room), Some(read)) = (one_ref(&p, "room"), one_ref(&p, "attachedRoom")) else {
        return Ok(None);
    };
    let participants = groups_named(rec.sys, id, PARTICIPANTS, Some(&room))?
        .0
        .into_iter()
        .next();
    Ok(Some(Ctx {
        room,
        read,
        participants,
    }))
}

/// A step unit: its own placement and those of its dependencies, its rooms, the group `lead` with
/// its assignments and memberships, `lead` in `participants`, its attachments.
fn sync_step(rec: &mut Rec, ctx: &Ctx, id: &str) -> Result<(), String> {
    rec.tick()?;
    let Some(s) = rec.view(id)? else {
        return Ok(());
    };
    let own = own_rooms(&s);
    let need = placement_writes(&own, &ctx.room)
        + room_writes(rec, &s, "room", &ctx.room)?
        + room_writes(rec, &s, "attachedRoom", &ctx.read)?;
    rec.reserve(need)?;
    sync_own_placement(rec, id, &own, &ctx.room)?;
    let room = sync_room(rec, id, &s, "room", "projects:Step.room", &ctx.room)?;
    let read = sync_room(
        rec,
        id,
        &s,
        "attachedRoom",
        "projects:Step.attachedRoom",
        &ctx.read,
    )?;
    for d in rec.ends(id, "predecessorLinks")? {
        if let Some(v) = rec.view(&d)? {
            sync_own_placement(rec, &d, &own_rooms(&v), &ctx.room)?;
        }
    }
    if let Some(lead) = sync_group(rec, id, LEAD, &room)? {
        sync_assignments(
            rec,
            &lead,
            &[(PROFILE_LEAD, &room), (PROFILE_ATTACHED_READER, &read)],
        )?;
        let want = rec.ends(id, "stepLead")?;
        sync_members(rec, &lead, &room, &want)?;
        if let Some(pg) = &ctx.participants {
            let member = !dry_id(pg)
                && !dry_id(&lead)
                && memberships(rec.sys, pg)?.iter().any(|(_, m)| *m == lead);
            if !member {
                rec.write(Value::Array(membership_ops("m", pg, &lead, &ctx.room)))?;
                rec.n.created += 1;
            }
        }
    }
    for item in rec.ends(id, "attachments")? {
        ensure_placed(rec, &item, &read)?;
    }
    rec.n.steps += 1;
    Ok(())
}

/// Whether a room is the room or read room of some project or step.
fn owned_room(rec: &Rec, room: &str) -> Result<bool, String> {
    Ok(rec.view(room)?.is_some_and(|v| {
        ROOM_ENDS.iter().any(|e| {
            v["references"][*e]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        })
    }))
}

/// What the project's rooms hold that nobody looks after (reads only, after its steps): rooms below
/// the project room or read room that belong to no project or step (left from deleted steps, or
/// hung there by hand); items lying only
/// in the read rooms that neither the project nor one of its steps links (`attachments` or
/// `concerns`), which only the carrier and the readers of that room still see; with `legacy`, the
/// documents and tasks lying only in the project's working rooms (filed into them in 0.4.0).
fn count_project(rec: &mut Rec, id: &str, legacy: bool) -> Result<(), String> {
    let Some(p) = rec.view(id)? else {
        return Ok(());
    };
    let (Some(room), Some(read)) = (one_ref(&p, "room"), one_ref(&p, "attachedRoom")) else {
        return Ok(());
    };
    let steps = rec.ends(id, "steps")?;
    let (mut work, mut reads) = (vec![room.clone()], vec![read.clone()]);
    for s in &steps {
        if let Some(v) = rec.view(s)? {
            work.extend(one_ref(&v, "room"));
            reads.extend(one_ref(&v, "attachedRoom"));
        }
    }
    let structure: BTreeSet<&str> = work.iter().chain(&reads).map(String::as_str).collect();
    let linkers: BTreeSet<&str> = std::iter::once(id)
        .chain(steps.iter().map(String::as_str))
        .collect();
    for r in [&room, &read] {
        for child in room_listing(rec.sys, r)?.1 {
            if !structure.contains(child.as_str()) && !owned_room(rec, &child)? {
                rec.n.orphan_rooms += 1;
            }
        }
    }
    let read_set: BTreeSet<&str> = reads.iter().map(String::as_str).collect();
    let mut seen = BTreeSet::new();
    for r in &reads {
        for obj in room_listing(rec.sys, r)?.0 {
            if !seen.insert(obj.clone()) {
                continue;
            }
            let v = rec.sys.get(&obj)?;
            let only_here = rooms_of(&v).iter().all(|x| read_set.contains(x.as_str()));
            let linked = ["concerns", "attachedToProjects", "attachedToSteps"]
                .iter()
                .any(|end| {
                    v["references"][*end].as_array().is_some_and(|a| {
                        a.iter()
                            .any(|x| x.as_str().is_some_and(|x| linkers.contains(x)))
                    })
                });
            if only_here && !linked && !is_plan_or_access(&v) {
                rec.n.stranded += 1;
            }
        }
    }
    if legacy {
        let mut seen = BTreeSet::new();
        for r in &work {
            for obj in room_listing(rec.sys, r)?.0 {
                if !seen.insert(obj.clone()) {
                    continue;
                }
                let v = rec.sys.get(&obj)?;
                if (carries(&v, DOCUMENT) || carries(&v, TASK))
                    && rooms_of(&v).iter().all(|x| structure.contains(x.as_str()))
                {
                    rec.n.legacy_filed += 1;
                }
            }
        }
    }
    Ok(())
}

/// What the module rooms hold that belongs to no project (reads only): rooms below `projects` and
/// `projects/archive` that are no project's room, rooms below `projects/attached` that are no
/// project's read room, and items lying directly in `projects/attached` (stranded: only the carrier
/// reads them there).
fn count_tenant(rec: &mut Rec) -> Result<(), String> {
    let projects = need_module_room(rec.sys, ROOM_PROJECTS)?;
    let archive = module_room(rec.sys, ROOM_ARCHIVE)?;
    let attached = module_room(rec.sys, ROOM_ATTACHED)?;
    let module: Vec<&str> = [archive.as_deref(), attached.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    for (parent, end) in [
        (Some(projects.as_str()), "roomProject"),
        (archive.as_deref(), "roomProject"),
        (attached.as_deref(), "attachedOfProject"),
    ] {
        let Some(parent) = parent else { continue };
        for child in room_listing(rec.sys, parent)?.1 {
            if module.contains(&child.as_str()) {
                continue;
            }
            let owned = rec.view(&child)?.is_some_and(|v| {
                v["references"][end]
                    .as_array()
                    .is_some_and(|a| !a.is_empty())
            });
            if !owned {
                rec.n.orphan_rooms += 1;
            }
        }
    }
    if let Some(a) = &attached {
        for obj in room_listing(rec.sys, a)?.0 {
            if own_rooms(&rec.sys.get(&obj)?).iter().any(|r| r == a) {
                rec.n.stranded += 1;
            }
        }
    }
    Ok(())
}

/// Where a project's reconciliation stands between two calls: `None` before the project unit,
/// `p` after it, `s:<step>` after that step (steps go by ID).
fn steps_after(position: Option<&str>) -> Option<&str> {
    position?.strip_prefix("s:")
}

/// One project in full, from `position` on: the project unit, its steps by ID, then the counts.
/// Returns whether it is done, and where it stands if not.
fn reconcile_project(
    rec: &mut Rec,
    id: &str,
    position: Option<&str>,
    legacy: bool,
) -> Result<(bool, Option<String>), String> {
    let mut ctx = None;
    if position.is_none() {
        let mut out = None;
        if !rec.unit(|rec| {
            out = sync_project(rec, id)?;
            Ok(())
        })? {
            return Ok((false, None));
        }
        let Some(c) = out else {
            return Ok((true, None));
        };
        ctx = Some(c);
    }
    let ctx = match ctx {
        Some(c) => c,
        None => match project_ctx(rec, id)? {
            Some(c) => c,
            None => return Ok((true, None)),
        },
    };
    let mut at = position.unwrap_or("p").to_string();
    let mut steps = rec.ends(id, "steps")?;
    steps.sort_unstable();
    let after = steps_after(position).map(String::from);
    for s in steps
        .iter()
        .filter(|s| after.as_ref().is_none_or(|a| s.as_str() > a.as_str()))
    {
        if !rec.unit(|rec| sync_step(rec, &ctx, s))? {
            return Ok((false, Some(at)));
        }
        at = format!("s:{s}");
    }
    count_project(rec, id, legacy)?;
    rec.n.projects += 1;
    Ok((true, None))
}

fn not_admin(id: Option<&str>) -> String {
    error(
        "projects.not_permitted",
        "only an administrator of projects repairs access",
        json!({ "id": id, "art": "repair" }),
        "ask an administrator of projects to run repairAccess",
    )
}

/// `repairAccess`: optional `project`, `cursor` and `count`. Only for a holder of `projects:admin`
/// (without a mask) at the project's room or a room above it, or, for a project without a project
/// room and without `project`, at the module room `projects` or above.
///
/// With `project`: the full reconciliation of that project in sections (see the module's
/// description). Returns `{done, cursor, created, ended, moved, duplicateGroups, decoyGroups,
/// strandedItems, orphanRooms}` for this call; while `done` is `false`, call again with `cursor`.
/// With `count: true` it writes nothing and counts in one call what a full run would do. After a
/// complete run a second one gives `created: 0, ended: 0, moved: 0`.
///
/// Without `project`: writes nothing and counts, page by page over the projects (`cursor`), the
/// projects without their group `participants` (`withoutParticipants`, the first 50 in `items`),
/// groups of the module's name outside their owner's room (`decoyGroups`), and in the first call
/// the module rooms' orphan rooms and stranded items.
pub fn repair_access(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let sys = host.system()?;
    let carriers = carriers_of(sys.as_ref(), &host.me())?;
    let cursor = param_str(params, "cursor");
    let count = match &params["count"] {
        Value::Null => false,
        Value::Bool(b) => *b,
        _ => {
            return Err(bad_params(
                "count",
                "give true to only count, or leave it out",
            ));
        }
    };
    let Some(project) = param_str(params, "project") else {
        let start = need_module_room(sys.as_ref(), ROOM_PROJECTS)?;
        if !holds_at(sys.as_ref(), &carriers, PROFILE_ADMIN, Some(start))? {
            return Err(not_admin(None));
        }
        return tenant_counts(sys.as_ref(), cursor);
    };
    // the caller must see the project; whether it may repair it is asked as the carrier
    get_kind(host, project, PROJECT, "project")?;
    let room = match one_ref(&sys.get(project)?, "room") {
        Some(r) => r,
        None => need_module_room(sys.as_ref(), ROOM_PROJECTS)?,
    };
    if !holds_at(sys.as_ref(), &carriers, PROFILE_ADMIN, Some(room))? {
        return Err(not_admin(Some(project)));
    }
    if let Some(c) = cursor
        && c != "p"
        && !c.starts_with("s:")
    {
        return Err(bad_params(
            "cursor",
            "pass the cursor the previous call answered, or leave it out to start",
        ));
    }
    let mut rec = Rec::new(sys.as_ref(), count);
    let (done, next) = reconcile_project(&mut rec, project, cursor, false)?;
    let mut out = rec.n.pick(&[
        "created",
        "ended",
        "moved",
        "duplicateGroups",
        "decoyGroups",
        "strandedItems",
        "orphanRooms",
    ]);
    out.insert("done".into(), json!(done));
    out.insert("cursor".into(), json!(next));
    Ok(Value::Object(out))
}

/// `repairAccess` without `project`: counts only.
fn tenant_counts(sys: &dyn Host, cursor: Option<&str>) -> Result<Value, String> {
    let mut rec = Rec::new(sys, true);
    if cursor.is_none() {
        count_tenant(&mut rec)?;
    }
    let mut filter = json!({ "limit": TENANT_PAGE });
    if let Some(c) = cursor {
        filter["after"] = json!(c);
    }
    let page = sys.query(PROJECT, &filter)?;
    let (mut items, mut without) = (vec![], 0usize);
    for p in page["items"].as_array().into_iter().flatten() {
        let Some(id) = p["id"].as_str() else { continue };
        let room = get_live(sys, id)?.and_then(|v| one_ref(&v, "room"));
        for role in [MEMBERS, MANAGER, PARTICIPANTS] {
            let (real, decoys) = groups_named(sys, id, role, room.as_deref())?;
            rec.n.decoy_groups += decoys;
            rec.n.duplicate_groups += real.len().saturating_sub(1);
            if role == PARTICIPANTS && real.is_empty() {
                without += 1;
                if items.len() < MAX_LISTED {
                    items.push(id.to_string());
                }
            }
        }
    }
    let next = page["next"].as_str().filter(|n| !n.is_empty());
    let mut out = rec.n.pick(&[
        "created",
        "ended",
        "moved",
        "duplicateGroups",
        "decoyGroups",
        "strandedItems",
        "orphanRooms",
    ]);
    out.insert("done".into(), json!(next.is_none()));
    out.insert("cursor".into(), json!(next));
    out.insert("withoutParticipants".into(), json!(without));
    out.insert("items".into(), json!(items));
    Ok(Value::Object(out))
}

/// The project after `after` by ID, or the first.
fn next_project(sys: &dyn Host, after: Option<&str>) -> Result<Option<String>, String> {
    let mut filter = json!({ "limit": 1 });
    if let Some(a) = after {
        filter["after"] = json!(a);
    }
    Ok(sys.query(PROJECT, &filter)?["items"][0]["id"]
        .as_str()
        .map(String::from))
}

/// Lifecycle hook `upgrade` (`upgradeAccess`), as the carrier: every project of the tenant in full,
/// by ID, each step by ID, in sections. A section stops before a write past the budget and answers
/// `{"more": true, "state": {after, project, step, totals}}` (`after` the last project done,
/// `project` the one in progress and `step` where it stands); the kernel commits the section and
/// calls again with `state`. A project without a project room gets its rooms first. The last
/// section counts the module rooms' orphan rooms and stranded items and answers `{projects, steps,
/// created, ended, moved, legacyFiled, orphanRooms, strandedItems, duplicateGroups, decoyGroups}`
/// over the whole run. Runs again from the start, it ends in the same state.
pub fn upgrade_access(host: &dyn Host, params: &Value) -> Result<Value, String> {
    // a lifecycle hook runs as the module's carrier already
    let boxed;
    let sys: &dyn Host = if host.me() == CARRIER {
        host
    } else {
        boxed = host.system()?;
        boxed.as_ref()
    };
    let state = &params["state"];
    let mut rec = Rec::new(sys, false);
    rec.n = Counts::from_json(&state["totals"]);
    let mut after = state["after"].as_str().map(String::from);
    let mut current = state["project"].as_str().map(String::from);
    let mut position = state["step"].as_str().map(String::from);
    loop {
        let project = match current.take() {
            Some(p) => p,
            None => {
                position = None;
                match next_project(sys, after.as_deref())? {
                    Some(p) => p,
                    None => break,
                }
            }
        };
        let (done, at) = reconcile_project(&mut rec, &project, position.as_deref(), true)?;
        if !done {
            return Ok(json!({
                "more": true,
                "state": { "after": after, "project": project, "step": at, "totals": rec.n.to_json() },
            }));
        }
        after = Some(project);
        position = None;
    }
    count_tenant(&mut rec)?;
    Ok(Value::Object(rec.n.pick(&[
        "projects",
        "steps",
        "created",
        "ended",
        "moved",
        "legacyFiled",
        "orphanRooms",
        "strandedItems",
        "duplicateGroups",
        "decoyGroups",
    ])))
}
