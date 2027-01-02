//! The full reconciliation of a project: target state against actual state, creating what is
//! missing and ending what is too much (operation `repairAccess`, lifecycle hook `upgradeAccess`).
//!
//! The hooks write only the difference their trigger asks for; drift (someone unseated by hand, a
//! room hung elsewhere, data from 0.4.0) does not heal by itself. This module brings one project at
//! a time to the state the hooks would have built: its project room and read room in their place
//! (each made with its kind where missing), the project lying of its own in its project room only,
//! the seats of its rooms and area rooms exactly as its parties give them (`seats`, in parts bounded
//! by the time of the call, the position staying at the core until none is left), and every item
//! at `attachments` with a placement of the module's own in the read room; then each step the same
//! way (step room, read room, the seats
//! that follow its lead, the step and its dependencies lying of their own in the project room
//! only).
//!
//! A project, step or dependency whose room or own placement lies outside the module room
//! `projects` is out of the reach of the module's account, which can move and remove only there: it
//! is left out before anything of it is written and reported in `failed` (`projects.out_of_reach`),
//! and the run goes on. The tenant administrator hangs the room back, then a repair heals it.
//!
//! The work goes in small units, each with a position to go on from: the project's core, its
//! attachments one by one, each step's core and its attachments one by one, and the counting of
//! what the rooms hold page by page. Every unit is idempotent: it finds what exists by the room
//! ends and the seats, so a unit cut short and run again ends in the same state. The seats are
//! settled as the hooks settle them, outside the budget (a write per seat that changes) and only
//! when writing; counting mode counts rooms and placements. A call stops before a unit would go past the budget, which
//! counts writes, reads and every unit looked at, and answers where to go on; every state between
//! two calls is a valid one. Counting mode (`count: true`) runs the same code and writes nothing.
//!
//! A completed project is protected against writing (`state`): the kernel refuses every write
//! there, the module's as well. Where the module set that protection itself (the project carries
//! `Archived` and its project room itself is protected, `state::own_protection`), a run lifts it
//! first and sets it again at its end, in the same order, so nobody else writes in between and a
//! run taken back leaves the protection as it was. A protection someone else set is passed over
//! and named (`room.protected`). The conversion converts an archived project of 0.8 (the group
//! `archived` with its block) the same way: the group ends and the protection is set, the room
//! stays where it hangs (below `projects/archive`). A project whose protection an administrator
//! lifted counts as reopened: the conversion takes `Archived` off.

use super::*;
use access::{GENERAL, PROFILE_ADMIN};
use remove::is_plan_or_access;
use seats::{KIND_ATTACHED, KIND_GENERAL, KIND_PROJECT, KIND_STEP, KIND_STEP_ATTACHED};
use std::collections::BTreeMap;

/// Most writes one call of `removeStep`, `repairAccess` or one section of
/// `upgradeAccess` may cause (a starting value until measured on a kernel).
pub const BUDGET: usize = 50;
/// Writes one work run of the schedule `repairQueue` may cause: more than a call of `repairAccess`,
/// since an attempt takes a run of its own each minute, and a party costs few reads since its hooks
/// settle only the account it names; bounded so that the run's hold stays short (`HELD_LIMIT`).
pub const QUEUE_BUDGET: usize = 100;
/// Time after which a call starts no further unit once it wrote (or counts only): the kernel ends
/// module code after 10 s, the reads and the hooks of its writes included (`module.timeout`, which
/// takes the call back and counts as a failed run of a schedule). A call aims at 5 s at most, half
/// of that: a unit begun before runs on for a second or so.
pub const TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(3);
/// Time after which a call starts no further unit even if it wrote nothing yet: a run of units
/// that only read (a large project that fits) is cut there. Safe, since every such unit moves the
/// position on, so the next call goes on after it.
pub const HARD_LIMIT: std::time::Duration = std::time::Duration::from_secs(4);
/// `TIME_LIMIT` and `HARD_LIMIT` of a call that holds its project (a run of the queue, a call of
/// `repairAccess` that writes), counted from the hold: a change of the project waits for the hold
/// until the call commits, and that wait counts against the kernel's 10 s of the change. With the
/// unit begun before the limit and the commit the hold lasts about 3 s at most, as long as the
/// seats of such a call take (`seats::REPAIR_SEAT_TIME`).
pub const HELD_LIMIT: std::time::Duration = std::time::Duration::from_millis(1_500);
pub const HELD_HARD_LIMIT: std::time::Duration = std::time::Duration::from_millis(2_000);
/// Reads after which a call starts no further unit, whatever the budget of writes says: a read is
/// a tenth of a write in the budget, but takes the kernel 12 to 15 ms, so a call that reads much
/// is cut here, at some 3 to 4 s, before the clock does it.
pub const READ_MAX: usize = 250;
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
    kinds: usize,
    stranded: usize,
    orphan_rooms: usize,
    legacy_filed: usize,
    projects: usize,
    steps: usize,
    failed: usize,
}

const COUNT_KEYS: [&str; 10] = [
    "created",
    "ended",
    "moved",
    "kindsGiven",
    "strandedItems",
    "orphanRooms",
    "legacyFiled",
    "projects",
    "steps",
    "failed",
];

impl Counts {
    fn fields(&mut self) -> [&mut usize; 10] {
        [
            &mut self.created,
            &mut self.ended,
            &mut self.moved,
            &mut self.kinds,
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
            kinds: self.kinds,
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
    /// The project in progress is closed: nothing that gives access is written there.
    closed: bool,
    /// When the call began (a call that holds its project: when it took the hold), for
    /// `TIME_LIMIT`, and the limits themselves (`held`).
    started: std::time::Instant,
    time_limit: std::time::Duration,
    hard_limit: std::time::Duration,
    /// Reads of the call so far (in the units of `spend`), for `READ_MAX`.
    reads: usize,
    /// Failed attempts before this call (the repair queue's), for the share of the seats
    /// (`seats::RepairLimit`).
    failures: usize,
    /// The project's core left seat changes for the next call (`seats::settle_project_repair`).
    seats_open: bool,
    /// The repair ends with the project's core (a project queued for its seats alone,
    /// `seats_only`): nothing after it is looked at.
    core_only: bool,
    /// The project stays completed, protected again at the end of the run: the run lifted the
    /// module's own protection at its start, or the conversion completed a project archived by an
    /// earlier version. The conversion then never takes `Archived` off as lifted.
    completing: bool,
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
            unit_wrote: false,
            at: String::new(),
            at_step: None,
            step_project: BTreeMap::new(),
            room_owner: BTreeMap::new(),
            reach: BTreeMap::new(),
            closed: false,
            started,
            time_limit: TIME_LIMIT,
            hard_limit: HARD_LIMIT,
            reads: 0,
            failures: 0,
            seats_open: false,
            core_only: false,
            completing: false,
        }
    }

