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
//! A project, step or dependency whose room or own placement lies outside the module room
//! `projects` is out of the reach of the module's account, which can move and remove only there: it
//! is left out before anything of it is written and reported in `failed` (`projects.out_of_reach`),
//! and the run goes on. The tenant administrator hangs the room back, then a repair heals it.
//!
//! The work goes in small units, each with a position to go on from: the project's core, its
//! attachments one by one, each step's core and its attachments one by one, the memberships of
//! `participants` page by page, and the counting of what the rooms hold page by page. Every unit is
//! idempotent: it finds what exists by the room ends and by the group name, so a unit cut short and
//! run again ends in the same state. A call stops before a unit would go past the budget, which
//! counts writes, reads and every unit looked at, and answers where to go on; every state between
//! two calls is a valid one. Counting mode (`count: true`) runs the same code and writes nothing.

use super::*;
use access::{
    GENERAL, GROUP, MANAGER, MEMBERS, MODULE_PROFILES, PROFILE_ADMIN, PROFILE_ARCHIVED,
    PROFILE_ATTACHED_READER, PROFILE_LEAD, PROFILE_MANAGER, PROFILE_MEMBER, PROFILE_PLAN_READER,
    assignment_ops, assignments, group_name, membership_ops, memberships,
};
use remove::is_plan_or_access;
use std::collections::BTreeMap;

/// Most writes one call of `removeStep`, `repairAccess` or one section of
/// `upgradeAccess` may cause (a starting value until measured on a kernel).
pub const BUDGET: usize = 50;
/// Writes one work run of the schedule `repairQueue` may cause: more than a call of `repairAccess`,
/// since an attempt takes a run of its own each minute, and a party costs few reads since its hooks
/// settle only the account it names.
pub const QUEUE_BUDGET: usize = 200;
/// Time after which a call starts no further unit once it wrote (or counts only): the kernel ends
/// module code after 10 s, the reads and the hooks of its writes included (`module.timeout`, which
/// takes the call back and counts as a failed run of a schedule). A call aims at 5 s at most, half
/// of that: a unit begun before runs on for a second or so.
pub const TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(3);
/// Time after which a call starts no further unit even if it wrote nothing yet: a run of units
/// that only read (a large project that fits) is cut there. Safe, since every such unit moves the
/// position on, so the next call goes on after it.
pub const HARD_LIMIT: std::time::Duration = std::time::Duration::from_secs(4);
/// Reads after which a call starts no further unit, whatever the budget of writes says: a read is
/// a tenth of a write in the budget, but takes the kernel 12 to 15 ms, so a call that reads much
/// is cut here, at some 3 to 4 s, before the clock does it.
pub const READ_MAX: usize = 250;
/// The memberships one page of `Pos::Fill` or `Pos::Trim` looks at: each costs up to some seven
/// reads, and a page is cut between two of them once the call is past its limits.
const MEMBER_PAGE: u32 = 10;

/// The reconciliation counts in tenths of a write: a write is 10, a read 1, a unit looked at 2
/// (a project or step that needs nothing costs a fifth of a write besides its reads).
const WRITE: usize = 10;
const READ: usize = 1;
const QUIET: usize = 2;
/// Room for the reads between reserving writes and making them.
const RESERVE_READS: usize = 20;

#[cfg(test)]
thread_local! {
    /// In tests: the time of a call counts as up once it spent this much (tenths of a write).
    pub(crate) static TIME_UP_AT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// The same for `HARD_LIMIT`.
    pub(crate) static HARD_UP_AT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// The answer of a write that would go past the budget; never leaves this module.
const STOP: &str = "\u{1}projects.section_full";
/// The prefix of the IDs counting mode makes up for what it would create.
const DRY: &str = "dry:";
/// Objects or child rooms one counting unit looks at.
const COUNT_PAGE: u32 = 20;

fn dry_id(id: &str) -> bool {
    id.starts_with(DRY)
}

/// What a run did and found. `created`, `ended` and `moved` count writes, `failed` the projects and
/// steps left out; the others count what was read and are taken back when a unit is cut short, so
/// that a unit run again counts once.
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
    failed: usize,
}

const COUNT_KEYS: [&str; 11] = [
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
    "failed",
];

impl Counts {
    fn fields(&mut self) -> [&mut usize; 11] {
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
            &mut self.failed,
        ]
    }

    fn to_json(mut self) -> Map<String, Value> {
        COUNT_KEYS
            .iter()
            .zip(self.fields())
            .map(|(k, v)| (k.to_string(), json!(*v)))
            .collect()
    }

    /// The write counts of `self` with the read counts of `before`.
    fn keep_writes(self, before: Counts) -> Counts {
        Counts {
            created: self.created,
            ended: self.ended,
            moved: self.moved,
            failed: self.failed,
            ..before
        }
    }
}

/// One run of the reconciliation: the carrier's handle, the budget and the counts.
struct Rec<'a> {
    sys: &'a dyn Host,
    /// Counting mode: nothing is written, and what would be created gets a made-up ID.
    dry: bool,
    limit: usize,
    /// What the unit in progress reserved; it may go up to here even past `limit`.
    floor: usize,
    spent: usize,
    /// A unit is running, and whether it is the first of the call: its reads never stop it, so
    /// that it reaches its writes.
    in_unit: bool,
    first: bool,
    /// Whether this call wrote yet: its first write always goes through, so that every call makes
    /// progress; a unit cut short after it runs again in the next call and finds what exists.
    wrote: bool,
    units: usize,
    fresh: usize,
    /// An order failed: the kernel aborts the whole order at its end, so nothing may go on.
    order_failed: bool,
    n: Counts,
    failed: Vec<Value>,
    duplicates: Vec<String>,
    /// The groups that stay the module's where duplicates of their name lie beside them.
    kept: Vec<String>,
    /// The unit in progress wrote (cleared when a unit ends without error): an error after that
    /// would leave a project half written in a section the kernel commits.
    unit_wrote: bool,
    /// Where the reconciliation stands, and the step it works on, for an error that ends the run.
    at: String,
    at_step: Option<String>,
    /// Per call: which project a step belongs to, and whose room a room is.
    step_project: BTreeMap<String, Option<String>>,
    room_owner: BTreeMap<String, Option<(String, bool)>>,
    /// Per call: whether a room lies below the module room `projects` (or is it).
    reach: BTreeMap<String, bool>,
    /// The project in progress is closed: access to it ends through the groups the administrator
    /// keeps, so nothing that gives access is created again (no group, membership or assignment
    /// but the block); what is too much still ends, and counting counts the same.
    closed: bool,
    /// Parties a unit of the conversion creates at most.
    chunk: usize,
    /// When the call began, for `TIME_LIMIT`.
    started: std::time::Instant,
    /// Reads of the call so far (in the units of `spend`), for `READ_MAX`.
    reads: usize,
    /// Per call: the key of a role (its ID to `key`), and the module role of a key.
    role_keys: BTreeMap<String, Option<String>>,
    key_roles: BTreeMap<String, Option<String>>,
    /// Per call: memberships (group, member) created or, counting, counted.
    made: BTreeSet<(String, String)>,
}

impl<'a> Rec<'a> {
    fn new(sys: &'a dyn Host, dry: bool) -> Self {
        Self::since(sys, dry, std::time::Instant::now())
    }

    /// As `new`, the call having begun at `started` (for `TIME_LIMIT`).
    fn since(sys: &'a dyn Host, dry: bool, started: std::time::Instant) -> Self {
        Rec {
            sys,
            dry,
            limit: BUDGET * WRITE,
            floor: 0,
            spent: 0,
            in_unit: false,
            first: false,
            wrote: false,
            units: 0,
            fresh: 0,
            order_failed: false,
            n: Counts::default(),
            failed: vec![],
            duplicates: vec![],
            kept: vec![],
            unit_wrote: false,
            at: String::new(),
            at_step: None,
            step_project: BTreeMap::new(),
            room_owner: BTreeMap::new(),
            reach: BTreeMap::new(),
            closed: false,
            chunk: CONVERT_CHUNK,
            started,
            reads: 0,
            role_keys: BTreeMap::new(),
            key_roles: BTreeMap::new(),
            made: BTreeSet::new(),
        }
    }

    /// Spend `n` tenths of a read or a unit, or stop here: inside a unit that is not the first of
    /// the call, before the budget (or what the unit reserved) would be passed. Outside units
    /// nothing stops. The time is asked at the start of a unit only (`unit`), so that a unit that
    /// reserved its writes is never cut short between them.
    fn spend(&mut self, n: usize) -> Result<(), String> {
        if self.in_unit && !self.first && self.over(n) {
            return Err(STOP.into());
        }
        self.spent += n;
        self.reads += n;
        Ok(())
    }

    fn over(&self, n: usize) -> bool {
        self.spent + n > self.limit.max(self.floor)
    }

    fn write_cost(&self, ops: usize) -> usize {
        if self.dry { 0 } else { ops * WRITE }
    }

    /// Make room for `n` writes that must land in the same call (a room end is checked on the end
    /// state of the order together with the placements it relies on), or stop here.
    fn reserve(&mut self, n: usize) -> Result<(), String> {
        let need = self.write_cost(n) + RESERVE_READS;
        if self.in_unit && self.wrote && self.over(need) {
            return Err(STOP.into());
        }
        self.floor = self.floor.max(self.spent + need);
        Ok(())
    }

    /// One order, counted with one write per operation; stops before it if the budget is spent.
    fn write(&mut self, ops: Value) -> Result<Value, String> {
        self.write_with_hooks(ops, 0)
    }

    /// As `write`, counting `hooks` writes more for what the module's hooks write in its wake.
    fn write_with_hooks(&mut self, ops: Value, hooks: usize) -> Result<Value, String> {
        let n = ops.as_array().map_or(1, Vec::len) + hooks;
        let cost = self.write_cost(n);
        if self.in_unit && self.wrote && self.over(cost) {
            return Err(STOP.into());
        }
        self.spent += cost;
        self.wrote = self.wrote || cost > 0;
        self.unit_wrote = self.unit_wrote || cost > 0;
        if !self.dry {
            return self
                .sys
                .order(&ops)
                .inspect_err(|_| self.order_failed = true);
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

    fn read(&mut self) -> Result<(), String> {
        self.spend(READ)
    }

    fn ends(&mut self, id: &str, end: &str) -> Result<Vec<String>, String> {
        if dry_id(id) {
            return Ok(vec![]);
        }
        self.read()?;
        all_ends(self.sys, id, end)
    }

    fn view(&mut self, id: &str) -> Result<Option<Value>, String> {
        if dry_id(id) {
            return Ok(None);
        }
        self.read()?;
        get_live(self.sys, id)
    }

    /// The parent of a room, `None` for one made up in counting mode.
    fn parent_of(&mut self, room: &str) -> Result<Option<String>, String> {
        Ok(self.view(room)?.and_then(|v| one_ref(&v, "parent")))
    }

    /// The key of a role, read once per call.
    fn role_key(&mut self, role: &str) -> Result<Option<String>, String> {
        if let Some(k) = self.role_keys.get(role) {
            return Ok(k.clone());
        }
        let k = self
            .view(role)?
            .and_then(|r| attr_str(&r, ROLE_KIND, "key").map(String::from));
        self.role_keys.insert(role.to_string(), k.clone());
        Ok(k)
    }

    /// The module role of a key, looked up once per call.
    fn key_role(&mut self, key: &str) -> Result<Option<String>, String> {
        if let Some(r) = self.key_roles.get(key) {
            return Ok(r.clone());
        }
        self.read()?;
        let r = parties::find_role(self.sys, key)?;
        self.key_roles.insert(key.to_string(), r.clone());
        Ok(r)
    }

    /// The memberships of `member` in `group`, read through both sides' IDs (two reads).
    fn memberships_of(&mut self, group: &str, member: &str) -> Result<Vec<String>, String> {
        if dry_id(group) || dry_id(member) {
            return Ok(vec![]);
        }
        self.spend(2 * READ)?;
        access::linking(self.sys, group, "memberships", member, "groupMemberships")
    }

    /// A page of `MEMBER_PAGE` IDs at an end, from `offset`.
    fn page(&mut self, id: &str, end: &str, offset: usize) -> Result<Vec<String>, String> {
        if dry_id(id) {
            return Ok(vec![]);
        }
        self.read()?;
        self.sys.ends(id, end, offset as u32, MEMBER_PAGE)
    }

    /// Whether a page of memberships stops before its next item, `done` items in: once the call
    /// is past its limits, after the first item at the earliest (so that every call gets on).
    /// Safe, since such a page returns where it stopped as its position.
    fn cut_page(&self, done: usize) -> bool {
        done > 0 && self.past_limits()
    }

    fn memberships(&mut self, group: &str) -> Result<Vec<(String, String)>, String> {
        if dry_id(group) {
            return Ok(vec![]);
        }
        let out = memberships(self.sys, group)?;
        self.spend(READ * (out.len() + 1))?;
        Ok(out)
    }

    fn assignments(&mut self, holder: &str) -> Result<Vec<(String, String, String)>, String> {
        if dry_id(holder) {
            return Ok(vec![]);
        }
        let out = assignments(self.sys, holder)?;
        self.spend(READ * (out.len() + 1))?;
        Ok(out)
    }

    /// Run one unit; `false` if the budget cut it short (its read counts are taken back). Every
    /// unit costs `QUIET` besides its reads and writes.
    fn unit(&mut self, f: impl FnOnce(&mut Self) -> Result<(), String>) -> Result<bool, String> {
        let before = self.n;
        self.in_unit = true;
        self.first = self.units == 0;
        self.unit_wrote = false;
        // past `TIME_LIMIT` no further unit starts once the call wrote (so every call gets on),
        // past `HARD_LIMIT` or `READ_MAX` none at all; one begun runs to its end
        let out = if !self.first && self.past_limits() {
            Err(STOP.into())
        } else {
            self.spend(QUIET).and_then(|()| f(self))
        };
        if out.as_ref().is_ok() || out.as_ref().is_err_and(|e| e == STOP) {
            self.unit_wrote = false;
        }
        self.in_unit = false;
        self.first = false;
        self.floor = 0;
        self.units += 1;
        match out {
            Ok(()) => Ok(true),
            Err(e) if e == STOP => {
                self.n = self.n.keep_writes(before);
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    /// Whether the call is past its limits: `TIME_LIMIT` once it wrote or when it only counts
    /// (units that only read move the position on), `HARD_LIMIT` in any case, or `READ_MAX`. The
    /// reads that pick up where an earlier call stopped (the project's context: its rooms and
    /// groups) count toward `READ_MAX` as well, so a call resumed late in a project still ends in
    /// time.
    fn past_limits(&self) -> bool {
        (self.time_up() && (self.wrote || self.dry || self.hard_up())) || self.reads >= READ_MAX
    }

    /// Whether the call ran past `TIME_LIMIT`. The tests set the point in spent tenths instead.
    fn time_up(&self) -> bool {
        #[cfg(test)]
        if let Some(at) = TIME_UP_AT.with(std::cell::Cell::get) {
            return self.spent >= at;
        }
        self.started.elapsed() > TIME_LIMIT
    }

    /// Whether the call ran past `HARD_LIMIT`. The tests set the point in spent tenths instead.
    fn hard_up(&self) -> bool {
        #[cfg(test)]
        if let Some(at) = HARD_UP_AT.with(std::cell::Cell::get) {
            return self.spent >= at;
        }
        self.started.elapsed() > HARD_LIMIT
    }

    /// A project or step left out with its error; the run goes on.
    fn fail(&mut self, project: &str, step: Option<&str>, e: &str) {
        self.n.failed += 1;
        if self.failed.len() < MAX_LISTED {
            let id = serde_json::from_str::<Value>(e)
                .ok()
                .and_then(|v| v["error_id"].as_str().map(String::from))
                .unwrap_or_else(|| e.chars().take(80).collect());
            self.failed
                .push(json!({ "project": project, "step": step, "errorId": id }));
        }
    }

    /// The project of a step (cached per call).
    fn project_of(&mut self, step: &str) -> Result<Option<String>, String> {
        if let Some(p) = self.step_project.get(step) {
            return Ok(p.clone());
        }
        let p = self.view(step)?.and_then(|v| one_ref(&v, "stepProject"));
        self.step_project.insert(step.to_string(), p.clone());
        Ok(p)
    }

    /// Whether `room` is the module room `projects` or lies below it, where the module's account
    /// moves and removes; a room counting mode made up does.
    fn in_reach(&mut self, room: &str) -> Result<bool, String> {
        if dry_id(room) {
            return Ok(true);
        }
        let top = need_module_room(self.sys, ROOM_PROJECTS)?;
        let (mut cur, mut path) = (room.to_string(), vec![]);
        let mut found = false;
        for _ in 0..64 {
            if cur == top {
                found = true;
                break;
            }
            if let Some(b) = self.reach.get(&cur) {
                found = *b;
                break;
            }
            path.push(cur.clone());
            match self.parent_of(&cur)? {
                Some(p) => cur = p,
                None => break,
            }
        }
        for r in path {
            self.reach.insert(r, found);
        }
        Ok(found)
    }

    /// The first of `rooms` out of reach, if any.
    fn first_out_of_reach(&mut self, rooms: &[String]) -> Result<Option<String>, String> {
        for r in rooms {
            if !self.in_reach(r)? {
                return Ok(Some(r.clone()));
            }
        }
        Ok(None)
    }

    /// The project whose room (`false`) or read room (`true`) a room is, through the project or one
    /// of its steps (cached per call).
    fn owner_of(&mut self, room: &str) -> Result<Option<(String, bool)>, String> {
        if let Some(o) = self.room_owner.get(room) {
            return Ok(o.clone());
        }
        let v = self.view(room)?;
        let one = |end: &str| v.as_ref().and_then(|v| one_ref(v, end));
        let owner = if let Some(p) = one("roomProject").or_else(|| one("generalOfProject")) {
            Some((p, false))
        } else if let Some(p) = one("attachedOfProject") {
            Some((p, true))
        } else if let Some(s) = one("roomStep") {
            self.project_of(&s)?.map(|p| (p, false))
        } else if let Some(s) = one("attachedOfStep") {
            self.project_of(&s)?.map(|p| (p, true))
        } else {
            None
        };
        self.room_owner.insert(room.to_string(), owner.clone());
        Ok(owner)
    }
}

/// A project, step or dependency of which a room or an own placement lies outside `projects`.
fn out_of_reach(project: &str, step: Option<&str>, id: &str, room: &str) -> String {
    error(
        "projects.out_of_reach",
        "a room of the project lies outside the module room projects, where the module's account cannot move or remove anything",
        json!({ "project": project, "step": step, "id": id, "room": room }),
        "ask the tenant administrator to hang the room back below projects (or to end the placement there), then run repairAccess for the project",
    )
}

/// Refuses before writing when the module's account may not do `art` on the project (its room
/// hangs outside `projects`): the order would be refused and say less.
fn refuse_unreached(sys: &dyn Host, project: &str, art: &str) -> Result<(), String> {
    if sys.may(project, art)? {
        return Ok(());
    }
    Err(unreached(project, art))
}

fn unreached(project: &str, art: &str) -> String {
    error(
        "projects.out_of_reach",
        "the module's account no longer reaches the project",
        json!({ "project": project, "art": art }),
        "ask the tenant administrator to hang the project room back below projects, then try again",
    )
}

pub(crate) fn is_error(e: &str, id: &str) -> bool {
    serde_json::from_str::<Value>(e).is_ok_and(|v| v["error_id"] == id)
}

/// The groups named after `role` of `owner`: those with a placement of their own in `room` (the
/// module's; more than one would be a duplicate), and how many lie elsewhere (decoys: someone
/// else made them, and their name keeps the module from creating its own).
fn groups_named(
    rec: &mut Rec,
    owner: &str,
    role: &str,
    room: Option<&str>,
) -> Result<(Vec<String>, usize), String> {
    rec.read()?;
    let found = rec.sys.query(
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
        let here = match room {
            Some(r) if !dry_id(r) => {
                rec.read()?;
                own_rooms(&rec.sys.get(&g)?).iter().any(|x| x == r)
            }
            _ => false,
        };
        if here {
            real.push(g);
        } else {
            decoys += 1;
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
    let name = if end == "generalRoom" {
        GENERAL
    } else {
        attr_str(view, PROJECT, "name")
            .or_else(|| attr_str(view, STEP, "name"))
            .unwrap_or(holder)
    }
    .to_string();
    let r = local(
        if end == "generalRoom" {
            "general"
        } else {
            "room"
        },
        holder,
    );
    let out = rec.write(json!([
        { "op": "create", "ref": r, "room": parent, "types": { "base:Room": { "name": name } } },
        { "op": "link", "reference": "base:Room.parent", "from": r, "to": parent },
        { "op": "link", "reference": reference, "from": holder, "to": r },
    ]))?;
    rec.n.created += 1;
    out[r.as_str()]
        .as_str()
        .map(String::from)
        .ok_or_else(|| "order returned no room".to_string())
}

/// How many writes `sync_room` needs at most for the room at `end` below `parent`.
fn room_writes(rec: &mut Rec, view: &Value, end: &str, parent: &str) -> Result<usize, String> {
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

/// An item at `attachments` has a placement of the module's own in the read room. Only what
/// passes the checks of `settleAttachments` that can be made again is placed: a document or task.
/// The read check of the one who attached is not made again; every link at `attachments` passed it
/// when it was made, because `settleAttachments` refuses a link while the holder has no read room
/// and building a project or step checks what was linked before.
/// 0.4.0 gave the readers of a project or step read on the items linked to it through `concerns`.
/// The upgrade links such an item at `attachments` of the project or step as well, so that the
/// read room shares it as before; the caller here is the module's account, which reads every part.
fn attach_concerned(rec: &mut Rec, holder: &str, item: &str) -> Result<(), String> {
    let reference = if rec.view(holder)?.is_some_and(|v| carries(&v, STEP)) {
        "projects:Step.attachments"
    } else {
        "projects:Project.attachments"
    };
    rec.write(json!([{ "op": "link", "reference": reference, "from": holder, "to": item }]))?;
    rec.n.created += 1;
    Ok(())
}

fn ensure_placed(rec: &mut Rec, item: &str, room: &str) -> Result<(), String> {
    let Some(v) = rec.view(item)? else {
        return Ok(());
    };
    if attachable(&v) && !own_rooms(&v).iter().any(|r| r == room) {
        rec.write(json!([{ "op": "place", "id": item, "room": room }]))?;
        rec.n.moved += 1;
    }
    Ok(())
}

/// The module's group `role` of `owner` in `room`: the one there is, or a new one. `None` when a
/// decoy of the same name blocks it; that is counted, not attempted. Of two or more groups of the
/// name in `room` (which the kernel's unique names rule out) the one with the lowest ID stays; the
/// others lose the module's assignments and are reported.
fn sync_group(
    rec: &mut Rec,
    owner: &str,
    role: &str,
    room: &str,
) -> Result<Option<String>, String> {
    let (real, decoys) = groups_named(rec, owner, role, Some(room))?;
    rec.n.decoy_groups += decoys;
    let mut real = real.into_iter();
    if let Some(g) = real.next() {
        let extras: Vec<String> = real.collect();
        if !extras.is_empty() && rec.kept.len() < MAX_LISTED && !rec.kept.contains(&g) {
            rec.kept.push(g.clone());
        }
        for extra in extras {
            rec.n.duplicate_groups += 1;
            if rec.duplicates.len() < MAX_LISTED && !rec.duplicates.contains(&extra) {
                rec.duplicates.push(extra.clone());
            }
            sync_assignments(rec, &extra, &[])?;
        }
        return Ok(Some(g));
    }
    // a closed project gets no group again: one deleted by hand stands for access ended
    if decoys > 0 || rec.closed {
        return Ok(None);
    }
    let g = local("group", owner);
    let out = rec.write(json!([
        { "op": "create", "ref": g, "room": room, "types": { GROUP: { "name": group_name(owner, role) } } },
    ]))?;
    rec.n.created += 1;
    Ok(out[g.as_str()].as_str().map(String::from))
}

/// The group's members are exactly `want`: missing memberships are created (in `room`), those of
/// anyone else and second ones of the same member end.
fn sync_members(rec: &mut Rec, group: &str, room: &str, want: &[String]) -> Result<(), String> {
    let current = rec.memberships(group)?;
    add_members(rec, group, room, want, &current)?;
    let mut kept = BTreeSet::new();
    for (m, member) in &current {
        if !want.contains(member) || !kept.insert(member.clone()) {
            rec.write(json!([{ "op": "delete", "id": m }]))?;
            rec.n.ended += 1;
        }
    }
    Ok(())
}

/// Memberships of `want` in the group, created where missing; none at a closed project, where one
/// ended by hand stays ended.
fn add_members(
    rec: &mut Rec,
    group: &str,
    room: &str,
    want: &[String],
    current: &[(String, String)],
) -> Result<(), String> {
    if rec.closed {
        return Ok(());
    }
    let mut done = BTreeSet::new();
    for w in want {
        if done.insert(w.clone()) && !current.iter().any(|(_, m)| m == w) {
            rec.write(Value::Array(membership_ops(group, w, room)))?;
            rec.n.created += 1;
        }
    }
    Ok(())
}

/// The group holds exactly the module's assignments `want` (profile, room): missing ones are
/// created, each alone in its order; other assignments of the module's profiles and second ones
/// end. Assignments of other profiles stay. At a closed project only the block is created again,
/// which takes rights away: an assignment ended by hand stays ended.
fn sync_assignments(rec: &mut Rec, holder: &str, want: &[(&str, &str)]) -> Result<(), String> {
    let current = rec.assignments(holder)?;
    for (profile, room) in want {
        if rec.closed && *profile != PROFILE_ARCHIVED {
            continue;
        }
        if !current.iter().any(|(_, p, r)| p == profile && r == room) {
            rec.write(Value::Array(assignment_ops(profile, room, holder)))?;
            rec.n.created += 1;
        }
    }
    let mut kept = BTreeSet::new();
    for (a, profile, room) in &current {
        if !MODULE_PROFILES.contains(&profile.as_str()) {
            continue;
        }
        let wanted = want.iter().any(|(p, r)| p == profile && r == room);
        // the assignments at area rooms are kept in step by the hooks of the areas
        if !wanted
            && !dry_id(room)
            && rec
                .view(room)?
                .is_some_and(|v| one_ref(&v, "roomArea").is_some())
        {
            continue;
        }
        if !wanted || !kept.insert((profile.clone(), room.clone())) {
            rec.write(json!([{ "op": "delete", "id": a }]))?;
            rec.n.ended += 1;
        }
    }
    Ok(())
}

/// What the later units of a project need of it.
struct Ctx {
    room: String,
    read: String,
    participants: Option<String>,
    members: Option<String>,
    manager: Option<String>,
}

/// The project's core unit: rooms, its own placement, groups, the memberships of `members` and
/// `manager` and of these two in `participants`, assignments. The rest of `participants` (the
/// steps' `lead`) is settled by the step units and the cleaning of `participants`.
fn sync_project(rec: &mut Rec, id: &str) -> Result<Option<Ctx>, String> {
    let Some(p) = rec.view(id)? else {
        return Ok(None);
    };
    rec.closed = state::closed(&p);
    let parent = need_module_room(
        rec.sys,
        if archived(&p) {
            ROOM_ARCHIVE
        } else {
            ROOM_PROJECTS
        },
    )?;
    let attached = need_module_room(rec.sys, ROOM_ATTACHED)?;
    let own = own_rooms(&p);
    // what lies outside `projects` cannot be moved or removed: left out before anything is written
    let mine: Vec<String> = one_ref(&p, "room")
        .into_iter()
        .chain(one_ref(&p, "attachedRoom"))
        .chain(own.iter().cloned())
        .collect();
    if let Some(r) = rec.first_out_of_reach(&mine)? {
        return Err(out_of_reach(id, None, id, &r));
    }
    // linking a room end runs the room check on the end state of the order, which also wants the
    // project in its room: rooms and placement land in the same call
    let room_now = one_ref(&p, "room").unwrap_or_default();
    let need = room_writes(rec, &p, "room", &parent)?
        + room_writes(rec, &p, "attachedRoom", &attached)?
        + placement_writes(&own, &room_now).max(1)
        + if one_ref(&p, "generalRoom").is_none() {
            3
        } else {
            0
        };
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
    // the room "General" for content without an area, below the project room
    sync_room(
        rec,
        id,
        &p,
        "generalRoom",
        "projects:Project.generalRoom",
        &room,
    )?;
    let members = sync_group(rec, id, MEMBERS, &room)?;
    let manager = sync_group(rec, id, MANAGER, &room)?;
    let participants = sync_group(rec, id, PARTICIPANTS, &room)?;
    // the memberships of `members` and `manager` follow in units of their own (`Pos::Fill`,
    // `Pos::Trim`), a page each: a large project would not fit one call
    if let Some(g) = &participants {
        for w in members.iter().chain(manager.iter()) {
            ensure_membership(rec, g, w, &room)?;
        }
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
    // the area rooms: groups, memberships and assignments, the block included. Only when
    // writing; these writes are outside the budget (one per change, few per project)
    if !rec.dry {
        areas::settle_areas(rec.sys, id)?;
    }
    Ok(Some(Ctx {
        room,
        read,
        participants,
        members,
        manager,
    }))
}

/// A membership of `member` in `group`, created unless there is one; none at a closed project,
/// where one ended by hand stays ended. Counted once per call and pair.
fn ensure_membership(rec: &mut Rec, group: &str, member: &str, room: &str) -> Result<(), String> {
    if rec.closed {
        return Ok(());
    }
    let pair = (group.to_string(), member.to_string());
    if rec.made.contains(&pair) {
        return Ok(());
    }
    match rec.memberships_of(group, member) {
        Ok(found) if !found.is_empty() => return Ok(()),
        Ok(_) => {}
        // not an account or a group (a party may name anything): it holds no membership, and
        // the parties' check refuses a role with access filled so. The group's side is always one
        // of the project's groups, which has `memberships`, so the unknown end is the member's
        // `groupMemberships`
        Err(e) if is_error(&e, "reference.unknown_end") => return Ok(()),
        Err(e) => return Err(e),
    }
    rec.write(Value::Array(membership_ops(group, member, room)))?;
    rec.n.created += 1;
    rec.made.insert(pair);
    Ok(())
}

/// The ends whose targets `Pos::Fill` makes members, by stage: the project's parties, then the
/// deprecated `projectMembers` and `projectManager`.
const FILL_ENDS: [&str; 3] = ["parties", "projectMembers", "projectManager"];

/// One page of `Pos::Fill`: whom the page names gets its membership in `members` or `manager`.
/// Returns how many IDs the page held (0: the stage is done), or how many it went through before
/// the call's limits cut it.
fn fill_unit(
    rec: &mut Rec,
    ctx: &Ctx,
    id: &str,
    stage: usize,
    offset: usize,
) -> Result<usize, String> {
    let page = rec.page(id, FILL_ENDS[stage], offset)?;
    for (done, x) in page.iter().enumerate() {
        if rec.cut_page(done) {
            return Ok(done);
        }
        let (group, who) = match stage {
            0 => {
                let Some(v) = rec.view(x)? else {
                    continue;
                };
                if one_ref(&v, "area").is_some() {
                    continue;
                }
                let (Some(role), Some(who)) = (one_ref(&v, "role"), one_ref(&v, "who")) else {
                    continue;
                };
                let group = match rec.role_key(&role)?.as_deref() {
                    Some(KEY_MEMBER) => &ctx.members,
                    Some(KEY_MANAGER) => &ctx.manager,
                    _ => continue,
                };
                (group, who)
            }
            1 => (&ctx.members, x.clone()),
            _ => (&ctx.manager, x.clone()),
        };
        if let Some(g) = group {
            ensure_membership(rec, g, &who, &ctx.room)?;
        }
    }
    Ok(page.len())
}

/// Whether `who` belongs in the group of the module role `key`: a party of the project in that
/// role names it (read through both sides' IDs), or the deprecated end of the role does.
fn wanted_in(rec: &mut Rec, project: &str, key: &str, who: &str) -> Result<bool, String> {
    if let Some(role) = rec.key_role(key)? {
        rec.spend(3 * READ)?;
        if parties::party_of(rec.sys, project, &role, who)? {
            return Ok(true);
        }
    }
    let legacy = if key == KEY_MANAGER {
        "managedProjects"
    } else {
        "projectMemberships"
    };
    Ok(rec.ends(who, legacy)?.iter().any(|p| p == project))
}

/// One page of `Pos::Trim` for the group of `key`: memberships of anyone not wanted there, and
/// second ones of the same member, end. Returns the memberships kept (the next offset moves by
/// those) and whether the page was empty.
fn trim_unit(
    rec: &mut Rec,
    project: &str,
    group: &str,
    key: &str,
    offset: usize,
) -> Result<(usize, bool), String> {
    let page = rec.page(group, "memberships", offset)?;
    let mut kept = 0;
    for (done, m) in page.iter().enumerate() {
        // cut between two memberships: the next page starts after those kept so far
        if rec.cut_page(done) {
            return Ok((kept, false));
        }
        // a membership the module's account cannot read is not its to end: it stays
        let Some(v) = rec.view(m)? else {
            kept += 1;
            continue;
        };
        let keep = match one_ref(&v, "member") {
            Some(w) => {
                let first = rec.memberships_of(group, &w)?.first() == Some(m);
                first && wanted_in(rec, project, key, &w)?
            }
            None => false,
        };
        if keep {
            kept += 1;
            continue;
        }
        if rec.dry {
            kept += 1;
        } else {
            rec.write(json!([{ "op": "delete", "id": m }]))?;
        }
        rec.n.ended += 1;
    }
    Ok((kept, page.is_empty()))
}

/// The context of a project whose core unit ran in an earlier call. `None` when the project is
/// gone, or (writing) when its rooms went missing since: its core runs again. In counting mode a
/// missing room stands for the one a run would create.
fn project_ctx(rec: &mut Rec, id: &str) -> Result<Option<Ctx>, String> {
    let Some(p) = rec.view(id)? else {
        return Ok(None);
    };
    rec.closed = state::closed(&p);
    let (room, read) = match (one_ref(&p, "room"), one_ref(&p, "attachedRoom")) {
        (Some(r), Some(a)) => (r, a),
        (r, a) if rec.dry => (
            r.unwrap_or_else(|| format!("{DRY}room")),
            a.unwrap_or_else(|| format!("{DRY}read")),
        ),
        _ => return Ok(None),
    };
    let mut groups = vec![];
    for role in [PARTICIPANTS, MEMBERS, MANAGER] {
        let (real, decoys) = groups_named(rec, id, role, Some(&room))?;
        groups.push(match real.into_iter().next() {
            Some(g) => Some(g),
            None if rec.dry && decoys == 0 => Some(format!("{DRY}{role}")),
            None => None,
        });
    }
    let mut groups = groups.into_iter();
    Ok(Some(Ctx {
        room,
        read,
        participants: groups.next().flatten(),
        members: groups.next().flatten(),
        manager: groups.next().flatten(),
    }))
}

/// A step's core unit: its own placement and those of its dependencies, its rooms, the group `lead`
/// with its assignments and memberships, `lead` in `participants`. A step that breaks a schedule
/// rule is left out: writing its rooms would set off the schedule check, which would refuse the
/// whole order; it is reported in `failed`. So is a step with a room or own placement outside
/// `projects`, or with a dependency placed there. Returns `false` for a step left out: its
/// attachments are then left out as well.
fn sync_step(rec: &mut Rec, ctx: &Ctx, project: &str, id: &str) -> Result<bool, String> {
    let Some(s) = rec.view(id)? else {
        return Ok(true);
    };
    if let Err(e) = check_step(rec.sys, id) {
        rec.fail(project, Some(id), &e);
        return Ok(false);
    }
    let own = own_rooms(&s);
    // the step's rooms and own placements and those of its dependencies must lie within reach;
    // otherwise the step is left out before anything of it is written
    let mut deps = vec![];
    for d in rec.ends(id, "predecessorLinks")? {
        if let Some(v) = rec.view(&d)? {
            deps.push((d, own_rooms(&v)));
        }
    }
    let mut mine: Vec<(String, String)> = one_ref(&s, "room")
        .into_iter()
        .chain(one_ref(&s, "attachedRoom"))
        .chain(own.iter().cloned())
        .map(|r| (id.to_string(), r))
        .collect();
    for (d, rooms) in &deps {
        mine.extend(rooms.iter().map(|r| (d.clone(), r.clone())));
    }
    for (holder, r) in &mine {
        if !rec.in_reach(r)? {
            rec.fail(
                project,
                Some(id),
                &out_of_reach(project, Some(id), holder, r),
            );
            return Ok(false);
        }
    }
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
    for (d, rooms) in &deps {
        sync_own_placement(rec, d, rooms, &ctx.room)?;
    }
    if let Some(lead) = sync_group(rec, id, LEAD, &room)? {
        sync_assignments(
            rec,
            &lead,
            &[(PROFILE_LEAD, &room), (PROFILE_ATTACHED_READER, &read)],
        )?;
        let want = rec.ends(id, "stepLead")?;
        sync_members(rec, &lead, &room, &want)?;
        if let Some(pg) = &ctx.participants
            && !rec.closed
            && !in_group(rec, &lead, pg)?
        {
            rec.write(Value::Array(membership_ops(pg, &lead, &ctx.room)))?;
            rec.n.created += 1;
        }
    }
    rec.n.steps += 1;
    Ok(true)
}

/// Whether `member` (a group) has a membership in `group`, read from the member's side, which holds
/// few.
fn in_group(rec: &mut Rec, member: &str, group: &str) -> Result<bool, String> {
    if dry_id(member) || dry_id(group) {
        return Ok(false);
    }
    for m in rec.ends(member, "groupMemberships")? {
        if rec.view(&m)?.and_then(|v| one_ref(&v, "group")).as_deref() == Some(group) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// One membership of `participants`: it stays if its member is the project's `members` or
/// `manager` or the group `lead` of one of its steps, and is the first membership of that member
/// there; otherwise it ends. Returns whether it ended.
fn clean_participant(rec: &mut Rec, ctx: &Ctx, project: &str, m: &str) -> Result<bool, String> {
    let Some(pg) = &ctx.participants else {
        return Ok(false);
    };
    let Some(member) = rec.view(m)?.and_then(|v| one_ref(&v, "member")) else {
        return Ok(false);
    };
    let wanted = ctx.members.as_deref() == Some(member.as_str())
        || ctx.manager.as_deref() == Some(member.as_str())
        || is_lead_of_project(rec, &member, project)?;
    let mut first = true;
    if wanted {
        // a second membership of the same member ends; the lowest ID stays
        for other in rec.ends(&member, "groupMemberships")? {
            if other.as_str() < m
                && rec
                    .view(&other)?
                    .and_then(|v| one_ref(&v, "group"))
                    .as_deref()
                    == Some(pg)
            {
                first = false;
                break;
            }
        }
    }
    if wanted && first {
        return Ok(false);
    }
    rec.write(json!([{ "op": "delete", "id": m }]))?;
    rec.n.ended += 1;
    Ok(true)
}

/// Whether `group` is the module's group `lead` of a step of `project`, in that step's room.
fn is_lead_of_project(rec: &mut Rec, group: &str, project: &str) -> Result<bool, String> {
    let Some(v) = rec.view(group)? else {
        return Ok(false);
    };
    let name = attr_str(&v, GROUP, "name").unwrap_or("");
    let Some(step) = name
        .strip_prefix("projects:")
        .and_then(|r| r.strip_suffix(":lead"))
    else {
        return Ok(false);
    };
    if rec.project_of(step)?.as_deref() != Some(project) {
        return Ok(false);
    }
    let room = rec.view(step)?.and_then(|s| one_ref(&s, "room"));
    Ok(room.is_some_and(|r| own_rooms(&v).contains(&r)))
}

/// Where a project's reconciliation stands. The cursor of `repairAccess` and the `step` of the
/// upgrade's state carry it as a string.
#[derive(Clone, PartialEq, Debug)]
enum Pos {
    /// The project's core is next.
    Core,
    /// The memberships of `members` and `manager` from what names them: stage 0 the parties,
    /// 1 `projectMembers`, 2 `projectManager`, from this offset.
    Fill(usize, usize),
    /// The memberships of `members` (0) and `manager` (1) against what names them, from this
    /// offset among those kept.
    Trim(usize, usize),
    /// The project's attachments, after this item.
    Attach(Option<String>),
    /// The steps by ID, after this step.
    Steps(Option<String>),
    /// This step's attachments, after this item; its core is done.
    StepAttach(String, Option<String>),
    /// The memberships of `participants`, from this offset among those kept.
    Clean(usize),
    /// Counting what the rooms hold: holder (the project or one of its steps), kind (`o` rooms
    /// below the project's rooms, `r` objects in the read room, `w` objects in the working room)
    /// and where in it (an index for `o`, the kernel's page cursor otherwise).
    Count(String, char, String),
}

impl Pos {
    fn encode(&self) -> String {
        let opt = |o: &Option<String>| o.clone().unwrap_or_default();
        match self {
            Pos::Core => "core".into(),
            Pos::Fill(st, n) => format!("f:{st}|{n}"),
            Pos::Trim(g, n) => format!("g:{g}|{n}"),
            Pos::Attach(a) => format!("a:{}", opt(a)),
            Pos::Steps(a) => format!("s:{}", opt(a)),
            Pos::StepAttach(s, a) => format!("t:{s}|{}", opt(a)),
            Pos::Clean(n) => format!("c:{n}"),
            Pos::Count(h, k, at) => format!("k:{h}|{k}|{at}"),
        }
    }

    fn decode(s: Option<&str>) -> Option<Pos> {
        let Some(s) = s else {
            return Some(Pos::Core);
        };
        let some = |x: &str| (!x.is_empty()).then(|| x.to_string());
        if s == "core" {
            return Some(Pos::Core);
        }
        let (tag, rest) = s.split_once(':')?;
        Some(match tag {
            "a" => Pos::Attach(some(rest)),
            "s" => Pos::Steps(some(rest)),
            "t" => {
                let (step, item) = rest.split_once('|')?;
                Pos::StepAttach(step.to_string(), some(item))
            }
            "c" => Pos::Clean(rest.parse().ok()?),
            "f" | "g" => {
                let (a, n) = rest.split_once('|')?;
                let (a, n) = (a.parse::<usize>().ok()?, n.parse::<usize>().ok()?);
                if tag == "f" && a < 3 {
                    Pos::Fill(a, n)
                } else if tag == "g" && a < 2 {
                    Pos::Trim(a, n)
                } else {
                    return None;
                }
            }
            "k" => {
                let mut it = rest.splitn(3, '|');
                let holder = it.next()?.to_string();
                let kind = it.next()?.chars().next()?;
                let at = it.next()?.to_string();
                if !"orw".contains(kind) {
                    return None;
                }
                Pos::Count(holder, kind, at)
            }
            _ => return None,
        })
    }
}

/// The first ID of `ids` (sorted) after `after`.
fn next_after(ids: &[String], after: Option<&str>) -> Option<String> {
    ids.iter()
        .find(|x| after.is_none_or(|a| x.as_str() > a))
        .cloned()
}

/// Where the attachments of a holder stand after one unit.
enum AttachStep {
    /// The budget is spent: the same unit again in the next section.
    Stop,
    /// Go on at this place: `<end>.<offset>`.
    Next(String),
    /// Every item is seen.
    Done,
}

/// The ends whose items go into a holder's read room: `attachments`, and with `relink` (the upgrade
/// from a version before 0.5.0) also the items linked through `concerns`.
const ATTACH_ENDS: [&str; 3] = ["attachments", "documents", "relatedTasks"];

/// One item of a holder's attachments at `at` (`<end>.<offset>`, the start when `None`), read one
/// at a time so that a section reads a bounded amount however many items there are: the item is
/// placed in `read`, and an item linked only through `concerns` is linked at `attachments` first
/// (`relink` only). Nothing without a read room.
fn attach_unit(
    rec: &mut Rec,
    holder: &str,
    read: Option<&str>,
    at: Option<&str>,
    relink: bool,
) -> Result<AttachStep, String> {
    let Some(read) = read else {
        return Ok(AttachStep::Done);
    };
    let (mut k, mut n) = at
        .and_then(|a| a.split_once('.'))
        .and_then(|(k, n)| Some((k.parse::<usize>().ok()?, n.parse::<u32>().ok()?)))
        .unwrap_or((0, 0));
    let ends = if relink { ATTACH_ENDS.len() } else { 1 };
    loop {
        if k >= ends {
            return Ok(AttachStep::Done);
        }
        let page = if dry_id(holder) {
            vec![]
        } else {
            rec.read()?;
            rec.sys.ends(holder, ATTACH_ENDS[k], n, 1)?
        };
        let Some(item) = page.into_iter().next() else {
            (k, n) = (k + 1, 0);
            continue;
        };
        if !rec.unit(|rec| {
            if k > 0 && !attached_to(rec, &item, holder)? {
                attach_concerned(rec, holder, &item)?;
            }
            ensure_placed(rec, &item, read)
        })? {
            return Ok(AttachStep::Stop);
        }
        return Ok(AttachStep::Next(format!("{k}.{}", n + 1)));
    }
}

/// Whether `item` is linked at `attachments` of `holder`, read from the item's side.
fn attached_to(rec: &mut Rec, item: &str, holder: &str) -> Result<bool, String> {
    for end in ["attachedToProjects", "attachedToSteps"] {
        if rec.ends(item, end)?.iter().any(|h| h == holder) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the version an upgrade comes from is older than 0.5.0; `false` when it is missing or
/// cannot be read.
fn from_before_050(from: Option<&str>) -> bool {
    before(from, (0, 5))
}

/// Whether `version` (`major.minor…`) is older than `major.minor`; `false` without one or for one
/// that does not parse.
fn before(version: Option<&str>, than: (u64, u64)) -> bool {
    let Some(from) = version else {
        return false;
    };
    let mut it = from.trim_start_matches('v').split('.');
    let (Some(major), Some(minor)) = (
        it.next().and_then(|x| x.parse::<u64>().ok()),
        it.next()
            .and_then(|x| x.split(['-', '+']).next())
            .and_then(|x| x.parse::<u64>().ok()),
    ) else {
        return false;
    };
    (major, minor) < than
}

/// One project in full, from `pos` on, unit by unit, until the budget stops it. Returns where it
/// stands if not done. With `legacy` the counting also counts what 0.4.0 filed into the project's
/// working rooms.
fn reconcile_project(
    rec: &mut Rec,
    id: &str,
    pos: Pos,
    legacy: bool,
    relink: bool,
) -> Result<Option<Pos>, String> {
    let mut pos = pos;
    let mut ctx: Option<Ctx> = None;
    let mut steps: Option<Vec<String>> = None;
    loop {
        rec.at = pos.encode();
        rec.at_step = match &pos {
            Pos::StepAttach(s, _) => Some(s.clone()),
            _ => None,
        };
        if pos != Pos::Core && ctx.is_none() {
            match project_ctx(rec, id)? {
                Some(c) => ctx = Some(c),
                None if rec.view(id)?.is_none() => return Ok(None),
                None => pos = Pos::Core,
            }
        }
        let next = match &pos {
            Pos::Core => {
                // the form of an earlier build first, each step a unit that finds what is done
                if !convert(rec, id)? {
                    // only a unit after the first is ever cut, and a second unit of the
                    // conversion follows only one that wrote: so the call wrote, and the next
                    // call finds the conversion further on
                    debug_assert!(rec.wrote, "the conversion was cut before it wrote");
                    return Ok(Some(pos));
                }
                let mut out = None;
                // the core has no position of its own: a call cut here before it wrote would
                // start here again. It reads a bounded amount (rooms, groups, assignments; the
                // memberships follow in pages), so while the call wrote nothing it counts as the
                // first unit of the call, which neither budget nor time stops
                if !rec.wrote {
                    rec.units = 0;
                }
                let done = match rec.unit(|rec| {
                    out = sync_project(rec, id)?;
                    Ok(())
                }) {
                    // left out before anything of it was written, and reported
                    Err(e) if is_error(&e, "projects.out_of_reach") => {
                        rec.fail(id, None, &e);
                        return Ok(None);
                    }
                    other => other?,
                };
                if !done {
                    return Ok(Some(pos));
                }
                let Some(c) = out else {
                    return Ok(None);
                };
                ctx = Some(c);
                Pos::Fill(0, 0)
            }
            Pos::Fill(stage, offset) => {
                let (stage, offset) = (*stage, *offset);
                let c = ctx.as_ref().expect("context of the project");
                let mut n = 0;
                if !rec.unit(|rec| {
                    n = fill_unit(rec, c, id, stage, offset)?;
                    Ok(())
                })? {
                    return Ok(Some(pos));
                }
                match (n, stage) {
                    (0, 2) => Pos::Trim(0, 0),
                    (0, _) => Pos::Fill(stage + 1, 0),
                    _ => Pos::Fill(stage, offset + n),
                }
            }
            Pos::Trim(g, offset) => {
                let (g, offset) = (*g, *offset);
                let c = ctx.as_ref().expect("context of the project");
                let (group, key) = if g == 0 {
                    (c.members.clone(), KEY_MEMBER)
                } else {
                    (c.manager.clone(), KEY_MANAGER)
                };
                let next = |g: usize| {
                    if g == 0 {
                        Pos::Trim(1, 0)
                    } else {
                        Pos::Attach(None)
                    }
                };
                match group {
                    None => next(g),
                    Some(group) => {
                        let mut out = (0, true);
                        if !rec.unit(|rec| {
                            out = trim_unit(rec, id, &group, key, offset)?;
                            Ok(())
                        })? {
                            return Ok(Some(pos));
                        }
                        match out {
                            (_, true) => next(g),
                            (kept, false) => Pos::Trim(g, offset + kept),
                        }
                    }
                }
            }
            Pos::Attach(at) => {
                let read = ctx.as_ref().map(|c| c.read.clone()).unwrap_or_default();
                match attach_unit(rec, id, Some(&read), at.as_deref(), relink)? {
                    AttachStep::Stop => return Ok(Some(pos)),
                    AttachStep::Next(at) => Pos::Attach(Some(at)),
                    AttachStep::Done => Pos::Steps(None),
                }
            }
            Pos::Steps(after) => {
                if steps.is_none() {
                    let mut s = rec.ends(id, "steps")?;
                    s.sort_unstable();
                    steps = Some(s);
                }
                match next_after(steps.as_deref().unwrap_or_default(), after.as_deref()) {
                    None => Pos::Clean(0),
                    Some(step) => {
                        let c = ctx.as_ref().expect("context of the project");
                        rec.at_step = Some(step.clone());
                        let mut kept = true;
                        if !rec.unit(|rec| {
                            kept = sync_step(rec, c, id, &step)?;
                            Ok(())
                        })? {
                            return Ok(Some(pos));
                        }
                        if kept {
                            Pos::StepAttach(step, None)
                        } else {
                            // left out and reported: nothing of it is written, its attachments
                            // neither
                            Pos::Steps(Some(step))
                        }
                    }
                }
            }
            Pos::StepAttach(step, at) => {
                let read = rec.view(step)?.and_then(|v| one_ref(&v, "attachedRoom"));
                match attach_unit(rec, step, read.as_deref(), at.as_deref(), relink)? {
                    AttachStep::Stop => return Ok(Some(pos)),
                    AttachStep::Next(at) => Pos::StepAttach(step.clone(), Some(at)),
                    AttachStep::Done => Pos::Steps(Some(step.clone())),
                }
            }
            Pos::Clean(offset) => {
                let c = ctx.as_ref().expect("context of the project");
                let page = match &c.participants {
                    Some(pg) if !dry_id(pg) => {
                        rec.read()?;
                        rec.sys
                            .ends(pg, "memberships", *offset as u32, COUNT_PAGE)?
                    }
                    _ => vec![],
                };
                if page.is_empty() {
                    Pos::Count(id.to_string(), 'o', String::new())
                } else {
                    let mut kept = 0;
                    if !rec.unit(|rec| {
                        for m in &page {
                            // counting mode ends nothing, so every membership stays in the list
                            if !clean_participant(rec, c, id, m)? || rec.dry {
                                kept += 1;
                            }
                        }
                        Ok(())
                    })? {
                        return Ok(Some(pos));
                    }
                    Pos::Clean(offset + kept)
                }
            }
            Pos::Count(holder, kind, at) => {
                let c = ctx.as_ref().expect("context of the project");
                if dry_id(&c.room) || dry_id(&c.read) {
                    break;
                }
                if steps.is_none() {
                    let mut s = rec.ends(id, "steps")?;
                    s.sort_unstable();
                    steps = Some(s);
                }
                let step_list = steps.clone().unwrap_or_default();
                let (holder, kind, at) = (holder.clone(), *kind, at.clone());
                let mut next = None;
                if !rec.unit(|rec| {
                    next = count_unit(rec, c, id, &holder, kind, &at, legacy)?;
                    Ok(())
                })? {
                    return Ok(Some(pos));
                }
                match next {
                    Some(at) => Pos::Count(holder, kind, at),
                    None => match next_kind(id, &holder, kind, legacy) {
                        Some(k) => Pos::Count(holder, k, String::new()),
                        None => {
                            let after = (holder != id).then_some(holder.as_str());
                            match next_after(&step_list, after) {
                                Some(s) => Pos::Count(s, 'r', String::new()),
                                None => break,
                            }
                        }
                    },
                }
            }
        };
        pos = next;
    }
    rec.n.projects += 1;
    Ok(None)
}

/// The kind of counting that follows `kind` for `holder`.
fn next_kind(project: &str, holder: &str, kind: char, legacy: bool) -> Option<char> {
    match kind {
        'o' if holder == project => Some('r'),
        'r' if legacy => Some('w'),
        _ => None,
    }
}

/// One counting unit. `o`: up to a page of the child rooms of the project's two rooms from index
/// `at`, counting those that belong to no project or step (left from deleted steps, or hung there
/// by hand). `r`: a page of the objects in the holder's read room, counting those that lie only in
/// the project's read rooms and that neither the project nor one of its steps links at
/// `attachments`: only the readers of that room still see them. `w` (with `legacy`): a page of
/// the objects in the holder's working room, counting documents and tasks that lie only in the
/// project's working rooms (filed into them in 0.4.0, or created there). Each object is counted in
/// the first of its rooms only. Returns where the next unit goes on, `None` when this kind is done.
fn count_unit(
    rec: &mut Rec,
    ctx: &Ctx,
    project: &str,
    holder: &str,
    kind: char,
    at: &str,
    legacy: bool,
) -> Result<Option<String>, String> {
    if kind == 'o' {
        let start: usize = at.parse().unwrap_or(0);
        let mut children = vec![];
        for r in [&ctx.room, &ctx.read] {
            rec.read()?;
            children.extend(room_ids(&rec.sys.room_children(r, 1, "")?, "rooms"));
        }
        let end = (start + COUNT_PAGE as usize).min(children.len());
        for child in &children[start.min(end)..end] {
            if owned_room(rec, child)?.is_none() {
                rec.n.orphan_rooms += 1;
            }
        }
        return Ok((end < children.len()).then(|| end.to_string()));
    }
    let view = if holder == project {
        rec.view(project)?
    } else {
        rec.view(holder)?
    };
    let room = view.and_then(|v| one_ref(&v, if kind == 'r' { "attachedRoom" } else { "room" }));
    let Some(room) = room else {
        return Ok(None);
    };
    // the upgrade moves what lies of its own in the project room to "General" (content filed into
    // the project room before folders came)
    let general = if kind == 'w' && legacy && holder == project {
        rec.view(project)?.and_then(|v| one_ref(&v, "generalRoom"))
    } else {
        None
    };
    rec.read()?;
    let page = rec.sys.room_children(&room, COUNT_PAGE, at)?;
    for obj in room_ids(&page, "objects") {
        rec.read()?;
        let v = rec.sys.get(&obj)?;
        if let Some(g) = &general
            && !is_plan_or_access(&v)
            && !explicit_types(&v)
                .iter()
                .any(|t| t.starts_with("projects:"))
            && own_rooms(&v).contains(&room)
        {
            rec.write(json!([{ "op": "move", "id": obj, "room": g, "from": room }]))?;
            rec.n.moved += 1;
        }
        let rooms = rooms_of(&v);
        if rooms.iter().min() != Some(&room) || is_plan_or_access(&v) {
            continue;
        }
        let mut only_project = true;
        for r in &rooms {
            if rec.owner_of(r)? != Some((project.to_string(), kind == 'r')) {
                only_project = false;
                break;
            }
        }
        if !only_project {
            continue;
        }
        if kind == 'r' {
            let mut linked = false;
            'ends: for end in ["attachedToProjects", "attachedToSteps"] {
                for t in v["references"][end].as_array().into_iter().flatten() {
                    let Some(t) = t.as_str() else { continue };
                    if t == project || rec.project_of(t)?.as_deref() == Some(project) {
                        linked = true;
                        break 'ends;
                    }
                }
            }
            if !linked {
                rec.n.stranded += 1;
            }
        } else if legacy && (carries(&v, DOCUMENT) || carries(&v, TASK)) {
            rec.n.legacy_filed += 1;
        }
    }
    Ok(page["next"]
        .as_str()
        .filter(|n| !n.is_empty())
        .map(String::from))
}

fn room_ids(v: &Value, k: &str) -> Vec<String> {
    v[k].as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// Whose room a room is: the project or step at one of the room ends, if any.
fn owned_room(rec: &mut Rec, room: &str) -> Result<Option<String>, String> {
    Ok(rec.view(room)?.and_then(|v| {
        ROOM_ENDS
            .iter()
            .find_map(|e| v["references"][*e][0].as_str().map(String::from))
    }))
}

/// Where the counting of the module rooms stands: stage (0 to 2: the child rooms of `projects`,
/// `projects/archive`, `projects/attached`; 3: the objects lying directly in `projects/attached`)
/// and where in it (an index, or the kernel's page cursor).
fn scan_decode(s: Option<&str>) -> Option<(usize, String)> {
    let s = s?.strip_prefix("m:")?;
    let (stage, at) = s.split_once('|')?;
    Some((stage.parse().ok()?, at.to_string()))
}

/// One unit of counting the module rooms: rooms below `projects` and `projects/archive` that are
/// no project's room, rooms below `projects/attached` that are no project's read room (at most the
/// first 500 child rooms of each, which the kernel lists), and items lying directly in
/// `projects/attached` (stranded: only the carrier reads them there). Returns the next position,
/// `None` when done.
fn scan_unit(rec: &mut Rec, stage: usize, at: &str) -> Result<Option<(usize, String)>, String> {
    let names = [ROOM_PROJECTS, ROOM_ARCHIVE, ROOM_ATTACHED];
    let ends = ["roomProject", "roomProject", "attachedOfProject"];
    if stage < 3 {
        let Some(parent) = module_room(rec.sys, names[stage])? else {
            return Ok(Some((stage + 1, String::new())));
        };
        let module: Vec<String> = [
            ROOM_ARCHIVE,
            ROOM_ATTACHED,
            parties::ROOM_ROLES,
            areas::ROOM_AREAS,
        ]
        .iter()
        .filter_map(|n| module_room(rec.sys, n).ok().flatten())
        .collect();
        rec.read()?;
        let children = room_ids(&rec.sys.room_children(&parent, 1, "")?, "rooms");
        let start: usize = at.parse().unwrap_or(0);
        let end = (start + COUNT_PAGE as usize).min(children.len());
        for child in &children[start.min(end)..end] {
            if module.contains(child) {
                continue;
            }
            let owned = rec.view(child)?.is_some_and(|v| {
                v["references"][ends[stage]]
                    .as_array()
                    .is_some_and(|a| !a.is_empty())
            });
            if !owned {
                rec.n.orphan_rooms += 1;
            }
        }
        return Ok(Some(if end < children.len() {
            (stage, end.to_string())
        } else {
            (stage + 1, String::new())
        }));
    }
    let Some(attached) = module_room(rec.sys, ROOM_ATTACHED)? else {
        return Ok(None);
    };
    rec.read()?;
    let page = rec.sys.room_children(&attached, COUNT_PAGE, at)?;
    for obj in room_ids(&page, "objects") {
        rec.read()?;
        if own_rooms(&rec.sys.get(&obj)?).contains(&attached) {
            rec.n.stranded += 1;
        }
    }
    Ok(page["next"]
        .as_str()
        .filter(|n| !n.is_empty())
        .map(|n| (3, n.to_string())))
}

/// Counts the module rooms from `at` on, unit by unit; returns where it stands if the budget stops
/// it.
fn scan(rec: &mut Rec, at: (usize, String)) -> Result<Option<(usize, String)>, String> {
    let mut at = at;
    loop {
        let mut next = None;
        if !rec.unit(|rec| {
            next = scan_unit(rec, at.0, &at.1)?;
            Ok(())
        })? {
            return Ok(Some(at));
        }
        match next {
            Some(n) => at = n,
            None => return Ok(None),
        }
    }
}

fn scan_encode(at: &(usize, String)) -> String {
    format!("m:{}|{}", at.0, at.1)
}

/// Whether the caller holds `create` on `projects:RoleKind` in `projects/roles`: of the profiles of
/// people only projects:admin holds it.
pub(crate) fn keeps_roles(host: &dyn Host, sys: &dyn Host) -> Result<bool, String> {
    let roles = need_module_room(sys, parties::ROOM_ROLES)?;
    host.may(&roles, &format!("create@{}", parties::ROLE_KIND))
}

/// The check of `repairAccess` and `retryRepair` for one project: the caller reads the project and
/// keeps the catalog of roles (`keeps_roles`), or holds projects:admin, without a mask, assigned
/// at the project's room or a room above it (an administrator of that project only). Both are
/// rights of projects:admin; neither asks whether the caller is a person.
fn may_repair(host: &dyn Host, sys: &dyn Host, project: &str) -> Result<(), String> {
    get_kind(host, project, PROJECT, "project")?;
    // the caller reads the project and the module's account does not: its room hangs outside
    // `projects` (a caller who does not read it learns nothing: `object.not_found` above)
    if get_live(sys, project)?.is_none() {
        return Err(unreached(project, "read"));
    }
    if keeps_roles(host, sys)? {
        return Ok(());
    }
    let room = one_ref(&sys.get(project)?, "room");
    if room.is_none() || !access::holds_profile(sys, &host.me(), PROFILE_ADMIN, room)? {
        return Err(not_admin(Some(project)));
    }
    Ok(())
}

fn not_admin(id: Option<&str>) -> String {
    error(
        "projects.not_permitted",
        "only an administrator of projects repairs access",
        json!({ "id": id, "art": "create@projects:RoleKind" }),
        "ask an administrator of projects to run repairAccess",
    )
}

/// The counts one answer of `repairAccess` names.
const REPAIR_KEYS: [&str; 8] = [
    "created",
    "ended",
    "moved",
    "duplicateGroups",
    "decoyGroups",
    "strandedItems",
    "orphanRooms",
    "failed",
];

fn answer(rec: &Rec, keys: &[&str]) -> Map<String, Value> {
    let all = rec.n.to_json();
    let mut out: Map<String, Value> = keys
        .iter()
        .map(|k| (k.to_string(), all[*k].clone()))
        .collect();
    out.insert("failedItems".into(), json!(rec.failed));
    out.insert("duplicateGroupIds".into(), json!(rec.duplicates));
    out.insert("keptGroupIds".into(), json!(rec.kept));
    out
}

/// Refuses a cursor that leads out of `project`: a step or holder in it must be one of the
/// project's steps (a step deleted meanwhile passes, it only marks a place in the order).
fn check_cursor(sys: &dyn Host, project: &str, pos: &Pos) -> Result<bool, String> {
    let step = match pos {
        Pos::Steps(Some(s)) | Pos::StepAttach(s, _) => Some(s),
        Pos::Count(h, _, _) if h != project => Some(h),
        _ => None,
    };
    let Some(step) = step else {
        return Ok(true);
    };
    Ok(match get_live(sys, step)? {
        None => true,
        Some(v) => carries(&v, STEP) && one_ref(&v, "stepProject").as_deref() == Some(project),
    })
}

/// `repairAccess`: optional `project`, `cursor` and `count`. Only for whoever holds `create` on
/// `projects:RoleKind` in the module room `projects/roles` (`may`): of the profiles of people only
/// projects:admin holds it, an agent a person invited only through a copy of that person's
/// projects:admin. Keeping the tenant's roles is what the access of every project follows from;
/// the right lies outside every project room, so the block of an archived project does not stop
/// it, and it is asked the same way with or without a project. For one project it also passes a
/// holder of projects:admin assigned, without a mask, at the project's room or a room above it (an
/// administrator of that project only, whose fixed rooms may not reach `projects/roles`). Without
/// either `projects.not_permitted`.
/// The kernel refuses module code acting for an invited agent to create assignments, memberships
/// or tokens (`grant.reserved`): such an agent counts and ends, but a call that would create one
/// stops with that error.
///
/// With `project`: the full reconciliation of that project in sections (see the module's
/// description). A project or step with a room or own placement outside `projects` is left out
/// before anything of it is written and listed in `failedItems` with `projects.out_of_reach`.
/// Returns `{done, cursor, created, ended, moved, duplicateGroups, decoyGroups, strandedItems,
/// orphanRooms, failed, failedItems, duplicateGroupIds}` for this call; while `done` is `false`,
/// call again with `cursor`. `count: true` writes nothing and counts the same way, also
/// in sections. After a complete run a second one gives `created: 0, ended: 0, moved: 0`.
///
/// Without `project`: writes nothing and counts in sections along `cursor`: per project, the
/// projects without their group `participants` (`withoutParticipants`, the first 50 in `items`)
/// and groups of the module's name outside their owner's room (`decoyGroups`), then the module
/// rooms' orphan rooms and stranded items. A project whose counting fails is listed in
/// `failedItems` and left out.
pub fn repair_access(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let sys = host.system()?;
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
    let bad_cursor = || {
        bad_params(
            "cursor",
            "pass the cursor the previous call answered, or leave it out to start",
        )
    };
    let Some(project) = param_str(params, "project") else {
        if !keeps_roles(host, sys.as_ref())? {
            return Err(not_admin(None));
        }
        return tenant_counts(sys.as_ref(), cursor).and_then(|v| v.ok_or_else(bad_cursor));
    };
    may_repair(host, sys.as_ref(), project)?;
    // a cursor starting with `!`: an earlier call of this run left something out
    let (left_out, cursor) = match cursor.and_then(|c| c.strip_prefix('!')) {
        Some(rest) => (true, (!rest.is_empty()).then_some(rest)),
        None => (false, cursor),
    };
    let pos = Pos::decode(cursor).ok_or_else(bad_cursor)?;
    if !check_cursor(sys.as_ref(), project, &pos)? {
        return Err(bad_cursor());
    }
    // a tenant that runs this build without its setup gets the module's roles here, once
    if !count && cursor.is_none() {
        parties::ensure_roles(sys.as_ref())?;
    }
    // as the queue: a project the upgrade from before 0.5.0 queued links what `concerns` names
    let relink = relinks(&sys.get(project)?);
    let mut rec = Rec::new(sys.as_ref(), count);
    let next = reconcile_project(&mut rec, project, pos, true, relink)?;
    let left_out = left_out || !rec.failed.is_empty();
    // the run is complete and no call of it left anything out: the project needs no repair any more
    if !count && next.is_none() && !left_out {
        repaired(sys.as_ref(), project)?;
    }
    let mut out = answer(&rec, &REPAIR_KEYS);
    out.insert("done".into(), json!(next.is_none()));
    let cursor = match next {
        None => None,
        Some(p) if left_out => Some(format!("!{}", p.encode())),
        Some(p) => Some(p.encode()),
    };
    out.insert("cursor".into(), json!(cursor));
    Ok(Value::Object(out))
}

/// `repairAccess` without `project`: counts only. The cursor is `p:<last project>` while it goes
/// through the projects, then the position in the module rooms. `None` for a cursor it does not
/// know.
fn tenant_counts(sys: &dyn Host, cursor: Option<&str>) -> Result<Option<Value>, String> {
    let mut rec = Rec::new(sys, true);
    let (mut items, mut without) = (vec![], 0usize);
    let mut after = match cursor {
        None => Some(None),
        Some(c) => c.strip_prefix("p:").map(|p| Some(p.to_string())),
    };
    let mut at = match (cursor, &after) {
        (Some(c), None) => match scan_decode(Some(c)) {
            Some(a) => Some(a),
            None => return Ok(None),
        },
        _ => None,
    };
    let mut next: Option<String> = None;
    while let Some(a) = after.clone() {
        let Some(project) = next_project(sys, a.as_deref())? else {
            at = Some((0, String::new()));
            break;
        };
        let mut missing = false;
        let out = rec.unit(|rec| {
            let room = rec.view(&project)?.and_then(|v| one_ref(&v, "room"));
            for role in [MEMBERS, MANAGER, PARTICIPANTS] {
                let (real, decoys) = groups_named(rec, &project, role, room.as_deref())?;
                rec.n.decoy_groups += decoys;
                rec.n.duplicate_groups += real.len().saturating_sub(1);
                if role == PARTICIPANTS && real.is_empty() {
                    missing = true;
                }
            }
            Ok(())
        });
        match out {
            Ok(true) => {}
            Ok(false) => {
                next = Some(format!("p:{}", a.unwrap_or_default()));
                break;
            }
            Err(e) => rec.fail(&project, None, &e),
        }
        if missing {
            without += 1;
            if items.len() < MAX_LISTED {
                items.push(project.clone());
            }
        }
        after = Some(Some(project));
    }
    if next.is_none()
        && let Some(a) = at
    {
        next = scan(&mut rec, a)?.map(|a| scan_encode(&a));
    }
    let mut out = answer(&rec, &REPAIR_KEYS);
    out.insert("done".into(), json!(next.is_none()));
    out.insert("cursor".into(), json!(next));
    out.insert("withoutParticipants".into(), json!(without));
    out.insert("items".into(), json!(items));
    Ok(Some(Value::Object(out)))
}

/// The project after `after` by ID, or the first.
fn next_project(sys: &dyn Host, after: Option<&str>) -> Result<Option<String>, String> {
    let mut filter = json!({ "limit": 1 });
    if let Some(a) = after.filter(|a| !a.is_empty()) {
        filter["after"] = json!(a);
    }
    Ok(sys.query(PROJECT, &filter)?["items"][0]["id"]
        .as_str()
        .map(String::from))
}

/// A project the upgrade leaves out because the module's account may not attach or write
/// `NeedsRepair` there: counted in `failed`, listed with `projects.out_of_reach`.
fn out_of_reach_upgrade(failed: &mut u64, items: &mut Vec<Value>, project: &str) {
    *failed += 1;
    if items.len() < MAX_LISTED {
        items.push(json!({ "project": project, "errorId": "projects.out_of_reach" }));
    }
}

/// An upgrade from before 0.8.0 to 0.8.0 or later fails while the tenant has a project
/// (`projects.upgrade_unsupported`): 0.8.0 replaces the folders of 0.6.0 and 0.7.0 by the kernel's
/// folders and access areas, and the conversion of existing projects is not built yet. The kernel
/// keeps the new package, leaves the module's sync of the tenant undone and holds the module there
/// (`module.upgrade_pending`) until the hook succeeds: the data stays, nobody gains rights; the
/// operator installs the earlier package again or restores the backup. Without `to`, the upgrade
/// counts as one to this version.
fn refuse_upgrade_to_folders(sys: &dyn Host, params: &Value) -> Result<(), String> {
    let from = params["from"].as_str();
    let to = params["to"].as_str();
    if !before(from, (0, 8)) || (to.is_some() && before(to, (0, 8))) {
        return Ok(());
    }
    if next_project(sys, None)?.is_none() {
        return Ok(());
    }
    Err(error(
        "projects.upgrade_unsupported",
        "this version replaces the folders of earlier versions and cannot take over existing projects yet",
        json!({ "from": from, "to": to }),
        "keep the earlier version on a tenant with projects; install this one on a tenant without project data",
    ))
}

/// Projects one section of `upgradeAccess` looks at at most.
const UPGRADE_LOOKS: usize = 200;

/// Lifecycle hook `upgrade` (`upgradeAccess`), as the carrier: puts the module's roles into the
/// catalog (once), then attaches `NeedsRepair` to every project of the tenant, by ID, in sections
/// (at most `BUDGET` attachments or `UPGRADE_LOOKS` projects each); the schedule `repairQueue`
/// does the conversion and the reconciliation afterwards, one project per run. So the upgrade, and
/// the time the kernel answers the tenant with 503 meanwhile, stays short. `repairReason` is
/// `upgrade`, or `upgrade from before 0.5.0` for an upgrade from a version before 0.5.0 (then the
/// repair also links what `concerns` names at `attachments`). A project that carries
/// `NeedsRepair` already keeps it as it is (a project the queue gave up on stays given up). A
/// closed project is left out before anything is written (it is frozen and takes no type); one
/// still in the form of an earlier build is listed in `closedUnconverted` (at most 50): neither the
/// conversion nor a finding can reach it. Answers `{"more": true, "state": {...}}` between
/// sections and at the end `{projects, queued, alreadyQueued, closed, closedUnconverted,
/// closedUnconvertedCount, failed, failedItems, roles}`; a project it cannot read is left out and
/// listed in `failedItems`, and so is one the module's account may not attach `NeedsRepair` to
/// (`projects.out_of_reach`: its room hangs outside `projects`), asked with `may` before anything
/// is written; the module's roles are created only where `may` allows it (`roles`: created,
/// missing, outside `projects/roles`). The hook sends no order the kernel could refuse for
/// rights: a refused order takes back the whole upgrade, and the kernel then holds the module
/// (`module.upgrade_pending`). `may` answers for rights only; an order refused for another reason
/// (a lock held, a hook of another module) still holds it. Run again from the start, it ends in
/// the same state.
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
    if state.is_null() {
        refuse_upgrade_to_folders(sys, params)?;
    }
    let reason = if from_before_050(params["from"].as_str()) {
        REASON_UPGRADE_RELINK
    } else {
        REASON_UPGRADE
    };
    // the module's roles first, once: every later section finds them; reported, never refused
    let roles = if state.is_null() {
        parties::ensure_roles_reported(sys)?
    } else {
        state["roles"].clone()
    };
    let count = |k: &str| state[k].as_u64().unwrap_or(0);
    let mut unconverted_count = count("closedUnconvertedCount");
    let mut requeued = count("requeued");
    let (mut projects, mut queued, mut already, mut closed) = (
        count("projects"),
        count("queued"),
        count("alreadyQueued"),
        count("closed"),
    );
    let mut unconverted: Vec<Value> = state["closedUnconverted"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut failed = count("failed");
    let mut failed_items: Vec<Value> = state["failedItems"].as_array().cloned().unwrap_or_default();
    let mut after = state["after"].as_str().map(String::from);
    let (mut writes, mut looks) = (0, 0);
    while let Some(project) = next_project(sys, after.as_deref())? {
        if writes >= BUDGET || looks >= UPGRADE_LOOKS {
            return Ok(json!({ "more": true, "state": {
                "after": after, "projects": projects, "queued": queued, "alreadyQueued": already,
                "closed": closed, "closedUnconverted": unconverted, "closedUnconvertedCount": unconverted_count, "requeued": requeued, "failed": failed,
                "failedItems": failed_items,
                "roles": roles,
            } }));
        }
        looks += 1;
        let view = match get_live(sys, &project) {
            Ok(v) => v,
            // left out and listed: an administrator runs repairAccess for it
            Err(e) => {
                failed += 1;
                if failed_items.len() < MAX_LISTED {
                    failed_items.push(json!({ "project": project, "errorId": error_name(&e) }));
                }
                None
            }
        };
        if let Some(v) = view {
            projects += 1;
            if state::closed(&v) {
                closed += 1;
                if legacy_form(&v) {
                    unconverted_count += 1;
                    if unconverted.len() < MAX_LISTED {
                        unconverted.push(json!(project));
                    }
                }
            } else if carries(&v, NEEDS_REPAIR) {
                already += 1;
                // a new version may mend what made the queue give up: back into the queue
                let gave_up = attr(&v, NEEDS_REPAIR, "failures")
                    .and_then(Value::as_i64)
                    .is_some_and(|n| n >= FAILURE_LIMIT)
                    || attr(&v, NEEDS_REPAIR, "findingState").is_some();
                if gave_up && !sys.may(&project, &format!("write@{NEEDS_REPAIR}"))? {
                    out_of_reach_upgrade(&mut failed, &mut failed_items, &project);
                } else if gave_up {
                    sys.order(
                        &json!([{ "op": "update", "id": project, "types": { NEEDS_REPAIR: {
                        "failures": null, "findingState": null, "attemptAt": null } } }]),
                    )?;
                    requeued += 1;
                    writes += 1;
                }
            } else if !sys.may(&project, &format!("create@{NEEDS_REPAIR}"))? {
                // a refused order would take back the whole upgrade and hold the module: a
                // project the module's account does not reach (its room hangs outside
                // `projects`) is left out and listed
                out_of_reach_upgrade(&mut failed, &mut failed_items, &project);
            } else {
                // the kernel brings back the values of a type attached before: every attribute
                // is set, so that no old mark, count or position comes back with it
                sys.order(
                    &json!([{ "op": "attach", "id": project, "type": NEEDS_REPAIR,
                    "values": fresh_needs_repair(reason) }]),
                )?;
                queued += 1;
                writes += 1;
            }
        }
        after = Some(project);
    }
    Ok(json!({
        "projects": projects, "queued": queued, "alreadyQueued": already, "closed": closed,
        "closedUnconverted": unconverted, "closedUnconvertedCount": unconverted_count, "requeued": requeued, "failed": failed, "failedItems": failed_items,
        "roles": roles,
    }))
}

// ---------- converting the form of an earlier build ----------

/// Parties a unit of the conversion creates at most.
const CONVERT_CHUNK: usize = 3;
/// What the hooks write for one party created (memberships of the role's group), as counted.
const PARTY_HOOK_WRITES: usize = 3;
/// What the hooks read for one party created and its deprecated link ended (some 40 calls of the
/// kernel, measured on the stand-in): counted toward `READ_MAX`, which the hooks' reads, made
/// inside the order, would not reach otherwise.
const PARTY_HOOK_READS: usize = 40;
/// The finding a project carries: a `tasks:Task` part with the role `projects:admin`.
const FINDING_ORIGIN: &str = "projects";
const FINDING_SUBJECT: &str = "Project needs an administrator of projects";
/// The keys of the points a finding names, one line each.
const POINT_REPAIR: &str = "repair";
const POINT_REMOVAL: &str = "removal";
const POINT_REMOVAL_TEXT: &str = "An earlier build had begun to remove this project. Projects are no longer removed: the removal was not continued and the project was archived instead. Check the project and reopen it if it is still needed.";

/// The project's points of its finding, by key, from the description of its `tasks:Task` part.
fn finding_points(view: &Value) -> Vec<(String, String)> {
    // `description` is a `Text`: the kernel reads it back as `{content, format}`
    let d = attr(view, TASK, "description");
    d.and_then(|d| d.as_str().or_else(|| d["content"].as_str()))
        .unwrap_or("")
        .lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("- [")?;
            let (k, text) = rest.split_once("] ")?;
            Some((k.to_string(), text.to_string()))
        })
        .collect()
}

/// Whether the project's `tasks:Task` part is the module's finding: it has the role
/// `projects:admin`, which only the module sets (`tasks` lets only the carrier of the module whose
/// type the object carries write the role). Subject, origin and description may be changed by
/// whoever writes tasks in the project's room; they do not decide it.
pub(crate) fn is_finding(view: &Value) -> bool {
    carries(view, TASK) && attr_str(view, TASK, "role") == Some(PROFILE_ADMIN)
}

/// Whether the project carries a `tasks:Task` part that is not the module's finding: then the
/// module writes no finding there.
fn foreign_task(view: &Value) -> bool {
    carries(view, TASK) && !is_finding(view)
}

/// The note in `NeedsRepair.lastError` for a point that cannot go into a finding.
fn no_finding_note(key: &str) -> String {
    format!("finding not written ({key}): the project carries a task part of someone else")
}

fn finding_text(points: &[(String, String)]) -> String {
    points
        .iter()
        .map(|(k, t)| format!("- [{k}] {t}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The operations that put the point `key` into the project's finding: a `tasks:Task` part with
/// the role `projects:admin`, open, attached where the project has none, else the point added or
/// its text replaced and the task opened again. At most one finding per project. Nothing when the
/// project carries a task of someone else (it is not the module's to write).
fn raise_point(view: &Value, id: &str, key: &str, text: &str) -> Vec<Value> {
    if carries(view, TASK) && !is_finding(view) {
        return vec![];
    }
    let mut points = finding_points(view);
    match points.iter_mut().find(|(k, _)| k == key) {
        Some(p) => p.1 = text.to_string(),
        None => points.push((key.to_string(), text.to_string())),
    }
    let values = json!({
        "subject": FINDING_SUBJECT, "status": "open", "role": PROFILE_ADMIN,
        "origin": FINDING_ORIGIN, "description": finding_text(&points),
    });
    if carries(view, TASK) {
        vec![json!({ "op": "update", "id": id, "types": { TASK: {
            "status": "open", "description": values["description"] } } })]
    } else {
        vec![json!({ "op": "attach", "id": id, "type": TASK, "values": values })]
    }
}

/// The ends of `tasks:Task` at a project that carries it as its finding: those the task holds and
/// those other tasks hold to it (as their parent, series or current occurrence). Someone may have
/// set a person to edit the finding or named assignees.
pub(crate) const TASK_ENDS: [&str; 10] = [
    "assignees",
    "editor",
    "parent",
    "series",
    "current",
    "concerns",
    "escalateTo",
    "subtasks",
    "occurrences",
    "currentOf",
];

/// The type of `tasks` that requires `tasks:Task` and that `tasks` does not take off with it:
/// someone may have given the finding a deadline. (`tasks:Open` and `tasks:Escalation`, of later
/// versions of `tasks`, its own account takes off in its hook after `tasks:Task` goes.)
pub(crate) const DEADLINE: &str = "tasks:Deadline";

/// Taking the finding off the project: every link at an end of `tasks:Task` goes first, and a
/// `tasks:Deadline`, in the same order. The kernel keeps no link of a type an object no longer
/// carries (`reference.type_lost`), and no type whose required type went (`type.precondition`);
/// the module's account holds `write` on `tasks:Task` and `delete` on `tasks:Deadline` for it.
pub(crate) fn finding_detach_ops(view: &Value, id: &str) -> Vec<Value> {
    let mut ops: Vec<Value> = TASK_ENDS.iter().map(|end| task_unlink(id, end)).collect();
    if carries(view, DEADLINE) {
        ops.push(json!({ "op": "detach", "id": id, "type": DEADLINE }));
    }
    ops.push(json!({ "op": "detach", "id": id, "type": TASK }));
    ops
}

/// Unlinking every link at `end` of the task on `id`, with the reference named: a bare end that
/// another type at the object also declares (a document's `concerns`) is ambiguous for the module.
/// The ends other tasks hold to it belong to the references `parent`, `series` and `current`.
fn task_unlink(id: &str, end: &str) -> Value {
    let field = match end {
        "subtasks" => "parent",
        "occurrences" => "series",
        "currentOf" => "current",
        e => e,
    };
    json!({ "op": "unlink", "id": id, "end": end, "reference": format!("{TASK}.{field}") })
}

/// The ends of `tasks:Task` that other tasks hold to the object: as their parent (a subtask, a part
/// of it), series or current occurrence. They are data of those tasks.
const FOREIGN_TASK_ENDS: [&str; 3] = ["subtasks", "occurrences", "currentOf"];

/// The operations, before deleting `id` in the same order, that take a task someone attached to
/// it off first: the kernel asks `delete` on every type of an object it deletes, and `tasks` (from
/// 0.8) gives a task its marker `tasks:Open` and the record `tasks:Escalation`, on which the
/// module's accounts hold no right. Taken off with `tasks:Task`, they go with it (the account of
/// `tasks` detaches them in the same order). Nothing for an object without a task. Only what the
/// object holds itself is unlinked (assignees, editor, parent, series, current, concerns,
/// escalation targets); while other tasks hold links to it (subtasks, occurrences of a series, a
/// series whose current occurrence it is), it refuses with `projects.task_linked` and names the
/// ends: those links are data of other tasks, which the module does not change, and the kernel
/// would not take the type off while they stand. With `tasks` 0.8.0-alpha.8 or later, whose
/// `concerns`, assignees, editor and escalation targets are `@weak`, unlinking those is redundant
/// (the kernel ends them with their target); kept for earlier versions.
pub(crate) fn task_off(sys: &dyn Host, id: &str) -> Result<Vec<Value>, String> {
    let Some(v) = get_live(sys, id)? else {
        return Ok(vec![]);
    };
    if !carries(&v, TASK) {
        return Ok(vec![]);
    }
    let truncated = |end: &str| {
        v["referencesTruncated"]
            .as_array()
            .is_some_and(|a| a.iter().any(|e| e == end))
    };
    let linked: Vec<&str> = FOREIGN_TASK_ENDS
        .iter()
        .copied()
        .filter(|end| {
            v["references"][*end]
                .as_array()
                .is_some_and(|a| !a.is_empty())
                || truncated(end)
        })
        .collect();
    if !linked.is_empty() {
        return Err(error(
            "projects.task_linked",
            "other tasks hold links to the task on this object",
            json!({ "id": id, "ends": linked }),
            "take the subtasks off the task, or end the series or its current occurrence, in tasks first",
        ));
    }
    let mut ops: Vec<Value> = TASK_ENDS
        .iter()
        .filter(|end| !FOREIGN_TASK_ENDS.contains(end))
        .map(|end| task_unlink(id, end))
        .collect();
    if carries(&v, DEADLINE) {
        ops.push(json!({ "op": "detach", "id": id, "type": DEADLINE }));
    }
    ops.push(json!({ "op": "detach", "id": id, "type": TASK }));
    Ok(ops)
}

/// The operations that take the point `key` out of the project's finding; the finding goes when
/// no point is left. A description someone changed so that it no longer names the point is left
/// as it is: the finding then stays until `settleFinding`, which takes it off whatever it says.
fn clear_point(view: &Value, id: &str, key: &str) -> Vec<Value> {
    if !is_finding(view) {
        return vec![];
    }
    let mut points = finding_points(view);
    let n = points.len();
    points.retain(|(k, _)| k != key);
    if points.len() == n {
        return vec![];
    }
    if points.is_empty() {
        return finding_detach_ops(view, id);
    }
    vec![
        json!({ "op": "update", "id": id, "types": { TASK: { "description": finding_text(&points) } } }),
    ]
}

/// Whether the project still has the form of an earlier build: a deprecated `status`, a removal
/// begun, or someone named at `projectManager` or `projectMembers`.
pub(crate) fn legacy_form(view: &Value) -> bool {
    attr_str(view, PROJECT, "status").is_some_and(|v| !v.is_empty())
        || attr(view, PROJECT, "removal").is_some()
        || one_ref(view, "projectManager").is_some()
        || one_ref(view, "projectMembers").is_some()
}

/// Converts a project of an earlier build, step by step, each step a unit that first looks whether
/// it is done (so a run cut short and started again ends in the same state):
/// 1. a removal begun: cleared, `Archived` attached, the point `removal` in the finding;
/// 2. a deprecated `status` of `on_hold`, `cancelled` or `archived`: the state type attached (one
///    the project carries already stays, so an archived project that carries `OnHold` keeps both),
///    then `status` cleared (other values are cleared only);
/// 3. `projectManager`: a party in the role `projects:manager`, then the link ended;
/// 4. `projectMembers`: a party in the role `projects:member` each, one per account, then the
///    links ended (up to `CONVERT_CHUNK` per unit).
///
/// The room "General" and moving the project room's own content there follow in the
/// reconciliation. A closed project is left as it is: it cannot change. `false` when the budget
/// stopped it.
fn convert(rec: &mut Rec, id: &str) -> Result<bool, String> {
    // counting mode counts access only: what a conversion would write depends on what it wrote
    if rec.dry {
        return Ok(true);
    }
    loop {
        let mut more = false;
        let done = rec.unit(|rec| {
            more = convert_unit(rec, id)?;
            Ok(())
        })?;
        if !done {
            return Ok(false);
        }
        if !more {
            return Ok(true);
        }
    }
}

/// One step of `convert`, the first one not done; `true` when it wrote (another may follow).
fn convert_unit(rec: &mut Rec, id: &str) -> Result<bool, String> {
    let Some(v) = rec.view(id)? else {
        return Ok(false);
    };
    if state::closed(&v) || !legacy_form(&v) {
        return Ok(false);
    }
    let now = rec.sys.now();
    if attr(&v, PROJECT, "removal").is_some() {
        let mut ops =
            vec![json!({ "op": "update", "id": id, "types": { PROJECT: { "removal": null } } })];
        if !state::archived(&v) {
            ops.extend(state::attach_ops(ARCHIVED, id, &now, None));
        }
        if foreign_task(&v) {
            // the point cannot go into a finding: it goes to NeedsRepair, where there is one
            if carries(&v, NEEDS_REPAIR) {
                ops.push(json!({ "op": "update", "id": id, "types": { NEEDS_REPAIR: {
                    "lastError": no_finding_note(POINT_REMOVAL) } } }));
            }
        } else {
            ops.extend(raise_point(&v, id, POINT_REMOVAL, POINT_REMOVAL_TEXT));
        }
        rec.write(Value::Array(ops))?;
        rec.n.created += 1;
        return Ok(true);
    }
    if let Some(status) = attr_str(&v, PROJECT, "status").filter(|s| !s.is_empty()) {
        let mut ops = vec![];
        let t = match status {
            "on_hold" => Some(ON_HOLD),
            "cancelled" => Some(CANCELLED),
            "archived" => Some(ARCHIVED),
            _ => None,
        };
        if let Some(t) = t
            && !carries(&v, t)
        {
            // a stronger state the project carries already wins over OnHold; a cancellation is
            // never lost: Cancelled goes beside Archived too (guardState lets the module's account)
            let stronger = t == ON_HOLD && [CANCELLED, ARCHIVED].iter().any(|x| carries(&v, x));
            if !stronger {
                if t == CANCELLED && carries(&v, ON_HOLD) {
                    ops.extend(state::detach_ops(ON_HOLD, id));
                }
                ops.extend(state::attach_ops(t, id, &now, None));
            }
        }
        ops.push(json!({ "op": "update", "id": id, "types": { PROJECT: { "status": null } } }));
        rec.write(Value::Array(ops))?;
        rec.n.created += 1;
        return Ok(true);
    }
    for (end, key) in [
        ("projectManager", KEY_MANAGER),
        ("projectMembers", KEY_MEMBER),
    ] {
        let named = rec.ends(id, end)?;
        if named.is_empty() {
            continue;
        }
        let role = parties::module_role(rec.sys, key)?;
        rec.read()?;
        let room = one_ref(&v, "room");
        let mut ops = vec![];
        let mut seen: Vec<&String> = vec![];
        let mut hooks = 0;
        for w in named.iter().take(rec.chunk) {
            // whether a party names it already, read from its side: a large project's parties
            // are not read again for every unit
            rec.read()?;
            let present = parties::party_of(rec.sys, id, &role, w)?;
            if !present && !seen.contains(&w) {
                let x = local("party", id);
                ops.push(match &room {
                    Some(r) => json!({ "op": "create", "ref": x, "room": r, "types": { PARTY: {} } }),
                    None => json!({ "op": "create", "ref": x, "sameRoomsAs": id, "types": { PARTY: {} } }),
                });
                ops.push(json!({ "op": "link", "reference": "projects:Party.partyProject", "from": x, "to": id }));
                ops.push(json!({ "op": "link", "reference": "projects:Party.role", "from": x, "to": role }));
                ops.push(
                    json!({ "op": "link", "reference": "projects:Party.who", "from": x, "to": w }),
                );
                rec.n.created += 1;
                hooks += PARTY_HOOK_WRITES;
                rec.reads += PARTY_HOOK_READS;
            }
            seen.push(w);
            ops.push(json!({ "op": "unlink", "id": id, "end": end, "target": w }));
        }
        rec.write_with_hooks(Value::Array(ops), hooks)?;
        return Ok(true);
    }
    Ok(false)
}

// ---------- the repair queue ----------

/// Failed attempts after which the queue leaves a project to people: it keeps `NeedsRepair` and
/// gets the point `repair` in its finding, until `repairAccess` or `retryRepair`.
pub const FAILURE_LIMIT: i64 = 5;
/// The schedule's period in seconds (`FREQ=MINUTELY`). An attempt belongs to the minute after its
/// mark: a run in the mark's own minute waits, a run in the next minute works, and a run two or
/// more minutes after the mark counts the attempt as failed (its run was taken back). So after a
/// failed run the next one always ends well, however late within its minute the mark was written,
/// and the kernel never sees three failed runs in a row (it lets the generator rest then).
pub const ATTEMPT_MINUTE_SECS: i64 = 60;
/// Every attribute of a fresh `NeedsRepair`: the kernel brings back the values of a type that
/// was attached to the object before, so an attachment names them all.
pub(crate) fn fresh_needs_repair(reason: &str) -> Value {
    json!({ "repairReason": reason, "failures": null, "lastError": null, "attemptAt": null,
        "position": null, "findingState": null })
}

/// `repairReason` of the upgrade; the second also links what `concerns` names at `attachments`
/// (an upgrade from before 0.5.0).
pub const REASON_UPGRADE: &str = "upgrade";
pub const REASON_UPGRADE_RELINK: &str = "upgrade from before 0.5.0";

/// Whether the repair of the project links what `concerns` names at `attachments`: only for a
/// project the upgrade from before 0.5.0 queued.
fn relinks(view: &Value) -> bool {
    attr_str(view, NEEDS_REPAIR, "repairReason") == Some(REASON_UPGRADE_RELINK)
}

fn needs(view: &Value, key: &str) -> Option<Value> {
    attr(view, NEEDS_REPAIR, key).cloned()
}

/// The error id of an error, or its first characters.
fn error_name(e: &str) -> String {
    serde_json::from_str::<Value>(e)
        .ok()
        .and_then(|v| v["error_id"].as_str().map(String::from))
        .unwrap_or_else(|| e.chars().take(80).collect())
}

/// A failed attempt: `failures` counted up, `lastError` set, in an order of its own that writes
/// only `NeedsRepair`. The module's own rules let it pass, and the run asked `may` for the project
/// first; a `before` hook of another module on the project can still refuse it. Then the run
/// fails, and if that hook refuses every write to the project, so does every later run, and the
/// kernel lets the generator rest: an administrator resumes it and repairs that project with
/// `repairAccess` (see the operator guide); `mark` starts the next attempt at once. At
/// the limit the mark goes and `findingState` becomes `pending`: the finding follows in later runs,
/// so that a finding that cannot be written does not take the count back.
fn count_failure(
    sys: &dyn Host,
    view: &Value,
    id: &str,
    error: &str,
    mark: bool,
) -> Result<Value, String> {
    let now = sys.now();
    let failures = needs(view, "failures")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        + 1;
    let limit = failures >= FAILURE_LIMIT;
    let at = if mark && !limit {
        json!(now)
    } else {
        Value::Null
    };
    let mut values = json!({ "failures": failures, "lastError": error, "attemptAt": at });
    if limit {
        values["findingState"] = json!("pending");
    }
    sys.order(&json!([{ "op": "update", "id": id, "types": { NEEDS_REPAIR: values } }]))?;
    Ok(
        json!({ "project": id, "phase": if limit { "given_up" } else { "failed" }, "failures": failures, "lastError": error }),
    )
}

/// The finding of a project the queue gave up on (`findingState` `pending`), over two runs like an
/// attempt: a run marks it, the next writes the point `repair` (`raised`); a mark older than the
/// window means the run that wrote it was taken back: the module gives the finding up (`failed`)
/// and says so in `lastError`. A project that carries a task part of someone else gets no finding
/// either (`failed`, with the note).
fn finding_run(sys: &dyn Host, view: &Value, id: &str) -> Result<Value, String> {
    let now = sys.now();
    let last = needs(view, "lastError")
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default();
    let give_up = |note: String| -> Result<Value, String> {
        sys.order(&json!([{ "op": "update", "id": id, "types": { NEEDS_REPAIR: {
            "findingState": "failed", "attemptAt": null, "lastError": format!("{last}; {note}") } } }]))?;
        Ok(json!({ "project": id, "phase": "finding_failed" }))
    };
    if foreign_task(view) {
        return give_up(no_finding_note(POINT_REPAIR));
    }
    let Some(mark) = needs(view, "attemptAt").and_then(|v| v.as_str().map(String::from)) else {
        sys.order(
            &json!([{ "op": "update", "id": id, "types": { NEEDS_REPAIR: { "attemptAt": now } } }]),
        )?;
        return Ok(json!({ "project": id, "phase": "marked" }));
    };
    match attempt(&mark, &now) {
        Attempt::Wait => return Ok(json!({ "project": id, "phase": "waiting" })),
        Attempt::Stale => {
            return give_up("the finding could not be written; its run was taken back".into());
        }
        Attempt::Work => {}
    }
    let failures = needs(view, "failures")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let text = format!(
        "The repair stopped after {failures} failed attempts (last: {last}). Mend the cause, then run repairAccess for the project or retryRepair."
    );
    let mut ops = raise_point(view, id, POINT_REPAIR, &text);
    ops.push(json!({ "op": "update", "id": id, "types": { NEEDS_REPAIR: {
        "findingState": "raised", "attemptAt": null } } }));
    sys.order(&Value::Array(ops))?;
    Ok(json!({ "project": id, "phase": "finding" }))
}

/// What a run at `now` does with an attempt marked at `mark`, by whole minutes of the schedule.
#[derive(Debug, PartialEq)]
pub(crate) enum Attempt {
    /// the mark's own minute: the run that marked it, or a second run within the minute
    Wait,
    /// the minute after the mark
    Work,
    /// two minutes or more after the mark, or a mark that cannot be read: its run was taken back
    Stale,
}

pub(crate) fn attempt(mark: &str, now: &str) -> Attempt {
    let minute = |t: &str| {
        chrono::DateTime::parse_from_rfc3339(t)
            .ok()
            .map(|d| d.timestamp().div_euclid(ATTEMPT_MINUTE_SECS))
    };
    match (minute(mark), minute(now)) {
        (Some(m), Some(n)) if n == m => Attempt::Wait,
        (Some(m), Some(n)) if n == m + 1 => Attempt::Work,
        _ => Attempt::Stale,
    }
}

/// Projects of a filter the queue reads per page, to pass over those out of reach.
const QUEUE_PAGE: u32 = 50;
/// Projects out of reach one run passes over at most, over all pages and filters; beyond them the
/// run answers `more` and the next run starts from the first again (each `may` is a call).
pub const QUEUE_LOOK_MAX: u64 = 500;

/// What a run of the queue passed over.
#[derive(Default)]
struct Look {
    /// the first of them (at most `MAX_LISTED`)
    listed: Vec<Value>,
    /// how many, each once
    count: u64,
    seen: BTreeSet<String>,
    /// the run stopped at `QUEUE_LOOK_MAX`
    more: bool,
}

/// The first project of a named filter, by ID, that the module's account writes `NeedsRepair`
/// of (`may`, `write` and `delete`), read page by page after the last ID; those passed over go
/// into `look`, up to `QUEUE_LOOK_MAX` in one run.
fn first_reachable(
    sys: &dyn Host,
    filter: &str,
    look: &mut Look,
) -> Result<Option<String>, String> {
    let mut after = String::new();
    loop {
        let mut q = json!({ "where": format!("@projects:{filter}"), "limit": QUEUE_PAGE });
        if !after.is_empty() {
            q["after"] = json!(after);
        }
        let found = sys.query(PROJECT, &q)?;
        let items = found["items"].as_array().cloned().unwrap_or_default();
        for item in &items {
            let Some(id) = item["id"].as_str() else {
                continue;
            };
            after = id.to_string();
            if sys.may(id, &format!("write@{NEEDS_REPAIR}"))?
                && sys.may(id, &format!("delete@{NEEDS_REPAIR}"))?
            {
                return Ok(Some(id.to_string()));
            }
            if look.seen.insert(id.to_string()) {
                look.count += 1;
                if look.listed.len() < MAX_LISTED {
                    look.listed
                        .push(json!({ "project": id, "errorId": "projects.out_of_reach" }));
                }
            }
            if look.count >= QUEUE_LOOK_MAX {
                look.more = true;
                return Ok(None);
            }
        }
        if items.len() < QUEUE_PAGE as usize {
            return Ok(None);
        }
    }
}

/// Schedule `repairQueue` (every minute, as the module's account): one project carrying
/// `NeedsRepair` per run, in one order. A refused order takes back everything its run wrote, so
/// an attempt takes two runs:
/// - a run that finds no mark marks the attempt (`attemptAt`);
/// - a run in the minute after the mark (`attempt`, by whole minutes of the schedule) does the
///   work: the conversion and the full reconciliation, as far as the budget goes. Done, it takes
///   `NeedsRepair` off and the point `repair` out of the finding; not done, it keeps the position
///   in `position` for the next attempt. Either way the failures go back to none. After a failure
///   it works in smaller pieces (one party per unit, a fifth of the budget), so that a slow project
///   is not given up for its size;
/// - a run that finds an older mark counts the attempt as failed (its run was taken back), and
///   marks the next one. So does a work run whose project or a step was left out (`lastError`
///   names the error).
///
/// A project with a mark comes first (by ID), so that the mark of one project does not grow old
/// while another is worked on; then a project whose finding is pending (`finding_run`); then the
/// queue by ID. Refused, writing nothing, for an account that may not create rooms in `projects`
/// as the module's account may: a request of a person runs nothing here.
///
/// Answers `{project, phase}` (`phase`: `marked`, `section`, `done`, `failed`, `given_up`,
/// `finding`, `finding_failed`), or `{project: null}` when no project waits.
pub fn repair_queue(host: &dyn Host, _params: &Value) -> Result<Value, String> {
    // the time of the run counts from here: finding the project and the roles take some of it
    let started = std::time::Instant::now();
    let sys = host;
    let top = need_module_room(sys, ROOM_PROJECTS)?;
    if !sys.may(&top, "create@base:Room")? {
        return Err(error(
            "projects.not_permitted",
            "the repair queue runs as the module's account, in its schedule",
            json!({ "art": "repairQueue" }),
            "leave it to the schedule; for one project run repairAccess or retryRepair",
        ));
    }
    // a project the module's account no longer writes (its room hangs outside `projects`) is
    // passed over: a refused write would fail the run, and the kernel lets a schedule whose runs
    // fail three times in a row rest, for every project. Its failure cannot be counted either
    // (that is a write to it as well); the answer lists it, and an administrator mends it
    let mut look = Look::default();
    let mut id = None;
    for filter in ["repairInProgress", "repairFindings", "repairQueue"] {
        id = first_reachable(sys, filter, &mut look)?;
        if id.is_some() || look.more {
            break;
        }
    }
    let Some(id) = id else {
        return Ok(json!({ "project": null, "outOfReach": look.listed,
            "outOfReachCount": look.count, "more": look.more }));
    };
    let Some(view) = get_live(sys, &id)? else {
        return Ok(json!({ "project": null }));
    };
    if needs(&view, "findingState").and_then(|v| v.as_str().map(String::from))
        == Some("pending".into())
    {
        return finding_run(sys, &view, &id);
    }
    let now = sys.now();
    let mark = needs(&view, "attemptAt").and_then(|v| v.as_str().map(String::from));
    let Some(mark) = mark else {
        sys.order(
            &json!([{ "op": "update", "id": id, "types": { NEEDS_REPAIR: { "attemptAt": now } } }]),
        )?;
        return Ok(json!({ "project": id, "phase": "marked" }));
    };
    match attempt(&mark, &now) {
        Attempt::Wait => return Ok(json!({ "project": id, "phase": "waiting" })),
        Attempt::Stale => {
            let e = format!(
                "the attempt marked at {mark} did not finish; its run was taken back (the schedule's run names the error)"
            );
            return count_failure(sys, &view, &id, &e, true);
        }
        Attempt::Work => {}
    }
    let relink = relinks(&view);
    let pos = needs(&view, "position")
        .and_then(|v| v.as_str().map(String::from))
        .and_then(|p| Pos::decode(Some(&p)))
        .unwrap_or(Pos::Core);
    parties::ensure_roles(sys)?;
    let mut rec = Rec::since(sys, false, started);
    if needs(&view, "failures")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        > 0
    {
        rec.chunk = 1;
        rec.limit = BUDGET / 5 * WRITE;
    } else {
        rec.limit = QUEUE_BUDGET * WRITE;
    }
    let out = reconcile_project(&mut rec, &id, pos, true, relink);
    let next = match out {
        Ok(next) => next,
        // a refused order: the kernel takes back the run; the next run counts it
        // a unit that wrote and then failed: committing it would leave the project half written;
        // the run is taken back as well, and the next run counts it by the old mark
        Err(e) if rec.order_failed || rec.unit_wrote => return Err(e),
        Err(e) => {
            let view = get_live(sys, &id)?.unwrap_or(view);
            return count_failure(sys, &view, &id, &error_name(&e), false);
        }
    };
    let view = get_live(sys, &id)?.unwrap_or(view);
    if let Some(first) = rec.failed.first() {
        let e = first["errorId"].as_str().unwrap_or("").to_string();
        return count_failure(sys, &view, &id, &e, false);
    }
    match next {
        Some(p) => {
            // the next section is the next attempt, marked now: the run of the next minute works
            sys.order(&json!([{ "op": "update", "id": id, "types": { NEEDS_REPAIR: {
                "attemptAt": now, "failures": null, "lastError": null, "position": p.encode() } } }]))?;
            Ok(json!({ "project": id, "phase": "section", "position": p.encode() }))
        }
        None => {
            let mut ops = vec![json!({ "op": "detach", "id": id, "type": NEEDS_REPAIR })];
            ops.extend(clear_point(&view, &id, POINT_REPAIR));
            sys.order(&Value::Array(ops))?;
            Ok(json!({ "project": id, "phase": "done" }))
        }
    }
}

/// After a complete `repairAccess` that left nothing out: `NeedsRepair` off, the point `repair`
/// out of the finding. Nothing at a closed project (it carries no `NeedsRepair`).
fn repaired(sys: &dyn Host, id: &str) -> Result<(), String> {
    let Some(view) = get_live(sys, id)? else {
        return Ok(());
    };
    if state::closed(&view) {
        return Ok(());
    }
    let mut ops = vec![];
    if carries(&view, NEEDS_REPAIR) {
        ops.push(json!({ "op": "detach", "id": id, "type": NEEDS_REPAIR }));
    }
    ops.extend(clear_point(&view, id, POINT_REPAIR));
    if !ops.is_empty() {
        sys.order(&Value::Array(ops))?;
    }
    Ok(())
}

/// `retryRepair`: `project`. For an administrator of projects, with the same right as
/// `repairAccess` for one project (`may_repair`, `projects.not_permitted` without it): puts a
/// project the queue gave up on back into it (failures, mark and last error cleared; the position
/// stays). The point `repair` of its finding stays until the repair is done. Answers `{project,
/// queued}`; `queued` is `false` for a project without `NeedsRepair`.
pub fn retry_repair(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let sys = host.system()?;
    let project = param_str(params, "project")
        .ok_or_else(|| bad_params("project", "give the ID of the project"))?;
    may_repair(host, sys.as_ref(), project)?;
    let view = sys.get(project)?;
    if !carries(&view, NEEDS_REPAIR) {
        return Ok(json!({ "project": project, "queued": false }));
    }
    refuse_unreached(sys.as_ref(), project, &format!("write@{NEEDS_REPAIR}"))?;
    sys.order(
        &json!([{ "op": "update", "id": project, "types": { NEEDS_REPAIR: {
        "attemptAt": null, "failures": null, "lastError": null, "findingState": null } } }]),
    )?;
    Ok(json!({ "project": project, "queued": true }))
}

/// `settleFinding`: `project`. For an administrator of projects, with the same right as
/// `repairAccess` for one project (`may_repair`, `projects.not_permitted` without it): takes the
/// project's finding off as the module's account, with every point it names. The `tasks` module
/// lets no one close a task with a role (`tasks.status_reserved`): the module that attached it
/// ends it by detaching it, and this is how a person tells the module the points are settled. It
/// works on an archived project too (the block of an archived project binds its people, not the
/// module's account); a closed project is frozen and keeps its finding (`projects.closed`). A task
/// part of someone else (another role) is left alone. The finding goes whatever its subject or
/// description says now; a still open repair keeps `NeedsRepair`, and its `findingState` is
/// cleared so the queue raises no finding again. Answers `{project, removed, points, needsRepair}`:
/// the keys the description still names; `removed` is `false` when the project has no finding.
pub fn settle_finding(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let sys = host.system()?;
    let project = params["project"]
        .as_str()
        .ok_or_else(|| bad_params("project", "give the ID of the project"))?;
    may_repair(host, sys.as_ref(), project)?;
    let view = sys.get(project)?;
    if !is_finding(&view) {
        return Ok(
            json!({ "project": project, "removed": false, "points": [], "needsRepair": carries(&view, NEEDS_REPAIR) }),
        );
    }
    if state::closed(&view) {
        return Err(error(
            "projects.closed",
            "a closed project is frozen and keeps its finding",
            json!({ "id": project }),
            "the versions keep the finding; nothing is left to settle",
        ));
    }
    // the points as the description names them; a changed or emptied text names fewer or none,
    // and the finding goes all the same
    let points: Vec<String> = finding_points(&view).into_iter().map(|(k, _)| k).collect();
    refuse_unreached(sys.as_ref(), project, &format!("delete@{TASK}"))?;
    let mut ops = finding_detach_ops(&view, project);
    // a repair still open (the queue gave up): the finding state goes with the finding, so that
    // the queue raises none again; NeedsRepair stays for retryRepair or repairAccess
    let needs_repair = carries(&view, NEEDS_REPAIR);
    if needs_repair && needs(&view, "findingState").is_some_and(|v| !v.is_null()) {
        ops.push(
            json!({ "op": "update", "id": project, "types": { NEEDS_REPAIR: {
            "findingState": null } } }),
        );
    }
    sys.order(&Value::Array(ops))?;
    Ok(
        json!({ "project": project, "removed": true, "points": points, "needsRepair": needs_repair }),
    )
}