    /// As `since`, for a call that holds its project from `held` on: the shorter limits of a hold
    /// (`HELD_LIMIT`, `HELD_HARD_LIMIT`), counted from it.
    fn held(sys: &'a dyn Host, held: std::time::Instant) -> Self {
        Rec {
            time_limit: HELD_LIMIT,
            hard_limit: HELD_HARD_LIMIT,
            ..Self::since(sys, false, held)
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
        self.started.elapsed() > self.time_limit
    }

    /// Whether the call ran past `HARD_LIMIT`. The tests set the point in spent tenths instead.
    fn hard_up(&self) -> bool {
        #[cfg(test)]
        if let Some(at) = HARD_UP_AT.with(std::cell::Cell::get) {
            return self.spent >= at;
        }
        self.started.elapsed() > self.hard_limit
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
    if let Some(room) = protected_room(sys, project)? {
        return Err(error(
            "room.protected",
            "the project's room, or a room above it, is protected against writing: the kernel refuses every write there, the module's as well",
            json!({ "project": project, "room": room, "art": art }),
            "ask the tenant administrator to lift the protection (unprotect), then try again; the repair queue goes on with the project by itself",
        ));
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

/// The room at `end` of `holder` directly below `parent`: hung there if it hangs elsewhere, created
/// with its kind `kind` if there is none. A room of an earlier build without a kind gets `kind`
/// (kernel feature `room-kind-later`), where the module's account created it (`gives_kind`).
fn sync_room(
    rec: &mut Rec,
    holder: &str,
    view: &Value,
    end: &str,
    reference: &str,
    parent: &str,
    kind: &str,
) -> Result<String, String> {
    if let Some(r) = one_ref(view, end) {
        if !dry_id(parent) && rec.parent_of(&r)?.as_deref() != Some(parent) {
            rec.write(json!([{ "op": "move", "id": r, "room": parent }]))?;
            rec.n.moved += 1;
        }
        if gives_kind(rec, &r)? {
            rec.write(
                json!([{ "op": "update", "id": r, "types": { "base:Room": { "kind": kind } } }]),
            )?;
            rec.n.kinds += 1;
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
        { "op": "create", "ref": r, "room": parent, "types": { "base:Room": { "name": name, "kind": kind } } },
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
        Some(r) if dry_id(parent) => usize::from(gives_kind(rec, &r)?),
        Some(r) => {
            usize::from(rec.parent_of(&r)?.as_deref() != Some(parent))
                + usize::from(gives_kind(rec, &r)?)
        }
    })
}

/// Whether the repair gives `room` its kind: it has none (a room of a build before the room
/// kinds), and the module's account made it, the one account the kernel lets give a kind outside
/// a lifecycle hook (feature `room-kind-later`; anyone else is refused with `room.kind_fixed`).
fn gives_kind(rec: &mut Rec, room: &str) -> Result<bool, String> {
    let Some(v) = rec.view(room)? else {
        return Ok(false);
    };
    Ok(attr_str(&v, "base:Room", "kind").is_none_or(str::is_empty)
        && v["created_by"].as_str() == Some(rec.sys.me().as_str()))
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

/// What the later units of a project need of it.
struct Ctx {
    room: String,
    read: String,
}

/// The project's core unit: rooms, its own placement, and (when writing) the seats of its rooms
/// and area rooms (`seats::settle_project`). The seats the steps' leads give follow in the step
/// units. Nothing that gives access at a closed project. The project room hangs below `projects`;
/// that of a project archived by an earlier version stays below `projects/archive` while the
/// project is archived.
fn sync_project(rec: &mut Rec, id: &str) -> Result<Option<Ctx>, String> {
    let Some(p) = rec.view(id)? else {
        return Ok(None);
    };
    rec.closed = state::closed(&p);
    let archive = need_module_room(rec.sys, ROOM_ARCHIVE)?;
    let in_archive = match one_ref(&p, "room") {
        Some(r) if archived(&p) => rec.parent_of(&r)?.as_deref() == Some(archive.as_str()),
        _ => false,
    };
    let parent = if in_archive {
        archive
    } else {
        need_module_room(rec.sys, ROOM_PROJECTS)?
    };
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
    // a room of an earlier build has no kind and so no seats: the kernel would refuse the first
    // seat with a bare `seat.unknown`. The repair gives the kind where it may (`gives_kind`, in
    // `sync_room`); a room with another kind, or one someone else made, is left out before
    // anything is written, and reported
    for (end, kind) in [
        ("room", KIND_PROJECT),
        ("attachedRoom", KIND_ATTACHED),
        ("generalRoom", KIND_GENERAL),
    ] {
        if let Some(r) = one_ref(&p, end)
            && let Some(v) = rec.view(&r)?
            && attr_str(&v, "base:Room", "kind") != Some(kind)
            && !gives_kind(rec, &r)?
        {
            return Err(error(
                "projects.room_without_kind",
                "a room of the project has no kind, or another one, so it has no seats; it comes from a build before the seats",
                json!({ "project": id, "room": r, "end": end, "kind": kind }),
                "the module's account did not make this room, so it cannot give it its kind; ask the tenant administrator to recreate the project",
            ));
        }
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
    let room = sync_room(
        rec,
        id,
        &p,
        "room",
        "projects:Project.room",
        &parent,
        KIND_PROJECT,
    )?;
    let read = sync_room(
        rec,
        id,
        &p,
        "attachedRoom",
        "projects:Project.attachedRoom",
        &attached,
        KIND_ATTACHED,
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
        KIND_GENERAL,
    )?;
    // the seats of the project's rooms and area rooms: only when writing; these writes are
    // outside the budget (one per seat that changes) and bounded by the time of the call: what
    // does not fit stays for the next call, which starts at the core again (`seats_open`). A group
    // `archived` of an earlier version left at a project that is not archived ends
    if !rec.dry {
        let limit = seats::RepairLimit {
            started: rec.started,
            failures: rec.failures,
        };
        rec.seats_open = seats::settle_project_repair(rec.sys, id, limit)? > 0;
        if !state::archived(&p) {
            seats::end_archive_group(rec.sys, id)?;
        }
    }
    Ok(Some(Ctx { room, read }))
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
    Ok(Some(Ctx { room, read }))
}

/// A step's core unit: its own placement and those of its dependencies, its rooms, and (when
/// writing) the seats that follow its lead (`seats::settle_step`). A step that breaks a schedule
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
    sync_room(
        rec,
        id,
        &s,
        "room",
        "projects:Step.room",
        &ctx.room,
        KIND_STEP,
    )?;
    sync_room(
        rec,
        id,
        &s,
        "attachedRoom",
        "projects:Step.attachedRoom",
        &ctx.read,
        KIND_STEP_ATTACHED,
    )?;
    for (d, rooms) in &deps {
        sync_own_placement(rec, d, rooms, &ctx.room)?;
    }
    if !rec.dry && !rec.closed {
        seats::settle_step(rec.sys, id)?;
    }
    rec.n.steps += 1;
    Ok(true)
}

/// Where a project's reconciliation stands. The cursor of `repairAccess` and the `step` of the
/// upgrade's state carry it as a string.
#[derive(Clone, PartialEq, Debug)]
enum Pos {
    /// The project's core is next.
    Core,
    /// The project's attachments, after this item.
    Attach(Option<String>),
    /// The steps by ID, after this step.
    Steps(Option<String>),
    /// This step's attachments, after this item; its core is done.
    StepAttach(String, Option<String>),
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
            Pos::Attach(a) => format!("a:{}", opt(a)),
            Pos::Steps(a) => format!("s:{}", opt(a)),
            Pos::StepAttach(s, a) => format!("t:{s}|{}", opt(a)),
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
/// working rooms. `resume`: where a repair the queue had taken past the core goes on once the core
/// is done (`queue_op` sent it back to the core for seats); else the core goes on with the
/// attachments.
fn reconcile_project(
    rec: &mut Rec,
    id: &str,
    pos: Pos,
    resume: Option<Pos>,
    legacy: bool,
    relink: bool,
) -> Result<Option<Pos>, String> {
    let mut pos = pos;
    let mut resume = resume;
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
                    Err(e)
                        if is_error(&e, "projects.out_of_reach")
                            || is_error(&e, "projects.room_without_kind") =>
                    {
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
                // seats left for the next call: it starts at the core again, so that nothing
                // else of the project goes before them
                if rec.seats_open {
                    return Ok(Some(Pos::Core));
                }
                // queued for its seats alone: with the seats settled, the repair is done
                if rec.core_only {
                    return Ok(None);
                }
                ctx = Some(c);
                resume.take().unwrap_or(Pos::Attach(None))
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
                    None => Pos::Count(id.to_string(), 'o', String::new()),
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
const REPAIR_KEYS: [&str; 7] = [
    "created",
    "ended",
    "moved",
    "kindsGiven",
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
/// the right lies outside every project room, and it is asked the same way with or without a
/// project. For one project it also passes a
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
/// Returns `{done, cursor, created, ended, moved, strandedItems, orphanRooms, failed,
/// failedItems}` for this call; while `done` is `false`,
/// call again with `cursor`. `count: true` writes nothing and counts the same way, also
/// in sections. After a complete run a second one gives `created: 0, ended: 0, moved: 0`.
///
/// Without `project`: writes nothing and counts in sections along `cursor`: per project, the
/// projects whose project room is missing or has no kind, so that it has no seats
/// (`withoutSeats`, the first 50 in `items`), then the module rooms' orphan rooms and stranded
/// items. A project whose counting fails is listed in
/// `failedItems` and left out.
pub fn repair_access(host: &dyn Host, params: &Value) -> Result<Value, String> {
    // the time of the call counts from here: the checks, the hold and its wait take some of it
    let started = std::time::Instant::now();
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
    // every call that writes holds the project before it reads anything of it (`lock_project`):
    // a change that leaves seats for the queue waits for this call, or this call for it, and
    // `NeedsRepair` goes only under this hold. A project the module's account may not write (out
    // of reach) is not held; nothing of it is written either
    let mut held = None;
    // a completed project the module protected itself: lifted for the call, set again at its end
    let mut completing = !count && lift_own(sys.as_ref(), project)?;
    if !count && sys.may(project, &format!("write@{PROJECT}"))? {
        lock_project(sys.as_ref(), project)?;
        held = Some(std::time::Instant::now());
    }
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
    let view = sys.get(project)?;
    let relink = relinks(&view);
    let queued = !count
        && carries(&view, NEEDS_REPAIR)
        && sys.may(project, &format!("write@{NEEDS_REPAIR}"))?;
    let from_core = pos == Pos::Core;
    // a call that holds the project keeps the hold short: its limits count from the hold
    let mut rec = match held {
        Some(at) => Rec::held(sys.as_ref(), at),
        None => Rec::since(sys.as_ref(), count, started),
    };
    rec.completing = completing;
    let next = reconcile_project(&mut rec, project, pos, None, true, relink)?;
    completing = rec.completing;
    if queued && from_core && rec.failed.is_empty() {
        mark_core_done(sys.as_ref(), project, next.as_ref())?;
    }
    let left_out = left_out || !rec.failed.is_empty();
    // the run is complete and no call of it left anything out: the project needs no repair any
    // more, unless a change left seats for the queue after this run's core (between an earlier
    // call and this one, which held the project only from its start): the queue settles them and
    // then takes `NeedsRepair` off
    if !count && next.is_none() && !left_out {
        let late = !from_core && get_live(sys.as_ref(), project)?.is_some_and(|v| seats_queued(&v));
        if !late {
            repaired(sys.as_ref(), project)?;
        }
    }
    protect_again(sys.as_ref(), project, completing)?;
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
            let kind = match room {
                Some(r) => rec
                    .view(&r)?
                    .and_then(|v| attr_str(&v, "base:Room", "kind").map(String::from)),
                None => None,
            };
            missing = kind.as_deref() != Some(KIND_PROJECT);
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
    out.insert("withoutSeats".into(), json!(without));
    out.insert("items".into(), json!(items));
    Ok(Some(Value::Object(out)))
}

/// The project after `after` by ID, or the first. A page of one ID may come without its view (a
/// project the module's account does not read): then the next page, after the kernel's `next`;
/// only a page without `next` ends the search.
fn next_project(sys: &dyn Host, after: Option<&str>) -> Result<Option<String>, String> {
    let mut after = after.unwrap_or("").to_string();
    loop {
        let mut filter = json!({ "limit": 1 });
        if !after.is_empty() {
            filter["after"] = json!(after);
        }
        let found = sys.query(PROJECT, &filter)?;
        if let Some(id) = found["items"][0]["id"].as_str() {
            return Ok(Some(id.to_string()));
        }
        match found["next"].as_str() {
            Some(n) if !n.is_empty() => after = n.to_string(),
            _ => return Ok(None),
        }
    }
}

/// A project the upgrade leaves out because the module's account may not attach or write
/// `NeedsRepair` there: counted in `failed`, listed with `projects.out_of_reach`.
fn out_of_reach_upgrade(failed: &mut u64, items: &mut Vec<Value>, project: &str) {
    *failed += 1;
    if items.len() < MAX_LISTED {
        items.push(json!({ "project": project, "errorId": "projects.out_of_reach" }));
    }
}

/// An upgrade from a version before 0.8.0, a pre-release of 0.8.0 included, to 0.8.0 or later
/// fails while the tenant has a project (`projects.upgrade_unsupported`): 0.8.0 replaces the
/// folders of 0.6.0 and 0.7.0 by the kernel's folders and access areas, and the groups of earlier
/// builds by the seats of rooms with a kind; the seats of the rooms changed again during the 0.8.0
/// pre-releases (`readers` and `writers` became roles). The kernel does not bring the kinds of
/// existing rooms up to date on an update and lists only declared seats, and the module cannot
/// empty a seat that is no longer declared, so a holder of an old seat would keep its rights
/// unseen; the conversion of existing projects is not built yet. The kernel keeps the new package,
/// leaves the module's sync of the tenant undone and holds the module there
/// (`module.upgrade_pending`) until the hook succeeds: the data stays, nobody gains rights; the
/// operator installs the earlier package again or restores the backup. The same version installed
/// again is no upgrade and goes on. Without `to`, the upgrade counts as one to this version.
fn refuse_upgrade_to_folders(sys: &dyn Host, params: &Value) -> Result<(), String> {
    let from = params["from"].as_str();
    let to = params["to"].as_str();
    if !before_final(from) || (to.is_some() && before(to, (0, 8))) {
        return Ok(());
    }
    let bare = |v: Option<&str>| v.map(|v| v.trim_start_matches('v').to_string());
    if to.is_some() && bare(from) == bare(to) {
        return Ok(());
    }
    if next_project(sys, None)?.is_none() {
        return Ok(());
    }
    Err(error(
        "projects.upgrade_unsupported",
        "this version replaces the folders and seats of earlier versions and pre-releases and cannot take over existing projects yet",
        json!({ "from": from, "to": to }),
        "keep the earlier version on a tenant with projects; install this one on a tenant without project data",
    ))
}

/// Whether `version` comes before 0.8.0 final: older than 0.8.0, or a pre-release of 0.8.0
/// (`0.8.0-alpha.N` comes before `0.8.0`). `false` without one or for one that does not parse.
pub(crate) fn before_final(version: Option<&str>) -> bool {
    if before(version, (0, 8)) {
        return true;
    }
    let Some(v) = version.map(|v| v.trim_start_matches('v')) else {
        return false;
    };
    let core = v.split('+').next().unwrap_or("");
    core.strip_prefix("0.8.0-")
        .is_some_and(|pre| !pre.is_empty())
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
/// conversion nor a finding can reach it. A completed project (archived and protected against
/// writing, `state::protected_by`) is passed over as well and counted in `completed` (the first 50
/// in `completedItems`): the kernel refuses every write under the protection, and reopening it
/// puts it into the queue (`queue_reopened`). Answers `{"more": true, "state": {...}}` between
/// sections and at the end `{projects, queued, alreadyQueued, closed, closedUnconverted,
/// closedUnconvertedCount, completed, completedItems, failed, failedItems, roles, report}`, the
/// counts once more as the hook's `report` (kernel feature `hook-report`: the kernel logs it and
/// puts it into the sync report); a project it cannot read is left out and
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
    let mut completed = count("completed");
    let mut completed_items: Vec<Value> = state["completedItems"]
        .as_array()
        .cloned()
        .unwrap_or_default();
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
                "completed": completed, "completedItems": completed_items,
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
        // a project whose `NeedsRepair` the upgrade writes is held before the read its write
        // follows (`lock_project`), as every other writer of `NeedsRepair` holds it: a change
        // that leaves seats for the queue meanwhile either committed before (and the read sees
        // its seats open) or waits for the upgrade's call. Read once before, so that only those
        // it writes are held; one the module's account may not write is not held (a refused hold
        // would take back the whole call) and is listed below
        let view = match view {
            Some(v) if upgrade_writes(&v) && sys.may(&project, &format!("write@{PROJECT}"))? => {
                lock_project(sys, &project)?;
                get_live(sys, &project)?
            }
            v => v,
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
            } else if archived(&v) && state::protected_by(&v).is_some() {
                // completed: nothing is written under the protection; reopening catches up
                completed += 1;
                if completed_items.len() < MAX_LISTED {
                    completed_items.push(json!(project));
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
                // queued for its seats alone, it would end with its core: the upgrade needs the
                // whole repair after it (`SEATS_ONLY`)
                if seats_only(&v) && sys.may(&project, &format!("write@{NEEDS_REPAIR}"))? {
                    let seats_reason = if reason == REASON_UPGRADE_RELINK {
                        REASON_SEATS_RELINK
                    } else {
                        REASON_SEATS
                    };
                    let resume = format!("{CORE_THEN}{}", Pos::Attach(None).encode());
                    sys.order(
                        &json!([{ "op": "update", "id": project, "types": { NEEDS_REPAIR: {
                        "repairReason": seats_reason, "position": resume } } }]),
                    )?;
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
    let mut out = json!({
        "projects": projects, "queued": queued, "alreadyQueued": already, "closed": closed,
        "closedUnconverted": unconverted, "closedUnconvertedCount": unconverted_count, "requeued": requeued, "failed": failed, "failedItems": failed_items,
        "completed": completed, "completedItems": completed_items,
        "roles": roles,
    });
    out["report"] = out.clone();
    Ok(out)
}

/// Whether `upgrade_access` may write `NeedsRepair` of the project (viewed as `view`): an open
/// project without it, one the queue gave up on, or one queued for its seats alone; never a
/// closed or completed one.
fn upgrade_writes(view: &Value) -> bool {
    !state::closed(view)
        && !(archived(view) && state::protected_by(view).is_some())
        && (!carries(view, NEEDS_REPAIR)
            || given_up(view)
            || attr(view, NEEDS_REPAIR, "findingState").is_some()
            || seats_only(view))
}

// ---------- converting the form of an earlier build ----------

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

/// Whether the project still has the form of an earlier build: a deprecated `status` or a removal
/// begun. (`projectManager` and `projectMembers` derive from the seats now.)
pub(crate) fn legacy_form(view: &Value) -> bool {
    attr_str(view, PROJECT, "status").is_some_and(|v| !v.is_empty())
        || attr(view, PROJECT, "removal").is_some()
}

/// Converts a project of an earlier build, step by step, each step a unit that first looks whether
/// it is done (so a run cut short and started again ends in the same state):
/// 1. a removal begun: cleared, `Archived` attached, the point `removal` in the finding;
/// 2. a deprecated `status` of `on_hold`, `cancelled` or `archived`: the state type attached (one
///    the project carries already stays, so an archived project that carries `OnHold` keeps both),
///    then `status` cleared (other values are cleared only);
/// 3. an archived project of 0.8, with the group `archived` and its block: the group ends with its
///    memberships and assignments, and the run protects the project room at its end
///    (`Rec::completing`); the room stays where it hangs;
/// 4. an archived project nothing protects any more that the module protected once
///    (`state::Completion::Lifted`: an administrator lifted the protection of its project room):
///    the protection of its other rooms is lifted as well and `Archived` goes, and the project
///    counts as reopened; one the module never protected (`state::Completion::Unconverted`, no
///    mark at `Archived`) is completed instead, never reopened.
///
/// Each of 1 to 3, and 4 for a project never protected, leaves the project to be completed at the
/// end of the run (`Rec::completing`).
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
    if state::closed(&v) {
        return Ok(false);
    }
    if !legacy_form(&v) {
        return convert_completion(rec, id, &v);
    }
    let now = rec.sys.now();
    if attr(&v, PROJECT, "removal").is_some() {
        let mut ops =
            vec![json!({ "op": "update", "id": id, "types": { PROJECT: { "removal": null } } })];
        if !state::archived(&v) {
            ops.extend(state::attach_ops(ARCHIVED, id, &now, None));
        }
        rec.completing = true;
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
        if t == Some(ARCHIVED) || carries(&v, ARCHIVED) {
            rec.completing = true;
        }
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
    Ok(false)
}

/// Steps 3 and 4 of `convert`, for a project in no other form of an earlier build: an archived
/// project that nothing protects. `true` when it wrote.
fn convert_completion(rec: &mut Rec, id: &str, v: &Value) -> Result<bool, String> {
    if !archived(v) || state::protected_by(v).is_some() {
        return Ok(false);
    }
    rec.read()?;
    if let Some(g) = access::find_group(rec.sys, id, seats::ARCHIVED_GROUP)? {
        rec.completing = true;
        rec.write(json!([{ "op": "delete", "id": g }]))?;
        rec.n.ended += 1;
        return Ok(true);
    }
    if rec.completing {
        return Ok(false);
    }
    if state::completion(v) == state::Completion::Freezing {
        if attr_str(v, NEEDS_REPAIR, "repairReason") == Some(state::REASON_ARCHIVE) {
            // being archived for good: the queue's run of reason `archiving` finishes it
            return Ok(false);
        }
        // the archiving lost its queue entry (another repair took the reason over): take it back,
        // so that the project does not stay unprotected; it stays completed
        rec.write(Value::Array(state::end_freezing(v, id)))?;
        rec.completing = true;
        return Ok(true);
    }
    if state::completion(v) != state::Completion::Lifted {
        // never protected by the module: completed at the end of the run, not reopened
        rec.completing = true;
        return Ok(false);
    }
    // the protection of the project room was lifted by someone who may: the project counts as
    // reopened, and the protection of its area rooms goes with it
    let mut ops = state::unprotect_ops(&state::completion_rooms(rec.sys, id)?);
    ops.extend(state::detach_ops(ARCHIVED, id));
    rec.write(Value::Array(ops))?;
    rec.n.ended += 1;
    Ok(true)
}

/// Sets the protection of the completed project `id` again at the end of a run that lifted it or
/// completed the project (`completing`): where the project still carries `Archived` (a reopening
/// that committed meanwhile took it off), is not closed and is not protected already.
pub(crate) fn protect_again(sys: &dyn Host, id: &str, completing: bool) -> Result<(), String> {
    if !completing {
        return Ok(());
    }
    let Some(p) = peek(sys, id, PROJECT)? else {
        return Ok(());
    };
    if !archived(&p) || state::protected_by(&p).is_some() {
        return Ok(());
    }
    let ops = state::completing_ops(sys, id, &p)?;
    if !ops.is_empty() {
        sys.order(&Value::Array(ops))?;
    }
    Ok(())
}

/// Lifts the module's own protection of the completed project `id` (`state::own_protection`) for
/// the rest of the order, as `sys`; answers whether it did. The caller sets it again before its
/// order ends (`protect_again`), or the order fails and the protection stays as it was.
pub(crate) fn lift_own(sys: &dyn Host, id: &str) -> Result<bool, String> {
    let Some(p) = peek(sys, id, PROJECT)? else {
        return Ok(false);
    };
    match state::own_protection(sys, id, &p)? {
        Some(_) => {
            let rooms = state::completion_rooms(sys, id)?;
            sys.order(&Value::Array(state::unprotect_ops(&rooms)))?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Runs `f` between lifting the module's own protection of the completed project `id` and setting
/// it again, all in the one order of the call, as `sys` (a carrier of the module); a project the
/// module does not protect runs `f` as it is.
pub(crate) fn within_own_protection<T>(
    sys: &dyn Host,
    id: &str,
    f: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let lifted = lift_own(sys, id)?;
    let out = f()?;
    protect_again(sys, id, lifted)?;
    Ok(out)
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
/// was attached to the object before, so an attachment names them all, the cursor of the queue's
/// reading of areas (`seatsFrom`, `unseatsFrom`, `unseatsLeft`, `seats::Cursor`) included.
pub(crate) fn fresh_needs_repair(reason: &str) -> Value {
    json!({ "repairReason": reason, "failures": null, "lastError": null, "attemptAt": null,
        "position": null, "findingState": null, "turns": null, "yieldedAt": null,
        "seatsFrom": null, "unseatsFrom": null, "unseatsLeft": null })
}

/// The attributes of `fresh_needs_repair` an attachment by hand need not name (`guardState`):
/// they only share the runs of the queue out (`turns`, `yieldedAt`) or say where its reading of
/// areas stands (the cursor), which the module's own attachments clear.
pub(crate) const NEEDS_REPAIR_OPTIONAL: [&str; 5] = [
    "turns",
    "yieldedAt",
    "seatsFrom",
    "unseatsFrom",
    "unseatsLeft",
];

/// `repairReason` of the upgrade; the second also links what `concerns` names at `attachments`
/// (an upgrade from before 0.5.0).
pub const REASON_UPGRADE: &str = "upgrade";
pub const REASON_UPGRADE_RELINK: &str = "upgrade from before 0.5.0";

/// `repairReason` of a project reopened out of its completion (`reopenProject`, or `Archived`
/// taken off after its protection was lifted): what the upgrade and the hooks passed over while it
/// was protected is caught up with.
pub const REASON_REOPEN: &str = "after reopening";

/// `repairReason` of a project whose seats a change left partly for the queue: a person removed
/// from more area rooms than one order unseats (`seats::settle_project`), or an area whose removal
/// was cancelled with more seats to give back than one order seats (`removeArea` with `cancel`).
/// The second for a project the upgrade from before 0.5.0 had queued: its repair still links what
/// `concerns` names.
pub const REASON_SEATS: &str = "seats left for the queue";
pub const REASON_SEATS_RELINK: &str = "seats left for the queue, upgrade from before 0.5.0";

/// Whether the repair queue has seats of the project (viewed as `p`) open: it carries
/// `NeedsRepair` for seats (`REASON_SEATS`), its repair stands at the core (where the seats are
/// settled; `core>…` keeps where it goes on afterwards, `queue_pos`) and the queue has not given
/// it up. The filter `repairSeats` of `module.ts` asks the same.
pub(crate) fn seats_queued(p: &Value) -> bool {
    let reason = attr_str(p, NEEDS_REPAIR, "repairReason");
    let position = attr_str(p, NEEDS_REPAIR, "position");
    carries(p, NEEDS_REPAIR)
        && matches!(reason, Some(REASON_SEATS | REASON_SEATS_RELINK))
        && position.is_none_or(|x| x.is_empty() || x.starts_with("core"))
        && !given_up(p)
}

/// Whether the queue gave the project (viewed as `p`) up: `FAILURE_LIMIT` failures, or a finding
/// state set.
fn given_up(p: &Value) -> bool {
    needs(p, "failures")
        .and_then(|v| v.as_i64())
        .is_some_and(|f| f >= FAILURE_LIMIT)
        || needs(p, "findingState").is_some_and(|v| !v.is_null())
}

/// The prefix of a position that stands at the core for seats and goes on at the position after
/// it once they are settled (`queue_op`).
const CORE_THEN: &str = "core>";

/// The position of a project queued for its seats alone (`queue_op` on a project without
/// `NeedsRepair`): the core, and nothing after it. The run that settles the last seat takes
/// `NeedsRepair` off at once, and so does a `repairAccess` that settled the core
/// (`mark_core_done`). An upgrade that finds such a project turns it into a full repair
/// (`upgrade_access`: `core>a:`).
pub(crate) const SEATS_ONLY: &str = "core>.";

/// Whether the project (viewed as `view`) is queued for its seats alone (`SEATS_ONLY`).
pub(crate) fn seats_only(view: &Value) -> bool {
    carries(view, NEEDS_REPAIR)
        && attr_str(view, NEEDS_REPAIR, "repairReason") == Some(REASON_SEATS)
        && attr_str(view, NEEDS_REPAIR, "position") == Some(SEATS_ONLY)
}

/// Where the queue's repair of the project (viewed as `view`) stands: the position, and for
/// `core>…` the core with the position it goes on at after the core (`queue_op`).
fn queue_pos(view: &Value) -> (Pos, Option<Pos>) {
    let raw = needs(view, "position").and_then(|v| v.as_str().map(String::from));
    match raw.as_deref().and_then(|p| p.strip_prefix(CORE_THEN)) {
        Some(rest) => (
            Pos::Core,
            Pos::decode(Some(rest)).filter(|p| *p != Pos::Core),
        ),
        None => (Pos::decode(raw.as_deref()).unwrap_or(Pos::Core), None),
    }
}

/// What a change left to the repair queue (`queue_op`): seats, unseats, or both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Left {
    pub seats: bool,
    pub unseats: bool,
}

impl Left {
    /// Both: where it is not known which (`seats::reseat_area`, a write the time cut off).
    pub(crate) const BOTH: Left = Left {
        seats: true,
        unseats: true,
    };
}

/// The operation that puts the project (viewed as `p`) into the repair queue for seats a change
/// left over (`left`, which starts the queue's reading of seats anew or a sweep for unseats,
/// `seats::Cursor`), as the module's account. Its runs settle the project's seats first, in bounded parts
/// (`settle_project_repair`), and go on with the rest of the project only once none is open; the
/// filter `repairSeats` takes such projects before the rest of the queue. A project already in the
/// queue becomes one for seats (a project the upgrade from before 0.5.0 queued keeps its linking);
/// one past its core goes back to the core and keeps its position for afterwards (`core>…`), and
/// one the queue gave up on goes back into it (failures, mark, last error and finding state
/// cleared, as `retryRepair` clears them); any other keeps counting its failures. The operation
/// always writes `NeedsRepair`, also where nothing changes. The change that sends it held the
/// project before it read `p` (`lock_project`), so no run of the queue or `repairAccess` works on
/// the project between that read and its commit.
pub(crate) fn queue_op(p: &Value, project: &str, left: Left) -> Value {
    if !carries(p, NEEDS_REPAIR) {
        let mut values = fresh_needs_repair(REASON_SEATS);
        values["position"] = json!(SEATS_ONLY);
        if left.unseats {
            values["unseatsLeft"] = json!(seats::SWEEP_ALL);
        }
        return json!({ "op": "attach", "id": project, "type": NEEDS_REPAIR, "values": values });
    }
    let reason = if relinks(p) {
        REASON_SEATS_RELINK
    } else {
        REASON_SEATS
    };
    let mut values = json!({ "repairReason": reason });
    // the queue's reading of seats starts again at the first area where seats were left (or the
    // project was not at its core for seats), and a sweep for unseats starts its round anew from
    // where it stands where unseats were left (`seats::Cursor`)
    if left.seats || !seats_queued(p) {
        values["seatsFrom"] = Value::Null;
    }
    if left.unseats {
        values["unseatsLeft"] = json!(seats::SWEEP_ALL);
    }
    let (pos, _) = queue_pos(p);
    if pos != Pos::Core {
        values["position"] = json!(format!("{CORE_THEN}{}", pos.encode()));
    }
    if given_up(p) {
        for k in ["failures", "lastError", "attemptAt", "findingState"] {
            values[k] = Value::Null;
        }
    }
    json!({ "op": "update", "id": project, "types": { NEEDS_REPAIR: values } })
}

/// As `queue_op`, for the whole repair after the seats: once the core has settled them, the runs
/// go on with the attachments and the steps (each step's unit settles the seats that follow its
/// lead, `seats::settle_step`), as the upgrade turns a project queued for its seats alone into a
/// full repair. A position past the core starts again at the attachments.
pub(crate) fn queue_whole_op(p: &Value, project: &str, left: Left) -> Value {
    let mut op = queue_op(p, project, left);
    let resume = json!(format!("{CORE_THEN}{}", Pos::Attach(None).encode()));
    if op["op"] == "attach" {
        op["values"]["position"] = resume;
    } else {
        op["types"][NEEDS_REPAIR]["position"] = resume;
    }
    op
}

/// Holds the project (`hold`: a row lock until the request commits, no new version) before
/// anything of it is read. Every order of a request runs in one database transaction, so the
/// lock lasts for the rest of the request, also when the hold is an order of its own. The
/// repair (`repairAccess`, a run of the queue) and every change that may leave seats for the
/// queue (`queue_op`) hold first and read after: one of them waits for the other (at most the
/// kernel's lock wait, then `order.retry`) and reads what it committed, so no seat left for the
/// queue is lost and `NeedsRepair` never goes while seats are open. No expected version: inside
/// an explicit transaction the kernel checks those only at its end, against the version before
/// the transaction's first write, which a change of the same transaction would never match.
pub(crate) fn lock_project(sys: &dyn Host, id: &str) -> Result<(), String> {
    sys.order(&json!([{ "op": "hold", "id": id }])).map(|_| ())
}

/// Puts a reopened project into the repair queue for the whole repair (`REASON_REOPEN`), as the
/// module's account in the order that took `Archived` off (hook `settleAccess`): a project queued
/// already keeps its place, one queued for its seats alone goes on past them, and one the queue
/// gave up on is queued again. Nothing at a closed project or one the module's account may not
/// queue (its room hangs outside `projects`).
pub(crate) fn queue_reopened(sys: &dyn Host, id: &str) -> Result<(), String> {
    let Some(p) = peek(sys, id, PROJECT)? else {
        return Ok(());
    };
    if state::closed(&p) {
        return Ok(());
    }
    if carries(&p, NEEDS_REPAIR) {
        let mut values = Map::new();
        if seats_only(&p) {
            values.insert("repairReason".into(), json!(REASON_REOPEN));
            values.insert(
                "position".into(),
                json!(format!("{CORE_THEN}{}", Pos::Attach(None).encode())),
            );
        }
        if given_up(&p) || needs(&p, "findingState").is_some_and(|v| !v.is_null()) {
            for k in ["failures", "lastError", "attemptAt", "findingState"] {
                values.insert(k.into(), Value::Null);
            }
        }
        if !values.is_empty() && sys.may(id, &format!("write@{NEEDS_REPAIR}"))? {
            sys.order(&json!([{ "op": "update", "id": id, "types": { NEEDS_REPAIR: values } }]))?;
        }
        return Ok(());
    }
    if !sys.may(id, &format!("create@{NEEDS_REPAIR}"))? {
        return Ok(());
    }
    sys.order(&json!([{ "op": "attach", "id": id, "type": NEEDS_REPAIR,
        "values": fresh_needs_repair(REASON_REOPEN) }]))?;
    Ok(())
}

/// Whether the repair of the project links what `concerns` names at `attachments`: only for a
/// project the upgrade from before 0.5.0 queued.
fn relinks(view: &Value) -> bool {
    matches!(
        attr_str(view, NEEDS_REPAIR, "repairReason"),
        Some(REASON_UPGRADE_RELINK | REASON_SEATS_RELINK)
    )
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
    /// the first of those out of reach (at most `MAX_LISTED`)
    listed: Vec<Value>,
    /// how many, each once
    count: u64,
    /// the first of those in a room protected against writing (`room.protected`, at most
    /// `MAX_LISTED`), and how many
    protected: Vec<Value>,
    protected_count: u64,
    seen: BTreeSet<String>,
    /// the run stopped at `QUEUE_LOOK_MAX`
    more: bool,
}

/// Why the module's account may not write the project `id`: the protected room that keeps its
/// project room from being written (the project room itself or a room above it, as the kernel's
/// `room-protection` names it), where the project room lies below `projects`; `None` where it lies
/// out of reach (the module's account does not read it, or its room hangs outside `projects`) or
/// nothing protects it.
pub(crate) fn protected_room(sys: &dyn Host, id: &str) -> Result<Option<String>, String> {
    let Some(room) = live_with(sys, id, &["room"])?.and_then(|v| one_ref(&v, "room")) else {
        return Ok(None);
    };
    let top = need_module_room(sys, ROOM_PROJECTS)?;
    let mut cur = room.clone();
    let mut below = false;
    for _ in 0..64 {
        if cur == top {
            below = true;
            break;
        }
        match live_with(sys, &cur, &["parent"])?.and_then(|v| one_ref(&v, "parent")) {
            Some(p) => cur = p,
            None => break,
        }
    }
    if !below {
        return Ok(None);
    }
    match sys.room_protection(&room) {
        Ok(v) => Ok(v["protectedBy"].as_str().map(String::from)),
        Err(e) if e.contains("\"room.unknown\"") => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether `id` is a completed project whose protection the module set itself.
fn own_completed(sys: &dyn Host, id: &str) -> Result<bool, String> {
    Ok(match peek(sys, id, PROJECT)? {
        Some(p) => state::own_protection(sys, id, &p)?.is_some(),
        None => false,
    })
}

/// The entry of a project the run passed over for a protected room (`room.protected`).
pub(crate) fn protected_entry(project: &str, room: &str) -> Value {
    json!({ "project": project, "room": room, "errorId": "room.protected" })
}

/// The first project of a named filter, by ID, that `accept` takes and the module's account
/// writes `NeedsRepair` of (`may`, `write` and `delete`), read page by page after the kernel's
/// `next`; those out of reach go into `look`, up to `QUEUE_LOOK_MAX` in one run.
fn first_reachable(
    sys: &dyn Host,
    filter: &str,
    look: &mut Look,
    accept: &dyn Fn(&str) -> Result<bool, String>,
) -> Result<Option<String>, String> {
    Ok(reachable(sys, filter, look, accept, 1)?.into_iter().next())
}

/// As `first_reachable`, the first `max` such projects.
fn reachable(
    sys: &dyn Host,
    filter: &str,
    look: &mut Look,
    accept: &dyn Fn(&str) -> Result<bool, String>,
    max: usize,
) -> Result<Vec<String>, String> {
    let mut out = vec![];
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
            if !accept(id)? {
                continue;
            }
            // a completed project the module protected itself: the run lifts the protection and
            // sets it again (`lift_own`)
            let writes = (sys.may(id, &format!("write@{NEEDS_REPAIR}"))?
                && sys.may(id, &format!("delete@{NEEDS_REPAIR}"))?)
                || own_completed(sys, id)?;
            if writes {
                out.push(id.to_string());
                if out.len() >= max {
                    return Ok(out);
                }
                continue;
            }
            if look.seen.insert(id.to_string()) {
                // a protected room is passed over as one out of reach, but named as such: the
                // kernel refuses every write there, the module's `NeedsRepair` and finding
                // included, so the run's answer is where it shows; the run after the protection
                // is lifted goes on with the project
                match protected_room(sys, id)? {
                    Some(room) => {
                        look.protected_count += 1;
                        if look.protected.len() < MAX_LISTED {
                            look.protected.push(protected_entry(id, &room));
                        }
                    }
                    None => {
                        look.count += 1;
                        if look.listed.len() < MAX_LISTED {
                            look.listed
                                .push(json!({ "project": id, "errorId": "projects.out_of_reach" }));
                        }
                    }
                }
            }
            if look.count + look.protected_count >= QUEUE_LOOK_MAX {
                look.more = true;
                return Ok(out);
            }
        }
        // only `next` ends the pages: a full page of IDs may carry fewer views, even none
        match found["next"].as_str() {
            Some(n) if !n.is_empty() => after = n.to_string(),
            _ => return Ok(out),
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
///   in `position` for the next attempt, and the failures halve (`seats::RepairLimit` grows back
///   step by step). After a failure
///   it works in smaller pieces (one party per unit, a fifth of the budget), so that a slow project
///   is not given up for its size;
/// - a run that finds an older mark counts the attempt as failed (its run was taken back), and
///   marks the next one. So does a work run whose project or a step was left out (`lastError`
///   names the error).
///
/// A project with a mark comes first (by ID), so that the mark of one project does not grow old
/// while another is worked on; then a project whose finding is pending (`finding_run`); then a
/// project whose seats are open (`repairSeats`, `queue_op`), in rounds (`seats_turn`); then the
/// queue by ID. A project past its core that ends a section while a project with seats open waits
/// gives way: it keeps its position without a mark (`yielded`). The project's seats go in parts
/// bounded by the time of the run (`seats::RepairLimit`); while seats are left the position stays
/// at the core (`core>…` where the repair goes on past it afterwards, `queue_pos`), and such a
/// section is progress, not a failure. After `SEAT_TURNS` such sections in a row a project with
/// seats open gives way to any other project of the queue that waits (`yielded`, with seats open
/// or not): the next project with seats open that has not had its turns, and once each had them,
/// one run for the rest of the queue. The run holds its project before it reads it
/// (`lock_project`) and keeps the hold until it commits. The hold is kept short, since a change of
/// the project waits for it and the wait counts against the change's 10 s: the seats take at most
/// `REPAIR_SEAT_TIME` (2.3 s) from the hold, the units after the core start only within
/// `HELD_LIMIT` of it, so the hold lasts about 3 s at most. A change of the project meanwhile
/// waits for the run (the kernel's lock wait is 5 s; past it the change is refused with
/// `order.retry` and is repeated), and a run waits for a change the same way, which costs it no
/// failure; a run whose project a `repairAccess`
/// took out of the queue while it waited ends without writing (`{project: null}`). Refused,
/// writing nothing, for an account that may not create rooms in `projects` as the module's
/// account may: a request of a person runs nothing here.
///
/// Answers `{project, phase}` (`phase`: `marked`, `section`, `done`, `failed`, `given_up`,
/// `finding`, `finding_failed`), or `{project: null}` when no project waits.
pub fn repair_queue(host: &dyn Host, _params: &Value) -> Result<Value, String> {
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
    // whether the project with seats open starts a new row of turns (`seats_turn`)
    let mut new_row = false;
    for filter in [
        "repairInProgress",
        "repairFindings",
        "repairSeats",
        "repairQueue",
    ] {
        id = if filter == "repairSeats" {
            let turn = seats_turn(sys, &mut look)?;
            new_row = turn.as_ref().is_some_and(|t| t.1);
            turn.map(|t| t.0)
        } else {
            first_reachable(sys, filter, &mut look, &|_| Ok(true))?
        };
        if id.is_some() || look.more {
            break;
        }
    }
    let Some(id) = id else {
        let mut out = json!({ "project": null, "outOfReach": look.listed,
            "outOfReachCount": look.count, "more": look.more });
        if look.protected_count > 0 {
            out["protected"] = json!(look.protected);
            out["protectedCount"] = json!(look.protected_count);
        }
        // nothing waits: an archived project whose protection was lifted, or one an earlier
        // version archived and nobody queued, goes into the queue; a completed one with an area
        // room lifted alone is protected again
        if !look.more
            && let Some((p, phase)) = queue_unprotected(sys)?
        {
            out["project"] = json!(p);
            out["phase"] = json!(phase);
        }
        return Ok(out);
    };
    // a completed project the module protected itself: the protection is lifted for this run and
    // set again at its end (`protect_again`), in the same order; a run taken back leaves it as it
    // was
    let mut completing = lift_own(sys, &id)?;
    let out = queue_run(sys, &id, new_row, &mut completing)?;
    protect_again(sys, &id, completing)?;
    Ok(out)
}

/// The queue's run for a project being archived for good (`state::Completion::Freezing`, reason
/// `archiving`): marked first, as every attempt; in the minute after the mark it takes
/// `NeedsRepair` off, freezes the project with its parts and sets the protection again, in one
/// order (the run began with the protection lifted, so the kernel freezes the parts at its end).
/// An attempt whose run was taken back (the kernel refused the freeze) takes the archiving back:
/// the protection is set again and the project stays completed (phase `archiveTakenBack`), so it
/// never stays open; `archiveProject` says why when it is called again.
fn archive_run(
    sys: &dyn Host,
    view: &Value,
    id: &str,
    mark: Option<&str>,
    now: &str,
) -> Result<Value, String> {
    let Some(mark) = mark else {
        sys.order(
            &json!([{ "op": "update", "id": id, "types": { NEEDS_REPAIR: { "attemptAt": now } } }]),
        )?;
        return Ok(json!({ "project": id, "phase": "marked" }));
    };
    let rooms = state::completion_rooms(sys, id)?;
    match attempt(mark, now) {
        Attempt::Wait => Ok(json!({ "project": id, "phase": "waiting" })),
        Attempt::Work => {
            let mut ops = state::end_freezing(view, id);
            ops.push(json!({ "op": "freeze", "id": id }));
            ops.extend(state::protect_ops(&rooms));
            sys.order(&Value::Array(ops))?;
            Ok(json!({ "project": id, "phase": "archived" }))
        }
        Attempt::Stale => {
            let mut ops = state::end_freezing(view, id);
            ops.extend(state::completing_ops(sys, id, view)?);
            sys.order(&Value::Array(ops))?;
            Ok(json!({ "project": id, "phase": "archiveTakenBack",
                "lastError": format!("the freeze marked at {mark} did not go through; the project stays completed") }))
        }
    }
}

/// The run of the queue for the project `id` it chose (`repair_queue`); `completing` says whether
/// the project is protected again at the end of the run, and the conversion may set it.
fn queue_run(
    sys: &dyn Host,
    id: &str,
    new_row: bool,
    completing: &mut bool,
) -> Result<Value, String> {
    let id = id.to_string();
    // held before its view is read (`lock_project`; a second hold in the same request is free):
    // a change that leaves seats for the queue waits for this run, or this run for it, and every
    // write of the run below follows the state the change committed. A project deleted while the
    // run waited answers the hold with `object.not_found`, and the kernel takes back the run (a
    // failed order aborts it whatever the code answers): it wrote nothing, and the next run does
    // not find the project
    lock_project(sys, &id)?;
    // the run's limits count from here: a change of the project waits for this hold until the
    // run commits (`Rec::held`, `seats::RepairLimit`)
    let held = std::time::Instant::now();
    // a `repairAccess` that committed while this run waited may have taken `NeedsRepair` off: then
    // nothing waits here any more, and the run ends without writing
    let Some(view) = get_live(sys, &id)?.filter(|v| carries(v, NEEDS_REPAIR)) else {
        return Ok(json!({ "project": null }));
    };
    if needs(&view, "findingState").and_then(|v| v.as_str().map(String::from))
        == Some("pending".into())
    {
        return finding_run(sys, &view, &id);
    }
    let now = sys.now();
    let mark = needs(&view, "attemptAt").and_then(|v| v.as_str().map(String::from));
    if needs(&view, "repairReason").and_then(|v| v.as_str().map(String::from))
        == Some(state::REASON_ARCHIVE.to_string())
        && state::completion(&view) == state::Completion::Freezing
    {
        return archive_run(sys, &view, &id, mark.as_deref(), &now);
    }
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
    let (pos, resume) = queue_pos(&view);
    let core_only = seats_only(&view);
    parties::ensure_roles(sys)?;
    let mut rec = Rec::held(sys, held);
    rec.core_only = core_only;
    rec.completing = *completing;
    let failures = needs(&view, "failures")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    rec.failures = usize::try_from(failures).unwrap_or(0);
    if failures > 0 {
        rec.limit = BUDGET / 5 * WRITE;
    } else {
        rec.limit = QUEUE_BUDGET * WRITE;
    }
    let out = reconcile_project(&mut rec, &id, pos, resume.clone(), true, relink);
    *completing = rec.completing;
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
            // the next section is the next attempt, marked now: the run of the next minute works.
            // A project whose seats are settled gives way to one whose seats are open: it keeps
            // its position without a mark, and the queue comes back to it after them. A project
            // whose seats are still open counts its turns: after `SEAT_TURNS` sections in a row it
            // gives way to the rest of the queue for one run (`repair_queue` takes that first);
            // chosen again after it had its turns (`seats_turn`), it starts a new row
            let seats_left = p == Pos::Core;
            let turn = match (seats_left, new_row) {
                (false, _) => 0,
                (true, true) => 1,
                (true, false) => turns(&view) + 1,
            };
            let yields = if seats_left {
                turn >= SEAT_TURNS && any_waiting(sys, &id)?
            } else {
                seats_waiting(sys, &id)?
            };
            let at = if yields { Value::Null } else { json!(now) };
            let position = match (&p, &resume) {
                (Pos::Core, _) if core_only => SEATS_ONLY.to_string(),
                (Pos::Core, Some(r)) => format!("{CORE_THEN}{}", r.encode()),
                _ => p.encode(),
            };
            // a success after failures takes the next sections back up step by step: the failures
            // halve, and with them the share of the time the seats take (`seats::RepairLimit`)
            let left = failures / 2;
            let mut values = json!({ "attemptAt": at, "position": position,
                "turns": if turn > 0 { json!(turn) } else { Value::Null } });
            // the time the project gave way, with seats open after its turns or as the rest's
            // project for one with seats open: the order of the next turns (`seats_turn`)
            if yields {
                values["yieldedAt"] = json!(now);
            }
            if left == 0 {
                values["failures"] = Value::Null;
                values["lastError"] = Value::Null;
            } else {
                values["failures"] = json!(left);
            }
            sys.order(&json!([{ "op": "update", "id": id, "types": { NEEDS_REPAIR: values } }]))?;
            let mut out = json!({ "project": id, "phase": "section", "position": position });
            if yields {
                out["yielded"] = json!(true);
            }
            Ok(out)
        }
        None => {
            let mut ops = vec![json!({ "op": "detach", "id": id, "type": NEEDS_REPAIR })];
            ops.extend(clear_point(&view, &id, POINT_REPAIR));
            sys.order(&Value::Array(ops))?;
            Ok(json!({ "project": id, "phase": "done" }))
        }
    }
}

/// Archived projects one idle run of the queue looks at for one nothing protects (`archivedProjects`).
pub const UNPROTECTED_LOOKS: u32 = 20;

/// The ID the idle look starts after (`queue_unprotected`), from the minute of the day of `now`
/// (an RFC 3339 time): one of `LOOK_STARTS` start points, the first three hex digits of an ID.
pub(crate) fn look_start(now: &str) -> String {
    let part =
        |r: std::ops::Range<usize>| now.get(r).and_then(|m| m.parse::<u32>().ok()).unwrap_or(0);
    let minute = (part(11..13) * 60 + part(14..16)) % 1440;
    format!(
        "{:03x}00000-0000-0000-0000-000000000000",
        minute * LOOK_STARTS / 1440
    )
}

/// Rooms of completed projects one idle run of the queue reads the protection of
/// (`protect_lifted_areas`): past that many, the completed projects after are looked at in later
/// runs.
pub const AREA_ROOM_LOOKS: usize = 200;

/// Start points of the idle look (`queue_unprotected`): the first three hex digits of an ID, one
/// drawn from each minute of the day.
const LOOK_STARTS: u32 = 4096;

/// In a run that found nothing waiting: the first archived project that carries no `NeedsRepair`
/// and whose protection is not as the module set it is seen to, one per run:
/// - one whose protection an administrator lifted (reason `after reopening`: the conversion lifts
///   the protection of its area rooms too and takes `Archived` off) or one an earlier version
///   archived or the module never protected (reason `upgrade`: the conversion completes it) goes
///   into the queue (phase `queued`); neither is closed;
/// - a completed one the module protects (`state::own_protection`) with an area room whose
///   protection was lifted alone is protected again at once (phase `protected`), closed or not:
///   only lifting the protection of the project room counts as reopening.
///
/// The look starts after an ID drawn from the minute of the day (three hex digits, 4096 start
/// points), so that runs one after the other look at different parts of a tenant with many
/// archived projects, and goes round to the first IDs where it finds too few. Answers the project
/// and the phase.
fn queue_unprotected(sys: &dyn Host) -> Result<Option<(String, &'static str)>, String> {
    let start = look_start(&sys.now());
    let page = |after: Option<&str>, limit: u32| -> Result<Vec<String>, String> {
        let mut q = json!({ "where": "@projects:archivedProjects", "limit": limit });
        if let Some(a) = after {
            q["after"] = json!(a);
        }
        let found = sys.query(PROJECT, &q)?;
        Ok(found["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|i| i["id"].as_str().map(String::from))
            .collect())
    };
    let mut ids = page(Some(&start), UNPROTECTED_LOOKS)?;
    let rest = UNPROTECTED_LOOKS.saturating_sub(ids.len() as u32);
    if rest > 0 {
        for id in page(None, rest)? {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    let mut rooms_left = AREA_ROOM_LOOKS;
    for id in ids {
        let Some(v) = peek(sys, &id, PROJECT)? else {
            continue;
        };
        if carries(&v, NEEDS_REPAIR) {
            continue;
        }
        if state::protected_by(&v).is_some() {
            if protect_lifted_areas(sys, &id, &v, &mut rooms_left)? {
                return Ok(Some((id, "protected")));
            }
            continue;
        }
        if state::closed(&v) {
            continue;
        }
        let reason = match state::completion(&v) {
            state::Completion::Lifted => REASON_REOPEN,
            state::Completion::Unconverted => REASON_UPGRADE,
            // being archived for good, and nobody queued it: the queue finishes it
            state::Completion::Freezing => state::REASON_ARCHIVE,
            _ => continue,
        };
        if !sys.may(&id, &format!("create@{NEEDS_REPAIR}"))? {
            continue;
        }
        lock_project(sys, &id)?;
        sys.order(&json!([{ "op": "attach", "id": id, "type": NEEDS_REPAIR,
            "values": fresh_needs_repair(reason) }]))?;
        return Ok(Some((id, "queued")));
    }
    Ok(None)
}

/// Protects again the area rooms of the completed project `id` whose protection was lifted alone,
/// where the module protects the project (`state::own_protection`; a protection someone else set
/// is left alone), reading at most `left` rooms more. `true` when it wrote.
fn protect_lifted_areas(
    sys: &dyn Host,
    id: &str,
    v: &Value,
    left: &mut usize,
) -> Result<bool, String> {
    if *left == 0 || state::own_protection(sys, id, v)?.is_none() {
        return Ok(false);
    }
    let mut lifted = vec![];
    // the project room is protected itself (`own_protection`)
    for r in state::completion_rooms(sys, id)?.into_iter().skip(1) {
        if *left == 0 {
            break;
        }
        *left -= 1;
        if sys.room_protection(&r)?["protectedBy"].is_null() {
            lifted.push(r);
        }
    }
    if lifted.is_empty() {
        return Ok(false);
    }
    sys.order(&Value::Array(state::protect_ops(&lifted)))?;
    Ok(true)
}

/// Whether a project other than `id` waits in the queue with seats open (`repairSeats`) that the
/// module's account writes. A completed project the module protects counts (`reachable`: its run
/// lifts the protection); one that a protection someone else set keeps out of reach does not, so
/// the project at hand does not give way to it, and it waits until that protection goes. The same
/// holds for `any_waiting`.
fn seats_waiting(sys: &dyn Host, id: &str) -> Result<bool, String> {
    let mut look = Look::default();
    Ok(first_reachable(sys, "repairSeats", &mut look, &|x| Ok(x != id))?.is_some())
}

/// Sections in a row a project with seats open gets while another project of the queue waits
/// (with seats open or not); then it gives way (`repair_queue`, `seats_turn`).
pub const SEAT_TURNS: i64 = 3;

/// Most projects with seats open `seats_turn` reads to find the one that gave way first, by ID:
/// beyond that many at once, those after the first 200 by ID wait until fewer are open.
const TIRED_READ_MAX: usize = 200;

/// Whether a project other than `id` waits in the queue (with seats open or not) that the
/// module's account writes.
fn any_waiting(sys: &dyn Host, id: &str) -> Result<bool, String> {
    let mut look = Look::default();
    Ok(first_reachable(sys, "repairQueue", &mut look, &|x| Ok(x != id))?.is_some())
}

/// The project with seats open whose turn it is, and whether it starts a new row of turns. First
/// one that has not had its `SEAT_TURNS` sections in a row yet (by ID). Where every one had them,
/// the one that gave way first (`yieldedAt`; never is first, then by ID) starts a new row, unless
/// the first project of the rest of the queue (without seats open, `other_waiting`) gave way
/// before all of them had theirs since: then the rest gets its run. So the projects with seats
/// open take turns oldest first, every one of them however many there are (up to
/// `TIRED_READ_MAX`), and the rest gets a run once each of them had a row. Nothing is written
/// or held here: `turns` and `yieldedAt` only share the runs out, and the run holds the project it
/// takes (`lock_project`) and writes its new row under that hold (`repair_queue`). Where a
/// project has had its turns with nothing else waiting, it keeps its row.
fn seats_turn(sys: &dyn Host, look: &mut Look) -> Result<Option<(String, bool)>, String> {
    let fresh = first_reachable(sys, "repairSeats", look, &|x| {
        Ok(get_live(sys, x)?.is_some_and(|v| turns(&v) < SEAT_TURNS))
    })?;
    if fresh.is_some() || look.more {
        return Ok(fresh.map(|f| (f, false)));
    }
    let tired = reachable(sys, "repairSeats", look, &|_| Ok(true), TIRED_READ_MAX)?;
    let mut by_age = vec![];
    for t in tired {
        if let Some(v) = get_live(sys, &t)?.filter(|v| carries(v, NEEDS_REPAIR)) {
            by_age.push((yielded_at(&v), t));
        }
    }
    by_age.sort();
    let Some((oldest, first)) = by_age.first().cloned() else {
        return Ok(None);
    };
    let rest = other_waiting(sys, &first, look)?;
    if let Some(r) = &rest
        && let Some(v) = get_live(sys, r)?.filter(|v| carries(v, NEEDS_REPAIR))
        && yielded_at(&v) < oldest
    {
        return Ok(Some((r.clone(), false)));
    }
    Ok(Some((first, by_age.len() > 1 || rest.is_some())))
}

/// When the project (viewed as `view`) last gave way (`yieldedAt`); empty for never, which sorts
/// first.
fn yielded_at(view: &Value) -> String {
    needs(view, "yieldedAt")
        .and_then(|x| x.as_str().map(String::from))
        .unwrap_or_default()
}

/// The sections in a row the project (viewed as `view`) had with seats open (`turns`).
fn turns(view: &Value) -> i64 {
    needs(view, "turns").and_then(|v| v.as_i64()).unwrap_or(0)
}

/// The first project of the queue other than `id`, without seats open, that the module's account
/// writes.
fn other_waiting(sys: &dyn Host, id: &str, look: &mut Look) -> Result<Option<String>, String> {
    first_reachable(sys, "repairQueue", look, &|x| {
        Ok(x != id && get_live(sys, x)?.is_none_or(|v| !seats_queued(&v)))
    })
}

/// After a call of `repairAccess` that settled the core of a project the queue has seats of open,
/// left nothing out and goes on past the core (`next`): the queue's position follows (the seats
/// are settled) to where the queue itself goes on after the core (`core>X`: `X`), or to the
/// project's attachments, never to the call's own cursor; so the seats open again only when a
/// change leaves some for the queue later (`queue_op`). A project queued for its seats alone
/// (`SEATS_ONLY`) needs nothing more: `NeedsRepair` goes. Runs under the call's hold.
fn mark_core_done(sys: &dyn Host, id: &str, next: Option<&Pos>) -> Result<(), String> {
    if next.is_none_or(|p| *p == Pos::Core) {
        return Ok(());
    }
    let Some(view) = get_live(sys, id)?.filter(seats_queued) else {
        return Ok(());
    };
    // queued for its seats alone: they are settled, so nothing is left to repair
    if seats_only(&view) {
        let mut ops = vec![json!({ "op": "detach", "id": id, "type": NEEDS_REPAIR })];
        ops.extend(clear_point(&view, id, POINT_REPAIR));
        sys.order(&Value::Array(ops))?;
        return Ok(());
    }
    let resume = queue_pos(&view).1.unwrap_or(Pos::Attach(None));
    sys.order(
        &json!([{ "op": "update", "id": id, "types": { NEEDS_REPAIR: {
        "position": resume.encode(), "turns": null } } }]),
    )?;
    Ok(())
}

/// After a complete `repairAccess` that left nothing out: `NeedsRepair` off, the point `repair`
/// out of the finding. Only under the hold the call took first (`lock_project`). Nothing at a
/// closed project (it carries no `NeedsRepair`).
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
    within_own_protection(sys.as_ref(), project, || {
        refuse_unreached(sys.as_ref(), project, &format!("write@{NEEDS_REPAIR}"))?;
        sys.order(
            &json!([{ "op": "update", "id": project, "types": { NEEDS_REPAIR: {
            "attemptAt": null, "failures": null, "lastError": null, "findingState": null } } }]),
        )
    })?;
    Ok(json!({ "project": project, "queued": true }))
}

/// `settleFinding`: `project`. For an administrator of projects, with the same right as
/// `repairAccess` for one project (`may_repair`, `projects.not_permitted` without it): takes the
/// project's finding off as the module's account, with every point it names. The `tasks` module
/// lets no one close a task with a role (`tasks.status_reserved`): the module that attached it
/// ends it by detaching it, and this is how a person tells the module the points are settled. It
/// works on a completed project too, between lifting the protection the module set and setting it
/// again (`within_own_protection`); a closed project is frozen and keeps its finding
/// (`projects.frozen`). A task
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
            "projects.frozen",
            "a closed project is frozen and keeps its finding",
            json!({ "id": project }),
            "the versions keep the finding; nothing is left to settle",
        ));
    }
    // the points as the description names them; a changed or emptied text names fewer or none,
    // and the finding goes all the same
    let points: Vec<String> = finding_points(&view).into_iter().map(|(k, _)| k).collect();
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
    within_own_protection(sys.as_ref(), project, || {
        refuse_unreached(sys.as_ref(), project, &format!("delete@{TASK}"))?;
        sys.order(&Value::Array(ops))
    })?;
    Ok(
        json!({ "project": project, "removed": true, "points": points, "needsRepair": needs_repair }),
    )
}
