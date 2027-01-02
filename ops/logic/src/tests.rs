//! Tests against an in-memory host: references with both ends, deletion with parts, placements in
//! several rooms with their origin (own, rule, whole), rooms with their parents, group names unique
//! in the tenant, queries by attribute, by page and by the module's named filters over steps, and a
//! set of objects the caller may not write (the carrier may). Only the carrier places, removes and
//! moves. Local names of orders are refused when used a second time: the kernel keeps them for the
//! whole order, across the `order` calls of an operation and of the hooks inside it, and the
//! stand-in is stricter still, keeping them for its whole life. Orders are logged and reads
//! counted, so that a test can count the writes and reads of one call against the budget, and
//! lifecycle sections are driven the way the kernel drives them (`more` and `state`). The rights
//! that removeStep, removeFolder, archiveProject and repairAccess ask for with `may` follow the
//! module's profiles (manager through its group, admin by an unmasked assignment, the block of an
//! archived project), so that an agent holding a profile's right and a person without it can be
//! told apart.

use super::repair::DEADLINE;

/// The marker and record `tasks` 0.8 attaches beside `tasks:Task`.
const TASK_MARKERS: [&str; 2] = ["tasks:Open", "tasks:Escalation"];
use super::*;
use std::cell::RefCell;

/// The step room's seat `lead`, as `Fake::find` names it.
const LEAD: &str = "lead";

thread_local! {
    /// The operations running, innermost last: a hook runs as an operation of its own.
    static RUNNING: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// How deep in one order the fake is: an operation and every `order` inside it, hooks
    /// included. Back at 0 the order ends.
    static LEVEL: RefCell<usize> = const { RefCell::new(0) };
    /// Live references to what the open order deleted, as (holder, declaring type, field,
    /// target): the kernel keeps the links of a deleted object and refuses the order at its end
    /// with `object.referenced` while one is left. An entry goes when its holder is deleted too
    /// or lets go of the target.
    static PENDING: RefCell<Vec<(String, String, String, String)>> = const { RefCell::new(Vec::new()) };
    /// What the open order deleted: `blockers` answers for these without a read right.
    static DELETED: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
    /// What the open order created: deleted again in the same order, it stays not found.
    static MADE: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
    /// As the kernel for a module naming `minKernel` 0.13.0-beta.2 or later: an object that
    /// existed before the open order and that the order deleted is still read by module code, as
    /// it was (here: just before its delete) with the rooms it lay in, marked `"deleted": true`,
    /// and `ends` lists its links to live objects.
    static GONE: RefCell<BTreeMap<String, (Obj, Vec<String>)>> = const { RefCell::new(BTreeMap::new()) };
    /// What the open order marked to freeze (`freeze`): as the kernel, it freezes at the end of
    /// the whole order (the run of an operation, with every `order` inside it), on the end state.
    static TO_FREEZE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The protected rooms as the open order's own context read them when it began (the
    /// caller's, for an operation): the kernel checks the parts frozen with a whole against them,
    /// not against the protection a handle lifted or set within the order.
    static RUN_START: RefCell<Option<BTreeSet<String>>> = const { RefCell::new(None) };
    /// The stand-in the open order runs on (set by each handle made or used), for the freeze at
    /// the end of the order. Only read while that stand-in is borrowed by the handle in use.
    static FAKE: std::cell::Cell<*const Fake> = const { std::cell::Cell::new(std::ptr::null()) };
}

/// Weak references (`@weak`, kernel feature `weak-references`): they keep no target from being
/// deleted, `blockers` does not list them, and the delete ends their links (as the fake ends every
/// link to a deleted object). The module's records of who attached a state type, and the
/// references `tasks` 0.8.0-alpha.8 and `dms` 0.7.0-alpha.22 mark so.
const WEAK_REFS: [&str; 10] = [
    "projects:Folder.defaultArea",
    "base:Folder.items",
    "projects:OnHold.heldBy",
    "projects:Cancelled.cancelledBy",
    "projects:Archived.archivedBy",
    "dms:Document.concerns",
    "tasks:Task.concerns",
    "tasks:Task.assignees",
    "tasks:Task.escalateTo",
    "tasks:Task.editor",
];

/// References the kernel keeps for itself: the room tree and the records of rights, which never
/// keep their target from being deleted.
const KERNEL_REFS: [&str; 4] = [
    "base:Room.parent",
    "base:GroupMembership.group",
    "base:GroupMembership.member",
    "base:Assignment.holder",
];

/// The blocker entries as the kernel names them.
fn blocker_list(entries: &[(String, String, String, String)]) -> Value {
    Value::Array(
        entries
            .iter()
            .take(100)
            .map(|(o, t, f, x)| json!({ "object": o, "type": t, "field": f, "target": x }))
            .collect(),
    )
}

/// One level of the open order. `leave` ends it with the check at the end of the order; dropped
/// without `leave` (a test that panics in between), it still goes back a level and, at the end,
/// forgets what the order left pending.
struct Level {
    left: bool,
}

impl Level {
    fn enter() -> Self {
        let first = LEVEL.with(|l| {
            let mut l = l.borrow_mut();
            *l += 1;
            *l == 1
        });
        if first {
            let f = FAKE.with(|f| f.get());
            // SAFETY: set by a handle of the stand-in that is in use for this order
            let start = (!f.is_null()).then(|| unsafe { &*f }.state.borrow().protected.clone());
            RUN_START.with(|r| *r.borrow_mut() = start);
        }
        Level { left: false }
    }

    /// Back one level; at the end of the order a live reference to something it deleted refuses
    /// it, as the kernel does after the hooks (`object.referenced` with `params.blockers`), and
    /// what it marked to freeze freezes (`Fake::freeze_marked`).
    fn leave<T>(mut self, out: Result<T, String>) -> Result<T, String> {
        self.left = true;
        let ending = LEVEL.with(|l| *l.borrow() == 1);
        let (marks, start) = if ending {
            (
                TO_FREEZE.with(|t| std::mem::take(&mut *t.borrow_mut())),
                RUN_START.with(|r| r.borrow_mut().take()),
            )
        } else {
            (vec![], None)
        };
        let Some(pending) = Self::back() else {
            return out;
        };
        let out = match out {
            Ok(_) if !pending.is_empty() => Err(kernel_error(
                "object.referenced",
                json!({ "blockers": blocker_list(&pending), "total": pending.len(), "more_hidden": false }),
            )),
            out => out,
        };
        match out {
            Ok(v) if !marks.is_empty() => {
                let f = FAKE.with(|f| f.get());
                // SAFETY: as in `enter`
                let fake = unsafe { &*f };
                fake.freeze_marked(&marks, &start.unwrap_or_default())
                    .map(|_| v)
            }
            out => out,
        }
    }

    /// Goes back a level; at 0 the order ends: what it left pending, and the record of what it
    /// deleted goes.
    fn back() -> Option<Vec<(String, String, String, String)>> {
        let end = LEVEL.with(|l| {
            let mut l = l.borrow_mut();
            *l -= 1;
            *l == 0
        });
        end.then(|| {
            TO_FREEZE.with(|t| t.borrow_mut().clear());
            RUN_START.with(|r| *r.borrow_mut() = None);
            DELETED.with(|d| d.borrow_mut().clear());
            MADE.with(|m| m.borrow_mut().clear());
            GONE.with(|g| g.borrow_mut().clear());
            PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()))
        })
    }
}

impl Drop for Level {
    fn drop(&mut self) {
        if !self.left {
            Self::back();
        }
    }
}

/// The module's `dispatch`, as the kernel calls it: while it runs, the fake knows the operation,
/// and `system()` and `clerk()` are refused unless module.ts declares the carrier for it
/// (`impersonates`), as the kernel refuses them (`module.impersonate_denied`). An operation called
/// from outside an order is an order of its own.
fn dispatch(host: &dyn Host, op: &str, params: &Value) -> Result<Value, String> {
    RUNNING.with(|r| r.borrow_mut().push(op.to_string()));
    let level = Level::enter();
    let out = super::dispatch(host, op, params);
    let out = level.leave(out);
    RUNNING.with(|r| r.borrow_mut().pop());
    out
}

/// The carriers module.ts declares for operation `op` (`impersonates: [...]`).
fn declared_carriers(op: &str) -> Vec<String> {
    let src = include_str!("../../../i3cm/module.ts");
    let key = format!("{{ name: \"{op}\"");
    let Some(line) = src.lines().find(|l| l.trim_start().starts_with(&key)) else {
        return vec![];
    };
    let Some(rest) = line.split("impersonates: [").nth(1) else {
        return vec![];
    };
    rest.split(']')
        .next()
        .unwrap_or("")
        .split(',')
        .map(|x| x.trim().trim_matches('"').to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

/// Refuses a carrier the running operation does not declare; outside an operation (a test
/// writing as a carrier directly) anything goes.
fn impersonate(carrier: &str) -> Result<(), String> {
    let Some(op) = RUNNING.with(|r| r.borrow().last().cloned()) else {
        return Ok(());
    };
    if declared_carriers(&op).iter().any(|c| c == carrier) {
        return Ok(());
    }
    Err(kernel_error(
        "module.impersonate_denied",
        json!({ "op": format!("projects:{op}"), "carrier": format!("projects:{carrier}") }),
    ))
}
use std::collections::BTreeMap;

/// Reference name → (end at the holder, end at the target, part of the target?).
fn reference(name: &str) -> (&'static str, &'static str, bool) {
    match name {
        "projects:Project.projectManager" => ("projectManager", "managedProjects", false),
        "projects:Project.projectMembers" => ("projectMembers", "projectMemberships", false),
        "projects:Project.room" => ("room", "roomProject", false),
        "projects:Project.attachedRoom" => ("attachedRoom", "attachedOfProject", false),
        "projects:Project.attachments" => ("attachments", "attachedToProjects", false),
        "projects:Step.stepProject" => ("stepProject", "steps", true),
        "projects:Step.stepLead" => ("stepLead", "ledSteps", false),
        "projects:Step.room" => ("room", "roomStep", false),
        "projects:Step.attachedRoom" => ("attachedRoom", "attachedOfStep", false),
        "projects:Step.attachments" => ("attachments", "attachedToSteps", false),
        "projects:Dependency.successor" => ("successor", "predecessorLinks", true),
        "projects:Dependency.predecessor" => ("predecessor", "successorLinks", false),
        "base:Room.parent" => ("parent", "children", false),
        "dms:Document.concerns" => ("concerns", "documents", false),
        "tasks:Task.concerns" => ("concerns", "relatedTasks", false),
        "tasks:Task.parent" => ("parent", "subtasks", true),
        "tasks:Task.series" => ("series", "occurrences", false),
        "tasks:Task.current" => ("current", "currentOf", false),
        "tasks:Task.escalateTo" => ("escalateTo", "escalationTasks", false),
        "tasks:Task.editor" => ("editor", "taskEdits", false),
        "tasks:Task.assignees" => ("assignees", "assignedTasks", false),
        "base:GroupMembership.group" => ("group", "memberships", false),
        "base:GroupMembership.member" => ("member", "groupMemberships", false),
        "base:Assignment.holder" => ("holder", "assignments", false),
        "projects:OnHold.heldBy" => ("heldBy", "heldProjects", false),
        "projects:Cancelled.cancelledBy" => ("cancelledBy", "cancelledProjects", false),
        "projects:Archived.archivedBy" => ("archivedBy", "archivedProjects", false),
        "projects:Party.partyProject" => ("partyProject", "parties", true),
        "projects:Party.role" => ("role", "roleParties", false),
        "projects:Party.who" => ("who", "partyIn", false),
        "projects:Party.area" => ("area", "areaParties", false),
        "projects:Project.generalRoom" => ("generalRoom", "generalOfProject", false),
        "projects:Area.areaProject" => ("areaProject", "areas", true),
        "projects:ProjectFolder.project" => ("project", "projectFolder", true),
        "projects:Folder.defaultArea" => ("defaultArea", "defaultFolders", false),
        "base:Folder.parent" => ("parent", "children", true),
        "base:Folder.items" => ("items", "_folders", false),
        "base:Folder.of" => ("of", "_ownFolders", true),
        "projects:Area.room" => ("room", "roomArea", false),
        "projects:AreaAccess.accessArea" => ("accessArea", "accessEntries", true),
        "projects:AreaAccess.accessRole" => ("accessRole", "areaAccessEntries", false),
        // a reference of another module that protects its target (not `@weak`)
        "other:Record.about" => ("about", "aboutRecords", false),
        other => panic!("unknown reference {other}"),
    }
}

/// The references whose end at the holder takes one target (`Ref<T, "…">` without a list): the
/// kernel refuses a second link there at once (`cardinality.violated`), unless the link replaces.
const SINGLE_REFS: [&str; 21] = [
    "projects:Project.room",
    "projects:Project.attachedRoom",
    "projects:Project.generalRoom",
    "projects:Step.stepProject",
    "projects:Step.room",
    "projects:Step.attachedRoom",
    "projects:Dependency.successor",
    "projects:Dependency.predecessor",
    "projects:Party.partyProject",
    "projects:Party.role",
    "projects:Party.who",
    "projects:Party.area",
    "projects:ProjectFolder.project",
    "projects:Folder.defaultArea",
    "projects:Area.areaProject",
    "projects:Area.room",
    "projects:AreaAccess.accessArea",
    "projects:AreaAccess.accessRole",
    "base:Folder.parent",
    "base:Folder.of",
    "tasks:Task.parent",
];

/// Every reference the fake knows, by name.
const REFERENCES: [&str; 42] = [
    "tasks:Task.series",
    "tasks:Task.current",
    "tasks:Task.escalateTo",
    "tasks:Task.editor",
    "tasks:Task.assignees",
    "projects:Project.projectManager",
    "projects:Project.projectMembers",
    "projects:Project.room",
    "projects:Project.attachedRoom",
    "projects:Project.attachments",
    "projects:Step.stepProject",
    "projects:Step.stepLead",
    "projects:Step.room",
    "projects:Step.attachedRoom",
    "projects:Step.attachments",
    "projects:Dependency.successor",
    "projects:Dependency.predecessor",
    "base:Room.parent",
    "dms:Document.concerns",
    "tasks:Task.concerns",
    "tasks:Task.parent",
    "base:GroupMembership.group",
    "base:GroupMembership.member",
    "base:Assignment.holder",
    "projects:OnHold.heldBy",
    "projects:Cancelled.cancelledBy",
    "projects:Archived.archivedBy",
    "projects:Party.partyProject",
    "projects:Party.role",
    "projects:Party.who",
    "projects:Party.area",
    "projects:Project.generalRoom",
    "projects:Area.areaProject",
    "projects:ProjectFolder.project",
    "projects:Folder.defaultArea",
    "base:Folder.parent",
    "base:Folder.items",
    "base:Folder.of",
    "projects:Area.room",
    "projects:AreaAccess.accessArea",
    "projects:AreaAccess.accessRole",
    "other:Record.about",
];

/// The end at the target of the reference whose end at the holder `o` is `end`.
fn target_end(o: &Obj, end: &str) -> Option<&'static str> {
    REFERENCES.iter().find_map(|name| {
        let (fe, te, _) = reference(name);
        let t = name.rsplit_once('.').unwrap().0;
        (fe == end && (o.has(t) || o.attrs.contains_key(t))).then_some(te)
    })
}

/// The live references from outside `set` to objects of `set` that keep them from being deleted:
/// held at a data end of a live object that is not frozen, but for the kernel's own references.
fn live_holders(
    objects: &BTreeMap<String, Obj>,
    set: &BTreeSet<String>,
) -> Vec<(String, String, String, String)> {
    let mut out = vec![];
    for (hid, o) in objects
        .iter()
        .filter(|(h, o)| !set.contains(*h) && !o.frozen)
    {
        for (end, ids) in &o.refs {
            let Some(name) = REFERENCES.iter().find(|name| {
                let (fe, _, _) = reference(name);
                let t = name.rsplit_once('.').unwrap().0;
                fe == end && (o.has(t) || o.attrs.contains_key(t))
            }) else {
                continue;
            };
            if KERNEL_REFS.contains(name) || WEAK_REFS.contains(name) {
                continue;
            }
            let t = name.rsplit_once('.').unwrap().0;
            for x in ids.iter().filter(|x| set.contains(*x)) {
                out.push((hid.clone(), t.to_string(), end.clone(), x.clone()));
            }
        }
    }
    out
}

#[derive(Clone, Default)]
struct Obj {
    /// The first placement; for a room its parent.
    room: String,
    /// Further placements.
    more: Vec<String>,
    types: Vec<(String, bool)>,
    attrs: BTreeMap<String, Map<String, Value>>,
    refs: BTreeMap<String, Vec<String>>,
    /// Ends whose targets are parts of this object (deleted with it).
    parts: BTreeSet<String>,
    frozen: bool,
    /// Placements a placement rule made (origin `rule`).
    rule: Vec<String>,
    /// `_version` as `get` shows it, where a test sets one.
    version: Option<u64>,
    /// As the kernel: the values of a type taken off, which come back when it is attached again.
    ghosts: BTreeMap<String, Map<String, Value>>,
}

impl Obj {
    /// The object's own placements (an empty `room` means none of its own).
    fn placements(&self) -> Vec<String> {
        std::iter::once(self.room.clone())
            .filter(|r| !r.is_empty())
            .chain(self.more.iter().cloned())
            .collect()
    }

    /// Ends an own placement; returns whether there was one.
    fn drop_own(&mut self, room: &str) -> bool {
        if self.room == room {
            self.room = if self.more.is_empty() {
                String::new()
            } else {
                self.more.remove(0)
            };
            true
        } else {
            let n = self.more.len();
            self.more.retain(|r| r != room);
            n != self.more.len()
        }
    }

    fn is_room(&self) -> bool {
        self.has("base:Room")
    }

    fn has(&self, t: &str) -> bool {
        self.types.iter().any(|(x, _)| x == t)
    }
}

#[derive(Default)]
struct State {
    /// Orders refused so far: the kernel aborts the whole order of a call in which one was
    /// refused, even when the module goes on and answers success.
    refused_orders: u32,
    /// As the kernel from 0.13.0-beta.6 on: `seat` refuses a deactivated account that does not
    /// hold the seat yet (`seat.holder_invalid`, `reason: deactivated`). Off: as 0.13.0-beta.5,
    /// which seats it.
    refuse_deactivated: bool,
    /// The module's account lacks the rights on `NeedsRepair` everywhere (a profile changed by
    /// hand): `may` answers `false` for every art on it, while the project stays writable.
    lacks_needs_repair: bool,
    /// Projects whose `NeedsRepair` a run of the queue takes off right after the module's account
    /// read them and before it holds them: at its first `may` with `NeedsRepair` or its `hold`,
    /// whichever comes first, the type goes.
    needs_repair_taken_off: BTreeSet<String>,
    /// Rooms protected against writing (`protect`): every write to an object that lies only in
    /// them or below them, and every seat change there, is refused with `room.protected`, the
    /// module's account included; reading stays.
    protected: BTreeSet<String>,
    /// Who set the protection of each room in `protected` by an order (`protectedBy` of the
    /// kernel's `room-protection`); a room a test protects directly has none.
    protected_by: BTreeMap<String, String>,
    /// Accounts in the park room of `base` (invited agents'): the module's carriers do not read
    /// them, and linking one at a lookup end needs read on it (the account itself needs none).
    park: BTreeSet<String>,
    /// The schedule's generator as the kernel keeps it: failed runs in a row, and whether it rests
    /// (three in a row; errors that pass, such as `lock.held`, do not count).
    generator_failures: u32,
    generator_resting: bool,
    /// Whether the module's account may not create roles in `projects/roles` (`may` says false).
    roles_closed: bool,
    objects: BTreeMap<String, Obj>,
    next: u32,
    /// Objects the caller may not write (nor delete).
    read_only: BTreeSet<String>,
    /// Objects the caller may write but not delete.
    no_delete: BTreeSet<String>,
    /// Objects the caller may not read in full (`may(id, "read@…")` is false).
    no_read: BTreeSet<String>,
    /// Types the caller's views leave out (it may not read those parts).
    hidden_from_caller: BTreeSet<String>,
    /// Types nobody may create (as the kernel answers a clone that takes over a type the module's
    /// account holds no `create` for in `projects`): `rights.denied`.
    create_denied: BTreeSet<String>,
    /// Rights (`art@type`) the caller does not hold anywhere, as `may` answers them.
    caller_lacks: BTreeSet<String>,
    /// Types of other modules marked `@noClone` (as `tasks` from 0.8.0-alpha.4 marks its own).
    foreign_no_clone: BTreeSet<String>,
    /// Who created each object (`created_by` of a view).
    created_by: BTreeMap<String, String>,
    /// Every order as (carrier?, ops); `carrier` is true for both carriers.
    log: Vec<(bool, Value)>,
    /// Every order as (who wrote: `caller`, `system` or `clerk`; how deep in hooks; ops).
    writes: Vec<(&'static str, usize, Value)>,
    /// How many hooks run inside each other right now.
    depth: usize,
    /// Every carrier handle asked for, as (`system` or `clerk`, how deep in hooks).
    handles: Vec<(&'static str, usize)>,
    /// The caller's account, if not `me`.
    caller_as: Option<String>,
    /// Whether orders run the module's hooks `settleAccess` (after) and `guardDelete` (before).
    hooks: bool,
    /// What the kernel ends with a deleted object or room: every object deleted (the one an
    /// operation names included) and every placement ended with a room.
    cascade: usize,
    /// Objects whose reading fails, and objects an operation on which refuses the order.
    broken_reads: BTreeSet<String>,
    /// Reference ends (object, end) whose reading through `ends` fails.
    broken_ends: BTreeSet<(String, String)>,
    broken_writes: BTreeSet<String>,
    /// Every local name an order used (`ref` of `create`).
    locals: BTreeSet<String>,
    /// Reads so far: `get`, `ends`, `query`, `may` and `room_children`, each call one.
    reads: usize,
    /// Calls of `seats_of` so far.
    seats_of_calls: usize,
    /// What those reads touched, as the kernel's cost grows with it: each read one, and on top a
    /// `get` one per reference target it answers and `ends` one per ID it answers.
    touched: usize,
    /// Most child rooms `room_children` lists (the kernel: 500), `roomsMore` beyond.
    rooms_cap: Option<usize>,
    /// Most objects one page of `room_children` holds, whatever the limit asked (the kernel: 500).
    objects_cap: Option<usize>,
    /// `query` pages as the kernel does: a page of `limit` IDs first, then the views the handle
    /// reads of them, and `next` the last ID of a full page of IDs, so a page may carry fewer
    /// views than IDs, even none, and still go on.
    id_pages: bool,
    /// Whether the caller holds `freeze` on every type (as `base:admin` does); the module's
    /// profiles give it to the manager and administrators of projects on projects only.
    may_freeze: bool,
    /// The caller holds base:admin (the tenant administrator): it keeps the catalog of roles.
    tenant_admin: bool,
    /// The time the clock shows, where a test moves it on (else `NOW`).
    clock: Option<String>,
    /// Objects the caller does not read: `get` and `blockers` answer `object.not_found` for them,
    /// and `blockers` counts them as holders in `more_hidden` only.
    hidden: BTreeSet<String>,
    /// As kernels up to 0.13.0-beta.4.1: the maximum of an end is not checked at the link, the
    /// links of `sameWholeAs` run no link hooks, and parts deleted with their whole run no delete
    /// hooks. Off by default: the fake answers as the kernel the module is pinned to.
    old_kernel: bool,
    /// Every hook the fake ran, as (operation, parameters), for tests that look at the events.
    hook_log: Vec<(String, Value)>,
    /// Another order that commits right after the next read of an object (`Fake::meanwhile`):
    /// the object's ID and what that order does, as a concurrent writer would between the read
    /// and the order of the module.
    meanwhile: Option<(String, Meanwhile)>,
    /// `meanwhile` runs only once the running request holds the object (`held`).
    meanwhile_held: bool,
    /// Objects the running request holds (`hold`): another request (`other`) that holds or writes
    /// one waits for the running request; the fake runs one request at a time, so it answers as
    /// the kernel does once its lock wait (5 s) runs out, `order.retry`. A request boundary
    /// (`op`, a run of `drain_until`) forgets them.
    held: BTreeSet<String>,
    /// While another request runs (`Fake::as_other`): what the running request holds.
    foreign: BTreeSet<String>,
    /// An object another request holds: an order of the running request that holds or writes it
    /// waits. With what that request still does before it commits, the wait ends with it and the
    /// order goes on; without, the kernel's lock wait runs out (`order.retry`).
    held_by_other: Option<(String, Option<Meanwhile>)>,
    /// An explicit transaction: the version of each object before its first write in it. As the
    /// kernel at the end of the transaction, an expected version is compared with that one.
    tx: Option<BTreeMap<String, u64>>,
}

/// What another order does in `State::meanwhile`.
type Meanwhile = Box<dyn FnOnce(&Fake)>;

/// How many levels of wholes the fake follows for the rooms of an object: as the kernel, a whole
/// spreads its rooms to every level of parts (a chain of folders included); the bound only keeps
/// a cycle the fake does not refuse from running on.
const WHOLE_DEPTH: u8 = 32;

impl State {
    /// The rooms an object lies in through its wholes, over up to `depth` levels.
    fn whole_rooms(&self, id: &str, depth: u8) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        if depth == 0 {
            return out;
        }
        for (wid, w) in &self.objects {
            let whole = w
                .parts
                .iter()
                .any(|e| w.refs.get(e).is_some_and(|v| v.iter().any(|x| x == id)));
            if whole {
                for r in self.all_rooms(wid, depth - 1) {
                    if !out.contains(&r) {
                        out.push(r);
                    }
                }
            }
        }
        out
    }

    /// Every room an object lies in: its own placements, those of rules, then those through its
    /// wholes.
    /// For each part, its wholes: one pass over the objects.
    fn wholes(&self) -> BTreeMap<String, Vec<String>> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (wid, w) in &self.objects {
            for e in &w.parts {
                for part in w.refs.get(e).into_iter().flatten() {
                    out.entry(part.clone()).or_default().push(wid.clone());
                }
            }
        }
        out
    }

    /// As `all_rooms`, with the wholes looked up in `wholes`.
    fn rooms_with(
        &self,
        id: &str,
        wholes: &BTreeMap<String, Vec<String>>,
        depth: u8,
    ) -> Vec<String> {
        let Some(o) = self.objects.get(id) else {
            return vec![];
        };
        let mut out = o.placements();
        let mut more: Vec<String> = o.rule.clone();
        if depth > 0 {
            for w in wholes.get(id).into_iter().flatten() {
                more.extend(self.rooms_with(w, wholes, depth - 1));
            }
        }
        for r in more {
            if !out.contains(&r) {
                out.push(r);
            }
        }
        out
    }

    fn all_rooms(&self, id: &str, depth: u8) -> Vec<String> {
        let Some(o) = self.objects.get(id) else {
            return vec![];
        };
        let mut out = o.placements();
        for r in o.rule.iter().cloned().chain(self.whole_rooms(id, depth)) {
            if !out.contains(&r) {
                out.push(r);
            }
        }
        out
    }
}

struct Fake {
    state: RefCell<State>,
}

impl Drop for Fake {
    /// A stand-in that goes is no longer the one an order runs on (`FAKE`).
    fn drop(&mut self) {
        let me = self as *const Fake;
        FAKE.with(|f| {
            if f.get() == me {
                f.set(std::ptr::null());
            }
        });
    }
}

struct Handle<'a> {
    fake: &'a Fake,
    /// Whether the handle acts as one of the module's carriers (`system` or `clerk`).
    carrier: bool,
    /// Whether that carrier is `projects:clerk`.
    clerk: bool,
    /// Projects this handle created as the caller, within one operation call. As the kernel: the
    /// caller's rights are fixed when the call starts, so rights the hooks grant on such a project
    /// (the manager's group) act only in a later call. The stand-in models that snapshot only for
    /// creating a party of such a project; rights the caller loses within a call (unlinking itself)
    /// it does not model.
    made: std::cell::RefCell<BTreeSet<String>>,
    /// The protected rooms as this handle sees them, as the kernel from 0.13.0-beta.7: read when
    /// the handle is made (an impersonation, the caller of an operation) and changed only by its
    /// own `protect` and `unprotect`; a protection another handle lifts meanwhile still binds it.
    /// `None` until first read (handles the tests make by hand).
    protected: RefCell<Option<BTreeSet<String>>>,
}

fn not_found(id: &str) -> String {
    json!({ "error_id": "object.not_found", "params": { "id": id } }).to_string()
}

/// A value as the kernel stores it: an attribute of type `Text` (the description of a task) given
/// as a string is read back as `{content, format}`.
fn stored(t: &str, k: &str, v: &Value) -> Value {
    match v {
        Value::String(c) if t == TASK && k == "description" => {
            json!({ "content": c, "format": "MD" })
        }
        v => v.clone(),
    }
}

/// Whether the object's types have the end: those of groups and carriers checked, and those of
/// `tasks:Task` (what a task holds, and what other tasks hold to one: subtasks, occurrences,
/// currentOf) only on an object that carries it; the others taken as present.
fn carries_end(o: &Obj, end: &str) -> bool {
    match end {
        "parent" | "children" | "items" if o.is_room() || o.has(folders::BASE_FOLDER) => {
            return true;
        }
        "parent" | "series" | "current" | "escalateTo" | "editor" | "assignees" | "subtasks"
        | "occurrences" | "currentOf" => return o.has(TASK),
        // a document, or a subtype of one (`mail:Mail`), or a task
        "concerns" => {
            return o.has(TASK)
                || o.has(DOCUMENT)
                || o.types.iter().any(|(t, _)| t.starts_with("mail:"));
        }
        "documents" | "relatedTasks" => return true,
        _ => {}
    }
    let carrier = o.types.iter().any(|(t, _)| {
        t == "base:Group"
            || t == "base:Carrier"
            || (t.starts_with("base:") && t.ends_with("Account"))
    });
    match end {
        "memberships" => o.has("base:Group"),
        "groupMemberships" | "assignments" | "managedProjects" | "projectMemberships" => carrier,
        _ => true,
    }
}

fn kernel_error(id: &str, params: Value) -> String {
    json!({ "error_id": id, "params": params }).to_string()
}

/// The required references of `projects:Project` (`name!: Ref<…>` in the types), which the kernel
/// counts at the end of an order that changed a project's types, the upgrade's included.
fn required_project_ends() -> Vec<&'static str> {
    required_ends("Project")
}

/// The required references (`name!: Ref<…>`) of the class `class` in the types.
fn required_ends(class: &str) -> Vec<&'static str> {
    let src = include_str!("../../../i3cm/types/projects.ts");
    let Some(start) = src.find(&format!("export class {class} {{")) else {
        return vec![];
    };
    let body = &src[start..];
    let body = &body[..body.find("\n}").unwrap_or(body.len())];
    body.lines()
        .filter_map(|l| {
            let l = l.trim();
            let (name, rest) = l.split_once("!:")?;
            rest.trim_start()
                .starts_with("Ref<")
                .then(|| name.rsplit(' ').next().unwrap_or(name))
        })
        .collect()
}

#[test]
fn a_project_requires_only_its_room_so_that_projects_of_earlier_builds_pass_the_upgrade() {
    // a required end a new version adds breaks every project of an earlier build at its first
    // change, the upgrade's NeedsRepair included: the module's rooms beyond the project room are
    // optional, and the repair makes them
    assert_eq!(required_project_ends(), vec!["room"]);
    // every required end is one 0.5.0 had already, or one of a type 0.5.0 did not know (Area,
    // AreaAccess, the folders), so that no object of 0.5.0 lacks one
    let all: Vec<String> = [
        "Project",
        "Step",
        "Dependency",
        "OnHold",
        "Cancelled",
        "Archived",
        "NeedsRepair",
        "RoleKind",
        "Party",
        "ProjectFolder",
        "Folder",
        "Area",
        "AreaAccess",
    ]
    .iter()
    .flat_map(|c| {
        required_ends(c)
            .into_iter()
            .map(move |e| format!("{c}.{e}"))
    })
    .collect();
    assert_eq!(
        all,
        [
            "Project.room",
            "Step.stepProject",
            "Step.room",
            "Dependency.successor",
            "Dependency.predecessor",
            "Party.partyProject",
            "Party.role",
            "Area.areaProject",
            "Area.room",
            "AreaAccess.accessArea",
            "AreaAccess.accessRole",
        ]
    );
}

/// The ends of `tasks:Task` the kernel checks when the type is taken off a project.
fn repair_task_ends() -> [&'static str; 10] {
    super::repair::TASK_ENDS
}

#[test]
fn a_finding_with_an_editor_is_taken_off_with_its_links() {
    // the manager names someone to work on the finding; settleFinding takes it off all the same
    let f = Fake::new();
    let (p, _) = closable(&f);
    finding_on(
        &f,
        &p,
        "open",
        "- [removal] An earlier build had begun to remove this project.",
    );
    f.link("tasks:Task.editor", &p, "ann");
    f.link("tasks:Task.assignees", &p, "lee");
    // as the kernel: the completed project is protected, the module's account too is refused
    let caller = f.caller();
    let e = caller
        .system()
        .unwrap()
        .order(&json!([{ "op": "detach", "id": p, "type": TASK }]))
        .unwrap_err();
    assert!(e.contains("room.protected"), "{e}");
    f.admin();
    dispatch(&f.caller(), "settleFinding", &json!({ "project": p })).unwrap();
    assert!(!f.obj(&p).has(TASK));
    assert!(f.refs(&p, "editor").is_empty() && f.refs(&p, "assignees").is_empty());
    assert!(f.refs("ann", "taskEdits").is_empty());
}

#[test]
fn a_cancelled_project_keeps_its_plan_and_one_on_hold_does_not() {
    let f = Fake::new();
    let (p, s1) = built(&f);
    let add = |f: &Fake, name: &str| {
        op(
            f,
            "addStep",
            json!({ "project": p, "name": name, "start": "2026-12-06", "finish": "2026-12-07" }),
        )
    };
    op(&f, "holdProject", json!({ "project": p })).unwrap();
    let s2 = add(&f, "On hold").unwrap()["step"]
        .as_str()
        .unwrap()
        .to_string();
    op(
        &f,
        "addDependency",
        json!({ "predecessor": s1, "successor": s2 }),
    )
    .unwrap();
    op(&f, "cancelProject", json!({ "project": p })).unwrap();
    let e = add(&f, "Cancelled").unwrap_err();
    assert_eq!(error_id(&e), "projects.state_conflict");
    let steps = f.refs(&p, "steps");
    assert_eq!(steps.len(), 2);
    // nor is a step removed
    let e = op(&f, "removeStep", json!({ "id": s2 })).unwrap_err();
    assert_eq!(error_id(&e), "projects.state_conflict");
    assert_eq!(f.refs(&p, "steps").len(), 2);
    // nor moved out: the state answers before the step's dependencies do
    let (q, _) = built(&f);
    let e = op(&f, "moveStep", json!({ "step": s2, "project": q })).unwrap_err();
    assert_eq!(error_id(&e), "projects.state_conflict");
}

#[test]
fn an_administrators_agent_with_nothing_to_take_off_answers_as_its_person() {
    // asked through `may` with `write` on the project, as the module does not read its account
    let f = Fake::new();
    let (p, _) = built(&f);
    invited_agent_with_admin(&f, "abot", None);
    f.state.borrow_mut().park.insert("abot".into());
    for name in ["resumeProject", "reopenProject"] {
        let out = op(&f, name, json!({ "project": p })).unwrap();
        assert_eq!(out["changed"], json!(false), "{name}");
    }
    // without `write` on the project (a manager's agent): refused
    f.state.borrow_mut().read_only.insert(p.clone());
    for name in ["resumeProject", "reopenProject"] {
        let e = op(&f, name, json!({ "project": p })).unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{name}");
    }
}

#[test]
fn an_invited_agent_in_the_park_room_holds_resumes_and_reopens_a_project() {
    // the agent's account lies where the module's accounts do not read it; its copied assignments
    // give it the rights of the inviting manager
    let f = Fake::new();
    let (p, _) = built(&f);
    f.put("bot", obj("base:AgentAccount", "room-root", json!({})));
    op(&f, "handOverProject", json!({ "project": p, "to": "bot" })).unwrap();
    f.state.borrow_mut().park.insert("bot".into());
    f.state.borrow_mut().caller_as = Some("bot".into());
    op(&f, "holdProject", json!({ "project": p })).unwrap();
    assert!(f.obj(&p).has(ON_HOLD));
    assert!(
        f.refs(&p, "heldBy").is_empty(),
        "not linked: the module does not read the account"
    );
    op(&f, "resumeProject", json!({ "project": p })).unwrap();
    assert!(!f.obj(&p).has(ON_HOLD));
    // archiving it the kernel refuses for such an agent (`grant.reserved`: the block is an
    // assignment the module makes for it), which the stand-in does not model
}

#[test]
fn a_finding_with_a_deadline_and_every_end_linked_is_taken_off() {
    let f = Fake::new();
    let (p, _) = closable(&f);
    finding_on(
        &f,
        &p,
        "open",
        "- [removal] An earlier build had begun to remove this project.",
    );
    f.put("other", obj(TASK, "room-root", json!({})));
    for (r, to) in [
        ("tasks:Task.editor", "ann"),
        ("tasks:Task.assignees", "lee"),
        ("tasks:Task.escalateTo", "lee"),
        ("tasks:Task.series", "other"),
        ("tasks:Task.current", "other"),
        ("tasks:Task.concerns", "other"),
    ] {
        f.link(r, &p, to);
    }
    // another task under the finding, in a series of it, its current occurrence
    f.link("tasks:Task.parent", "other", &p);
    f.state
        .borrow_mut()
        .objects
        .get_mut(&p)
        .unwrap()
        .types
        .push((DEADLINE.into(), false));
    f.set(&p, DEADLINE, "due", json!("2026-12-31T12:00:00Z"));
    f.admin();
    dispatch(&f.caller(), "settleFinding", &json!({ "project": p })).unwrap();
    assert!(!f.obj(&p).has(TASK) && !f.obj(&p).has(DEADLINE));
    for end in repair_task_ends() {
        assert!(f.refs(&p, end).is_empty(), "{end}");
    }
}

#[test]
fn an_operation_gets_only_the_carriers_it_declares() {
    let f = Fake::new();
    RUNNING.with(|r| r.borrow_mut().push("holdProject".into()));
    let caller = f.caller();
    let e = caller.clerk().err().unwrap();
    assert_eq!(error_id(&e), "module.impersonate_denied");
    assert!(caller.system().is_err());
    RUNNING.with(|r| r.borrow_mut().pop());
    assert_eq!(declared_carriers("cancelProject"), vec!["clerk"]);
    assert_eq!(declared_carriers("guardState"), vec!["system", "clerk"]);
}

fn room_obj(parent: &str) -> Obj {
    Obj {
        room: parent.into(),
        types: vec![("base:Room".into(), false)],
        ..Default::default()
    }
}

impl Fake {
    /// Runs the order set with `State::meanwhile` once `id` was read.
    fn meanwhile(&self, id: &str) {
        let due = {
            let st = self.state.borrow();
            matches!(&st.meanwhile, Some((x, _)) if x == id)
                && (!st.meanwhile_held || st.held.contains(id))
        };
        if due {
            let (_, f) = self.state.borrow_mut().meanwhile.take().unwrap();
            self.as_other(f);
        }
    }

    /// Runs `f` as another request: what it holds is its own, and the running request's holds
    /// stop it.
    fn as_other(&self, f: Meanwhile) {
        let held = {
            let mut st = self.state.borrow_mut();
            let held = std::mem::take(&mut st.held);
            st.foreign = held.clone();
            held
        };
        f(self);
        let mut st = self.state.borrow_mut();
        st.foreign.clear();
        st.held = held;
    }

    /// The end of a request: its holds go.
    fn commit(&self) {
        FAKE.with(|f| f.set(self as *const Fake));
        self.state.borrow_mut().held.clear();
    }

    /// The module rooms: `projects` below the root, `archive` and `attached` below it.
    fn new() -> Self {
        let f = Fake {
            state: RefCell::new(State::default()),
        };
        f.put("room-projects", room_obj("room-root"));
        f.room("room-archive", "room-projects");
        f.room("room-attached", "room-projects");
        f.room("room-roles", "room-projects");
        f.room("room-folders", "room-projects");
        f.put("me", obj("base:PersonAccount", "room-root", json!({})));
        f.state.borrow_mut().hooks = true;
        f
    }

    /// The caller (`me`) holds `projects:admin`.
    fn admin(&self) {
        let a = format!("asg-admin-{}", self.state.borrow().objects.len());
        self.put(
            &a,
            obj(
                "base:Assignment",
                "room-projects",
                json!({ "profile": "projects:admin" }),
            ),
        );
        self.link("base:Assignment.holder", &a, "me");
    }

    /// `member` belongs to `group`.
    fn member_of(&self, member: &str, group: &str) {
        let m = format!("mem-{group}-{member}");
        let room = self.obj(group).room;
        self.put(&m, obj("base:GroupMembership", &room, json!({})));
        self.link("base:GroupMembership.group", &m, group);
        self.link("base:GroupMembership.member", &m, member);
    }

    /// The members of a group.
    fn members(&self, group: &str) -> Vec<String> {
        self.refs(group, "memberships")
            .iter()
            .flat_map(|m| self.refs(m, "member"))
            .collect()
    }

    /// The group of `role` of `owner`: for `members`, `manager`, `participants` and `lead` the
    /// seat group of that name at the owner's room, otherwise the group named
    /// `projects:<owner>:<role>` (the module's group `archived`), if any.
    fn find(&self, owner: &str, role: &str) -> Option<String> {
        if let Some(seat) = seat_of_role(role)
            && self.exists(owner)
            && let Some(room) = self.refs(owner, "room").first().cloned()
        {
            return self.seat_group(&room, seat);
        }
        let name = json!(format!("projects:{owner}:{role}"));
        let st = self.state.borrow();
        st.objects
            .iter()
            .find(|(_, o)| {
                o.has("base:Group")
                    && o.attrs.get("base:Group").and_then(|a| a.get("name")) == Some(&name)
            })
            .map(|(id, _)| id.clone())
    }

    /// The assignments of a holder as (profile, room).
    fn assignments(&self, holder: &str) -> Vec<(String, String)> {
        self.refs(holder, "assignments")
            .iter()
            .map(|a| {
                let o = self.obj(a);
                (
                    o.attrs["base:Assignment"]["profile"]
                        .as_str()
                        .unwrap()
                        .to_string(),
                    o.room,
                )
            })
            .collect()
    }

    /// The kind of a room (`base:Room.kind`), if any.
    fn room_kind(&self, room: &str) -> Option<String> {
        if !self.exists(room) {
            return None;
        }
        self.obj(room)
            .attrs
            .get("base:Room")
            .and_then(|a| a.get("kind"))
            .and_then(Value::as_str)
            .map(String::from)
    }

    /// The seat group of `seat` at `room`, if the kernel made it.
    fn seat_group(&self, room: &str, seat: &str) -> Option<String> {
        let name = json!(format!("seat:{room}:{seat}"));
        let st = self.state.borrow();
        st.objects
            .iter()
            .find(|(_, o)| {
                o.has("base:Group")
                    && o.room == room
                    && o.attrs.get("base:Group").and_then(|a| a.get("name")) == Some(&name)
            })
            .map(|(id, _)| id.clone())
    }

    /// The direct holders of `seat` at `room`, in the order they were seated.
    fn seat_holders_of(&self, room: &str, seat: &str) -> Vec<String> {
        match self.seat_group(room, seat) {
            Some(g) => self
                .refs(&g, "memberships")
                .iter()
                .filter(|m| self.exists(m))
                .flat_map(|m| self.refs(m, "member"))
                .collect(),
            None => vec![],
        }
    }

    /// The seats `carrier` holds directly (`seats-of`; the stand-in names no seat held through a
    /// group): every seat group with a live membership of it.
    fn seats_of_json(&self, carrier: &str) -> Value {
        let groups: Vec<(String, String)> = {
            let st = self.state.borrow();
            st.objects
                .iter()
                .filter(|(_, o)| o.has("base:Group"))
                .filter_map(|(id, o)| {
                    let name = o.attrs.get("base:Group")?.get("name")?.as_str()?;
                    name.starts_with("seat:")
                        .then(|| (id.clone(), name.to_string()))
                })
                .collect()
        };
        let mut seats = vec![];
        for (g, name) in groups {
            if !self.exists(&g) {
                continue;
            }
            let Some((room, seat)) = name["seat:".len()..].rsplit_once(':') else {
                continue;
            };
            let holds = self
                .refs(&g, "memberships")
                .iter()
                .filter(|m| self.exists(m))
                .any(|m| self.refs(m, "member").iter().any(|x| x == carrier));
            if holds {
                seats.push(json!({ "room": room, "seat": seat,
                    "kind": self.room_kind(room) }));
            }
        }
        json!({ "seats": seats })
    }

    /// The seats of the room's kind, with their holders (`seat-holders`).
    fn seats_json(&self, room: &str) -> Value {
        let Some(kind) = self.room_kind(room) else {
            return json!({ "seats": [] });
        };
        let seats: Vec<Value> = SEATS
            .iter()
            .filter(|(k, _, _)| *k == kind)
            .map(|(_, seat, _)| {
                let holders: Vec<Value> = self
                    .seat_holders_of(room, seat)
                    .iter()
                    .map(|h| {
                        let t = if self.obj(h).has("base:Group") {
                            "group"
                        } else {
                            "account"
                        };
                        json!({ "id": h, "type": t })
                    })
                    .collect();
                json!({ "name": seat, "holders": holders })
            })
            .collect();
        json!({ "seats": seats })
    }

    /// Seats `holder` on `seat` at `room`, as the kernel: the seat group in the room with an
    /// assignment of each of the seat's profiles there, made with the first seating, and a
    /// membership of the holder; seating again changes nothing.
    fn seat(&self, room: &str, seat: &str, holder: &str) -> Result<(), String> {
        let kind = self.room_kind(room);
        let Some((_, _, profiles)) = SEATS
            .iter()
            .find(|(k, s, _)| Some(*k) == kind.as_deref() && *s == seat)
        else {
            return Err(kernel_error(
                "seat.unknown",
                json!({ "room": room, "seat": seat }),
            ));
        };
        let carrier = self.exists(holder)
            && !self.state.borrow().park.contains(holder)
            && self.obj(holder).types.iter().any(|(t, _)| {
                t == "base:Group" || (t.starts_with("base:") && t.ends_with("Account"))
            });
        if !carrier {
            return Err(kernel_error(
                "seat.holder_invalid",
                json!({ "holder": holder, "reason": "carrier" }),
            ));
        }
        if self
            .obj(holder)
            .attrs
            .get("base:Group")
            .is_some_and(|a| a.get("seat").is_some())
        {
            return Err(kernel_error(
                "seat.holder_invalid",
                json!({ "holder": holder, "reason": "seat" }),
            ));
        }
        let group = match self.seat_group(room, seat) {
            Some(g) => g,
            None => {
                let g = format!("seat-{room}-{seat}");
                self.put(
                    &g,
                    obj(
                        "base:Group",
                        room,
                        json!({ "name": format!("seat:{room}:{seat}"), "seat": format!("{}/{seat}", kind.clone().unwrap_or_default()) }),
                    ),
                );
                for p in profiles.iter() {
                    let a = format!("asg-{g}-{p}");
                    self.put(&a, obj("base:Assignment", room, json!({ "profile": p })));
                    self.link("base:Assignment.holder", &a, &g);
                }
                g
            }
        };
        if !self.seat_holders_of(room, seat).iter().any(|h| h == holder) {
            self.member_of(holder, &group);
        }
        self.refresh_derived(room);
        Ok(())
    }

    /// As the kernel from 0.13.0-beta.6 on (`refuse_deactivated`): a deactivated account that does
    /// not hold the seat yet is refused; seating it again changes nothing.
    fn refuse_deactivated(&self, room: &str, seat: &str, holder: &str) -> Result<(), String> {
        let off = self.exists(holder)
            && self
                .obj(holder)
                .attrs
                .get("base:Account")
                .is_some_and(|a| a.get("deactivated") == Some(&json!(true)));
        if self.state.borrow().refuse_deactivated
            && off
            && !self.seat_holders_of(room, seat).iter().any(|h| h == holder)
        {
            return Err(kernel_error(
                "seat.holder_invalid",
                json!({ "holder": holder, "reason": "deactivated" }),
            ));
        }
        Ok(())
    }

    /// Takes `holder` off `seat` at `room` (`seat.not_holder` otherwise).
    fn unseat(&self, room: &str, seat: &str, holder: &str) -> Result<(), String> {
        let group = self.seat_group(room, seat);
        let membership = group.as_ref().and_then(|g| {
            self.refs(g, "memberships")
                .into_iter()
                .find(|m| self.exists(m) && self.refs(m, "member").iter().any(|x| x == holder))
        });
        let Some(m) = membership else {
            return Err(kernel_error(
                "seat.not_holder",
                json!({ "room": room, "seat": seat, "holder": holder }),
            ));
        };
        self.delete(&m);
        self.refresh_derived(room);
        Ok(())
    }

    /// The references the kernel derives from the seats of `room` at the object the room serves
    /// (`@seat`): a project's `projectManager` and `projectMembers`, a step's `stepLead`. A frozen
    /// object keeps its value.
    fn refresh_derived(&self, room: &str) {
        let served: Vec<(String, &str, &str, &str)> = self
            .refs(room, "roomProject")
            .into_iter()
            .flat_map(|p| {
                [
                    (
                        p.clone(),
                        "projects:Project.projectManager",
                        "projectManager",
                        "manager",
                    ),
                    (
                        p,
                        "projects:Project.projectMembers",
                        "projectMembers",
                        "members",
                    ),
                ]
            })
            .chain(
                self.refs(room, "roomStep")
                    .into_iter()
                    .map(|s| (s, "projects:Step.stepLead", "stepLead", "lead")),
            )
            .collect();
        for (id, reference, end, seat) in served {
            if !self.exists(&id) || self.obj(&id).frozen {
                continue;
            }
            let want = self.seat_holders_of(room, seat);
            for old in self.refs(&id, end) {
                if !want.contains(&old) {
                    self.unlink(&id, end, &old);
                }
            }
            let have = self.refs(&id, end);
            for w in want {
                if !have.contains(&w) {
                    self.link(reference, &id, &w);
                }
            }
        }
    }

    fn put(&self, id: &str, o: Obj) {
        if LEVEL.with(|l| *l.borrow() > 0) {
            MADE.with(|m| m.borrow_mut().insert(id.to_string()));
        }
        self.state.borrow_mut().objects.insert(id.into(), o);
    }

    /// The groups `account` belongs to, also through groups, the account itself first.
    fn carriers(&self, account: &str) -> Vec<String> {
        let mut out = vec![account.to_string()];
        let mut i = 0;
        while i < out.len() {
            let c = out[i].clone();
            if self.exists(&c) {
                for m in self.refs(&c, "groupMemberships") {
                    if !self.exists(&m) {
                        continue;
                    }
                    for g in self.refs(&m, "group") {
                        if !out.contains(&g) {
                            out.push(g);
                        }
                    }
                }
            }
            i += 1;
        }
        out
    }

    /// A room and every room above it, up to the root.
    fn rooms_above(&self, room: &str) -> Vec<String> {
        let mut out = vec![];
        let mut next = Some(room.to_string());
        while let Some(r) = next {
            if out.contains(&r) || !self.exists(&r) {
                break;
            }
            next = self.refs(&r, "parent").first().cloned();
            out.push(r);
        }
        if !out.contains(&"room-root".to_string()) {
            out.push("room-root".into());
        }
        out
    }

    /// Whether one of `carriers` holds `profile` without a mask at one of `rooms`; through a group
    /// as well, since `carriers` holds the groups.
    fn holds_profile_at(&self, carriers: &[String], profile: &str, rooms: &[String]) -> bool {
        carriers.iter().filter(|c| self.exists(c)).any(|c| {
            self.refs(c, "assignments").iter().any(|a| {
                self.exists(a) && rooms.contains(&self.obj(a).room) && {
                    self.obj(a).attrs.get("base:Assignment").is_some_and(|v| {
                        v.get("profile") == Some(&json!(profile))
                            && v.get("mask")
                                .and_then(Value::as_str)
                                .is_none_or(str::is_empty)
                    })
                }
            })
        })
    }

    /// The project an object of the module belongs to: itself, or the whole it is a part of
    /// (a step, party or folder of the project, an entry of a folder, a dependency of a step).
    fn project_of(&self, id: &str) -> Option<String> {
        let o = self.obj(id);
        let up = |end: &str| self.refs(id, end).first().cloned();
        if o.has(PROJECT) {
            Some(id.to_string())
        } else if o.has(STEP) {
            up("stepProject")
        } else if o.has(PARTY) {
            up("partyProject")
        } else if o.has(AREA) {
            up("areaProject")
        } else if o.has(AREA_ACCESS) {
            up("accessArea").and_then(|f| self.project_of(&f))
        } else if o.has(PROJECT_FOLDER) {
            up("project")
        } else if o.has(FOLDER) || o.has(folders::BASE_FOLDER) {
            up("parent").and_then(|f| self.project_of(&f))
        } else if o.has(DEPENDENCY) {
            up("successor").and_then(|x| self.project_of(&x))
        } else {
            None
        }
    }

    /// Whether `account` holds, through its profiles, the rights projects:manager and
    /// projects:admin share at `project`: the manager through the group `manager` (in a project
    /// built by hand, without that group, the caller `me` stands for its manager), an
    /// administrator by an unmasked assignment at the project's room or a room above it.
    fn manages_or_administers(&self, account: &str, project: &str) -> bool {
        let carriers = self.carriers(account);
        let manages = match self.find(project, "manager") {
            Some(g) => carriers.contains(&g),
            None => account == "me",
        };
        let room = self.refs(project, "room").first().cloned();
        let rooms = match room {
            Some(r) => self.rooms_above(&r),
            None => self.rooms_above("room-projects"),
        };
        // as the kernel: the profile `projects:manager` assigned directly at the project room
        // gives its rights without the seat
        let direct = self.refs(project, "room").first().is_some_and(|r| {
            self.holds_profile_at(&carriers, "projects:manager", std::slice::from_ref(r))
        });
        manages || direct || self.holds_profile_at(&carriers, access::PROFILE_ADMIN, &rooms)
    }

    /// The rights the profiles of `module.ts` give people for what the five operations that act
    /// as a carrier ask the caller with `may`: `freeze` on a project and, as the kernel passes every
    /// right on the whole to its parts, on its parts (projects:manager, projects:admin; the block
    /// of an archived project does not name it), `delete` on a step or folder (the same profiles;
    /// the block stops it for everyone taking part) and `create@projects:RoleKind` in
    /// `projects/roles` (projects:admin assigned there or above). `None` for every other art: the
    /// stand-in answers it from its sets of refused objects. Not modelled: the fixed rooms of a
    /// profile through `profileRooms` (a runtime check).
    fn profile_may(&self, account: &str, id: &str, art: &str) -> Option<bool> {
        let (kind, ty) = match art.split_once('@') {
            Some((k, t)) => (k, Some(t)),
            None => (art, None),
        };
        let o = self.obj(id);
        let carriers = self.carriers(account);
        let blocked = |project: &str| {
            let rooms: Vec<String> = self.refs(project, "room");
            carriers.iter().filter(|c| self.exists(c)).any(|c| {
                self.assignments(c)
                    .iter()
                    .any(|(prof, r)| prof == "projects:archived" && rooms.contains(r))
            })
        };
        match kind {
            "create" if ty == Some(ROLE_KIND) && id == "room-roles" => Some(
                self.state.borrow().tenant_admin
                    || self.holds_profile_at(
                        &carriers,
                        access::PROFILE_ADMIN,
                        &self.rooms_above(id),
                    ),
            ),
            "freeze" => {
                let project = self.project_of(id)?;
                let base_admin = self.state.borrow().may_freeze;
                let types_ok = base_admin || !o.has(PROJECT) || people_freeze(&o);
                let open = std::iter::once(id.to_string())
                    .chain(self.parts_of(id))
                    .any(|x| self.obj(&x).has(NEEDS_REPAIR));
                Some(
                    (base_admin || self.manages_or_administers(account, &project))
                        && types_ok
                        && !open,
                )
            }
            "delete" if ty.is_none_or(|t| t == STEP || t == AREA || t == FOLDER) => {
                if !o.has(STEP) && !o.has(AREA) && !o.has(FOLDER) {
                    return None;
                }
                let project = self.project_of(id)?;
                let refused = {
                    let st = self.state.borrow();
                    st.read_only.contains(id) || st.no_delete.contains(id)
                };
                Some(
                    self.manages_or_administers(account, &project)
                        && !blocked(&project)
                        && !refused,
                )
            }
            _ => None,
        }
    }

    /// A room below `parent`, with its parent link.
    fn room(&self, id: &str, parent: &str) {
        self.put(id, room_obj(parent));
        self.link("base:Room.parent", id, parent);
    }

    fn caller(&self) -> Handle<'_> {
        FAKE.with(|f| f.set(self as *const Fake));
        Handle {
            fake: self,
            carrier: false,
            clerk: false,
            made: Default::default(),
            protected: RefCell::new(Some(self.state.borrow().protected.clone())),
        }
    }

    fn obj(&self, id: &str) -> Obj {
        self.state
            .borrow()
            .objects
            .get(id)
            .cloned()
            .unwrap_or_else(|| panic!("no object {id}"))
    }

    fn exists(&self, id: &str) -> bool {
        self.state.borrow().objects.contains_key(id)
    }

    fn attr(&self, id: &str, t: &str, k: &str) -> Value {
        self.obj(id)
            .attrs
            .get(t)
            .and_then(|a| a.get(k))
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn set(&self, id: &str, t: &str, k: &str, v: Value) {
        self.state
            .borrow_mut()
            .objects
            .get_mut(id)
            .unwrap()
            .attrs
            .entry(t.into())
            .or_default()
            .insert(k.into(), v);
    }

    fn refs(&self, id: &str, end: &str) -> Vec<String> {
        self.obj(id).refs.get(end).cloned().unwrap_or_default()
    }

    fn link(&self, reference_name: &str, from: &str, to: &str) {
        let (fe, te, part) = reference(reference_name);
        let mut s = self.state.borrow_mut();
        s.objects
            .get_mut(from)
            .unwrap_or_else(|| panic!("no object {from}"))
            .refs
            .entry(fe.into())
            .or_default()
            .push(to.into());
        let t = s
            .objects
            .get_mut(to)
            .unwrap_or_else(|| panic!("no object {to}"));
        t.refs.entry(te.into()).or_default().push(from.into());
        if part {
            t.parts.insert(te.into());
        }
    }

    /// Ends the link at end `end` of `id` to `target`, at both ends (the target's end is found by
    /// looking for `id` in its ends).
    fn unlink(&self, id: &str, end: &str, target: &str) {
        let mut s = self.state.borrow_mut();
        let v = s
            .objects
            .get_mut(id)
            .unwrap()
            .refs
            .get_mut(end)
            .unwrap_or_else(|| panic!("{id} has no end {end}"));
        assert!(
            v.iter().any(|x| x == target),
            "no link from {id} at {end} to {target}"
        );
        v.retain(|x| x != target);
        let back = target_end(&s.objects[id], end);
        let t = s.objects.get_mut(target).unwrap();
        match back {
            Some(te) => {
                if let Some(refs) = t.refs.get_mut(te) {
                    refs.retain(|x| x != id);
                }
            }
            None => {
                for refs in t.refs.values_mut() {
                    refs.retain(|x| x != id);
                }
            }
        }
    }

    /// Hangs a room below another parent, with its parent link.
    /// Whether the room lies in `projects` or below it.
    fn under_projects(&self, room: &str) -> bool {
        let mut r = room.to_string();
        for _ in 0..32 {
            if r == "room-projects" {
                return true;
            }
            if !self.exists(&r) {
                return false;
            }
            r = self.obj(&r).room;
            if r.is_empty() {
                return false;
            }
        }
        false
    }

    /// Whether the module's account reaches the object: it lies in a room of `projects` of its
    /// own. The profile of `system` holds its rights on NeedsRepair there only.
    fn system_reaches_in(&self, set: &BTreeSet<String>, id: &str) -> bool {
        self.obj(id)
            .placements()
            .iter()
            .any(|r| self.under_projects(r) && self.protecting_in(set, r).is_none())
    }

    /// As the kernel's end of an order (`freeze_marked`): each object marked to freeze freezes with
    /// its parts on the end state. Work still to do (`@noFreeze`, here `NeedsRepair`) at the object
    /// or a part refuses it (`object.no_freeze`), and so does a part write-protected under
    /// `start`, the protection as the order's own context read it when it began
    /// (`room.protected`, art `freeze`): a protection a handle lifted within the order does not
    /// count for the parts.
    fn freeze_marked(&self, marks: &[String], start: &BTreeSet<String>) -> Result<(), String> {
        let mut all: Vec<String> = vec![];
        for id in marks {
            if !self.exists(id) {
                continue;
            }
            let parts: Vec<String> = std::iter::once(id.clone())
                .chain(self.parts_of(id))
                .collect();
            if let Some(x) = parts.iter().find(|x| self.obj(x).has(NEEDS_REPAIR)) {
                return Err(kernel_error(
                    "object.no_freeze",
                    json!({ "type": NEEDS_REPAIR, "id": x, "whole": id }),
                ));
            }
            for x in parts.iter().skip(1) {
                if let Some(r) = self.write_protected_in(start, x) {
                    return Err(kernel_error(
                        "room.protected",
                        json!({ "room": r, "art": "freeze" }),
                    ));
                }
            }
            all.extend(parts);
        }
        let mut st = self.state.borrow_mut();
        for x in all {
            st.objects.get_mut(&x).unwrap().frozen = true;
        }
        Ok(())
    }

    /// The nearest room of `set` (the protected rooms as a handle sees them) on the path of
    /// `room` (the room itself first), if any.
    fn protecting_in(&self, set: &BTreeSet<String>, room: &str) -> Option<String> {
        let mut r = room.to_string();
        for _ in 0..32 {
            if set.contains(&r) {
                return Some(r);
            }
            if !self.exists(&r) {
                return None;
            }
            r = self.obj(&r).room;
            if r.is_empty() {
                return None;
            }
        }
        None
    }

    /// The protected room that keeps every placement of `id` from writing, if every one lies in
    /// a protected area (`None` for an unknown object or one with a placement outside).
    fn write_protected_in(&self, set: &BTreeSet<String>, id: &str) -> Option<String> {
        if !self.exists(id) {
            return None;
        }
        let mut first = None;
        for r in self.obj(id).placements() {
            let p = self.protecting_in(set, &r)?;
            first.get_or_insert(p);
        }
        first
    }

    /// Whether `room` is a module room or lies below one (`projects` and the rooms of its tree):
    /// where the module's carriers hold `protect`.
    fn under_module(&self, room: &str) -> bool {
        let mut r = room.to_string();
        for _ in 0..32 {
            if r.starts_with("room-")
                && [
                    "room-projects",
                    "room-archive",
                    "room-attached",
                    "room-roles",
                    "room-folders",
                ]
                .contains(&r.as_str())
            {
                return true;
            }
            if !self.exists(&r) {
                return false;
            }
            r = self.obj(&r).room;
            if r.is_empty() {
                return false;
            }
        }
        false
    }

    /// Marks an account deactivated or active again, as the kernel keeps it: in `base:Account`.
    /// A run of the queue taking `NeedsRepair` off `id` where `needs_repair_taken_off` says so.
    fn queue_takes_off(&self, id: &str) {
        let mut st = self.state.borrow_mut();
        if st.needs_repair_taken_off.remove(id) {
            let o = st.objects.get_mut(id).unwrap();
            o.types.retain(|(t, _)| t != NEEDS_REPAIR);
            o.attrs.remove(NEEDS_REPAIR);
        }
    }

    fn set_deactivated(&self, id: &str, on: bool) {
        self.state
            .borrow_mut()
            .objects
            .get_mut(id)
            .unwrap()
            .attrs
            .insert(
                "base:Account".into(),
                json!({ "deactivated": on }).as_object().unwrap().clone(),
            );
    }

    fn rehang(&self, room: &str, parent: &str) {
        let old = self.obj(room).room;
        if self.refs(room, "parent").contains(&old) {
            self.unlink(room, "parent", &old);
        }
        self.state.borrow_mut().objects.get_mut(room).unwrap().room = parent.into();
        self.link("base:Room.parent", room, parent);
    }

    /// Every room the object lies in, through its wholes as well.
    fn placed(&self, id: &str) -> Vec<String> {
        self.state.borrow().all_rooms(id, WHOLE_DEPTH)
    }

    /// Ends an own placement the way the kernel does: only an own one; one the object has solely
    /// through its whole is `placement.owned`, and the last room is never left.
    fn end_placement(&self, id: &str, room: &str) -> Result<(), String> {
        let mut st = self.state.borrow_mut();
        let own = st
            .objects
            .get(id)
            .ok_or_else(|| not_found(id))?
            .placements();
        if !own.iter().any(|r| r == room) {
            let id_err = if st.whole_rooms(id, WHOLE_DEPTH).iter().any(|r| r == room) {
                "placement.owned"
            } else {
                "object.not_in_room"
            };
            return Err(kernel_error(id_err, json!({ "id": id, "room": room })));
        }
        let mut after = st.objects[id].clone();
        after.drop_own(room);
        let still = !after.placements().is_empty() || !st.whole_rooms(id, WHOLE_DEPTH).is_empty();
        if !still {
            return Err(kernel_error("object.last_room", json!({ "id": id })));
        }
        st.objects.get_mut(id).unwrap().drop_own(room);
        Ok(())
    }

    fn place(&self, id: &str, room: &str) {
        let mut s = self.state.borrow_mut();
        let o = s.objects.get_mut(id).unwrap();
        if !o.placements().iter().any(|r| r == room) {
            o.more.push(room.into());
        }
    }

    /// The object's parts, at every level below it.
    fn parts_of(&self, id: &str) -> Vec<String> {
        let o = self.obj(id);
        let mut out = vec![];
        for end in &o.parts {
            for p in o.refs.get(end).cloned().unwrap_or_default() {
                if self.exists(&p) {
                    out.extend(self.parts_of(&p));
                    out.push(p);
                }
            }
        }
        out
    }

    /// As the kernel: a frozen object refuses writing its data, and deleting it or a whole with a
    /// frozen part. What a frozen object points to is no longer kept by it (references held by
    /// frozen objects do not count).
    fn refuse_frozen_delete(&self, id: &str) -> Result<(), String> {
        let frozen = |x: &str| -> Result<(), String> {
            if self.exists(x) && self.obj(x).frozen {
                return Err(kernel_error("object.frozen", json!({ "id": x })));
            }
            Ok(())
        };
        frozen(id)?;
        for p in self.parts_of(id) {
            frozen(&p)?;
        }
        Ok(())
    }

    /// A link or unlink between `id` (at its end `end`) and `other`, refused where a frozen object
    /// holds the link as its data: the holder of a reference, and for a part both ends.
    fn refuse_frozen_link(&self, id: &str, end: &str, other: &str) -> Result<(), String> {
        let (o, t) = (self.obj(id), self.obj(other));
        // (holder, whole of a part or nobody): `id` holds the end, or `other` does
        let (holder, whole) = match target_end(&o, end) {
            Some(te) => (id, t.parts.contains(te).then_some(other)),
            None => (other, o.parts.contains(end).then_some(id)),
        };
        for x in std::iter::once(holder).chain(whole) {
            if self.obj(x).frozen {
                return Err(kernel_error("object.frozen", json!({ "id": x })));
            }
        }
        Ok(())
    }

    fn delete(&self, id: &str) {
        let Some(o) = self.state.borrow().objects.get(id).cloned() else {
            return;
        };
        // deleting a group or an account ends its memberships and assignments
        for end in ["memberships", "groupMemberships", "assignments"] {
            for x in o.refs.get(end).cloned().unwrap_or_default() {
                self.delete(&x);
            }
        }
        for end in &o.parts {
            for p in o.refs.get(end).cloned().unwrap_or_default() {
                self.delete(&p);
            }
        }
        // deleting a room ends its seats: the seat groups lying in it go with it
        if o.is_room() {
            let seats: Vec<String> = self
                .state
                .borrow()
                .objects
                .iter()
                .filter(|(_, g)| {
                    g.room == id
                        && g.attrs
                            .get("base:Group")
                            .is_some_and(|a| a.get("seat").is_some())
                })
                .map(|(k, _)| k.clone())
                .collect();
            for g in seats {
                self.delete(&g);
            }
        }
        let mut s = self.state.borrow_mut();
        // only within an order: a test's setup deletes outside of one, and leaves nothing behind
        let in_order = LEVEL.with(|l| *l.borrow() > 0);
        if in_order && !MADE.with(|m| m.borrow().contains(id)) {
            let rooms = if o.is_room() {
                vec![o.room.clone()]
            } else {
                s.all_rooms(id, WHOLE_DEPTH)
            };
            GONE.with(|g| g.borrow_mut().insert(id.to_string(), (o.clone(), rooms)));
        }
        s.objects.remove(id);
        s.cascade += 1;
        // the deleted holder no longer keeps anything; its live holders do, at their data ends
        if in_order {
            DELETED.with(|d| d.borrow_mut().insert(id.to_string()));
        }
        PENDING.with(|p| p.borrow_mut().retain(|(h, ..)| h != id));
        let blockers = live_holders(&s.objects, &BTreeSet::from([id.to_string()]));
        PENDING.with(|p| p.borrow_mut().extend(blockers));
        for other in s.objects.values_mut() {
            for v in other.refs.values_mut() {
                v.retain(|x| x != id);
            }
        }
    }

    /// A project `p` with its room `room-p` below `projects` and its read room `att-p` below
    /// `projects/attached`, and steps (name, start, finish, status), each with its room `room-<id>`
    /// below the project room and its read room `att-<id>` below the project's read room.
    fn project(&self, steps: &[(&str, &str, &str, &str)]) {
        self.project_named("p", "active");
        for (id, start, finish, status) in steps {
            self.step(id, "p", start, finish, status);
        }
    }

    fn project_named(&self, id: &str, status: &str) {
        let (room, read) = (format!("room-{id}"), format!("att-{id}"));
        self.room(&room, "room-projects");
        self.room(&read, "room-attached");
        self.put(
            id,
            obj(PROJECT, &room, json!({ "name": id, "status": status })),
        );
        self.link("projects:Project.room", id, &room);
        self.link("projects:Project.attachedRoom", id, &read);
        self.set(&room, "base:Room", "kind", json!("projects:project"));
        self.set(&read, "base:Room", "kind", json!("projects:attached"));
    }

    /// Links `item`'s `concerns` to `target`; that places nothing.
    fn concern(&self, item: &str, target: &str) {
        let reference = if self.obj(item).has(TASK) {
            "tasks:Task.concerns"
        } else {
            "dms:Document.concerns"
        };
        self.link(reference, item, target);
    }

    /// The object's own placements and those of rules, as (room, origin).
    fn origins(&self, id: &str) -> Vec<(String, &'static str)> {
        let o = self.obj(id);
        o.placements()
            .into_iter()
            .map(|r| (r, "own"))
            .chain(o.rule.into_iter().map(|r| (r, "rule")))
            .collect()
    }

    fn step(&self, id: &str, project: &str, start: &str, finish: &str, status: &str) {
        let (room, read) = (format!("room-{id}"), format!("att-{id}"));
        let (project_room, project_read) = (format!("room-{project}"), format!("att-{project}"));
        self.room(&room, &project_room);
        self.room(&read, &project_read);
        self.put(
            id,
            obj(
                STEP,
                &project_room,
                json!({ "name": id, "start": start, "finish": finish, "status": status }),
            ),
        );
        self.link("projects:Step.stepProject", id, project);
        self.link("projects:Step.room", id, &room);
        self.link("projects:Step.attachedRoom", id, &read);
        self.set(&room, "base:Room", "kind", json!("projects:step"));
        self.set(&read, "base:Room", "kind", json!("projects:stepAttached"));
    }

    fn dependency(&self, id: &str, pred: &str, succ: &str, lag: i64) {
        self.put(
            id,
            obj(
                DEPENDENCY,
                "room-p",
                json!({ "kind": "finish_start", "lag": lag }),
            ),
        );
        self.link("projects:Dependency.successor", id, succ);
        self.link("projects:Dependency.predecessor", id, pred);
    }

    fn orders(&self) -> Vec<(bool, Value)> {
        self.state.borrow().log.clone()
    }

    /// Who wrote the orders an operation sent itself, outside hooks: `caller`, `system` or
    /// `clerk`, each with its operations (`op` of each).
    fn own_writes(&self) -> Vec<(&'static str, Vec<String>)> {
        self.state
            .borrow()
            .writes
            .iter()
            .filter(|(_, d, _)| *d == 0)
            .map(|(w, _, ops)| {
                let list = if ops.is_object() { &ops["ops"] } else { ops };
                let names = list
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|o| o["op"].as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                (*w, names)
            })
            .collect()
    }

    /// Forgets the orders written so far (for a test that looks at one call only).
    fn forget_writes(&self) {
        self.state.borrow_mut().writes.clear();
    }

    fn reads(&self) -> usize {
        self.state.borrow().reads
    }

    /// Reads and what they touched so far (`State::touched`).
    fn cost(&self) -> (usize, usize) {
        let st = self.state.borrow();
        (st.reads, st.touched)
    }

    /// Whether the project `id` has a step whose status is one of `statuses`.
    fn has_step(&self, id: &str, statuses: &[&str]) -> bool {
        let st = self.state.borrow();
        st.objects.get(id).is_some_and(|p| {
            p.refs.get("steps").into_iter().flatten().any(|s| {
                st.objects.get(s).is_some_and(|o| {
                    o.attrs
                        .get(STEP)
                        .and_then(|a| a.get("status"))
                        .and_then(Value::as_str)
                        .is_some_and(|x| statuses.contains(&x))
                })
            })
        })
    }
}

/// The types the clerk holds `freeze` on (its profile in `module.ts`).
const CLERK_FREEZES: [&str; 5] = [PROJECT, ON_HOLD, CANCELLED, ARCHIVED, NEEDS_REPAIR];

/// As the kernel: `freeze` needs the right on each explicit type of the object (the parts go with
/// the whole), so a type of another module the clerk holds no `freeze` on stops it.
fn clerk_freezes(o: &Obj) -> bool {
    o.has(PROJECT)
        && o.types
            .iter()
            .filter(|(_, implied)| !implied)
            .all(|(t, _)| CLERK_FREEZES.contains(&t.as_str()))
}

/// The types projects:manager, projects:admin and the module's account `system` hold `freeze` on
/// (their profiles in `module.ts`): the project and its state types, not `NeedsRepair`.
const PEOPLE_FREEZE: [&str; 4] = [PROJECT, ON_HOLD, CANCELLED, ARCHIVED];

/// As `clerk_freezes`, for the types of `PEOPLE_FREEZE`.
fn people_freeze(o: &Obj) -> bool {
    o.has(PROJECT)
        && o.types
            .iter()
            .filter(|(_, implied)| !implied)
            .all(|(t, _)| PEOPLE_FREEZE.contains(&t.as_str()))
}

/// As the kernel for a folder (of the module's folder types or a plain `base:Folder`): it carries
/// `base:Folder` and `base:Structure` as supertype parts (implied where not given), and its `name`
/// lies in `base:Structure`, whichever type part it was given with.
fn folder_shape(o: &mut Obj) {
    if ![PROJECT_FOLDER, FOLDER, folders::BASE_FOLDER]
        .iter()
        .any(|t| o.has(t))
    {
        return;
    }
    for t in [folders::BASE_FOLDER, STRUCTURE_TYPE] {
        if !o.has(t) {
            o.types.push((t.to_string(), true));
        }
        o.attrs.entry(t.to_string()).or_default();
    }
    for t in [PROJECT_FOLDER, FOLDER, folders::BASE_FOLDER] {
        if let Some(name) = o.attrs.get_mut(t).and_then(|a| a.remove("name")) {
            o.attrs
                .get_mut(STRUCTURE_TYPE)
                .unwrap()
                .insert("name".into(), name);
        }
    }
}

/// The kernel's type that holds the `name` of rooms and folders.
const STRUCTURE_TYPE: &str = "base:Structure";

/// The hooks `guardFolder` of `module.ts` (phase `before`), as `(type, on, end)`: the fake runs
/// them as the manifest wires them, not by a hand-written list.
fn folder_guard_hooks() -> Vec<(String, String, Option<String>)> {
    let src = include_str!("../../../i3cm/module.ts");
    let field = |l: &str, k: &str| -> Option<String> {
        let key = format!(" {k}: \"");
        let at = l.find(&key)? + key.len();
        let rest = &l[at..];
        Some(rest[..rest.find('"')?].to_string())
    };
    src.lines()
        .filter(|l| l.trim_start().starts_with("{ type:"))
        .filter(|l| {
            field(l, "op").as_deref() == Some("guardFolder")
                && field(l, "phase").as_deref() == Some("before")
        })
        .filter_map(|l| Some((field(l, "type")?, field(l, "on")?, field(l, "end"))))
        .collect()
}

fn obj(t: &str, room: &str, attrs: Value) -> Obj {
    let mut o = Obj {
        room: room.into(),
        types: vec![(t.into(), false)],
        ..Default::default()
    };
    o.attrs.insert(t.into(), attrs.as_object().unwrap().clone());
    o
}

impl Handle<'_> {
    /// As the kernel from 0.13.0-beta.7: an op that writes an object lying only in protected
    /// rooms (update, attach, detach, delete, freeze, move, place, remove, hold, a link or unlink
    /// from it), or creates in a protected room, is refused with `room.protected` (403), naming
    /// the nearest protected room.
    fn refuse_protected_op(&self, op: &Value, created: &Map<String, Value>) -> Result<(), String> {
        let resolve = |x: &str| {
            created
                .get(x)
                .and_then(Value::as_str)
                .unwrap_or(x)
                .to_string()
        };
        let refused = |r: String, art: &str| {
            Err(json!({ "error_id": "room.protected", "status": 403,
                "params": { "room": r, "art": art } })
            .to_string())
        };
        match op["op"].as_str().unwrap_or("") {
            k @ ("update" | "attach" | "detach" | "delete" | "freeze" | "move" | "place"
            | "remove" | "hold" | "unlink") => {
                let id = resolve(op["id"].as_str().unwrap_or(""));
                if let Some(r) = self.write_protected(&id) {
                    return refused(r, if k == "delete" { "delete" } else { "write" });
                }
            }
            "link" => {
                let from = resolve(op["from"].as_str().unwrap_or(""));
                if let Some(r) = self.write_protected(&from) {
                    return refused(r, "write");
                }
            }
            "create" => {
                if let Some(room) = op["room"].as_str() {
                    let room = resolve(room);
                    if let Some(r) = self.protecting(&room) {
                        return refused(r, "create");
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// What the module's account `clerk` holds (its profile in `module.ts`): `place` on documents,
    /// renditions, tasks, deadlines and steps, taking `OnHold` and `Archived` off, `write` on
    /// projects, `create`, `write` and `delete` on parties, and reading. Anything else is
    /// `rights.denied`.
    fn clerk_may(&self, op: &Value) -> Result<(), String> {
        const PLACES: [&str; 5] = [
            "dms:Document",
            "dms:Rendition",
            "tasks:Task",
            "tasks:Deadline",
            STEP,
        ];
        let id = op["id"].as_str().unwrap_or("");
        let allowed = match op["op"].as_str().unwrap_or("") {
            "place" => {
                // as the kernel from 0.13.0-beta.3: the right on one type the object was created
                // with (here its first type); types attached later go along
                self.fake.exists(id)
                    && self
                        .fake
                        .obj(id)
                        .types
                        .first()
                        .is_some_and(|(t, _)| PLACES.contains(&t.as_str()))
            }
            "detach" => {
                [ON_HOLD, ARCHIVED, NEEDS_REPAIR].contains(&op["type"].as_str().unwrap_or(""))
            }
            // `create` on NeedsRepair: the first step of archiving for good queues the freeze
            "attach" => op["type"] == NEEDS_REPAIR,
            // `write` on the state types it takes off, for their `by` link
            "unlink" => {
                self.fake.exists(id)
                    && ([("heldBy", ON_HOLD), ("archivedBy", ARCHIVED)]
                        .iter()
                        .any(|(e, t)| op["end"] == *e && self.fake.obj(id).has(t))
                        || self.fake.obj(id).has(PARTY))
            }
            "freeze" => self.fake.exists(id) && clerk_freezes(&self.fake.obj(id)),
            // as module.ts: `protect` on the module's rooms
            "protect" | "unprotect" => true,
            // `create`, `write` and `delete` on parties (handOverProject, removeParty)
            "create" => op["types"]
                .as_object()
                .is_some_and(|m| m.keys().all(|k| k == PARTY)),
            "link" => op["reference"]
                .as_str()
                .is_some_and(|r| r.starts_with("projects:Party.")),
            "delete" => self.fake.exists(id) && self.fake.obj(id).has(PARTY),
            "update" => op["types"].as_object().is_some_and(|m| {
                m.keys().all(|k| k == PROJECT)
                    || m.keys().all(|k| k == PARTY)
                    || m.keys().all(|k| k == ARCHIVED)
            }),
            _ => false,
        };
        if allowed {
            Ok(())
        } else {
            Err(kernel_error(
                "rights.denied",
                json!({ "id": id, "op": op["op"], "who": CLERK }),
            ))
        }
    }

    /// Whether the handle holds `freeze` on every explicit type of `id` (the right only, not
    /// whether work still to do holds it open): `system` as the profiles it assigns, the caller
    /// through its profiles (`profile_may`) or as `base:admin`.
    fn may_freeze_rights(&self, id: &str) -> bool {
        let o = self.fake.obj(id);
        // a part takes the right on its whole
        let Some(project) = self.fake.project_of(id) else {
            return !self.carrier && self.fake.state.borrow().may_freeze;
        };
        let types_ok = !o.has(PROJECT) || people_freeze(&o);
        if self.carrier {
            return types_ok;
        }
        if self.fake.state.borrow().may_freeze {
            return true;
        }
        types_ok && self.fake.manages_or_administers(&self.me(), &project)
    }

    fn carrier_only(&self, art: &str, id: &str) -> Result<(), String> {
        if self.carrier {
            Ok(())
        } else {
            Err(kernel_error(
                "rights.denied",
                json!({ "id": id, "art": art }),
            ))
        }
    }

    fn apply(&self, op: &Value, created: &mut Map<String, Value>) -> Result<(), String> {
        let resolve = |created: &Map<String, Value>, x: &str| {
            created
                .get(x)
                .and_then(Value::as_str)
                .unwrap_or(x)
                .to_string()
        };
        let module_room = |r: &str| match r {
            "projects" => "room-projects".to_string(),
            "projects/archive" => "room-archive".to_string(),
            "projects/attached" => "room-attached".to_string(),
            "projects/roles" => "room-roles".to_string(),
            "projects/folders" => "room-folders".to_string(),
            r => r.to_string(),
        };
        let s = |k: &str| op[k].as_str().map(String::from);
        if self.clerk {
            self.clerk_may(op)?;
        }
        match op["op"].as_str().unwrap() {
            "create" => {
                // a local name holds for the whole order (here: for the stand-in's whole life)
                let local = op["ref"].as_str().unwrap().to_string();
                if !self.fake.state.borrow_mut().locals.insert(local.clone()) {
                    return Err(kernel_error("order.duplicate_ref", json!({ "ref": local })));
                }
                // group names are unique in the tenant
                if let Some(name) = op["types"]["base:Group"].get("name")
                    && self.fake.state.borrow().objects.values().any(|o| {
                        o.has("base:Group")
                            && o.attrs.get("base:Group").and_then(|a| a.get("name")) == Some(name)
                    })
                {
                    return Err(kernel_error("value.not_unique", json!({ "name": name })));
                }
                let id = {
                    let mut st = self.fake.state.borrow_mut();
                    st.next += 1;
                    // IDs as the kernel gives them, UUIDs, which the named filters page by
                    format!("00000000-0000-4000-8000-{:012x}", st.next)
                };
                // `sameRoomsAs`: every room the model object lies in of its own
                let rooms: Vec<String> = match op["sameRoomsAs"].as_str() {
                    Some(m) => {
                        let m = resolve(created, m);
                        let own = self.fake.obj(&m).placements();
                        assert!(
                            !own.is_empty(),
                            "the model object {m} lies in no room of its own"
                        );
                        own
                    }
                    None => vec![module_room(op["room"].as_str().unwrap())],
                };
                // the module's type first: a folder is created with its type and `base:Folder`
                let given = op["types"].as_object().unwrap();
                let (t, a) = given
                    .iter()
                    .find(|(t, _)| !t.starts_with("base:"))
                    .or_else(|| given.iter().next())
                    .unwrap();
                if !self.carrier
                    && t == PARTY
                    && op["sameRoomsAs"]
                        .as_str()
                        .is_some_and(|m| self.made.borrow().contains(&resolve(created, m)))
                {
                    return Err(kernel_error(
                        "rights.denied",
                        json!({ "art": "create", "type": PARTY, "op_index": 0 }),
                    ));
                }
                if !self.carrier && t == PROJECT {
                    self.made.borrow_mut().insert(id.clone());
                }
                let mut o = obj(t, &rooms[0], a.clone());
                o.more = rooms[1..].to_vec();
                for (x, v) in given.iter().filter(|(x, _)| *x != t) {
                    o.types.push((x.clone(), false));
                    o.attrs
                        .insert(x.clone(), v.as_object().cloned().unwrap_or_default());
                }
                folder_shape(&mut o);
                self.fake.put(&id, o);
                // `sameWholeAs`: a part of each whole of the model object, over the same part
                // reference, linked inside the create: as the kernel up to now, no link event and
                // so no link hook runs for it
                if let Some(m) = op["sameWholeAs"].as_str() {
                    let m = resolve(created, m);
                    let model = self.fake.obj(&m);
                    for name in REFERENCES {
                        let (fe, _, part) = reference(name);
                        let holder = name.rsplit_once('.').unwrap().0;
                        if !part || !self.fake.obj(&id).has(holder) || !model.has(holder) {
                            continue;
                        }
                        for w in model.refs.get(fe).cloned().unwrap_or_default() {
                            self.fake.link(name, &id, &w);
                        }
                    }
                }
                let me = self.me();
                self.fake
                    .state
                    .borrow_mut()
                    .created_by
                    .insert(id.clone(), me);
                created.insert(op["ref"].as_str().unwrap().into(), json!(id));
            }
            "seat" | "unseat" => {
                let (room, seat, holder) = (
                    s("room").unwrap(),
                    s("seat").unwrap(),
                    resolve(created, op["holder"].as_str().unwrap()),
                );
                // `fill: "operation"`: only the module's code seats; a holder leaves on its own
                if op["op"] == "seat" && !self.carrier {
                    return Err(kernel_error(
                        "seat.operation_only",
                        json!({ "room": room, "seat": seat }),
                    ));
                }
                if op["op"] == "unseat" && !self.carrier && holder != self.me() {
                    return Err(kernel_error(
                        "rights.denied",
                        json!({ "id": room, "art": "grant", "type": "base:GroupMembership" }),
                    ));
                }
                if let Some(p) = self.protecting(&room) {
                    return Err(kernel_error(
                        "room.protected",
                        json!({ "room": p, "art": "grant" }),
                    ));
                }
                if op["op"] == "seat" {
                    self.fake.refuse_deactivated(&room, &seat, &holder)?;
                    self.fake.seat(&room, &seat, &holder)?;
                } else {
                    self.fake.unseat(&room, &seat, &holder)?;
                }
            }
            "link" => {
                let (from, to) = (
                    resolve(created, op["from"].as_str().unwrap()),
                    resolve(created, op["to"].as_str().unwrap()),
                );
                if DERIVED_REFS.contains(&op["reference"].as_str().unwrap_or("")) {
                    return Err(kernel_error(
                        "attribute.derived",
                        json!({ "id": from, "reference": op["reference"] }),
                    ));
                }
                // the holder's end is data, for a part the whole's end as well
                let (_, _, part) = reference(op["reference"].as_str().unwrap());
                if self.carrier && self.fake.state.borrow().park.contains(&to) {
                    return Err(kernel_error(
                        "rights.denied",
                        json!({ "art": "read", "type": "base:Carrier" }),
                    ));
                }
                if self.fake.obj(&from).frozen {
                    return Err(kernel_error("object.frozen", json!({ "id": from })));
                }
                if part && self.fake.obj(&to).frozen {
                    return Err(kernel_error("object.frozen", json!({ "id": to })));
                }
                // filing into a folder: write on the folder (its end is data)
                if op["reference"] == "base:Folder.items"
                    && !self.carrier
                    && self.fake.state.borrow().read_only.contains(&from)
                {
                    return Err(kernel_error(
                        "rights.denied",
                        json!({ "id": from, "art": "write", "type": folders::BASE_FOLDER }),
                    ));
                }
                // as the kernel: the maximum of the holder's end is checked at the link; with
                // `replace` the links there end in the same step, each as an unlink would end it
                let r = op["reference"].as_str().unwrap();
                let (fe, _, _) = reference(r);
                let single = SINGLE_REFS.contains(&r);
                let replace = op["replace"] == true;
                let current = if single {
                    self.fake.refs(&from, fe)
                } else {
                    vec![]
                };
                if single && !replace && !current.is_empty() && !self.fake.state.borrow().old_kernel
                {
                    return Err(kernel_error(
                        "integrity.violated",
                        json!({ "violations": [{ "error_id": "cardinality.violated",
                            "object": from, "end": fe, "count": current.len() + 1, "max": 1 }] }),
                    ));
                }
                let ended: Vec<String> = if replace { current } else { vec![] };
                for old in &ended {
                    self.fake.refuse_frozen_link(&from, fe, old)?;
                }
                // as the kernel: an existing part linked to a whole that lies in rooms the part
                // does not lie in yet follows it there, which needs `place` on the part's type in
                // each of them, also with `replace`. No profile of people holds `place`; both
                // carriers do here (the clerk's other limits are `clerk_may`)
                let made_here = created.values().any(|v| v.as_str() == Some(from.as_str()));
                if part && !self.carrier && !made_here && !self.fake.obj(&from).is_room() {
                    let have = self.fake.placed(&from);
                    let whole = self.fake.placed(&to);
                    if let Some(room) = whole.iter().find(|r| !have.contains(r)) {
                        return Err(kernel_error(
                            "rights.denied",
                            json!({ "id": from, "art": "place", "room": room }),
                        ));
                    }
                }
                self.fake.link(r, &from, &to);
                for old in &ended {
                    if fe == "defaultArea" {
                        let rooms = self.fake.refs(old, "room");
                        let mut st = self.fake.state.borrow_mut();
                        if let Some(o) = st.objects.get_mut(&from) {
                            o.rule.retain(|x| !rooms.contains(x));
                        }
                    }
                    self.fake.unlink(&from, fe, old);
                }
                // as the kernel: a folder linked to its parent lies where the parent lies,
                // through it; its own placements in those rooms end (one in another room stays),
                // whether it was created in this order or before
                if op["reference"] == "base:Folder.parent" && !self.fake.obj(&from).is_room() {
                    let mut st = self.fake.state.borrow_mut();
                    let through = st.whole_rooms(&from, WHOLE_DEPTH);
                    let o = st.objects.get_mut(&from).unwrap();
                    for r in &through {
                        o.drop_own(r);
                    }
                }
                // the rule folderInArea: a folder lies in the room of its default area as well
                if op["reference"] == "projects:Folder.defaultArea"
                    && let Some(room) = self.fake.refs(&to, "room").first().cloned()
                {
                    let mut st = self.fake.state.borrow_mut();
                    let o = st.objects.get_mut(&from).unwrap();
                    if !o.rule.contains(&room) {
                        o.rule.push(room);
                    }
                }
                // as after an unlink: the rooms follow the new whole first, then a part left in
                // no room refuses the order
                if replace && !self.fake.obj(&from).is_room() && self.fake.placed(&from).is_empty()
                {
                    return Err(kernel_error("object.last_room", json!({ "id": from })));
                }
            }
            "unlink" => {
                let (id, end) = (s("id").unwrap(), s("end").unwrap());
                if ["projectManager", "projectMembers", "stepLead"].contains(&end.as_str()) {
                    return Err(kernel_error(
                        "attribute.derived",
                        json!({ "id": id, "end": end }),
                    ));
                }
                // as the kernel: a reference named beside the end narrows it, and must hold it
                if let Some(r) = s("reference") {
                    let (from, to, _) = reference(&r);
                    assert!(from == end || to == end, "{r} has no end {end}");
                }
                // without a target: every link at the end, none an error
                let targets = match s("target") {
                    Some(t) => vec![t],
                    None => self.fake.refs(&id, &end),
                };
                for target in targets {
                    self.fake.refuse_frozen_link(&id, &end, &target)?;
                    // the rule folderInArea no longer holds: its placement ends
                    if end == "defaultArea" {
                        let rooms = self.fake.refs(&target, "room");
                        let mut st = self.fake.state.borrow_mut();
                        if let Some(o) = st.objects.get_mut(&id) {
                            o.rule.retain(|r| !rooms.contains(r));
                        }
                    }
                    self.fake.unlink(&id, &end, &target);
                }
                // a part that would then lie in no room refuses the order
                if !self.fake.obj(&id).is_room() && self.fake.placed(&id).is_empty() {
                    return Err(kernel_error("object.last_room", json!({ "id": id })));
                }
            }
            "update" => {
                let id = s("id").unwrap();
                // as the kernel: the module's account writes NeedsRepair only in `projects`
                if self.carrier
                    && op["types"].get(NEEDS_REPAIR).is_some()
                    && self.fake.exists(&id)
                    && !self.system_reaches(&id)
                {
                    return Err(kernel_error(
                        "rights.denied",
                        json!({ "id": id, "art": "write", "type": NEEDS_REPAIR }),
                    ));
                }
                if !self.carrier && self.fake.state.borrow().read_only.contains(&id) {
                    return Err(kernel_error(
                        "rights.denied",
                        json!({ "id": id, "art": "write" }),
                    ));
                }
                let mut st = self.fake.state.borrow_mut();
                let o = st.objects.get_mut(&id).ok_or_else(|| not_found(&id))?;
                if o.frozen {
                    return Err(kernel_error("object.frozen", json!({ "id": id })));
                }
                for (t, vals) in op["types"].as_object().unwrap() {
                    for (k, v) in vals.as_object().unwrap() {
                        // a folder's name lies in `base:Structure`, as the kernel keeps it
                        let at = if k == "name" && o.has(STRUCTURE_TYPE) {
                            STRUCTURE_TYPE.to_string()
                        } else {
                            t.clone()
                        };
                        o.attrs
                            .entry(at)
                            .or_default()
                            .insert(k.clone(), stored(t, k, v));
                    }
                }
            }
            "place" => {
                let (id, room) = (s("id").unwrap(), module_room(&s("room").unwrap()));
                self.carrier_only("place", &id)?;
                assert!(self.fake.exists(&room), "no room {room}");
                self.fake.place(&id, &room);
            }
            "remove" => {
                let (id, room) = (s("id").unwrap(), s("room").unwrap());
                self.carrier_only("remove", &id)?;
                self.fake.end_placement(&id, &room)?;
            }
            "move" => {
                let (id, room) = (s("id").unwrap(), module_room(&s("room").unwrap()));
                self.carrier_only("place", &id)?;
                assert!(self.fake.exists(&room), "no room {room}");
                if self.fake.obj(&id).is_room() {
                    self.fake.rehang(&id, &room);
                    return Ok(());
                }
                let rooms = self.fake.obj(&id).placements();
                let from = match s("from") {
                    Some(f) => f,
                    None if rooms.len() == 1 => rooms[0].clone(),
                    None => {
                        return Err(kernel_error("move.from_required", json!({ "id": id })));
                    }
                };
                if from != room {
                    self.fake.place(&id, &room);
                    self.fake.end_placement(&id, &from)?;
                }
            }
            "attach" | "detach" => {
                let (id, t) = (s("id").unwrap(), s("type").unwrap());
                let attach = op["op"] == "attach";
                // as the kernel: the module's account holds NeedsRepair only in `projects`
                if self.carrier && t == NEEDS_REPAIR && !self.system_reaches(&id) {
                    let art = if attach { "create" } else { "delete" };
                    return Err(kernel_error(
                        "rights.denied",
                        json!({ "id": id, "art": art, "type": t }),
                    ));
                }
                if !self.carrier && self.fake.state.borrow().read_only.contains(&id) {
                    let art = if attach { "create" } else { "delete" };
                    return Err(kernel_error(
                        "rights.denied",
                        json!({ "id": id, "art": art, "type": t }),
                    ));
                }
                let mut st = self.fake.state.borrow_mut();
                let o = st.objects.get_mut(&id).ok_or_else(|| not_found(&id))?;
                if o.frozen {
                    return Err(kernel_error("object.frozen", json!({ "id": id })));
                }
                match (attach, o.has(&t)) {
                    (true, true) => {
                        return Err(kernel_error("type.already_attached", json!({ "type": t })));
                    }
                    (false, false) => {
                        return Err(kernel_error("type.not_attached", json!({ "type": t })));
                    }
                    (true, false) => {
                        // as the kernel at the end of an order that changed the object's types:
                        // every required end of a project is filled (the ends `!:` in the types)
                        let required: Vec<&str> = o
                            .types
                            .iter()
                            .filter_map(|(x, _)| x.strip_prefix("projects:"))
                            .flat_map(required_ends)
                            .collect();
                        if let Some(end) = required
                            .into_iter()
                            .find(|e| o.refs.get(*e).is_none_or(|l| l.is_empty()))
                        {
                            return Err(kernel_error(
                                "integrity.violated",
                                json!({ "violations": [{ "error_id": "cardinality.violated",
                                    "object": id, "end": end, "count": 0, "min": 1 }] }),
                            ));
                        }
                        o.types.push((t.clone(), false));
                        let mut values = o.ghosts.remove(&t).unwrap_or_default();
                        for (k, v) in op["values"].as_object().into_iter().flatten() {
                            values.insert(k.clone(), stored(&t, k, v));
                        }
                        o.attrs.insert(t, values);
                    }
                    (false, true) => {
                        // as the kernel: an object keeps no link of a type it no longer carries
                        // (`reference.type_lost`); the link at the type's `by` end goes first
                        let end = match t.as_str() {
                            ON_HOLD => Some("heldBy"),
                            CANCELLED => Some("cancelledBy"),
                            ARCHIVED => Some("archivedBy"),
                            _ => None,
                        };
                        let ends: Vec<&str> = if t == TASK {
                            repair_task_ends().to_vec()
                        } else {
                            end.into_iter().collect()
                        };
                        if let Some(end) = ends
                            .into_iter()
                            .find(|e| o.refs.get(*e).is_some_and(|l| !l.is_empty()))
                        {
                            return Err(kernel_error(
                                "integrity.violated",
                                json!({ "violations": [{ "error_id": "reference.type_lost",
                                    "object": id, "end": end, "type": t }] }),
                            ));
                        }
                        // as the kernel: no type stays whose required type went
                        // (`type.precondition`): `tasks:Deadline` requires `tasks:Task`
                        if t == TASK && o.has(DEADLINE) {
                            return Err(kernel_error(
                                "integrity.violated",
                                json!({ "violations": [{ "error_id": "type.precondition",
                                    "object": id, "type": DEADLINE, "requires": [TASK] }] }),
                            ));
                        }
                        o.types.retain(|(x, _)| *x != t);
                        if let Some(old) = o.attrs.remove(&t) {
                            o.ghosts.insert(t.clone(), old);
                        }
                        // as `tasks` from 0.8, whose account takes its marker and record off
                        // with the task in the same order
                        if t == TASK {
                            o.types.retain(|(x, _)| !TASK_MARKERS.contains(&x.as_str()));
                            for m in TASK_MARKERS {
                                o.attrs.remove(m);
                            }
                        }
                    }
                }
            }
            "delete" => {
                let id = s("id").unwrap();
                // as the kernel: deleting asks `delete` on every type of the object, and the
                // module's accounts hold none on the marker and record of `tasks` 0.8
                if self.fake.exists(&id)
                    && let Some(m) = TASK_MARKERS.iter().find(|m| self.fake.obj(&id).has(m))
                {
                    return Err(kernel_error(
                        "rights.denied",
                        json!({ "id": id, "art": "delete", "type": m }),
                    ));
                }
                if !self.carrier {
                    let st = self.fake.state.borrow();
                    if st.read_only.contains(&id) || st.no_delete.contains(&id) {
                        return Err(kernel_error(
                            "rights.denied",
                            json!({ "id": id, "art": "delete" }),
                        ));
                    }
                }
                if self.fake.exists(&id) {
                    self.fake.refuse_frozen_delete(&id)?;
                }
                if self.fake.exists(&id) && self.fake.obj(&id).is_room() {
                    // groups, memberships and assignments end with their room
                    let access: Vec<String> = self
                        .fake
                        .state
                        .borrow()
                        .objects
                        .iter()
                        .filter(|(_, o)| ACCESS_TYPES.iter().any(|t| o.has(t)) && o.room == id)
                        .map(|(oid, _)| oid.clone())
                        .collect();
                    for a in access {
                        self.fake.delete(&a);
                    }
                    let mut st = self.fake.state.borrow_mut();
                    let blocked = st.objects.iter().any(|(oid, o)| {
                        if o.is_room() {
                            o.room == id
                        } else {
                            st.all_rooms(oid, WHOLE_DEPTH) == vec![id.clone()]
                        }
                    });
                    if blocked {
                        return Err(kernel_error("room.not_empty", json!({ "id": id })));
                    }
                    let mut ended = 0;
                    for o in st.objects.values_mut().filter(|o| !o.is_room()) {
                        ended += usize::from(o.drop_own(&id));
                        let n = o.rule.len();
                        o.rule.retain(|r| *r != id);
                        ended += n - o.rule.len();
                    }
                    st.cascade += ended;
                }
                let existed = self.fake.exists(&id);
                self.fake.delete(&id);
                // the operation itself counts as its write
                if existed {
                    self.fake.state.borrow_mut().cascade -= 1;
                }
            }
            "freeze" => {
                let id = s("id").unwrap();
                if !self.fake.exists(&id) {
                    return Err(not_found(&id));
                }
                // the clerk passed `clerk_may`; `system`, the manager and an administrator of
                // projects hold `freeze` on the project and its state types, `base:admin` on all
                if !self.clerk && !self.may_freeze_rights(&id) {
                    return Err(kernel_error(
                        "rights.denied",
                        json!({ "id": id, "art": "freeze" }),
                    ));
                }
                // as the kernel: `freeze` only marks; the object freezes with its parts at the end
                // of the whole order (`Fake::freeze_marked`)
                TO_FREEZE.with(|t| t.borrow_mut().push(id));
            }
            // as the kernel: locks the object until the order ends, without a new version; an
            // object the handle does not read does not exist for it, and only who may write one of
            // its types holds it (the module's account: in `projects`)
            "protect" | "unprotect" => {
                let room = resolve(created, op["room"].as_str().unwrap());
                if !self.fake.exists(&room) || !self.fake.obj(&room).is_room() {
                    return Err(kernel_error("room.unknown", json!({ "room": room })));
                }
                if self.fake.state.borrow().tx.is_some() {
                    return Err(kernel_error("tx.unsupported", json!({ "op": op["op"] })));
                }
                // the carriers on the module's rooms, a tenant administrator anywhere
                let may = if self.carrier {
                    self.fake.under_module(&room)
                } else {
                    self.fake.state.borrow().tenant_admin
                };
                if !may {
                    return Err(kernel_error(
                        "rights.denied",
                        json!({ "id": room, "art": "protect" }),
                    ));
                }
                // as the kernel: the handle that gave the order sees the change at once; other
                // handles keep the protection as they read it, new ones read it as it is now
                let mut mine = self.prot();
                let mut st = self.fake.state.borrow_mut();
                if op["op"] == "protect" {
                    mine.insert(room.clone());
                    if st.protected.insert(room.clone()) {
                        let by = self.me();
                        st.protected_by.insert(room, by);
                    }
                } else {
                    mine.remove(&room);
                    st.protected.remove(&room);
                    st.protected_by.remove(&room);
                }
                drop(st);
                *self.protected.borrow_mut() = Some(mine);
            }
            "hold" => {
                let id = resolve(created, op["id"].as_str().unwrap());
                if !self.fake.exists(&id) {
                    return Err(kernel_error("object.not_found", json!({ "id": id })));
                }
                let writes = if self.carrier {
                    self.system_reaches(&id)
                } else {
                    !self.fake.state.borrow().read_only.contains(&id)
                };
                if !writes {
                    return Err(kernel_error(
                        "rights.denied",
                        json!({ "id": id, "art": "write" }),
                    ));
                }
                self.fake.queue_takes_off(&id);
                self.fake.state.borrow_mut().held.insert(id);
            }
            other => panic!("unknown op {other}"),
        }
        Ok(())
    }
}

/// The ends whose links and unlinks run the hook `settleAccess`, with the holder's type.
const ACCESS_ENDS: [(&str, &str); 8] = [
    ("partyProject", PARTY),
    ("role", PARTY),
    ("who", PARTY),
    ("area", PARTY),
    ("areaProject", AREA),
    ("accessArea", AREA_ACCESS),
    ("accessRole", AREA_ACCESS),
    ("stepProject", STEP),
];

/// The references to the rooms of a project, a step and an area, which `guardEnds` keeps.
const ROOM_REFS: [&str; 6] = [
    "projects:Project.room",
    "projects:Project.attachedRoom",
    "projects:Project.generalRoom",
    "projects:Step.room",
    "projects:Step.attachedRoom",
    "projects:Area.room",
];

/// The references the kernel derives from seats (`@seat`): nobody writes them
/// (`attribute.derived`).
const DERIVED_REFS: [&str; 3] = [
    "projects:Project.projectManager",
    "projects:Project.projectMembers",
    "projects:Step.stepLead",
];

/// The room kinds of `module.ts` with their seats and the seats' profiles.
const SEATS: [(&str, &str, &[&str]); 10] = [
    ("projects:project", "manager", &["projects:manager"]),
    ("projects:project", "members", &["projects:member"]),
    ("projects:project", "participants", &["projects:planReader"]),
    ("projects:general", "editors", &["projects:contributor"]),
    ("projects:step", "lead", &["projects:lead"]),
    (
        "projects:attached",
        "informed",
        &["projects:attachedReader"],
    ),
    (
        "projects:stepAttached",
        "informed",
        &["projects:attachedReader"],
    ),
    ("projects:area", "manager", &["projects:manager"]),
    ("projects:area", "informed", &["projects:member"]),
    ("projects:area", "editors", &["projects:contributor"]),
];

/// The seats a project's role name of earlier builds stands for in the tests: the group of that
/// name is the seat group of the owner's room.
fn seat_of_role(role: &str) -> Option<&'static str> {
    match role {
        "members" => Some("members"),
        "manager" => Some("manager"),
        "participants" => Some("participants"),
        "lead" => Some("lead"),
        _ => None,
    }
}

impl Handle<'_> {
    fn hooks_on(&self) -> bool {
        self.fake.state.borrow().hooks
    }

    /// `guardTypes` as `module.ts` wires it (phase `before`): on `attach` when the object carries
    /// one of the module's main types or gets one (the kernel runs hooks on `attach` for every type
    /// of the object and the type attached), on `create` of a main type, and on linking
    /// `tasks:Task.parent` or `base:Folder.of` at an object carrying that type.
    fn types_hook(&self, op: &Value, created: &Map<String, Value>) -> Option<Value> {
        if !self.hooks_on() {
            return None;
        }
        let local = |x: &str| {
            created
                .get(x)
                .and_then(Value::as_str)
                .unwrap_or(x)
                .to_string()
        };
        let main = |t: &str| ends::OWN_MAIN.contains(&t);
        match op["op"].as_str()? {
            "attach" => {
                let id = local(op["id"].as_str()?);
                let t = op["type"].as_str()?;
                let o = self.fake.state.borrow().objects.get(&id)?.clone();
                let hooked = if main(t) {
                    t.to_string()
                } else {
                    o.types.iter().find(|(x, _)| main(x))?.0.clone()
                };
                Some(
                    json!({ "phase": "before", "on": "attach", "type": hooked, "id": id,
                    "typeName": t, "op": op }),
                )
            }
            "create" => {
                let t = op["types"].as_object()?.keys().find(|t| main(t))?.clone();
                Some(json!({ "phase": "before", "on": "create", "type": t, "op": op }))
            }
            "link" => {
                let r = op["reference"].as_str()?;
                if r != "tasks:Task.parent" && r != "base:Folder.of" {
                    return None;
                }
                let (t, end) = r.split_once('.')?;
                let (from, to) = (local(op["from"].as_str()?), local(op["to"].as_str()?));
                let holds = self.fake.state.borrow().objects.get(&from)?.has(t);
                holds.then(|| {
                    json!({ "phase": "before", "on": "link", "type": t, "end": end, "id": from,
                        "other": to })
                })
            }
            _ => None,
        }
    }

    /// `guardDelete` before deleting a project or step; `guardState` before attaching or taking
    /// off a state type or `NeedsRepair`, and before creating an object with one; `guardPlan`
    /// before linking or unlinking a step's project and before changing a dependency.
    fn before_hook(
        &self,
        op: &Value,
        created: &Map<String, Value>,
    ) -> Option<(&'static str, Value)> {
        if !self.hooks_on() {
            return None;
        }
        let local = |x: &str| {
            created
                .get(x)
                .and_then(Value::as_str)
                .unwrap_or(x)
                .to_string()
        };
        let guarded = |t: &str| STATE_TYPES_ALL.contains(&t);
        if let Some(h) = self.folder_guard(op, &local) {
            return Some(h);
        }
        match op["op"].as_str()? {
            // as the kernel: only for a writer who may freeze, for the object named
            "freeze" => {
                let id = op["id"].as_str()?;
                let o = self.fake.state.borrow().objects.get(id)?.clone();
                let may = if self.clerk {
                    clerk_freezes(&o)
                } else {
                    self.may_freeze_rights(id)
                };
                let t = state::FREEZE_GUARDED.into_iter().find(|t| o.has(t))?;
                may.then(|| {
                    (
                        "guardFreeze",
                        json!({ "phase": "before", "on": "freeze", "type": t, "id": id, "op": op }),
                    )
                })
            }
            "delete" => {
                let id = op["id"].as_str()?;
                let o = self.fake.state.borrow().objects.get(id)?.clone();
                if o.has(ROLE_KIND) {
                    return Some((
                        "guardRole",
                        json!({ "phase": "before", "on": "delete", "type": ROLE_KIND, "id": id }),
                    ));
                }
                if let Some(t) = [AREA, AREA_ACCESS].into_iter().find(|t| o.has(t)) {
                    return Some((
                        "guardArea",
                        json!({ "phase": "before", "on": "delete", "type": t, "id": id }),
                    ));
                }
                let t = [PROJECT, STEP, PARTY, DEPENDENCY]
                    .into_iter()
                    .find(|t| o.has(t))?;
                Some((
                    "guardDelete",
                    json!({ "phase": "before", "on": "delete", "type": t, "id": id }),
                ))
            }
            "attach" if guarded(op["type"].as_str()?) => {
                let t = op["type"].as_str()?;
                Some((
                    "guardState",
                    json!({ "phase": "before", "on": "create", "type": t, "id": op["id"], "op": { "op": "attach", "id": op["id"], "types": { t: op["values"] } } }),
                ))
            }
            "detach" if guarded(op["type"].as_str()?) => Some((
                "guardState",
                json!({ "phase": "before", "on": "delete", "type": op["type"], "id": op["id"], "op": op }),
            )),
            // the mark `removing` of an area is the module's (`guardArea`)
            "create" | "update" if op["types"].get(AREA).is_some() => Some((
                "guardArea",
                json!({ "phase": "before", "on": op["op"], "type": AREA, "id": op["id"], "op": op }),
            )),
            "create" => {
                let types = op["types"].as_object()?;
                let t = types
                    .keys()
                    .find(|t| guarded(t))
                    .cloned()
                    .or_else(|| types.contains_key(PROJECT).then(|| PROJECT.to_string()))?;
                Some((
                    "guardState",
                    json!({ "phase": "before", "on": "create", "type": t, "op": op }),
                ))
            }
            // the ends of one target that a guard keeps to one (`ends::POLICIES`)
            "link"
                if matches!(
                    op["reference"].as_str()?,
                    "projects:Party.role"
                        | "projects:Party.area"
                        | "projects:AreaAccess.accessRole"
                ) =>
            {
                let (end, _, _) = reference(op["reference"].as_str()?);
                let (t, hook) = if end == "accessRole" {
                    (AREA_ACCESS, "guardArea")
                } else {
                    (PARTY, "guardParty")
                };
                Some((
                    hook,
                    json!({ "phase": "before", "on": "link", "type": t, "id": local(op["from"].as_str()?), "end": end, "other": local(op["to"].as_str()?) }),
                ))
            }
            // the rooms of a project, a step and an area: the module's (`guardEnds`)
            "link" if ROOM_REFS.contains(&op["reference"].as_str()?) => {
                let name = op["reference"].as_str()?;
                let (t, _) = name.rsplit_once('.')?;
                let (end, _, _) = reference(name);
                Some((
                    "guardEnds",
                    json!({ "phase": "before", "on": "link", "type": t, "id": local(op["from"].as_str()?), "end": end, "other": local(op["to"].as_str()?) }),
                ))
            }
            "unlink" if matches!(op["end"].as_str()?, "room" | "attachedRoom" | "generalRoom") => {
                let id = op["id"].as_str()?;
                let o = self.fake.state.borrow().objects.get(id)?.clone();
                let t = [PROJECT, STEP, AREA].into_iter().find(|t| o.has(t))?;
                Some((
                    "guardEnds",
                    json!({ "phase": "before", "on": "unlink", "type": t, "id": id, "end": op["end"], "other": op["target"] }),
                ))
            }
            "unlink" if op["end"] == "successor" || op["end"] == "predecessor" => Some((
                "guardPlan",
                json!({ "phase": "before", "on": "unlink", "type": DEPENDENCY, "id": op["id"], "end": op["end"], "other": op["target"] }),
            )),
            "link" if op["reference"] == "projects:Party.partyProject" => Some((
                "guardParty",
                json!({ "phase": "before", "on": "link", "type": PARTY, "id": local(op["from"].as_str()?), "end": "partyProject", "other": local(op["to"].as_str()?) }),
            )),
            "link"
                if op["reference"] == "projects:Area.areaProject"
                    || op["reference"] == "projects:AreaAccess.accessArea" =>
            {
                let (end, _, _) = reference(op["reference"].as_str()?);
                let t = if end == "areaProject" {
                    AREA
                } else {
                    AREA_ACCESS
                };
                Some((
                    "guardArea",
                    json!({ "phase": "before", "on": "link", "type": t, "id": local(op["from"].as_str()?), "end": end, "other": local(op["to"].as_str()?) }),
                ))
            }
            "unlink" if op["end"] == "areaProject" => Some((
                "guardArea",
                json!({ "phase": "before", "on": "unlink", "type": AREA, "id": op["id"], "end": "areaProject", "other": op["target"] }),
            )),
            "unlink" if op["end"] == "partyProject" => Some((
                "guardParty",
                json!({ "phase": "before", "on": "unlink", "type": PARTY, "id": op["id"], "end": "partyProject", "other": op["target"] }),
            )),
            "update" if op["types"].get(PARTY).is_some() => Some((
                "guardParty",
                json!({ "phase": "before", "on": "update", "type": PARTY, "id": op["id"], "op": op }),
            )),
            "update" if op["types"].get(ROLE_KIND).is_some() => Some((
                "guardRole",
                json!({ "phase": "before", "on": "update", "type": ROLE_KIND, "id": op["id"], "op": op }),
            )),
            "update" if op["types"].get(PROJECT).is_some() => Some((
                "guardState",
                json!({ "phase": "before", "on": "update", "type": PROJECT, "id": op["id"], "op": op }),
            )),
            // who changes the plan
            "link"
                if op["reference"] == "projects:Step.stepProject"
                    || op["reference"] == "projects:Dependency.successor"
                    || op["reference"] == "projects:Dependency.predecessor" =>
            {
                let (end, _, _) = reference(op["reference"].as_str()?);
                let t = if end == "stepProject" {
                    STEP
                } else {
                    DEPENDENCY
                };
                Some((
                    "guardPlan",
                    json!({ "phase": "before", "on": "link", "type": t, "id": local(op["from"].as_str()?), "end": end, "other": local(op["to"].as_str()?) }),
                ))
            }
            "unlink" if op["end"] == "stepProject" => Some((
                "guardPlan",
                json!({ "phase": "before", "on": "unlink", "type": STEP, "id": op["id"], "end": "stepProject", "other": op["target"] }),
            )),
            "update" if op["types"].get(DEPENDENCY).is_some() => Some((
                "guardPlan",
                json!({ "phase": "before", "on": "update", "type": DEPENDENCY, "id": op["id"], "op": op }),
            )),
            _ => None,
        }
    }

    /// `settleAccess` after creating or updating a project, and after a link or unlink at an end
    /// of `ACCESS_ENDS`.
    fn after_hook(&self, op: &Value, created: &Map<String, Value>) -> Option<Value> {
        if !self.hooks_on() {
            return None;
        }
        let local = |x: &str| {
            created
                .get(x)
                .and_then(Value::as_str)
                .unwrap_or(x)
                .to_string()
        };
        match op["op"].as_str()? {
            "create" if op["types"].get(PROJECT).is_some() => {
                let id = local(op["ref"].as_str()?);
                Some(json!({ "phase": "after", "on": "create", "type": PROJECT, "id": id }))
            }
            // the create hooks of the parts, as `module.ts` wires them (a copy runs its own)
            "create" => {
                let types = op["types"].as_object()?;
                let t = [PARTY, STEP, DEPENDENCY, FOLDER, AREA, AREA_ACCESS]
                    .into_iter()
                    .find(|t| types.contains_key(*t))?;
                let id = local(op["ref"].as_str()?);
                Some(json!({ "phase": "after", "on": "create", "type": t, "id": id }))
            }
            "update" if op["types"].get(PROJECT).is_some() => Some(
                json!({ "phase": "after", "on": "update", "type": PROJECT, "id": op["id"], "op": op }),
            ),
            "update" if op["types"].get(AREA_ACCESS).is_some() => Some(
                json!({ "phase": "after", "on": "update", "type": AREA_ACCESS, "id": op["id"], "op": op }),
            ),
            // attaching runs the type's create hooks, taking off its delete hooks
            "attach" if op["type"] == ON_HOLD || op["type"] == CANCELLED => Some(
                json!({ "phase": "after", "on": "create", "type": op["type"], "id": op["id"], "op": op }),
            ),
            "attach" | "detach" if op["type"] == ARCHIVED => {
                let on = if op["op"] == "attach" {
                    "create"
                } else {
                    "delete"
                };
                Some(
                    json!({ "phase": "after", "on": on, "type": ARCHIVED, "id": op["id"], "op": op }),
                )
            }
            "link" => {
                let (end, _, _) = reference(op["reference"].as_str()?);
                let (_, t) = ACCESS_ENDS.iter().find(|(e, _)| *e == end)?;
                Some(
                    json!({ "phase": "after", "on": "link", "type": t, "id": local(op["from"].as_str()?), "end": end, "other": local(op["to"].as_str()?) }),
                )
            }
            "unlink" => {
                let end = op["end"].as_str()?;
                let (_, t) = ACCESS_ENDS.iter().find(|(e, _)| *e == end)?;
                Some(
                    json!({ "phase": "after", "on": "unlink", "type": t, "id": op["id"], "end": end, "other": op["target"] }),
                )
            }
            _ => None,
        }
    }

    /// Runs a hook in the identity of the order, as the kernel does.
    fn run_hook(&self, op: &str, params: Value) -> Result<(), String> {
        self.fake
            .state
            .borrow_mut()
            .hook_log
            .push((op.to_string(), params.clone()));
        self.fake.state.borrow_mut().depth += 1;
        let out = dispatch(self, op, &params).map(|_| ());
        self.fake.state.borrow_mut().depth -= 1;
        out
    }
}

impl Handle<'_> {
    /// The unlinks a `link` with `replace` makes: every link at the holder's end of a reference of
    /// one target (`SINGLE_REFS`), as unlink operations by end and target.
    fn replaced_by(&self, op: &Value, created: &Map<String, Value>) -> Vec<Value> {
        let r = op["reference"].as_str().unwrap_or("");
        if !SINGLE_REFS.contains(&r) {
            return vec![];
        }
        let from = op["from"].as_str().unwrap_or("");
        let from = created
            .get(from)
            .and_then(Value::as_str)
            .unwrap_or(from)
            .to_string();
        if !self.fake.exists(&from) {
            return vec![];
        }
        let (fe, _, _) = reference(r);
        self.fake
            .refs(&from, fe)
            .into_iter()
            .map(|t| json!({ "op": "unlink", "id": from, "end": fe, "target": t }))
            .collect()
    }

    /// As the kernel: the `before` link hooks of the links a create with `sameWholeAs` makes to
    /// the wholes of the model object, before the object exists (`new: "id"`, `op` the create).
    fn whole_link_hooks(&self, op: &Value, created: &Map<String, Value>) -> Result<(), String> {
        let resolve = |x: &str| {
            created
                .get(x)
                .and_then(Value::as_str)
                .unwrap_or(x)
                .to_string()
        };
        let model = self.fake.obj(&resolve(op["sameWholeAs"].as_str().unwrap()));
        let id = op["ref"].as_str().unwrap().to_string();
        let mut types: Vec<String> = op["types"]
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        let folder = types
            .iter()
            .any(|t| t == folders::FOLDER || t == folders::PROJECT_FOLDER);
        if folder {
            types.push(folders::BASE_FOLDER.to_string());
        }
        for name in REFERENCES {
            let (fe, _, part) = reference(name);
            let holder = name.rsplit_once('.').unwrap().0;
            if !part || !types.iter().any(|t| t == holder) || !model.has(holder) {
                continue;
            }
            for w in model.refs.get(fe).cloned().unwrap_or_default() {
                let link = json!({ "op": "link", "reference": name, "from": id, "to": w });
                let mut hooks: Vec<(&'static str, Value)> = vec![];
                match name {
                    "base:Folder.parent" => hooks.push((
                        "guardFolder",
                        json!({ "phase": "before", "on": "link", "type": folders::BASE_FOLDER, "id": id, "end": "parent", "other": w }),
                    )),
                    "tasks:Task.parent" | "base:Folder.of" => {
                        let (t, end) = name.split_once('.').unwrap();
                        hooks.push((
                            "guardTypes",
                            json!({ "phase": "before", "on": "link", "type": t, "id": id, "end": end, "other": w }),
                        ));
                        if name == "base:Folder.of" && folder {
                            hooks.push((
                                "guardFolder",
                                json!({ "phase": "before", "on": "link", "type": folders::FOLDER, "id": id, "end": "of", "other": w }),
                            ));
                        }
                    }
                    _ => hooks.extend(self.before_hook(&link, created)),
                }
                for (h, mut p) in hooks {
                    p["new"] = json!("id");
                    p["op"] = op.clone();
                    self.run_hook(h, p)?;
                }
            }
        }
        Ok(())
    }

    /// As the kernel: a delete runs the `delete` hooks (phase `before`) of every part it takes
    /// along that carries a type of the module, unless the part hangs at its whole of this delete
    /// over the module's own part references only (`deletedWith` the object deleted, `op` the
    /// delete).
    fn part_delete_hooks(&self, op: &Value) -> Result<(), String> {
        let top = op["id"].as_str().unwrap_or("").to_string();
        if !self.fake.exists(&top) {
            return Ok(());
        }
        let mut seen: BTreeSet<String> = BTreeSet::from([top.clone()]);
        let mut level = vec![top.clone()];
        let mut found: Vec<String> = vec![];
        while !level.is_empty() {
            let mut next = vec![];
            for w in &level {
                let o = self.fake.obj(w);
                for te in &o.parts {
                    for p in o.refs.get(te).cloned().unwrap_or_default() {
                        let Some(po) = self.fake.state.borrow().objects.get(&p).cloned() else {
                            continue;
                        };
                        // the reference the part hangs over, and whether it is the module's own
                        let own = REFERENCES.iter().any(|name| {
                            let (_, t_end, part) = reference(name);
                            let holder = name.rsplit_once('.').unwrap().0;
                            part && t_end == te && po.has(holder) && name.starts_with("projects:")
                        });
                        let ours = po.types.iter().any(|(t, _)| t.starts_with("projects:"));
                        if ours && !own && !found.contains(&p) {
                            found.push(p.clone());
                        }
                        if seen.insert(p.clone()) {
                            next.push(p);
                        }
                    }
                }
            }
            level = next;
        }
        for p in found {
            let del = json!({ "op": "delete", "id": p });
            if let Some((hook, mut params)) = self.before_hook(&del, &Map::new()) {
                params["deletedWith"] = json!(top);
                params["op"] = op.clone();
                self.run_hook(hook, params)?;
            }
        }
        Ok(())
    }
}

/// The clone marks of the module's types, read from `i3cm/types/projects.ts` as typecat reads
/// them: types marked `@notClonable`, types marked `@noClone`, and attributes and references
/// marked `@noClone` as (type, name).
struct CloneMarks {
    not_clonable: BTreeSet<String>,
    no_clone: BTreeSet<String>,
    fields: BTreeSet<(String, String)>,
}

fn clone_marks() -> CloneMarks {
    let src = include_str!("../../../i3cm/types/projects.ts");
    let mut marks = CloneMarks {
        not_clonable: BTreeSet::new(),
        no_clone: BTreeSet::new(),
        fields: BTreeSet::new(),
    };
    let (mut pending, mut class) = (vec![], String::new());
    for line in src.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("export class ") {
            class = format!("projects:{}", rest.split_whitespace().next().unwrap());
            for d in pending.drain(..) {
                if d == "@notClonable" {
                    marks.not_clonable.insert(class.clone());
                } else if d == "@noClone" {
                    marks.no_clone.insert(class.clone());
                }
            }
        } else if l.starts_with('@') && !l.contains(':') {
            pending.push(l.split_whitespace().next().unwrap().to_string());
        } else if line.starts_with("  ")
            && l.starts_with('@')
            && l.split_whitespace().any(|w| w == "@noClone")
        {
            // the attribute's name, past decorators with arguments (`@seat("step", "lead")`)
            let name = l
                .split_whitespace()
                .find(|w| !w.starts_with('@') && w.contains(':'))
                .unwrap();
            let name = name.split(['?', '!', ':']).next().unwrap();
            marks.fields.insert((class.clone(), name.to_string()));
        }
    }
    // the kernel's: what a folder files is not copied
    marks
        .fields
        .insert((folders::BASE_FOLDER.to_string(), "items".to_string()));
    marks
}

impl Handle<'_> {
    /// The module's folder type of `id`, if it is a folder of projects.
    /// `guardFolder` as `module.ts` wires it (`folder_guard_hooks`): for a link, unlink, update,
    /// delete or detach of an object carrying `base:Folder`, the first hook whose type the object
    /// carries (supertypes included: a hook on `base:Folder` runs for every folder) and whose
    /// `on` and `end` match; a detach runs the `delete` hooks of the detached type only.
    fn folder_guard(
        &self,
        op: &Value,
        local: &dyn Fn(&str) -> String,
    ) -> Option<(&'static str, Value)> {
        let kind = op["op"].as_str()?;
        // as the kernel: a create, an attach and each object of a clone run the type's create
        // hooks, the attach with `op` in the shape of a create
        if kind == "create" || kind == "attach" {
            let named: Vec<String> = match kind {
                "create" => op["types"].as_object()?.keys().cloned().collect(),
                _ => vec![op["type"].as_str()?.to_string()],
            };
            let (t, _, _) = folder_guard_hooks()
                .into_iter()
                .find(|(t, h_on, _)| h_on == "create" && named.contains(t))?;
            let mut p = json!({ "phase": "before", "on": "create", "type": t });
            if kind == "attach" {
                p["id"] = op["id"].clone();
                p["op"] = json!({ "op": "attach", "id": op["id"], "types": { t: op["values"] } });
            } else {
                p["op"] = op.clone();
            }
            return Some(("guardFolder", p));
        }
        let id = match kind {
            "link" => local(op["from"].as_str()?),
            "unlink" | "update" | "delete" | "detach" => op["id"].as_str()?.to_string(),
            _ => return None,
        };
        let o = self.fake.state.borrow().objects.get(&id)?.clone();
        if !o.has(folders::BASE_FOLDER) {
            return None;
        }
        let (on, end, other) = match kind {
            "link" => {
                let (end, _, _) = reference(op["reference"].as_str()?);
                (
                    "link",
                    Some(end.to_string()),
                    Some(local(op["to"].as_str()?)),
                )
            }
            "unlink" => (
                "unlink",
                op["end"].as_str().map(String::from),
                op["target"].as_str().map(String::from),
            ),
            "update" => ("update", None, None),
            _ => ("delete", None, None),
        };
        let detached = (kind == "detach").then(|| op["type"].as_str()).flatten();
        let (t, _, _) = folder_guard_hooks().into_iter().find(|(t, h_on, h_end)| {
            h_on == on
                && (h_end.is_none() || h_end.as_deref() == end.as_deref())
                && match detached {
                    Some(d) => d == t,
                    None => o.has(t),
                }
        })?;
        let mut p = json!({ "phase": "before", "on": on, "type": t, "id": id });
        if let Some(e) = end {
            p["end"] = json!(e);
        }
        if let Some(x) = other {
            p["other"] = json!(x);
        }
        if kind == "update" || kind == "detach" {
            p["op"] = op.clone();
        }
        Some(("guardFolder", p))
    }

    /// As the kernel's `clone`, as far as the module needs it: refused for a source with a type
    /// marked `@notClonable` (`object.no_clone`); the source and its parts, but for parts of such
    /// types, cloned parent first, every one created in the rooms of the operation (`room`), fixed
    /// before any hook runs, without the types marked `@noClone` and the attributes and references
    /// marked so; the links each holds taken over, to the clone of a target that is cloned as well
    /// (one cloned later comes with that part), else to the target itself. Per object: its
    /// `before` create hook (`guardState`), the right to create each type (`create_denied`:
    /// `rights.denied`), the create, then its `after` create hooks (`settleAccess` for a project,
    /// a step, a party and a dependency) with `clonedFrom`. `types` gives values to the clone of
    /// the source.
    fn clone_op(&self, op: &Value, created: &mut Map<String, Value>) -> Result<(), String> {
        let marks = clone_marks();
        let source = op["id"].as_str().unwrap().to_string();
        if !self.fake.exists(&source) {
            return Err(not_found(&source));
        }
        let refuse = |id: &str| -> Option<String> {
            let o = self.fake.obj(id);
            o.types
                .iter()
                .map(|(t, _)| t.clone())
                .find(|t| marks.not_clonable.contains(t))
        };
        if let Some(t) = refuse(&source) {
            return Err(kernel_error(
                "object.no_clone",
                json!({ "id": source, "type": t }),
            ));
        }
        // the objects of the clone, parent first
        fn walk(f: &Fake, id: &str, skip: &dyn Fn(&str) -> bool, out: &mut Vec<String>) {
            out.push(id.to_string());
            let o = f.obj(id);
            for end in &o.parts {
                for p in o.refs.get(end).cloned().unwrap_or_default() {
                    if f.exists(&p) && !skip(&p) && !out.contains(&p) {
                        walk(f, &p, skip, out);
                    }
                }
            }
        }
        let mut order = vec![];
        walk(self.fake, &source, &|p| refuse(p).is_some(), &mut order);
        let mut map: BTreeMap<String, String> = BTreeMap::new();
        let mut later: Vec<(String, String, String)> = vec![];
        for (i, src) in order.iter().enumerate() {
            let o = self.fake.obj(src);
            let id = {
                let mut st = self.fake.state.borrow_mut();
                st.next += 1;
                format!("00000000-0000-4000-8000-{:012x}", st.next)
            };
            // as the kernel: the rooms of the operation, for the whole and every part
            let room = match op["room"].as_str().unwrap() {
                "projects" => "room-projects".to_string(),
                r => r.to_string(),
            };
            let types: Vec<(String, bool)> = o
                .types
                .iter()
                .filter(|(t, _)| {
                    !marks.no_clone.contains(t)
                        && !self.fake.state.borrow().foreign_no_clone.contains(t)
                })
                .cloned()
                .collect();
            // as the kernel at the end state: a type whose required type was left out
            if types.iter().any(|(t, _)| t == "tasks:Deadline")
                && !types.iter().any(|(t, _)| t == TASK)
            {
                return Err(kernel_error(
                    "integrity.violated",
                    json!({ "violations": [{ "error_id": "type.precondition", "type": "tasks:Deadline", "requires": [TASK] }] }),
                ));
            }
            let mut attrs = BTreeMap::new();
            for (t, a) in &o.attrs {
                if !types.iter().any(|(x, _)| x == t) {
                    continue;
                }
                let mut a = a.clone();
                a.retain(|k, _| !marks.fields.contains(&(t.clone(), k.clone())));
                if i == 0
                    && let Some(given) = op["types"][t.as_str()].as_object()
                {
                    for (k, v) in given {
                        a.insert(k.clone(), v.clone());
                    }
                }
                attrs.insert(t.clone(), a);
            }
            let given: Map<String, Value> =
                attrs.iter().map(|(t, a)| (t.clone(), json!(a))).collect();
            if let Some((hook, mut p)) = self.before_hook(
                &json!({ "op": "create", "ref": "", "types": given }),
                created,
            ) {
                p["clonedFrom"] = json!(src);
                self.run_hook(hook, p)?;
            }
            if let Some((t, _)) = types
                .iter()
                .find(|(t, _)| self.fake.state.borrow().create_denied.contains(t))
            {
                return Err(kernel_error(
                    "rights.denied",
                    json!({ "art": "create", "type": t, "op_index": 0 }),
                ));
            }
            let mut c = Obj {
                room,
                types,
                attrs,
                ..Obj::default()
            };
            c.version = None;
            self.fake.put(&id, c);
            let me = self.me();
            self.fake
                .state
                .borrow_mut()
                .created_by
                .insert(id.clone(), me);
            map.insert(src.clone(), id.clone());
            // the links it holds, at its data ends
            for (end, targets) in &o.refs {
                let Some(name) = REFERENCES.iter().find(|name| {
                    let (fe, _, _) = reference(name);
                    let t = name.rsplit_once('.').unwrap().0;
                    fe == end && o.has(t)
                }) else {
                    continue;
                };
                let t = name.rsplit_once('.').unwrap().0;
                if marks.fields.contains(&(t.to_string(), end.clone()))
                    || KERNEL_REFS.contains(name)
                {
                    continue;
                }
                for x in targets {
                    match map.get(x) {
                        Some(cx) => self.fake.link(name, &id, cx),
                        None if order.contains(x) => {
                            later.push((name.to_string(), id.clone(), x.clone()))
                        }
                        None => self.fake.link(name, &id, x),
                    }
                }
            }
            // links of earlier clones to this one come with it
            let (now, rest): (Vec<_>, Vec<_>) = later.into_iter().partition(|(_, _, x)| x == src);
            later = rest;
            for (name, holder, _) in now {
                self.fake.link(&name, &holder, &id);
            }
            if i == 0 {
                created.insert(op["ref"].as_str().unwrap().into(), json!(id));
            }
            if self.hooks_on() {
                let o = self.fake.obj(&id);
                for t in [PROJECT, STEP, PARTY, DEPENDENCY, PROJECT_FOLDER, FOLDER] {
                    if o.has(t) {
                        self.run_hook(
                            "settleAccess",
                            json!({ "phase": "after", "on": "create", "type": t, "id": id,
                                "op": { "op": "create", "types": o.attrs }, "clonedFrom": src }),
                        )?;
                    }
                }
            }
        }
        Ok(())
    }
}

impl Handle<'_> {
    /// As the kernel's row locks: an order that holds or writes an object another request holds
    /// waits. A wait with an end (`held_by_other` with what that request still does) runs it as
    /// the other request's commit and goes on; one without (`held_by_other` alone, or a hold of
    /// the running request while another runs, `foreign`) runs out with `order.retry`, as after
    /// the kernel's lock wait of 5 s. Nothing of the order is written then.
    fn wait_for_locks(&self, ops: &Value) -> Result<(), String> {
        let list = if ops.is_object() { &ops["ops"] } else { ops };
        let ids: BTreeSet<String> = list
            .as_array()
            .into_iter()
            .flatten()
            .filter(|o| o["op"] != "create")
            .filter_map(|o| o["id"].as_str().map(String::from))
            .collect();
        let retry = |x: &str| {
            self.fake.state.borrow_mut().refused_orders += 1;
            Err(
                json!({ "error_id": "order.retry", "status": 409, "params": { "id": x } })
                    .to_string(),
            )
        };
        let waits =
            matches!(&self.fake.state.borrow().held_by_other, Some((x, _)) if ids.contains(x));
        if waits {
            let (x, then) = self.fake.state.borrow_mut().held_by_other.take().unwrap();
            match then {
                Some(f) => self.fake.as_other(f),
                None => {
                    self.fake.state.borrow_mut().held_by_other = Some((x.clone(), None));
                    return retry(&x);
                }
            }
        }
        let foreign = self.fake.state.borrow().foreign.clone();
        if let Some(x) = ids.iter().find(|i| foreign.contains(*i)) {
            return retry(x);
        }
        Ok(())
    }

    fn tick(&self) {
        FAKE.with(|f| f.set(self.fake as *const Fake));
        let mut st = self.fake.state.borrow_mut();
        st.reads += 1;
        st.touched += 1;
    }

    /// `n` objects more that a read answered.
    fn touch(&self, n: usize) {
        self.fake.state.borrow_mut().touched += n;
    }
}

impl Handle<'_> {
    /// An object's view as `get` answers it, without counting the read, and how many reference
    /// targets it answers.
    fn view(&self, id: &str) -> Result<(Value, usize), String> {
        let s = self.fake.state.borrow();
        if (self.carrier && s.park.contains(id)) || (!self.carrier && s.hidden.contains(id)) {
            return Err(not_found(id));
        }
        if s.broken_reads.contains(id) {
            return Err(kernel_error("store.unavailable", json!({ "id": id })));
        }
        // an object the open order deleted: as it was, marked, with its links to live objects
        let gone = match s.objects.get(id) {
            Some(_) => None,
            None => GONE.with(|g| g.borrow().get(id).cloned()),
        };
        let (o, rooms) = match (&gone, s.objects.get(id)) {
            (Some((o, rooms)), _) => (o, rooms.clone()),
            (None, Some(o)) if o.is_room() => (o, vec![o.room.clone()]),
            (None, Some(o)) => (o, s.all_rooms(id, WHOLE_DEPTH)),
            (None, None) => return Err(not_found(id)),
        };
        // as the kernel: only the targets the handle reads are listed
        let live = |t: &String| {
            (gone.is_none() || s.objects.contains_key(t)) && (self.carrier || !s.hidden.contains(t))
        };
        let refs: BTreeMap<String, Vec<String>> = o
            .refs
            .iter()
            .map(|(e, t)| {
                (
                    e.clone(),
                    t.iter().filter(|x| live(x)).cloned().collect::<Vec<_>>(),
                )
            })
            .filter(|(_, t)| gone.is_none() || !t.is_empty())
            .collect();
        let shown = |t: &str| self.carrier || !s.hidden_from_caller.contains(t);
        let placements: Vec<Value> = if o.is_room() {
            vec![json!({ "room": o.room, "origin": "own" })]
        } else {
            o.placements()
                .iter()
                .map(|r| json!({ "room": r, "origin": "own" }))
                .chain(
                    o.rule
                        .iter()
                        .map(|r| json!({ "room": r, "origin": "rule" })),
                )
                .chain(
                    s.whole_rooms(id, WHOLE_DEPTH)
                        .iter()
                        .map(|r| json!({ "room": r, "origin": "whole" })),
                )
                .collect()
        };
        let mut view = json!({
            "id": id,
            "room": rooms.first(),
            "rooms": rooms,
            "placements": placements,
            "types": o.types.iter().filter(|(t, _)| shown(t)).map(|(t, i)| json!({ "type": t, "implied": i })).collect::<Vec<_>>(),
            "parts": o.attrs.iter().map(|(t, a)| json!({ "type": t, "attributes": a })).collect::<Vec<_>>(),
            // as the kernel: at most 100 targets per end, the ends with more named apart
            "references": refs.iter().map(|(e, t)| (e.clone(), json!(t.iter().take(100).collect::<Vec<_>>()))).collect::<Map<String, Value>>(),
            "referencesTruncated": refs.iter().filter(|(_, t)| t.len() > 100).map(|(e, _)| e.clone()).collect::<Vec<_>>(),
            "frozen": o.frozen,
            "_version": o.version,
            "created_by": s.created_by.get(id),
        });
        // as the kernel from 0.13.0-beta.7 (`object-protected-by`): the nearest protected room
        // that keeps the object from being written, the same for every caller
        drop(s);
        view["protectedBy"] = json!(if gone.is_some() {
            None
        } else if self.fake.obj(id).is_room() {
            self.protecting(id)
        } else {
            self.write_protected(id)
        });
        if gone.is_some() {
            view["deleted"] = json!(true);
        }
        let answered: usize = refs.values().map(|t| t.len().min(100)).sum();
        Ok((view, answered))
    }
}

impl Handle<'_> {
    /// The protected rooms as this handle sees them (`protected`).
    fn prot(&self) -> BTreeSet<String> {
        self.protected
            .borrow_mut()
            .get_or_insert_with(|| self.fake.state.borrow().protected.clone())
            .clone()
    }

    /// The nearest protected room on the path of `room` as the handle sees it.
    fn protecting(&self, room: &str) -> Option<String> {
        self.fake.protecting_in(&self.prot(), room)
    }

    /// The protected room that keeps every placement of `id` from writing, as the handle sees it.
    fn write_protected(&self, id: &str) -> Option<String> {
        self.fake.write_protected_in(&self.prot(), id)
    }

    /// Whether the module's account reaches the object, under the protection as the handle sees it.
    fn system_reaches(&self, id: &str) -> bool {
        self.fake.system_reaches_in(&self.prot(), id)
    }

    /// `may` without the protection of rooms.
    fn may_unprotected(&self, id: &str, art: &str) -> Result<bool, String> {
        let s = self.fake.state.borrow();
        if self.carrier && art == "freeze" {
            // as the kernel: the right on every explicit type, and no work still to do
            let o = &s.objects[id];
            let right = if self.clerk {
                clerk_freezes(o)
            } else {
                people_freeze(o)
            };
            drop(s);
            let open = std::iter::once(id.to_string())
                .chain(self.fake.parts_of(id))
                .any(|x| self.fake.obj(&x).has(NEEDS_REPAIR));
            return Ok(right && !open);
        }
        if self.carrier {
            drop(s);
            if let Some(a) = art.strip_suffix(&format!("@{NEEDS_REPAIR}")) {
                self.fake.queue_takes_off(id);
                // as the kernel: `write`, `read`, `delete` and `remove` with a type answer only for
                // a type the object carries, `create` (attach) only where it is not attached yet
                // and the object is a project (the type requires one)
                let o = self.fake.obj(id);
                let carried = o.has(NEEDS_REPAIR);
                let fits = match a {
                    "create" => o.has(PROJECT) && !carried,
                    _ => carried,
                };
                return Ok(fits
                    && !self.fake.state.borrow().lacks_needs_repair
                    && self.system_reaches(id));
            }
            if art == format!("write@{PROJECT}") {
                return Ok(self.system_reaches(id));
            }
            if art == format!("create@{ROLE_KIND}") && self.fake.state.borrow().roles_closed {
                return Ok(false);
            }
            return Ok(true);
        }
        if self.fake.state.borrow().caller_lacks.contains(art) {
            return Ok(false);
        }
        // rooms in the module's rooms: the module's account creates them, no person
        if art == "create@base:Room" {
            return Ok(false);
        }
        let me = self.me();
        drop(s);
        if let Some(answer) = self.fake.profile_may(&me, id, art) {
            return Ok(answer);
        }
        let s = self.fake.state.borrow();
        let denied = match art.split('@').next().unwrap() {
            "write" => s.read_only.contains(id),
            "delete" => s.read_only.contains(id) || s.no_delete.contains(id),
            "read" => s.no_read.contains(id),
            _ => false,
        };
        Ok(!denied)
    }
}

impl Host for Handle<'_> {
    /// As the kernel's `room-protection`: `protected` for the room itself, `protectedBy` the
    /// nearest protected room on its path (itself first); `room.unknown` for a room that is none.
    fn room_protection(&self, room: &str) -> Result<Value, String> {
        self.tick();
        if !self.fake.exists(room) || !self.fake.obj(room).is_room() {
            return Err(kernel_error("room.unknown", json!({ "room": room })));
        }
        // `protected` through the room itself or a room above it, as the handle sees it
        let by = self.protecting(room);
        let protected = by.is_some();
        Ok(json!({ "id": room, "protected": protected,
            "protectedBy": by,
            "protectedAt": if protected { json!("2026-12-01T00:00:00Z") } else { Value::Null },
            "_may": { "protect": self.carrier && self.fake.under_module(room) } }))
    }

    fn seat_holders(&self, room: &str) -> Result<Value, String> {
        self.fake.state.borrow_mut().reads += 1;
        if !self.fake.exists(room) {
            return Err(not_found(room));
        }
        // `seats:<room>` breaks only this read, not the room's own
        if self
            .fake
            .state
            .borrow()
            .broken_reads
            .contains(&format!("seats:{room}"))
        {
            return Err(kernel_error("store.unavailable", json!({ "id": room })));
        }
        Ok(self.fake.seats_json(room))
    }
    fn seats_of(&self, carrier: &str) -> Result<Value, String> {
        self.fake.state.borrow_mut().reads += 1;
        self.fake.state.borrow_mut().seats_of_calls += 1;
        Ok(self.fake.seats_of_json(carrier))
    }
    fn get(&self, id: &str) -> Result<Value, String> {
        self.tick();
        let (view, answered) = self.view(id)?;
        self.touch(answered);
        self.fake.meanwhile(id);
        Ok(view)
    }

    fn get_with(&self, id: &str, ends: &[&str]) -> Result<Value, String> {
        self.tick();
        let (mut view, _) = self.view(id)?;
        self.fake.meanwhile(id);
        // as the kernel's `get-with`: `references` for the ends named only, none for no ends
        let o = view.as_object_mut().expect("a view is an object");
        let refs = o.remove("references").unwrap_or(json!({}));
        o.remove("referencesTruncated");
        if !ends.is_empty() {
            let mut kept = Map::new();
            let mut answered = 0;
            for e in ends {
                if let Some(t) = refs.get(*e) {
                    answered += t.as_array().map_or(0, |a| a.len().min(100));
                    kept.insert(e.to_string(), t.clone());
                }
            }
            self.touch(answered);
            o.insert("references".to_string(), Value::Object(kept));
        }
        Ok(view)
    }

    fn ends(&self, id: &str, end: &str, offset: u32, limit: u32) -> Result<Vec<String>, String> {
        self.tick();
        let out = (|| -> Result<Vec<String>, String> {
            let s = self.fake.state.borrow();
            if self.carrier && s.park.contains(id) {
                return Err(not_found(id));
            }
            if s.broken_ends.contains(&(id.to_string(), end.to_string())) {
                return Err(kernel_error("store.unavailable", json!({ "id": id })));
            }
            // an object the open order deleted lists its links to live objects
            let gone = match s.objects.get(id) {
                Some(_) => None,
                None => GONE.with(|g| g.borrow().get(id).map(|(o, _)| o.clone())),
            };
            if let Some(o) = &gone {
                if !carries_end(o, end) {
                    return Err(kernel_error("reference.unknown_end", json!({ "end": end })));
                }
                return Ok(o
                    .refs
                    .get(end)
                    .map(|v| {
                        v.iter()
                            .filter(|x| s.objects.contains_key(*x))
                            .skip(offset as usize)
                            .take(limit as usize)
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default());
            }
            let o = s.objects.get(id).ok_or_else(|| not_found(id))?;
            // as the kernel: an end the object's types lack is an error, not an empty list
            if !carries_end(o, end) {
                return Err(kernel_error("reference.unknown_end", json!({ "end": end })));
            }
            // as the kernel from 0.13.0-beta.1: `concerns` of a document that carries a task too is
            // declared by two other modules, so the bare name is ambiguous for this module
            if end == "concerns" && o.has(TASK) && o.has(DOCUMENT) {
                return Err(kernel_error("path.ambiguous", json!({ "end": end })));
            }
            Ok(o.refs
                .get(end)
                .map(|v| {
                    v.iter()
                        .skip(offset as usize)
                        .take(limit as usize)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default())
        })();
        if let Ok(v) = &out {
            self.touch(v.len());
        }
        out
    }

    fn order(&self, ops: &Value) -> Result<Value, String> {
        FAKE.with(|f| f.set(self.fake as *const Fake));
        self.wait_for_locks(ops)?;
        let level = Level::enter();
        let out = (|| -> Result<Value, String> {
            self.fake
                .state
                .borrow_mut()
                .log
                .push((self.carrier, ops.clone()));
            {
                let mut st = self.fake.state.borrow_mut();
                let who = if self.clerk {
                    "clerk"
                } else if self.carrier {
                    "system"
                } else {
                    "caller"
                };
                let depth = st.depth;
                st.writes.push((who, depth, ops.clone()));
            }
            let mut created = Map::new();
            let list = if ops.is_object() { &ops["ops"] } else { ops };
            let all = list.as_array().unwrap();
            // as tasks (`tasks.status_reserved`): nobody, the carriers included, closes a task with a
            // role; the module that attached it detaches it
            for o in all {
                let status = o["types"][TASK]["status"].as_str();
                let id = o["id"].as_str().unwrap_or("");
                if o["op"] == "update"
                    && matches!(status, Some("done" | "cancelled"))
                    && self.fake.exists(id)
                {
                    let role = self.fake.attr(id, TASK, "role");
                    let role = o["types"][TASK].get("role").cloned().unwrap_or(role);
                    if role.as_str().is_some_and(|r| !r.is_empty()) {
                        return Err(json!({ "error_id": "tasks.status_reserved", "status": 422,
                        "params": { "id": id, "status": status } })
                        .to_string());
                    }
                }
            }
            // as the kernel: an expected version is compared only for an object the order writes
            // (updates or deletes), against its version before the order; one that differs refuses
            // the whole order. An object with a version gets a new one once the order went through,
            // so a later order of the same call that expects the version read before is refused
            let written: BTreeSet<String> = all
                .iter()
                .filter(|o| o["op"] == "update" || o["op"] == "delete")
                .filter_map(|o| o["id"].as_str().map(String::from))
                .collect();
            // a held object is locked and compared as well, without a new version
            let held: BTreeSet<String> = all
                .iter()
                .filter(|o| o["op"] == "hold")
                .filter_map(|o| o["id"].as_str().map(String::from))
                .collect();
            let expect: Vec<(String, Value)> = ops["expectVersions"]
                .as_object()
                .map(|m| {
                    m.iter()
                        .filter(|(k, _)| written.contains(*k) || held.contains(*k))
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect()
                })
                .unwrap_or_default();
            for (id, want) in &expect {
                let current = {
                    let st = self.fake.state.borrow();
                    let now = st.objects.get(id).and_then(|o| o.version);
                    // in an explicit transaction: the version before its first write
                    st.tx.as_ref().and_then(|t| t.get(id).copied()).or(now)
                };
                if let Some(c) = current
                    && want.as_u64() != Some(c)
                {
                    return Err(kernel_error(
                        "version.changed",
                        json!({ "id": id, "expected": want.to_string(), "current": c.to_string() }),
                    ));
                }
            }
            // as the kernel: an assignment only alone in its order, with its holder link
            if all
                .iter()
                .any(|o| o["op"] == "create" && o["types"].get("base:Assignment").is_some())
                && (all.len() != 2 || all[1]["reference"] != "base:Assignment.holder")
            {
                return Err(error(
                    "assignment.alone",
                    "an assignment is created alone",
                    json!({}),
                    "",
                ));
            }
            for op in all {
                if op["id"]
                    .as_str()
                    .is_some_and(|id| self.fake.state.borrow().broken_writes.contains(id))
                {
                    return Err(kernel_error("store.refused", json!({ "id": op["id"] })));
                }
                // as the kernel from 0.13.0-beta.7: each op meets the protection as the order's
                // earlier ops left it
                self.refuse_protected_op(op, &created)?;
                if op["op"] == "clone" {
                    self.clone_op(op, &mut created)?;
                    continue;
                }
                let new_kernel = !self.fake.state.borrow().old_kernel;
                // a link with `replace`: the unlink hooks of the links it ends first, then those
                // of the link, all with `op` the link (as the kernel lays them out)
                let ended = if op["op"] == "link" && op["replace"] == true {
                    self.replaced_by(op, &created)
                } else {
                    vec![]
                };
                for u in &ended {
                    if let Some((hook, mut p)) = self.before_hook(u, &created) {
                        p["op"] = op.clone();
                        self.run_hook(hook, p)?;
                    }
                }
                if new_kernel && op["op"] == "create" && op["sameWholeAs"].is_string() {
                    self.whole_link_hooks(op, &created)?;
                }
                if let Some((hook, mut p)) = self.before_hook(op, &created) {
                    if op["replace"] == true {
                        p["op"] = op.clone();
                    }
                    self.run_hook(hook, p)?;
                }
                // a delete: the delete hooks of the parts it takes along over a reference foreign
                // to the module, after the object's own
                if new_kernel && op["op"] == "delete" {
                    self.part_delete_hooks(op)?;
                }
                if let Some(p) = self.types_hook(op, &created) {
                    self.run_hook("guardTypes", p)?;
                }
                self.apply(op, &mut created)?;
                for u in &ended {
                    if let Some(mut p) = self.after_hook(u, &created) {
                        p["op"] = op.clone();
                        self.run_hook("settleAccess", p)?;
                    }
                }
                if let Some(mut p) = self.after_hook(op, &created) {
                    if op["replace"] == true {
                        p["op"] = op.clone();
                    }
                    self.run_hook("settleAccess", p)?;
                }
            }
            for id in &written {
                let mut st = self.fake.state.borrow_mut();
                let before = st.objects.get(id).and_then(|o| o.version);
                if let (Some(t), Some(b)) = (st.tx.as_mut(), before) {
                    t.entry(id.clone()).or_insert(b);
                }
                if let Some(o) = st.objects.get_mut(id)
                    && let Some(v) = o.version.as_mut()
                {
                    *v += 1;
                }
            }
            Ok(Value::Object(created))
        })();
        let out = level.leave(out);
        if out.is_err() {
            self.fake.state.borrow_mut().refused_orders += 1;
        }
        out
    }

    /// As the kernel: for an id the open order deleted, the live references still pointing at it
    /// (no read right needed); for any other id a trial delete of it with its parts (refused for a
    /// frozen one or a whole with a frozen part, `object.frozen`), and `object.not_found` for an id
    /// that is unknown or that the caller does not read (`hidden`). The empty list answers what
    /// the order's own deletes leave in the way. Holders in `hidden` are not named to the caller
    /// (`more_hidden`).
    fn blockers(&self, ids: &[String]) -> Result<Value, String> {
        self.tick();
        let pending = PENDING.with(|p| p.borrow().clone());
        let mut found: Vec<(String, String, String, String)> = vec![];
        if ids.is_empty() {
            found = pending.clone();
        }
        for id in ids {
            if DELETED.with(|d| d.borrow().contains(id)) {
                found.extend(pending.iter().filter(|(.., x)| x == id).cloned());
                continue;
            }
            let unreadable = !self.carrier && self.fake.state.borrow().hidden.contains(id);
            if !self.fake.exists(id) || unreadable {
                return Err(not_found(id));
            }
            self.fake.refuse_frozen_delete(id)?;
            let set: BTreeSet<String> = std::iter::once(id.clone())
                .chain(self.fake.parts_of(id))
                .collect();
            found.extend(live_holders(&self.fake.state.borrow().objects, &set));
        }
        let hidden = &self.fake.state.borrow().hidden;
        let total = found.len();
        let seen: Vec<_> = found
            .into_iter()
            .filter(|(h, ..)| self.carrier || !hidden.contains(h))
            .collect();
        Ok(json!({
            "blockers": blocker_list(&seen),
            "total": seen.len(),
            "more_hidden": seen.len() < total,
        }))
    }

    fn me(&self) -> String {
        if self.clerk {
            CLERK.into()
        } else if self.carrier {
            CARRIER.into()
        } else {
            self.fake
                .state
                .borrow()
                .caller_as
                .clone()
                .unwrap_or_else(|| "me".into())
        }
    }

    fn query(&self, t: &str, filter: &Value) -> Result<Value, String> {
        self.tick();
        // the module's named filters over steps, as the catalog declares them
        let named: Option<&[&str]> = match filter["where"].as_str() {
            None | Some("") => None,
            Some("@projects:withSteps") => Some(&["planned", "active", "done", "cancelled"]),
            Some("@projects:withStartedSteps") => Some(&["active", "done"]),
            Some("@projects:withOpenSteps") => Some(&["planned", "active"]),
            Some("@projects:withDoneSteps") => Some(&["done"]),
            Some("@projects:rolesWithMinimum") => {
                let s = self.fake.state.borrow();
                let items: Vec<Value> = s
                    .objects
                    .iter()
                    .filter(|(_, o)| {
                        o.attrs
                            .get(ROLE_KIND)
                            .and_then(|a| a.get("minimum"))
                            .and_then(Value::as_u64)
                            .is_some_and(|m| m > 0)
                    })
                    .map(|(id, _)| json!({ "id": id }))
                    .collect();
                return Ok(json!({ "items": items, "next": null }));
            }
            Some(
                w @ ("@projects:repairQueue"
                | "@projects:repairInProgress"
                | "@projects:repairSeats"
                | "@projects:repairFindings"),
            ) => {
                let s = self.fake.state.borrow();
                let after = filter["after"].as_str().unwrap_or("");
                let limit = filter["limit"].as_u64().unwrap_or(100).clamp(1, 500) as usize;
                let set = |a: &Map<String, Value>, k: &str| a.get(k).is_some_and(|v| !v.is_null());
                let items: Vec<Value> = s
                    .objects
                    .iter()
                    .filter(|(id, o)| id.as_str() > after && o.has(PROJECT))
                    .filter(|(_, o)| {
                        o.attrs.get(NEEDS_REPAIR).is_some_and(|a| match w {
                            "@projects:repairInProgress" => set(a, "attemptAt"),
                            "@projects:repairFindings" => {
                                a.get("findingState") == Some(&json!("pending"))
                            }
                            // as module.ts declares it
                            "@projects:repairSeats" => {
                                let reason = a.get("repairReason").and_then(Value::as_str);
                                let pos = a.get("position").and_then(Value::as_str);
                                matches!(
                                    reason,
                                    Some(
                                        super::repair::REASON_SEATS
                                            | super::repair::REASON_SEATS_RELINK
                                    )
                                ) && pos.is_none_or(|p| p.is_empty() || p.starts_with("core"))
                                    && a.get("failures")
                                        .and_then(Value::as_i64)
                                        .is_none_or(|n| n < FAILURE_LIMIT)
                                    && !set(a, "findingState")
                            }
                            _ => a
                                .get("failures")
                                .and_then(Value::as_i64)
                                .is_none_or(|n| n < FAILURE_LIMIT),
                        })
                    })
                    .map(|(id, _)| json!({ "id": id }))
                    .take(limit)
                    .collect();
                // as the kernel: a full page names the last ID as `next`
                let next = if items.len() == limit {
                    items[limit - 1]["id"].clone()
                } else {
                    Value::Null
                };
                return Ok(json!({ "items": items, "next": next }));
            }
            Some("@projects:archivedProjects") => {
                let s = self.fake.state.borrow();
                let after = filter["after"].as_str().unwrap_or("");
                let limit = filter["limit"].as_u64().unwrap_or(100).clamp(1, 500) as usize;
                let items: Vec<Value> = s
                    .objects
                    .iter()
                    .filter(|(id, o)| id.as_str() > after && o.has(PROJECT))
                    .filter(|(_, o)| {
                        o.has(ARCHIVED)
                            || o.attrs.get(PROJECT).and_then(|a| a.get("status"))
                                == Some(&json!("archived"))
                    })
                    .map(|(id, _)| json!({ "id": id }))
                    .take(limit)
                    .collect();
                let next = if items.len() == limit {
                    items[limit - 1]["id"].clone()
                } else {
                    Value::Null
                };
                return Ok(json!({ "items": items, "next": next }));
            }
            Some(other) => panic!("the stand-in knows no filter {other}"),
        };
        let matching: BTreeSet<String> = match named {
            Some(statuses) => {
                let ids: Vec<String> = self.fake.state.borrow().objects.keys().cloned().collect();
                ids.into_iter()
                    .filter(|id| self.fake.has_step(id, statuses))
                    .collect()
            }
            None => BTreeSet::new(),
        };
        let s = self.fake.state.borrow();
        // as the kernel (feature `query-room`): `room` keeps the objects placed in that room (of
        // their own, by a rule or through a whole); a room the handle does not read, or none,
        // finds nothing; a `room` that is no ID, or one beside `equals`, is refused
        let room: Option<String> = match filter.get("room") {
            None | Some(Value::Null) => None,
            Some(Value::String(r)) if !filter["equals"].is_object() => Some(r.clone()),
            Some(r) => {
                return Err(kernel_error(
                    "query.bad_filter",
                    json!({ "room": r.to_string() }),
                ));
            }
        };
        let Some(want) = filter["equals"].as_object() else {
            // by ID, from after `after`, at most `limit`
            let after = filter["after"].as_str().unwrap_or("");
            let limit = filter["limit"].as_u64().unwrap_or(100) as usize;
            let with_references = filter["references"].as_bool() == Some(true);
            let wholes = if room.is_some() {
                s.wholes()
            } else {
                BTreeMap::new()
            };
            let in_room = |id: &str| {
                room.as_deref().is_none_or(|r| {
                    let unread = (self.carrier && s.park.contains(r))
                        || (!self.carrier && s.hidden.contains(r));
                    !unread
                        && s.objects.get(r).is_some_and(Obj::is_room)
                        && s.rooms_with(id, &wholes, WHOLE_DEPTH)
                            .iter()
                            .any(|x| x == r)
                })
            };
            // as the kernel: a supertype lists its subtypes' objects (`base:Carrier` accounts and
            // groups), and each item is the object's view without its references, as far as the
            // handle reads it
            let is_a = |o: &Obj| {
                o.has(t)
                    || (t == "base:Carrier"
                        && o.types.iter().any(|(x, _)| {
                            x == "base:Group" || (x.starts_with("base:") && x.ends_with("Account"))
                        }))
            };
            let ids: Vec<String> = s
                .objects
                .iter()
                .filter(|(id, o)| is_a(o) && id.as_str() > after)
                .filter(|(id, _)| named.is_none() || matching.contains(id.as_str()))
                .filter(|(id, _)| in_room(id))
                .map(|(id, _)| id.clone())
                .collect();
            let id_pages = s.id_pages;
            drop(s);
            if id_pages {
                let ids: Vec<String> = ids.into_iter().take(limit).collect();
                let mut page: Vec<Value> = vec![];
                for id in &ids {
                    let mut v = match self.view(id) {
                        Ok((v, _)) => v,
                        Err(e) if is_not_found(&e) => continue,
                        Err(_) => json!({ "id": id }),
                    };
                    if let Some(o) = v.as_object_mut()
                        && !with_references
                    {
                        o.remove("references");
                        o.remove("referencesTruncated");
                    }
                    page.push(v);
                }
                let next = if ids.len() == limit {
                    json!(ids[limit - 1])
                } else {
                    Value::Null
                };
                return Ok(json!({ "items": page, "next": next }));
            }
            let mut page: Vec<Value> = vec![];
            let mut more = false;
            for id in &ids {
                // an object the handle does not read is left out; one whose reading breaks is
                // listed by its ID (its own read fails then)
                let mut v = match self.view(id) {
                    Ok((v, _)) => v,
                    Err(e) if is_not_found(&e) => continue,
                    Err(_) => json!({ "id": id }),
                };
                if page.len() == limit {
                    more = true;
                    break;
                }
                if let Some(o) = v.as_object_mut()
                    && !with_references
                {
                    o.remove("references");
                    o.remove("referencesTruncated");
                }
                page.push(v);
            }
            let next = more.then(|| page[limit - 1]["id"].clone());
            return Ok(json!({ "items": page, "next": next }));
        };
        Ok(Value::Array(
            s.objects
                .iter()
                .filter(|(_, o)| o.has(t))
                .filter(|(_, o)| {
                    want.iter()
                        .all(|(k, v)| o.attrs.get(t).and_then(|a| a.get(k)) == Some(v))
                })
                .map(|(id, _)| json!({ "id": id }))
                .collect(),
        ))
    }

    fn rooms(&self) -> Result<Value, String> {
        Ok(json!({
            "projects": "room-projects",
            "projects/archive": "room-archive",
            "projects/attached": "room-attached",
            "projects/roles": "room-roles",
            "projects/folders": "room-folders",
        }))
    }

    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        self.tick();
        let s = self.fake.state.borrow();
        if !s.objects.contains_key(id) {
            return Ok(false);
        }
        // as the kernel from 0.13.0-beta.7: under a protection `may` answers `false` to every
        // art but reading, for everyone
        let kind = art.split('@').next().unwrap_or(art);
        if kind != "read" {
            drop(s);
            if self.write_protected(id).is_some() {
                return Ok(false);
            }
            return self.may_unprotected(id, art);
        }
        drop(s);
        self.may_unprotected(id, art)
    }

    /// Objects in ID order with their types, at most `limit` per page (`next` the last ID of a
    /// full page); child rooms with the first page.
    fn room_children(&self, room: &str, limit: u32, cursor: &str) -> Result<Value, String> {
        self.tick();
        let s = self.fake.state.borrow();
        let wholes = s.wholes();
        let all: Vec<Value> = s
            .objects
            .iter()
            .filter(|(id, o)| {
                !o.is_room()
                    && s.rooms_with(id, &wholes, WHOLE_DEPTH)
                        .iter()
                        .any(|r| r == room)
            })
            .filter(|(id, _)| cursor.is_empty() || id.as_str() > cursor)
            .map(|(id, o)| {
                // as the kernel: a group or account is listed with its supertype `base:Carrier`
                let mut types: Vec<String> = o.types.iter().map(|(t, _)| t.clone()).collect();
                if o.types.iter().any(|(t, _)| {
                    t == "base:Group" || (t.starts_with("base:") && t.ends_with("Account"))
                }) {
                    types.push("base:Carrier".into());
                }
                json!({ "id": id, "types": types })
            })
            .collect();
        let limit = (limit.max(1) as usize).min(s.objects_cap.unwrap_or(usize::MAX));
        let next = (all.len() > limit).then(|| all[limit - 1]["id"].clone());
        let objects: Vec<Value> = all.into_iter().take(limit).collect();
        let mut rooms: Vec<Value> = if cursor.is_empty() {
            s.objects
                .iter()
                .filter(|(_, o)| o.is_room() && o.room == room)
                .map(|(id, _)| json!({ "id": id }))
                .collect()
        } else {
            vec![]
        };
        let cap = s.rooms_cap.unwrap_or(500);
        let more = rooms.len() > cap;
        rooms.truncate(cap);
        Ok(json!({ "objects": objects, "rooms": rooms, "roomsMore": more, "next": next }))
    }

    fn system(&self) -> Result<Box<dyn Host + '_>, String> {
        impersonate("system")?;
        FAKE.with(|f| f.set(self.fake as *const Fake));
        {
            let mut st = self.fake.state.borrow_mut();
            let d = st.depth;
            st.handles.push(("system", d));
        }
        Ok(Box::new(Handle {
            fake: self.fake,
            carrier: true,
            clerk: false,
            made: Default::default(),
            protected: RefCell::new(Some(self.fake.state.borrow().protected.clone())),
        }))
    }

    fn clerk(&self) -> Result<Box<dyn Host + '_>, String> {
        impersonate("clerk")?;
        FAKE.with(|f| f.set(self.fake as *const Fake));
        {
            let mut st = self.fake.state.borrow_mut();
            let d = st.depth;
            st.handles.push(("clerk", d));
        }
        Ok(Box::new(Handle {
            fake: self.fake,
            carrier: true,
            clerk: true,
            made: Default::default(),
            protected: RefCell::new(Some(self.fake.state.borrow().protected.clone())),
        }))
    }

    fn now(&self) -> String {
        self.fake
            .state
            .borrow()
            .clock
            .clone()
            .unwrap_or_else(|| NOW.into())
    }
}

/// The time the stand-in's clock shows.
const NOW: &str = "2026-12-24T10:00:00Z";

/// The types `guardState` watches.
const STATE_TYPES_ALL: [&str; 4] = [ON_HOLD, CANCELLED, ARCHIVED, NEEDS_REPAIR];

/// The cursor of a removal of `id` at `phase`, with the mark of the object as it is now; read as
/// the carrier, outside the counted reads of a call.
fn cursor(f: &Fake, id: &str, phase: &str) -> String {
    let caller = f.caller();
    remove::cursor_of(caller.system().unwrap().as_ref(), id, phase)
}

fn error_id(e: &str) -> String {
    serde_json::from_str::<Value>(e).unwrap()["error_id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn rule(e: &str) -> String {
    serde_json::from_str::<Value>(e).unwrap()["params"]["rule"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

fn hint(e: &str) -> String {
    serde_json::from_str::<Value>(e).unwrap()["hint"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

fn status(e: &str) -> u64 {
    serde_json::from_str::<Value>(e).unwrap()["status"]
        .as_u64()
        .unwrap_or(0)
}

/// A transaction hook as the kernel calls it: one changed object of type `t` with the kinds of
/// change, written by the caller (`me`) and the module's account.
fn tx(t: &str, id: &str, kinds: &[&str]) -> Value {
    json!({
        "phase": "transaction",
        "type": t,
        "changed": [{ "id": id, "kinds": kinds, "deleted": false, "by": ["me", CARRIER] }],
        "page": 0,
        "pages": 1,
    })
}

/// `checkPlan` as the kernel runs it: as the module's first carrier.
fn check(f: &Fake, hook: &Value) -> Result<Value, String> {
    let caller = f.caller();
    let sys = caller.system().unwrap();
    dispatch(sys.as_ref(), "checkPlan", hook)
}

/// `guardPlan` in the caller's identity, before a link or unlink of `end` at `id` to `other`, or
/// before an update (`end` empty).
fn guard(f: &Fake, t: &str, on: &str, id: &str, end: &str, other: &str) -> Result<Value, String> {
    let mut p = json!({ "phase": "before", "on": on, "type": t, "id": id });
    if !end.is_empty() {
        p["end"] = json!(end);
        p["other"] = json!(other);
    }
    dispatch(&f.caller(), "guardPlan", &p)
}

/// Replaces the link at the end of `reference_name` from `id` with one to `to`.
fn relink(f: &Fake, id: &str, reference_name: &str, to: &str) {
    let end = reference(reference_name).0;
    for old in f.refs(id, end) {
        f.unlink(id, end, &old);
    }
    f.link(reference_name, id, to);
}

// ---------- createProject, addStep ----------

#[test]
fn create_project_makes_both_rooms_and_moves_the_project_into_its_room() {
    let f = Fake::new();
    f.put("ann", Obj::default());
    let out = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "Alpha", "projectManager": "me", "projectMembers": ["ann"] }),
    )
    .unwrap();
    let (p, r) = (
        out["project"].as_str().unwrap(),
        out["room"].as_str().unwrap(),
    );
    assert_eq!(f.placed(p), vec![r.to_string()]);
    assert_eq!(f.refs(r, "parent"), vec!["room-projects"]);
    assert_eq!(f.refs(p, "room"), vec![r.to_string()]);
    let read = f.refs(p, "attachedRoom")[0].clone();
    assert_eq!(f.refs(&read, "parent"), vec!["room-attached"]);
    // a new project has no status: its progress is computed, its state is the types attached
    assert_eq!(f.attr(p, PROJECT, "status"), Value::Null);
    // the project in the caller's identity; the parties it names as the module's account, since
    // the rights the hooks just granted the caller act only from its next call; rooms, groups
    // and moves in the hooks
    let own = f.own_writes();
    assert_eq!(own.len(), 2, "{own:?}");
    assert_eq!(own[0], ("caller", vec!["create".to_string()]));
    assert_eq!(
        own[1],
        (
            "system",
            ["create", "link", "link", "link"]
                .map(String::from)
                .to_vec()
        )
    );
    let parties: Vec<String> = f
        .state
        .borrow()
        .objects
        .iter()
        .filter(|(_, o)| o.has(PARTY))
        .map(|(id, _)| id.clone())
        .collect();
    assert!(
        parties
            .iter()
            .any(|x| f.refs(x, "partyProject") == vec![p.to_string()]
                && f.refs(x, "who") == vec!["ann".to_string()]),
        "ann is a party of the project"
    );
    // the end state keeps the room rules and the manager rule
    check(&f, &tx(PROJECT, p, &["create", "link"])).unwrap();
}

#[test]
fn the_caller_cannot_write_parties_of_the_project_it_creates_in_the_same_call() {
    // as the kernel: the rights of a call are fixed when it starts; the manager's group the hook
    // gives the caller acts only in its next call
    let f = Fake::new();
    f.put("ann", Obj::default());
    let h = f.caller();
    let out = h
        .order(&json!([{ "op": "create", "ref": "p", "room": ROOM_PROJECTS, "types": { PROJECT: { "name": "A" } } }]))
        .unwrap();
    let p = out["p"].as_str().unwrap().to_string();
    let e = h
        .order(&json!([{ "op": "create", "ref": "x", "sameRoomsAs": p, "types": { PARTY: {} } }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "rights.denied");
    // in a later call it may
    f.caller()
        .order(&json!([{ "op": "create", "ref": "y", "sameRoomsAs": p, "types": { PARTY: {} } }]))
        .unwrap();
}

#[test]
fn create_project_builds_rooms_with_kinds_and_seats_its_parties() {
    let f = Fake::new();
    f.put("ann", obj("base:PersonAccount", "room-root", json!({})));
    let out = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "Alpha", "projectManager": "me", "projectMembers": ["ann"] }),
    )
    .unwrap();
    let (p, r) = (
        out["project"].as_str().unwrap(),
        out["room"].as_str().unwrap().to_string(),
    );
    let read = f.refs(p, "attachedRoom")[0].clone();
    let general = f.refs(p, "generalRoom")[0].clone();
    assert_eq!(f.room_kind(&r).as_deref(), Some("projects:project"));
    assert_eq!(f.room_kind(&read).as_deref(), Some("projects:attached"));
    assert_eq!(f.room_kind(&general).as_deref(), Some("projects:general"));
    assert_eq!(f.seat_holders_of(&r, "members"), vec!["ann"]);
    assert_eq!(f.seat_holders_of(&r, "manager"), vec!["me"]);
    let mut part = f.seat_holders_of(&r, "participants");
    part.sort();
    assert_eq!(part, vec!["ann", "me"]);
    let mut readers = f.seat_holders_of(&read, "informed");
    readers.sort();
    assert_eq!(readers, vec!["ann", "me"]);
    // a member writes nothing in "General"
    assert!(f.seat_holders_of(&general, "editors").is_empty());
    // the seat groups carry the seat's profiles; the module keeps no group of its own
    let pair = |p: &str, room: &str| (p.to_string(), room.to_string());
    assert_eq!(
        f.assignments(&f.find(p, "members").unwrap()),
        vec![pair("projects:member", &r)]
    );
    assert_eq!(
        f.assignments(&f.find(p, "participants").unwrap()),
        vec![pair("projects:planReader", &r)]
    );
    assert!(f.find(p, "archived").is_none());
    // the derived references
    assert_eq!(f.refs(p, "projectManager"), vec!["me"]);
    assert_eq!(f.refs(p, "projectMembers"), vec!["ann"]);
    // a second run of the full build adds nothing
    assert_eq!(
        access::build_project(f.caller().system().unwrap().as_ref(), p).unwrap(),
        0
    );
}

#[test]
fn create_project_needs_the_creator_as_manager_or_an_admin() {
    let f = Fake::new();
    f.put("bob", obj("base:PersonAccount", "room-root", json!({})));
    let p = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "Alpha", "projectManager": "bob" }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    let created = tx(PROJECT, &p, &["create"]);
    let e = check(&f, &created).unwrap_err();
    assert_eq!(
        (error_id(&e), status(&e)),
        ("projects.not_permitted".into(), 404)
    );
    // a group of the creator at projectManager is enough, also through a group above it
    f.put(
        "team",
        obj("base:Group", "room-root", json!({ "name": "team" })),
    );
    f.put(
        "dept",
        obj("base:Group", "room-root", json!({ "name": "dept" })),
    );
    f.member_of("me", "team");
    f.member_of("team", "dept");
    let x = party_id(&f, &p, KEY_MANAGER, "bob");
    relink(&f, &x, "projects:Party.who", "dept");
    check(&f, &created).unwrap();
    // an administrator of projects names anyone
    relink(&f, &x, "projects:Party.who", "bob");
    assert!(check(&f, &created).is_err());
    f.admin();
    check(&f, &created).unwrap();
}

#[test]
fn a_project_created_outside_projects_is_refused() {
    let f = Fake::new();
    f.room("room-x", "room-projects");
    let e = f
        .caller()
        .order(&json!([{ "op": "create", "ref": "p", "room": "room-x", "types": { PROJECT: { "name": "X" } } }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_room");
}

#[test]
fn add_step_creates_the_step_and_its_two_rooms_without_writing_to_the_project() {
    let f = Fake::new();
    f.project(&[]);
    let out = dispatch(
        &f.caller(),
        "addStep",
        &json!({ "project": "p", "name": "Build", "start": "2026-12-01", "finish": "2026-12-05" }),
    )
    .unwrap();
    let (s, r) = (out["step"].as_str().unwrap(), out["room"].as_str().unwrap());
    assert_eq!(f.placed(s), vec!["room-p"]);
    assert_eq!(f.refs(r, "parent"), vec!["room-p"]);
    assert_eq!(f.refs(s, "room"), vec![r.to_string()]);
    assert_eq!(f.refs(s, "stepProject"), vec!["p"]);
    let read = f.refs(s, "attachedRoom")[0].clone();
    assert_eq!(f.refs(&read, "parent"), vec!["att-p"]);
    let orders = f.orders();
    assert!(
        !orders[0].0 && orders[0].1[0]["op"] == "create",
        "the caller's first order creates the step"
    );
    assert!(
        orders[1..].iter().all(|(carrier, _)| *carrier),
        "the rooms as the carrier"
    );
    assert!(
        !orders
            .iter()
            .any(|(_, ops)| ops.to_string().contains("\"update\"")),
        "no write probe"
    );
    check(&f, &tx(STEP, s, &["create", "link"])).unwrap();
}

// ---------- moveStep ----------

#[test]
fn move_step_moves_the_step_and_its_rooms_to_the_other_project() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.project_named("q", "active");
    let out = dispatch(
        &f.caller(),
        "moveStep",
        &json!({ "step": "s1", "project": "q", "expectVersions": { "s1": 3 } }),
    )
    .unwrap();
    assert_eq!(
        out,
        json!({ "step": "s1", "project": "q", "room": "room-s1" })
    );
    assert_eq!(f.refs("s1", "stepProject"), vec!["q"]);
    assert_eq!(f.refs("q", "steps"), vec!["s1"]);
    assert_eq!(f.refs("p", "steps"), vec!["s2"]);
    assert_eq!(
        f.placed("s1"),
        vec!["room-q"],
        "no longer in the old project room"
    );
    assert_eq!(f.refs("room-s1", "parent"), vec!["room-q"]);
    assert_eq!(f.refs("att-s1", "parent"), vec!["att-q"]);
    // the clerk places the step where its new whole lies, the caller relinks it, and the hook
    // settleAccess (as the module's account) ends the old placement and moves the rooms
    assert_eq!(
        f.own_writes(),
        vec![
            ("clerk", vec!["place".to_string()]),
            ("caller", vec!["link".to_string()]),
        ]
    );
    let writes = f.state.borrow().writes.clone();
    let caller = writes.iter().find(|(w, _, _)| *w == "caller").unwrap();
    assert_eq!(caller.2["expectVersions"], json!({ "s1": 3 }));
    assert_eq!(writes[0].2[0]["room"], "room-q");
    let hook: Vec<(String, String)> = writes
        .iter()
        .filter(|(w, d, _)| *w == "system" && *d > 0)
        .flat_map(|(_, _, ops)| ops.as_array().cloned().unwrap_or_default())
        .filter(|o| o["op"] == "remove" || o["op"] == "move")
        .map(|o| {
            (
                o["op"].as_str().unwrap().to_string(),
                o["room"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let want: Vec<(String, String)> = [("remove", "room-p"), ("move", "room-q"), ("move", "att-q")]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    assert_eq!(hook, want);
    // the end state passes the commit check for a caller who writes both projects
    check(&f, &tx(STEP, "s1", &["unlink", "link"])).unwrap();
}

#[test]
fn move_step_needs_write_on_both_projects() {
    for read_only in ["p", "q"] {
        let f = Fake::new();
        f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
        f.project_named("q", "active");
        f.state.borrow_mut().read_only.insert(read_only.into());
        // rights first: an unknown expected version does not hide the refusal
        let e = dispatch(
            &f.caller(),
            "moveStep",
            &json!({ "step": "s1", "project": "q", "expectVersions": { "other": 1 } }),
        )
        .unwrap_err();
        assert_eq!(
            (error_id(&e).as_str(), status(&e)),
            ("projects.not_permitted", 404)
        );
        assert!(f.orders().is_empty(), "nothing is written");
    }
}

#[test]
fn move_step_refuses_archived_projects_and_steps_with_dependencies() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.project_named("q", "archived");
    let mv = |step: &str, project: &str| {
        dispatch(
            &f.caller(),
            "moveStep",
            &json!({ "step": step, "project": project }),
        )
    };
    let e = mv("s1", "q").unwrap_err();
    assert_eq!(error_id(&e), "projects.completed");
    assert!(hint(&e).contains("reopen"), "{e}");
    f.set("q", PROJECT, "status", json!("active"));
    f.dependency("d", "s1", "s2", 0);
    for step in ["s1", "s2"] {
        let e = mv(step, "q").unwrap_err();
        assert_eq!(
            (error_id(&e).as_str(), rule(&e).as_str()),
            ("projects.schedule_violated", "project")
        );
    }
    // to its own project: nothing to do
    assert_eq!(mv("s2", "p").unwrap()["room"], json!("room-s2"));
    assert!(f.orders().is_empty());
}

// ---------- guardPlan: who changes the plan ----------

#[test]
fn guard_plan_relinking_a_step_needs_write_on_both_projects() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.project_named("q", "active");
    for read_only in ["p", "q"] {
        f.state.borrow_mut().read_only = BTreeSet::from([read_only.to_string()]);
        let e = guard(&f, STEP, "unlink", "s1", "stepProject", "p")
            .and_then(|_| guard(&f, STEP, "link", "s1", "stepProject", "q"))
            .unwrap_err();
        assert_eq!(
            (error_id(&e).as_str(), status(&e)),
            ("projects.not_permitted", 404),
            "{read_only}"
        );
        assert!(hint(&e).contains("moveStep"), "{e}");
    }
    f.state.borrow_mut().read_only.clear();
    guard(&f, STEP, "unlink", "s1", "stepProject", "p").unwrap();
    // a second project beside the first is refused: the unlink comes first
    let e = guard(&f, STEP, "link", "s1", "stepProject", "q").unwrap_err();
    assert_eq!(error_id(&e), "projects.end_taken", "{e}");
    f.unlink("s1", "stepProject", "p");
    guard(&f, STEP, "link", "s1", "stepProject", "q").unwrap();
    f.link("projects:Step.stepProject", "s1", "p");
    // other ends of a step are no change of the plan
    f.state.borrow_mut().read_only.insert("q".into());
    guard(&f, STEP, "link", "s1", "stepLead", "q").unwrap();
    // moveStep passes for a caller who writes both projects, and the end state passes checkPlan
    f.state.borrow_mut().read_only.clear();
    dispatch(
        &f.caller(),
        "moveStep",
        &json!({ "step": "s1", "project": "q" }),
    )
    .unwrap();
    check(&f, &tx(STEP, "s1", &["unlink", "link"])).unwrap();
}

#[test]
fn check_plan_refuses_a_step_relinked_without_its_rooms() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.project_named("q", "active");
    f.unlink("s1", "stepProject", "p");
    f.link("projects:Step.stepProject", "s1", "q");
    let e = check(&f, &tx(STEP, "s1", &["unlink", "link"])).unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_room");
    assert!(hint(&e).contains("moveStep"), "{e}");
}

#[test]
fn guard_plan_dependency_changes_need_write_on_the_project() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.dependency("d", "s1", "s2", 0);
    f.put(
        "new",
        obj(
            DEPENDENCY,
            "room-p",
            json!({ "kind": "finish_start", "lag": 0 }),
        ),
    );
    // a lead writes the successor, but not the project
    f.state.borrow_mut().read_only.insert("p".into());
    for (on, id, end, other) in [
        ("update", "d", "", ""),
        ("link", "d", "predecessor", "s1"),
        ("link", "new", "successor", "s2"),
        // before its successor: the predecessor's project stands in
        ("link", "new", "predecessor", "s1"),
    ] {
        let e = guard(&f, DEPENDENCY, on, id, end, other).unwrap_err();
        assert_eq!(
            (error_id(&e).as_str(), status(&e)),
            ("projects.not_permitted", 404),
            "{on} {id} {end}"
        );
    }
    f.state.borrow_mut().read_only.clear();
    guard(&f, DEPENDENCY, "update", "d", "", "").unwrap();
    guard(&f, DEPENDENCY, "link", "new", "successor", "s2").unwrap();
    // checkPlan reads as the module's account and does not ask the writer's rights
    f.state.borrow_mut().read_only.insert("p".into());
    check(&f, &tx(DEPENDENCY, "d", &["update"])).unwrap();
    assert!(f.orders().is_empty(), "the guards only read");
}

// ---------- checkPlan: rooms in their place ----------

#[test]
fn check_plan_accepts_project_and_step_rooms_in_their_place() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    check(&f, &tx(PROJECT, "p", &["update"])).unwrap();
    check(&f, &tx(PROJECT, "p", &["link"])).unwrap();
    check(&f, &tx(STEP, "s1", &["link"])).unwrap();
    check(&f, &tx(STEP, "s1", &["link"])).unwrap();
    assert!(f.orders().is_empty(), "the check writes nothing");
}

#[test]
fn check_plan_refuses_project_rooms_out_of_place() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.project_named("q", "active");
    f.put("room-dms", room_obj("room-root"));
    f.room("room-y", "room-projects");
    let hook = tx(PROJECT, "p", &["update"]);
    // another module's room, a step's room, another project's room
    for room in ["room-dms", "room-s1", "room-q"] {
        relink(&f, "p", "projects:Project.room", room);
        let e = check(&f, &hook).unwrap_err();
        assert_eq!(
            (error_id(&e).as_str(), status(&e)),
            ("projects.foreign_room", 422),
            "{room}"
        );
    }
    // a room below projects that is no one else's is in place, with the project lying in it
    relink(&f, "p", "projects:Project.room", "room-y");
    f.state.borrow_mut().objects.get_mut("p").unwrap().room = "room-y".into();
    check(&f, &hook).unwrap();
    relink(&f, "p", "projects:Project.room", "room-p");
    f.state.borrow_mut().objects.get_mut("p").unwrap().room = "room-p".into();
    // a placement of its own beside the project room breaks the invariant
    f.place("p", "room-y");
    let e = check(&f, &hook).unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_room");
    f.end_placement("p", "room-y").unwrap();
    // the read room: a step's read room, another project's read room
    for room in ["att-s1", "att-q", "room-y"] {
        relink(&f, "p", "projects:Project.attachedRoom", room);
        let e = check(&f, &hook).unwrap_err();
        assert_eq!(error_id(&e), "projects.foreign_room", "{room}");
    }
    relink(&f, "p", "projects:Project.attachedRoom", "att-p");
    check(&f, &hook).unwrap();
}

#[test]
fn check_plan_an_archived_project_room_lies_below_projects_or_the_archive() {
    let f = Fake::new();
    f.project(&[]);
    let hook = tx(PROJECT, "p", &["update"]);
    // a completed project keeps its room below projects
    f.set("p", PROJECT, "status", json!("archived"));
    check(&f, &hook).unwrap();
    // one an earlier version archived may keep it below projects/archive
    f.rehang("room-p", "room-archive");
    check(&f, &hook).unwrap();
    // an open project's room does not lie there
    f.set("p", PROJECT, "status", json!("active"));
    let e = check(&f, &hook).unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_room");
    assert!(hint(&e).contains("below projects"), "{e}");
}

#[test]
fn check_plan_refuses_step_rooms_out_of_place() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.room("room-y", "room-p");
    f.room("att-x", "room-p");
    let room_hook = tx(STEP, "s1", &["link"]);
    // the project room, another step's room
    for room in ["room-p", "room-s2"] {
        relink(&f, "s1", "projects:Step.room", room);
        let e = check(&f, &room_hook).unwrap_err();
        assert_eq!(error_id(&e), "projects.foreign_room", "{room}");
    }
    // a room below the project room that is no one else's is in place
    relink(&f, "s1", "projects:Step.room", "room-y");
    check(&f, &room_hook).unwrap();
    let read_hook = tx(STEP, "s1", &["link"]);
    // the project's read room, another step's read room, a room below the project room
    for room in ["att-p", "att-s2", "att-x"] {
        relink(&f, "s1", "projects:Step.attachedRoom", room);
        let e = check(&f, &read_hook).unwrap_err();
        assert_eq!(error_id(&e), "projects.foreign_room", "{room}");
    }
}

#[test]
fn check_plan_checks_every_trigger_of_an_order() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    relink(&f, "s1", "projects:Step.room", "room-p");
    // a plain update does not look at the rooms; the room event later in the order does
    check(&f, &tx(STEP, "s1", &["update"])).unwrap();
    let e = check(&f, &tx(STEP, "s1", &["update", "unlink", "link"])).unwrap_err();
    assert!(e.contains("\"projects.foreign_room\""), "{e}");
}

// ---------- removeStep ----------

#[test]
fn remove_step_deletes_it_with_dependencies_and_rooms_and_keeps_what_lay_only_there() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "done"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
        ("s3", "2026-12-09", "2026-12-10", "planned"),
    ]);
    f.dependency("d12", "s1", "s2", 0);
    f.dependency("d23", "s2", "s3", 0);
    // only in the step room; there and elsewhere; only in the step's read room; a room below
    f.put("doc", obj(DOCUMENT, "room-s2", json!({ "title": "Plan" })));
    f.put(
        "shared",
        obj(DOCUMENT, "room-dms", json!({ "title": "Offer" })),
    );
    f.place("shared", "room-s2");
    let mut mail = obj(DOCUMENT, "att-s2", json!({ "title": "Re: plan" }));
    mail.types = vec![("mail:Mail".into(), false)];
    f.put("mail", mail);
    f.room("room-sub", "room-s2");
    let out = dispatch(&f.caller(), "removeStep", &json!({ "id": "s2" })).unwrap();
    assert_eq!(
        out,
        json!({ "done": true, "cursor": null, "deletedRoom": "room-s2", "moved": 3, "removedDependencies": 2, "unassignedTasks": 0 })
    );
    assert!(!f.exists("s2") && !f.exists("d12") && !f.exists("d23"));
    assert!(!f.exists("room-s2") && !f.exists("att-s2"));
    assert_eq!(f.placed("doc"), vec!["room-p"]);
    assert_eq!(f.placed("shared"), vec!["room-dms"]);
    assert_eq!(
        f.placed("mail"),
        vec!["room-attached"],
        "not in the project's read room, which more people read"
    );
    assert_eq!(f.refs("room-sub", "parent"), vec!["room-p"]);
    let orders = f.orders();
    assert_eq!(orders.len(), 1);
    assert!(orders[0].0, "as the carrier, in one order");
}

/// `id` carries a task of `tasks` 0.8: `tasks:Task` with its marker `tasks:Open` and the record
/// `tasks:Escalation`, someone assigned to it.
fn open_task_on(f: &Fake, id: &str) {
    {
        let mut st = f.state.borrow_mut();
        let o = st.objects.get_mut(id).unwrap();
        for t in [TASK, TASK_MARKERS[0], TASK_MARKERS[1]] {
            o.types.push((t.into(), false));
        }
    }
    f.set(id, TASK, "status", json!("open"));
    f.link("tasks:Task.assignees", id, "ann");
}

#[test]
fn removing_a_step_or_a_dependency_with_an_open_task_takes_the_task_off_first() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "done"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.dependency("d12", "s1", "s2", 0);
    person(&f, "ann");
    open_task_on(&f, "s2");
    open_task_on(&f, "d12");
    // deleted directly, the kernel asks `delete` on the marker, which the module's account lacks
    let e = f
        .caller()
        .system()
        .unwrap()
        .order(&json!([{ "op": "delete", "id": "s2" }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "rights.denied");
    let before = f.orders().len();
    let out = dispatch(&f.caller(), "removeStep", &json!({ "id": "s2" })).unwrap();
    assert_eq!(out["done"], json!(true), "{out}");
    assert!(!f.exists("s2") && !f.exists("d12"));
    assert_eq!(f.orders().len() - before, 1, "in one order");
}

#[test]
fn a_finding_with_an_open_marker_is_settled() {
    let f = Fake::new();
    let (p, _) = closable(&f);
    finding_on(
        &f,
        &p,
        "open",
        "- [removal] An earlier build had begun to remove this project.",
    );
    for t in TASK_MARKERS {
        f.state
            .borrow_mut()
            .objects
            .get_mut(&p)
            .unwrap()
            .types
            .push((t.into(), false));
    }
    f.admin();
    dispatch(&f.caller(), "settleFinding", &json!({ "project": p })).unwrap();
    let o = f.obj(&p);
    assert!(!o.has(TASK), "the finding is off");
    assert!(
        TASK_MARKERS.iter().all(|m| !o.has(m)),
        "its marker and record went with it"
    );
}

#[test]
fn removing_an_area_with_an_open_task_takes_the_task_off_first() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    person(&f, "ann");
    open_task_on(&f, &costs);
    op(&f, "removeArea", json!({ "id": costs })).unwrap();
    assert!(!f.exists(&costs));
}

#[test]
fn remove_area_refuses_while_a_protecting_reference_points_at_the_area() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    f.put(
        "bill",
        obj("other:Record", "room-dms", json!({ "title": "Bill" })),
    );
    f.link("other:Record.about", "bill", &costs);
    let e = op(&f, "removeArea", json!({ "id": costs })).unwrap_err();
    assert_eq!(
        (error_id(&e), status(&e)),
        ("projects.referenced".into(), 409)
    );
    let params = &serde_json::from_str::<Value>(&e).unwrap()["params"];
    assert_eq!(
        params["blockers"],
        json!([{ "object": "bill", "type": "other:Record", "field": "about", "target": costs }])
    );
    assert!(hint(&e).contains("blockers"), "{e}");
}

/// Weak references (an item's `concerns`, a task's assignees, from `tasks` 0.8.0-alpha.8 and `dms`
/// 0.7.0-alpha.22 on) keep nothing from being removed: the links end with what is deleted, and
/// the tasks assigned to a group that goes are counted.
#[test]
fn remove_area_ends_weak_links_and_counts_the_tasks_that_lose_their_assignee() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    f.put(
        "bill",
        obj(DOCUMENT, "room-dms", json!({ "title": "Bill" })),
    );
    f.link("dms:Document.concerns", "bill", &costs);
    let out = op(&f, "removeArea", json!({ "id": costs })).unwrap();
    assert!(!f.exists(&costs));
    assert!(f.refs("bill", "concerns").is_empty(), "the link ended");
    assert_eq!(out["unassignedTasks"], json!(0));
}

#[test]
fn the_fake_keeps_links_on_delete_and_refuses_the_order_at_its_end() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.put(
        "offer",
        obj("other:Record", "room-dms", json!({ "title": "Offer" })),
    );
    f.link("other:Record.about", "offer", "s1");
    let sys = f.caller();
    let sys = sys.system().unwrap();
    // what still points at it, before and after the delete in the same order
    let b = sys.blockers(&["s1".to_string()]).unwrap();
    assert_eq!(b["blockers"][0]["object"], json!("offer"), "{b}");
    let e = sys
        .order(&json!([{ "op": "delete", "id": "s1" }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "object.referenced");
    let params = &serde_json::from_str::<Value>(&e).unwrap()["params"];
    assert_eq!(params["blockers"][0]["field"], json!("about"));
    // deleting the referencing object in the same order passes
    f.project(&[("s2", "2026-12-01", "2026-12-05", "planned")]);
    f.put(
        "memo",
        obj("other:Record", "room-dms", json!({ "title": "Memo" })),
    );
    f.link("other:Record.about", "memo", "s2");
    sys.order(&json!([{ "op": "delete", "id": "s2" }, { "op": "delete", "id": "memo" }]))
        .unwrap();
    assert!(!f.exists("s2") && !f.exists("memo"));
}

#[test]
fn deleting_a_project_through_the_right_on_one_of_its_state_types_is_refused() {
    // the kernel deletes the whole object when the delete right comes through a part type
    // (`delete` on OnHold, Archived or NeedsRepair) and runs the delete hooks of its types:
    // guardState lets a delete of the object pass to guardDelete, which refuses every project
    let f = Fake::new();
    let (p, _) = built(&f);
    op(&f, "holdProject", json!({ "project": p })).unwrap();
    for t in [ON_HOLD, ARCHIVED, NEEDS_REPAIR] {
        let params = json!({ "phase": "before", "on": "delete", "type": t, "id": p,
            "op": { "op": "delete", "id": p } });
        dispatch(&f.caller(), "guardState", &params).unwrap();
    }
    let params = json!({ "phase": "before", "on": "delete", "type": PROJECT, "id": p,
        "op": { "op": "delete", "id": p } });
    let e = dispatch(&f.caller(), "guardDelete", &params).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_deletable");
    // the fake runs guardDelete for the object as the kernel does, whatever type gives the right
    let e = f
        .caller()
        .order(&json!([{ "op": "delete", "id": p }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_deletable");
    assert!(f.exists(&p));
}

#[test]
fn remove_step_needs_delete_on_the_step() {
    // write on the project alone is not enough: the right is `delete` on the step
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.state.borrow_mut().no_delete.insert("s1".into());
    let e = dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap_err();
    assert_eq!(
        (error_id(&e), status(&e)),
        ("projects.not_permitted".into(), 404)
    );
    assert!(f.exists("s1") && f.orders().is_empty());
    f.state.borrow_mut().no_delete.clear();
    dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap();
    assert!(!f.exists("s1") && !f.exists("room-s1") && !f.exists("att-s1"));
}

// ---------- fileItem ----------

#[test]
fn file_item_links_and_places_a_rendered_document() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    let mut doc = obj(DOCUMENT, "room-dms", json!({ "title": "Offer" }));
    doc.types.push(("dms:Rendition".into(), false));
    f.put("doc", doc);
    let out = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "doc", "target": "s1" }),
    )
    .unwrap();
    assert_eq!(
        out,
        json!({ "linked": true, "placed": true, "room": "room-s1" })
    );
    assert_eq!(f.refs("doc", "concerns"), vec!["s1"]);
    assert_eq!(
        f.placed("doc"),
        vec!["room-dms", "room-s1"],
        "it stays in its own room"
    );
    let orders = f.orders();
    assert!(
        !orders[0].0 && orders[1].0,
        "linked by the caller, placed by the carrier"
    );
    assert_eq!(orders[1].1[0]["op"], json!("place"));
    // a second call links nothing twice and does not place again
    let out = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "doc", "target": "s1" }),
    )
    .unwrap();
    assert_eq!(
        out,
        json!({ "linked": false, "placed": false, "reason": "already" })
    );
    assert_eq!(f.refs("doc", "concerns").len(), 1);
}

/// From kernel 0.13.0-beta.3 on placing needs the right on one type the item was created with;
/// what `tasks` attaches later (`tasks:Open` on an open task, `tasks:Escalation`, a deadline) goes
/// along. Such an item is placed; one created as another type (a mail) is not.
#[test]
fn file_item_places_an_open_task_and_a_document_carrying_one() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    let mut task = obj(TASK, "room-tasks", json!({ "subject": "Call" }));
    task.types.push(("tasks:Open".into(), false));
    task.types.push(("tasks:Escalation".into(), false));
    f.put("task", task);
    let out = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "task", "target": "s1" }),
    )
    .unwrap();
    assert_eq!(out["placed"], json!(true), "{out}");
    assert!(f.placed("task").contains(&"room-s1".to_string()));
    let mut doc = obj(DOCUMENT, "room-dms", json!({ "title": "Offer" }));
    for t in [TASK, "tasks:Open", "tasks:Deadline"] {
        doc.types.push((t.into(), false));
    }
    f.put("doc", doc);
    let out = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "doc", "target": "s1" }),
    )
    .unwrap();
    assert_eq!(out["placed"], json!(true), "{out}");
    // a later type of another module that is not known to go along still keeps it out
    let mut other = obj(DOCUMENT, "room-dms", json!({ "title": "Ledger" }));
    other.types.push(("fibu:Voucher".into(), false));
    f.put("other", other);
    let out = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "other", "target": "s1" }),
    )
    .unwrap();
    assert_eq!(out["reason"], json!("subtype"), "{out}");
}

#[test]
fn file_item_links_but_does_not_place_subtypes_and_parts() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    // as the kernel shows a subtype: only mail:Mail in types, the document part in parts
    let mut mail = obj(DOCUMENT, "room-mail", json!({ "title": "Re: offer" }));
    mail.types = vec![("mail:Mail".into(), false)];
    f.put("mail", mail);
    let out = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "mail", "target": "p" }),
    )
    .unwrap();
    assert_eq!(
        out,
        json!({ "linked": true, "placed": false, "reason": "subtype" })
    );
    assert_eq!(f.placed("mail"), vec!["room-mail"]);
    f.put(
        "task",
        obj(TASK, "room-tasks", json!({ "subject": "Parent" })),
    );
    f.put(
        "sub",
        obj(TASK, "room-tasks", json!({ "subject": "Child" })),
    );
    f.link("tasks:Task.parent", "sub", "task");
    let out = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "sub", "target": "s1" }),
    )
    .unwrap();
    assert_eq!(out["reason"], json!("part"));
}

#[test]
fn file_item_to_a_project_places_into_the_project_room() {
    let f = Fake::new();
    f.project(&[]);
    let mut task = obj(TASK, "room-tasks", json!({ "subject": "Call" }));
    task.types.push(("tasks:Deadline".into(), false));
    f.put("task", task);
    let out = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "task", "target": "p" }),
    )
    .unwrap();
    assert_eq!(out["room"], json!("room-p"));
    assert_eq!(f.placed("task"), vec!["room-tasks", "room-p"]);
}

#[test]
fn file_item_attaches_a_frozen_item_at_the_target() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    let mut mail = obj(DOCUMENT, "room-mail", json!({ "title": "Re: offer" }));
    mail.types = vec![("mail:Mail".into(), false)];
    mail.frozen = true;
    f.put("mail", mail);
    // nobody writes a frozen item; reading it is enough to share it
    f.state.borrow_mut().read_only.insert("mail".into());
    let file = |target: &str| {
        dispatch(
            &f.caller(),
            "fileItem",
            &json!({ "item": "mail", "target": target }),
        )
    };
    assert_eq!(
        file("s1").unwrap(),
        json!({ "linked": true, "placed": false, "reason": "frozen" })
    );
    assert_eq!(f.refs("s1", "attachments"), vec!["mail"]);
    assert!(f.refs("mail", "concerns").is_empty());
    let orders = f.orders();
    assert_eq!(orders.len(), 1);
    assert!(!orders[0].0, "linked by the caller");
    assert_eq!(
        orders[0].1[0]["reference"],
        json!("projects:Step.attachments")
    );
    assert_eq!(file("s1").unwrap()["linked"], json!(false));
    assert_eq!(f.orders().len(), 1, "nothing written the second time");
    file("p").unwrap();
    assert_eq!(f.refs("p", "attachments"), vec!["mail"]);
    assert_eq!(
        f.orders()[1].1[0]["reference"],
        json!("projects:Project.attachments")
    );
    // without write on the target
    let f = Fake::new();
    f.project(&[]);
    let mut mail = obj(DOCUMENT, "room-mail", json!({ "title": "Re: offer" }));
    mail.frozen = true;
    f.put("mail", mail);
    f.state.borrow_mut().read_only.insert("p".into());
    let e = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "mail", "target": "p" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert!(f.orders().is_empty());
}

#[test]
fn file_item_already_linked_checks_the_version_on_the_placement() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.put("doc", obj(DOCUMENT, "room-dms", json!({ "title": "Plan" })));
    f.link("dms:Document.concerns", "doc", "s1");
    let out = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "doc", "target": "s1", "expectVersions": { "doc": 4 } }),
    )
    .unwrap();
    assert_eq!(
        out,
        json!({ "linked": false, "placed": true, "room": "room-s1" })
    );
    let (carrier, ops) = f.orders().last().unwrap().clone();
    assert!(carrier);
    assert_eq!(ops["expectVersions"], json!({ "doc": 4 }));
}

#[test]
fn file_item_finds_the_link_of_a_document_with_a_task_from_the_target() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.put("doc", obj(DOCUMENT, "room-dms", json!({ "title": "Plan" })));
    f.state
        .borrow_mut()
        .objects
        .get_mut("doc")
        .unwrap()
        .types
        .push((TASK.into(), false));
    f.set("doc", TASK, "title", json!("Review the plan"));
    f.link("dms:Document.concerns", "doc", "s1");
    // the bare end is ambiguous for the module, as the kernel answers it
    assert_eq!(
        error_id(&f.caller().ends("doc", "concerns", 0, 10).unwrap_err()),
        "path.ambiguous"
    );
    let out = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "doc", "target": "s1" }),
    )
    .unwrap();
    assert_eq!(out["linked"], json!(false), "{out}");
    assert_eq!(f.refs("s1", "documents"), vec!["doc"]);
}

// ---------- settleAttachments ----------

fn attach_hook(t: &str, id: &str, on: &str, item: &str) -> Value {
    json!({ "phase": "after", "on": on, "type": t, "id": id, "end": "attachments", "other": item })
}

fn settle_attachments(f: &Fake, t: &str, id: &str, on: &str, item: &str) -> Result<Value, String> {
    dispatch(
        &f.caller(),
        "settleAttachments",
        &attach_hook(t, id, on, item),
    )
}

#[test]
fn settle_attachments_places_into_the_read_room_and_removes_on_unlink() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.put(
        "doc",
        obj(DOCUMENT, "room-dms", json!({ "title": "Offer" })),
    );
    f.link("projects:Project.attachments", "p", "doc");
    settle_attachments(&f, PROJECT, "p", "link", "doc").unwrap();
    assert_eq!(f.placed("doc"), vec!["room-dms", "att-p"]);
    assert!(f.orders().iter().all(|(carrier, _)| *carrier));
    let n = f.orders().len();
    settle_attachments(&f, PROJECT, "p", "link", "doc").unwrap();
    assert_eq!(f.orders().len(), n, "placed already: nothing to do");
    // at a step: the step's read room
    f.link("projects:Step.attachments", "s1", "doc");
    settle_attachments(&f, STEP, "s1", "link", "doc").unwrap();
    assert_eq!(f.placed("doc"), vec!["room-dms", "att-p", "att-s1"]);
    // unlinked from the project: out of its read room
    f.unlink("p", "attachments", "doc");
    settle_attachments(&f, PROJECT, "p", "unlink", "doc").unwrap();
    assert_eq!(f.placed("doc"), vec!["room-dms", "att-s1"]);
}

#[test]
fn settle_attachments_keeps_the_last_placement() {
    let f = Fake::new();
    f.project(&[]);
    f.put("lone", obj(TASK, "att-p", json!({ "subject": "Call" })));
    settle_attachments(&f, PROJECT, "p", "unlink", "lone").unwrap();
    assert_eq!(f.placed("lone"), vec!["att-p"]);
    assert!(f.orders().is_empty());
}

#[test]
fn a_concerns_link_places_nothing_and_unlinking_attachments_ends_only_the_hooks_placement() {
    let f = Fake::new();
    f.project(&[]);
    f.put(
        "doc",
        obj(DOCUMENT, "room-dms", json!({ "title": "Offer" })),
    );
    // linked at concerns: no read room
    f.concern("doc", "p");
    assert_eq!(f.placed("doc"), vec!["room-dms"]);
    // filed into the project room (as fileItem does), then attached for reading
    f.place("doc", "room-p");
    f.link("projects:Project.attachments", "p", "doc");
    settle_attachments(&f, PROJECT, "p", "link", "doc").unwrap();
    assert_eq!(
        f.origins("doc"),
        vec![
            ("room-dms".to_string(), "own"),
            ("room-p".to_string(), "own"),
            ("att-p".to_string(), "own")
        ]
    );
    // while attachments still names it, an unlink event takes nothing
    settle_attachments(&f, PROJECT, "p", "unlink", "doc").unwrap();
    assert_eq!(f.placed("doc"), vec!["room-dms", "room-p", "att-p"]);
    // unlinked: only the read room's placement ends, the filed one stays
    f.unlink("p", "attachments", "doc");
    settle_attachments(&f, PROJECT, "p", "unlink", "doc").unwrap();
    assert_eq!(f.placed("doc"), vec!["room-dms", "room-p"]);
    assert!(f.orders().iter().all(|(carrier, _)| *carrier));
}

#[test]
fn settle_attachments_refuses_items_without_a_document_or_task_part() {
    let f = Fake::new();
    f.project(&[]);
    f.put(
        "note",
        obj("other:Note", "room-other", json!({ "text": "x" })),
    );
    // a note, and an item the carrier cannot read
    for item in ["note", "hidden"] {
        let e = settle_attachments(&f, PROJECT, "p", "link", item).unwrap_err();
        assert_eq!(
            (error_id(&e).as_str(), status(&e)),
            ("projects.wrong_type", 400),
            "{item}"
        );
    }
    // a mail is a document
    let mut mail = obj(DOCUMENT, "room-mail", json!({ "title": "Re: offer" }));
    mail.types = vec![("mail:Mail".into(), false)];
    mail.frozen = true;
    f.put("mail", mail);
    settle_attachments(&f, PROJECT, "p", "link", "mail").unwrap();
    assert_eq!(f.placed("mail"), vec!["room-mail", "att-p"]);
    // unlinking something that is gone changes nothing
    settle_attachments(&f, PROJECT, "p", "unlink", "hidden").unwrap();
}

// ---------- status hooks ----------

#[test]
fn every_module_error_has_a_hint() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    for (op, params) in [
        ("createProject", json!({})),
        ("addStep", json!({ "project": "p" })),
        (
            "addDependency",
            json!({ "predecessor": "s1", "successor": "s1" }),
        ),
        ("moveStep", json!({ "step": "s1" })),
        ("fileItem", json!({ "item": "s1", "target": "s1" })),
        ("settleAttachments", attach_hook(PROJECT, "p", "link", "s1")),
        ("repairAccess", json!({ "count": "yes" })),
        ("linkStepRooms", json!({ "project": "p" })),
        ("nothing", json!({})),
    ] {
        let e = dispatch(&f.caller(), op, &params).unwrap_err();
        assert!(!hint(&e).is_empty(), "{op}: {e}");
        let want = if error_id(&e) == "projects.dependency_cycle" {
            422
        } else {
            400
        };
        assert_eq!(status(&e), want, "{op}: {e}");
    }
}

#[test]
fn create_project_refuses_many_members_and_a_status() {
    let f = Fake::new();
    f.put("mgr", Obj::default());
    let members: Vec<String> = (0..11).map(|i| format!("m{i}")).collect();
    let e = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "Alpha", "projectManager": "mgr", "projectMembers": members }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.bad_params");
    assert!(hint(&e).contains("as parties afterwards"), "{e}");
    let e = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "Alpha", "projectManager": "mgr", "status": "archived" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.bad_params");
    assert!(f.orders().is_empty());
}

#[test]
fn add_dependency_creates_it_in_the_project_room() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    // the successor's own placement lies elsewhere; it lies in the project room through its project
    f.state.borrow_mut().objects.get_mut("s2").unwrap().room = "room-dms".into();
    let out = dispatch(
        &f.caller(),
        "addDependency",
        &json!({ "predecessor": "s1", "successor": "s2" }),
    )
    .unwrap();
    assert_eq!(f.obj(out["dependency"].as_str().unwrap()).room, "room-p");
}

#[test]
fn file_item_decides_on_other_types_by_the_carriers_view() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    // the caller may not read the mail part, so its view shows a plain document
    let mut mail = obj(DOCUMENT, "room-mail", json!({ "title": "Re: offer" }));
    mail.types = vec![("mail:Mail".into(), false)];
    f.put("mail", mail);
    f.state
        .borrow_mut()
        .hidden_from_caller
        .insert("mail:Mail".into());
    let out = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "mail", "target": "s1" }),
    )
    .unwrap();
    assert_eq!(
        out,
        json!({ "linked": true, "placed": false, "reason": "subtype" })
    );
    assert_eq!(f.placed("mail"), vec!["room-mail"]);
}

#[test]
fn file_item_attaches_a_frozen_item_also_when_it_concerns_the_target() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    let mut doc = obj(DOCUMENT, "room-dms", json!({ "title": "Signed" }));
    doc.frozen = true;
    f.put("doc", doc);
    f.link("dms:Document.concerns", "doc", "s1");
    let out = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "doc", "target": "s1" }),
    )
    .unwrap();
    assert_eq!(
        out,
        json!({ "linked": true, "placed": false, "reason": "frozen" })
    );
    // the concerns link places nothing; the link at attachments shares it for reading
    assert_eq!(f.refs("s1", "attachments"), vec!["doc"]);
}

#[test]
fn settle_attachments_needs_the_callers_read_on_every_part_it_shares() {
    let f = Fake::new();
    f.project(&[]);
    let mut task = obj(TASK, "room-tasks", json!({ "subject": "Call" }));
    task.attrs.insert("tasks:Deadline".into(), Map::new());
    f.put("task", task);
    f.state.borrow_mut().no_read.insert("task".into());
    let e = settle_attachments(&f, PROJECT, "p", "link", "task").unwrap_err();
    assert_eq!(
        (error_id(&e).as_str(), status(&e)),
        ("projects.not_permitted", 404)
    );
    assert_eq!(f.placed("task"), vec!["room-tasks"]);
    assert!(f.orders().is_empty());
    f.state.borrow_mut().no_read.clear();
    settle_attachments(&f, PROJECT, "p", "link", "task").unwrap();
    assert_eq!(f.placed("task"), vec!["room-tasks", "att-p"]);
}

#[test]
fn the_fake_ends_own_placements_only() {
    // as the kernel does: removing a room where a part has its own placement ends only that one;
    // a room it has solely through its whole is placement.owned
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    let sys = f.caller();
    let sys = sys.system().unwrap();
    sys.order(&json!([{ "op": "remove", "id": "s1", "room": "room-p" }]))
        .unwrap();
    assert_eq!(
        f.placed("s1"),
        vec!["room-p"],
        "still there through its project"
    );
    assert!(f.obj("s1").placements().is_empty());
    let e = sys
        .order(&json!([{ "op": "remove", "id": "s1", "room": "room-p" }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "placement.owned");
}

// ---------- addStep, addDependency ----------

#[test]
fn add_step_refused_without_write_on_the_project() {
    let f = Fake::new();
    f.project(&[]);
    f.state.borrow_mut().read_only.insert("p".into());
    let e = dispatch(
        &f.caller(),
        "addStep",
        &json!({ "project": "p", "name": "Build", "start": "2026-12-01", "finish": "2026-12-05" }),
    )
    .unwrap_err();
    assert_eq!(
        (error_id(&e).as_str(), status(&e)),
        ("projects.not_permitted", 404)
    );
    assert!(f.orders().is_empty(), "nothing is written");
}

#[test]
fn add_step_checks_its_own_dates_first() {
    let f = Fake::new();
    f.project(&[]);
    let e = dispatch(
        &f.caller(),
        "addStep",
        &json!({ "project": "p", "name": "x", "start": "2026-12-05", "finish": "2026-12-01" }),
    )
    .unwrap_err();
    assert_eq!(
        (error_id(&e).as_str(), rule(&e).as_str()),
        ("projects.schedule_violated", "order")
    );
    let e = dispatch(&f.caller(), "addStep", &json!({ "project": "p", "name": "x", "start": "2026-12-01", "finish": "2026-12-02", "milestone": true })).unwrap_err();
    assert_eq!(rule(&e), "milestone");
    assert!(f.orders().is_empty());
}

#[test]
fn add_dependency_links_two_steps() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    let out = dispatch(
        &f.caller(),
        "addDependency",
        &json!({ "predecessor": "s1", "successor": "s2" }),
    )
    .unwrap();
    let d = out["dependency"].as_str().unwrap();
    assert_eq!(f.obj(d).refs["successor"], vec!["s2"]);
    assert_eq!(f.obj(d).refs["predecessor"], vec!["s1"]);
    assert_eq!(f.attr(d, DEPENDENCY, "lag"), json!(0));
}

#[test]
fn add_dependency_refuses_cycles_also_with_negative_lag() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-03", "2026-12-08", "planned"),
        ("s3", "2026-12-04", "2026-12-09", "planned"),
    ]);
    f.dependency("d12", "s1", "s2", -3);
    f.dependency("d23", "s2", "s3", -5);
    let e = dispatch(
        &f.caller(),
        "addDependency",
        &json!({ "predecessor": "s3", "successor": "s1", "lag": -20 }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.dependency_cycle");
    let e = dispatch(
        &f.caller(),
        "addDependency",
        &json!({ "predecessor": "s1", "successor": "s1" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.dependency_cycle");
}

#[test]
fn add_dependency_refuses_duplicates_and_late_successors() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-05", "2026-12-08", "planned"),
    ]);
    let e = dispatch(
        &f.caller(),
        "addDependency",
        &json!({ "predecessor": "s1", "successor": "s2" }),
    )
    .unwrap_err();
    assert_eq!(rule(&e), "dependency");
    assert!(hint(&e).contains("earliest start"));
    assert_eq!(
        serde_json::from_str::<Value>(&e).unwrap()["params"]["earliestStart"],
        json!("2026-12-06")
    );
    dispatch(
        &f.caller(),
        "addDependency",
        &json!({ "predecessor": "s1", "successor": "s2", "lag": -1 }),
    )
    .unwrap();
    let e = dispatch(
        &f.caller(),
        "addDependency",
        &json!({ "predecessor": "s1", "successor": "s2", "lag": -1 }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.dependency_exists");
}

#[test]
fn add_dependency_refuses_steps_of_two_projects() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.put(
        "q",
        obj(
            PROJECT,
            "room-projects",
            json!({ "name": "Beta", "status": "active" }),
        ),
    );
    f.put("t1", obj(STEP, "room-projects", json!({ "name": "t1", "start": "2026-12-10", "finish": "2026-12-11", "status": "planned" })));
    f.link("projects:Step.stepProject", "t1", "q");
    let e = dispatch(
        &f.caller(),
        "addDependency",
        &json!({ "predecessor": "s1", "successor": "t1" }),
    )
    .unwrap_err();
    assert_eq!(rule(&e), "project");
}

// ---------- checkPlan: schedule rules ----------

#[test]
fn check_plan_rules() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.dependency("d", "s1", "s2", 0);
    let check = |id: &str, t: &str| check(&f, &tx(t, id, &["update"]));
    check("s1", STEP).unwrap();
    check("s2", STEP).unwrap();
    // move s1 later: the successor now starts too early
    f.state
        .borrow_mut()
        .objects
        .get_mut("s1")
        .unwrap()
        .attrs
        .get_mut(STEP)
        .unwrap()
        .insert("finish".into(), json!("2026-12-06"));
    assert_eq!(rule(&check("s1", STEP).unwrap_err()), "dependency");
    // a cancelled predecessor does not count
    f.state
        .borrow_mut()
        .objects
        .get_mut("s1")
        .unwrap()
        .attrs
        .get_mut(STEP)
        .unwrap()
        .insert("status".into(), json!("cancelled"));
    check("s2", STEP).unwrap();
    // but a dependency of a cancelled step still links two steps of the same project
    f.put(
        "q",
        obj(
            PROJECT,
            "room-p",
            json!({ "name": "Beta", "status": "active" }),
        ),
    );
    f.put("x", obj(STEP, "room-p", json!({ "name": "x", "start": "2026-12-20", "finish": "2026-12-21", "status": "planned" })));
    f.link("projects:Step.stepProject", "x", "q");
    f.dependency("dx", "s1", "x", 0);
    // the call on dependencies checks the dependency's own rules; its successor, which gets
    // `part` in the same order, is checked in the call on steps
    check("dx", DEPENDENCY).unwrap();
    let e = self::check(&f, &tx(STEP, "x", &["part"])).unwrap_err();
    assert_eq!(rule(&e), "project");
    // the same when the cancelled step itself is checked, e.g. after it moved to another project
    assert_eq!(rule(&check("s1", STEP).unwrap_err()), "project");
    f.delete("dx");
    f.state
        .borrow_mut()
        .objects
        .get_mut("s1")
        .unwrap()
        .attrs
        .get_mut(STEP)
        .unwrap()
        .insert("status".into(), json!("active"));
    // a lag of -1 makes it valid again; a changed lag is checked at the successor, which the
    // kernel gives `part` when a dependency of it changes
    f.state
        .borrow_mut()
        .objects
        .get_mut("d")
        .unwrap()
        .attrs
        .get_mut(DEPENDENCY)
        .unwrap()
        .insert("lag".into(), json!(-1));
    check("d", DEPENDENCY).unwrap();
    f.state
        .borrow_mut()
        .objects
        .get_mut("d")
        .unwrap()
        .attrs
        .get_mut(DEPENDENCY)
        .unwrap()
        .insert("lag".into(), json!(2));
    check("d", DEPENDENCY).unwrap();
    let e = self::check(&f, &tx(STEP, "s2", &["part"])).unwrap_err();
    assert_eq!(rule(&e), "dependency");
    // own rules
    f.state
        .borrow_mut()
        .objects
        .get_mut("s2")
        .unwrap()
        .attrs
        .get_mut(STEP)
        .unwrap()
        .insert("progress".into(), json!(120));
    let e = check("s2", STEP).unwrap_err();
    assert_eq!(rule(&e), "progress");
    assert!(hint(&e).contains("0 to 100"));
}

#[test]
fn check_plan_reads_as_carrier_and_ignores_deleted_steps() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    check(&f, &tx(STEP, "gone", &["update"])).unwrap();
    // an object deleted in the order is not read at all
    let mut deleted = tx(STEP, "s1", &["create", "delete"]);
    deleted["changed"][0]["deleted"] = json!(true);
    f.set("s1", STEP, "finish", json!("2026-11-01"));
    check(&f, &deleted).unwrap();
    assert!(f.orders().is_empty(), "the check writes nothing");
}

/// From kernel 0.13.0-beta.2 on (for a module naming such a `minKernel`), module code reads an
/// object its order deleted as it was, marked `"deleted": true`, and `ends` lists its links; the
/// module takes that as gone, as it takes `object.not_found`. An object the order created and
/// deleted again, and any deleted object once the order is over, stays not found.
#[test]
fn an_object_the_order_deleted_reads_as_gone() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-09", "planned"),
    ]);
    let level = Level::enter();
    let h = f.caller();
    f.delete("s1");
    let view = h.get("s1").unwrap();
    assert_eq!(view["deleted"], json!(true));
    assert_eq!(view["references"]["stepProject"], json!(["p"]));
    assert!(get_live(&h, "s1").unwrap().is_none());
    assert_eq!(
        h.ends("s1", "stepProject", 0, 10).unwrap(),
        vec!["p".to_string()]
    );
    check_step(&h, "s1").unwrap();
    // the live step reads as before
    assert!(get_live(&h, "s2").unwrap().is_some());
    // made and deleted in the same order: not found
    f.put("new", obj(STEP, "room-p", json!({ "name": "new" })));
    f.delete("new");
    assert!(is_not_found(&h.get("new").unwrap_err()));
    drop(level);
    assert!(is_not_found(&h.get("s1").unwrap_err()));
    assert!(get_live(&h, "s1").unwrap().is_none());
}

#[test]
fn check_plan_on_a_dependency_refuses_self_duplicate_and_cycle() {
    let commit = |f: &Fake, id: &str| check(f, &tx(DEPENDENCY, id, &["link"]));
    // a dependency of a step on itself, written directly (negative lag keeps the dates valid)
    let f = Fake::new();
    f.project(&[("a", "2026-12-01", "2026-12-05", "planned")]);
    f.dependency("self", "a", "a", -10);
    let e = commit(&f, "self").unwrap_err();
    assert_eq!(
        (error_id(&e).as_str(), status(&e)),
        ("projects.dependency_cycle", 422)
    );
    // a -> b -> a
    let f = Fake::new();
    f.project(&[
        ("a", "2026-12-01", "2026-12-05", "planned"),
        ("b", "2026-12-02", "2026-12-06", "planned"),
    ]);
    f.dependency("ab", "a", "b", -10);
    commit(&f, "ab").unwrap();
    f.dependency("ba", "b", "a", -10);
    assert_eq!(
        error_id(&commit(&f, "ba").unwrap_err()),
        "projects.dependency_cycle"
    );
    // the same pair twice
    let f = Fake::new();
    f.project(&[
        ("a", "2026-12-01", "2026-12-05", "planned"),
        ("b", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.dependency("d1", "a", "b", 0);
    f.dependency("d2", "a", "b", 0);
    let e = commit(&f, "d2").unwrap_err();
    assert_eq!(
        (error_id(&e).as_str(), status(&e)),
        ("projects.dependency_exists", 409)
    );
    assert!(f.orders().is_empty(), "the check only reads");
}

#[test]
fn check_plan_sees_only_the_end_state() {
    // both steps moved in one order: only the result counts, not the order of the updates
    let f = Fake::new();
    f.project(&[
        ("a", "2026-12-01", "2026-12-05", "planned"),
        ("b", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.dependency("d", "a", "b", 0);
    f.state
        .borrow_mut()
        .objects
        .get_mut("a")
        .unwrap()
        .attrs
        .get_mut(STEP)
        .unwrap()
        .insert("finish".into(), json!("2026-12-10"));
    f.state
        .borrow_mut()
        .objects
        .get_mut("b")
        .unwrap()
        .attrs
        .get_mut(STEP)
        .unwrap()
        .insert("start".into(), json!("2026-12-11"));
    f.state
        .borrow_mut()
        .objects
        .get_mut("b")
        .unwrap()
        .attrs
        .get_mut(STEP)
        .unwrap()
        .insert("finish".into(), json!("2026-12-12"));
    for id in ["a", "b"] {
        check(&f, &tx(STEP, id, &["update"])).unwrap();
    }
}

#[test]
fn check_plan_keeps_the_schedule_rules_when_a_room_event_comes_first() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.state
        .borrow_mut()
        .objects
        .get_mut("s1")
        .unwrap()
        .attrs
        .get_mut(STEP)
        .unwrap()
        .insert("finish".into(), json!("2026-11-01"));
    let e = check(&f, &tx(STEP, "s1", &["link", "update"])).unwrap_err();
    assert!(e.contains("\"projects.schedule_violated\""), "{e}");
}

/// A transaction hook with several changed objects of type `t`, each with its kinds.
fn tx_all(t: &str, changed: &[(&str, &[&str])]) -> Value {
    let list: Vec<Value> = changed
        .iter()
        .map(|(id, kinds)| json!({ "id": id, "kinds": kinds, "deleted": false, "by": "me" }))
        .collect();
    json!({ "phase": "transaction", "type": t, "changed": list, "page": 0, "pages": 1 })
}

#[test]
fn check_plan_runs_once_per_order_with_all_moved_steps() {
    // a chain of ten steps, all moved by five days in one order (a drag in the chart)
    let f = Fake::new();
    let ids: Vec<String> = (0..10).map(|i| format!("s{i}")).collect();
    let day = |k: i64| {
        (chrono::NaiveDate::from_ymd_opt(2027, 1, 1).unwrap() + chrono::Duration::days(k))
            .to_string()
    };
    let steps: Vec<(String, String, String)> = (0..10)
        .map(|i| (ids[i].clone(), day(2 * i as i64), day(2 * i as i64 + 1)))
        .collect();
    let list: Vec<(&str, &str, &str, &str)> = steps
        .iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str(), "planned"))
        .collect();
    f.project(&list);
    for i in 1..10 {
        f.dependency(&format!("d{i}"), &ids[i - 1], &ids[i], 0);
    }
    for (i, id) in ids.iter().enumerate() {
        f.set(id, STEP, "start", json!(day(2 * i as i64 + 5)));
        f.set(id, STEP, "finish", json!(day(2 * i as i64 + 6)));
    }
    let moved: Vec<(&str, &[&str])> = ids
        .iter()
        .map(|id| (id.as_str(), &["update"][..]))
        .collect();
    let before = f.reads();
    check(&f, &tx_all(STEP, &moved)).unwrap();
    let all_at_once = f.reads() - before;
    // one call reads no more than checking the steps one by one
    let before = f.reads();
    for id in &ids {
        check(&f, &tx(STEP, id, &["update"])).unwrap();
    }
    assert!(all_at_once <= f.reads() - before, "{all_at_once}");
    // the same step named by several dependencies is checked once
    let deps: Vec<(String, &[&str])> = (1..10)
        .map(|i| (format!("d{i}"), &["update"][..]))
        .collect();
    let deps: Vec<(&str, &[&str])> = deps.iter().map(|(d, k)| (d.as_str(), *k)).collect();
    check(&f, &tx_all(DEPENDENCY, &deps)).unwrap();
    // one step out of line refuses the whole order and names it
    f.set("s9", STEP, "start", json!(day(10)));
    let e = check(&f, &tx_all(STEP, &moved)).unwrap_err();
    assert_eq!(rule(&e), "dependency");
    assert_eq!(
        serde_json::from_str::<Value>(&e).unwrap()["params"]["dependency"],
        json!("d9")
    );
    assert!(f.orders().is_empty(), "the check only reads");
}

#[test]
fn check_plan_refuses_cycle_and_foreign_project() {
    let f = Fake::new();
    f.project(&[
        ("a", "2026-12-01", "2026-12-05", "planned"),
        ("b", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.dependency("ab", "a", "b", 0);
    check(&f, &tx(DEPENDENCY, "ab", &["create", "link"])).unwrap();
    // b -> a closes a cycle (a negative lag keeps the dates valid)
    f.dependency("ba", "b", "a", -10);
    let e = check(
        &f,
        &tx_all(
            DEPENDENCY,
            &[("ab", &["update"][..]), ("ba", &["create", "link"][..])],
        ),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.dependency_cycle");
    f.delete("ba");
    // a step of another project
    f.project_named("q", "active");
    f.put("x", obj(STEP, "room-q", json!({ "name": "x", "start": "2026-12-20", "finish": "2026-12-21", "status": "planned" })));
    f.link("projects:Step.stepProject", "x", "q");
    f.dependency("bx", "b", "x", 0);
    // the dependency's own rules hold; its successor, which the kernel gives `link` and `part` in
    // the same order, is of another project
    check(&f, &tx(DEPENDENCY, "bx", &["link"])).unwrap();
    let e = check(
        &f,
        &tx_all(STEP, &[("x", &["link", "part"][..]), ("b", &["link"][..])]),
    )
    .unwrap_err();
    assert_eq!(
        (error_id(&e).as_str(), rule(&e).as_str()),
        ("projects.schedule_violated", "project")
    );
}

#[test]
fn the_schedule_of_a_new_dependency_is_checked_at_its_steps() {
    let f = Fake::new();
    f.project(&[
        ("a", "2026-12-01", "2026-12-05", "planned"),
        ("b", "2026-12-03", "2026-12-08", "planned"),
    ]);
    f.dependency("ab", "a", "b", 0);
    // the call on dependencies checks the dependency's own rules
    check(&f, &tx(DEPENDENCY, "ab", &["create", "link"])).unwrap();
    // the successor gets `part` and `link` in the same order: its call refuses the dates
    let e = check(&f, &tx(STEP, "b", &["link", "part"])).unwrap_err();
    assert_eq!(
        (error_id(&e).as_str(), rule(&e).as_str()),
        ("projects.schedule_violated", "dependency")
    );
    // so does the call on the predecessor, linked at its other end
    let e = check(&f, &tx(STEP, "a", &["link"])).unwrap_err();
    assert_eq!(rule(&e), "dependency");
    // a dependency type attached to an object that existed already: its successor is checked in
    // the call on dependencies
    let mut dep = tx(DEPENDENCY, "ab", &["attach"]);
    dep["changed"][0]["attached"] = json!([DEPENDENCY]);
    let e = check(&f, &dep).unwrap_err();
    assert_eq!(rule(&e), "dependency");
    // another type attached to a dependency: its successor's call checks the schedule, not this one
    dep["changed"][0]["attached"] = json!(["other:Facet"]);
    check(&f, &dep).unwrap();
}

#[test]
fn a_change_to_a_part_runs_the_hooks_of_the_whole() {
    // a dependency is a part of its successor: changing its lag reaches the successor's
    // transaction hook as `part`, and the step's schedule is checked again
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.dependency("d", "s1", "s2", 0);
    check(&f, &tx(STEP, "s2", &["part"])).unwrap();
    f.set("d", DEPENDENCY, "lag", json!(3));
    let e = check(&f, &tx(STEP, "s2", &["part"])).unwrap_err();
    assert_eq!(
        (error_id(&e).as_str(), rule(&e).as_str()),
        ("projects.schedule_violated", "dependency")
    );
    // a project whose step changed gets `part` as well; its own rules still hold
    check(&f, &tx(PROJECT, "p", &["part"])).unwrap();
}

#[test]
fn check_plan_manager_rule_asks_every_writer_but_the_modules_account() {
    let f = Fake::new();
    person(&f, "bob");
    let p = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "Alpha", "projectManager": "me" }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    let by = |by: Value| {
        let mut h = tx(PROJECT, &p, &["create", "link"]);
        h["changed"][0]["by"] = by;
        h
    };
    // the creator manages it; the module's account counts for nobody
    check(&f, &by(json!(["me", CARRIER]))).unwrap();
    check(&f, &by(json!(CARRIER))).unwrap();
    // another account that wrote the new project must manage it as well
    for who in [json!("bob"), json!(["me", "bob"])] {
        let e = check(&f, &by(who.clone())).unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{who}");
    }
    // only on creation
    let mut later = by(json!("bob"));
    later["changed"][0]["kinds"] = json!(["update"]);
    check(&f, &later).unwrap();
}

/// `id`, a person's account holding `projects:admin` itself, assigned at `projects`.
fn admin_person(f: &Fake, id: &str) {
    person(f, id);
    let a = format!("asg-admin-{id}");
    f.put(
        &a,
        obj(
            "base:Assignment",
            "room-projects",
            json!({ "profile": "projects:admin" }),
        ),
    );
    f.link("base:Assignment.holder", &a, id);
}

#[test]
fn two_administrators_assigned_as_persons_each_act_as_one() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.admin();
    admin_person(&f, "bob");
    f.caller()
        .system()
        .unwrap()
        .order(&attach(NEEDS_REPAIR, &p))
        .unwrap();
    // the second administrator: the first one's assignment, held by a person, is passed over
    f.state.borrow_mut().caller_as = Some("bob".into());
    let out = dispatch(&f.caller(), "retryRepair", &json!({ "project": p })).unwrap();
    assert_eq!(out["queued"], json!(true));
    repair(&f, json!({ "project": p })).unwrap();
    // a member is no administrator
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = dispatch(&f.caller(), "retryRepair", &json!({ "project": p })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}

#[test]
fn a_member_resuming_a_project_is_not_permitted() {
    let f = Fake::new();
    let (p, _) = built(&f);
    op(&f, "holdProject", json!({ "project": p })).unwrap();
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = op(&f, "resumeProject", json!({ "project": p })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}

#[test]
fn an_administrator_creates_a_project_for_another_manager() {
    let f = Fake::new();
    admin_person(&f, "bob");
    person(&f, "lee");
    // through the operation, as bob, naming lee
    f.state.borrow_mut().caller_as = Some("bob".into());
    let p = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "For Lee", "projectManager": "lee" }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    f.state.borrow_mut().caller_as = None;
    let manager = f.find(&p, "manager").unwrap();
    assert_eq!(f.members(&manager), vec!["lee"]);
    // by plain order: the manager rule asks bob, who administers projects
    let mut h = tx(PROJECT, &p, &["create", "link"]);
    h["changed"][0]["by"] = json!("bob");
    check(&f, &h).unwrap();
    // and a person who neither manages nor administers is refused
    person(&f, "eve");
    h["changed"][0]["by"] = json!("eve");
    let e = check(&f, &h).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}

#[test]
fn a_party_naming_no_account_in_a_role_with_access_is_refused_as_such() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.put(
        "pat",
        obj("base:Person", "room-root", json!({ "lastName": "Doe" })),
    );
    let member = role_of(&f, KEY_MEMBER);
    // the hooks pass over it (it holds no membership); the parties' check refuses it
    f.caller()
        .order(&party(&f, &p, &member, Some("pat")))
        .unwrap();
    let e = check_parties_of(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.party_needs_account");
    // the repair passes over it as well
    f.admin();
    repair(&f, json!({ "project": p })).unwrap();
}

#[test]
fn attaching_the_type_counts_as_creating_it() {
    let f = Fake::new();
    person(&f, "bob");
    let p = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "Alpha", "projectManager": "me" }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    let attached = |types: Value| {
        let mut h = tx(PROJECT, &p, &["attach"]);
        h["changed"][0]["attached"] = types;
        h["changed"][0]["by"] = json!("bob");
        h
    };
    // the project type attached to an object of bob's: the manager rule asks bob
    let e = check(&f, &attached(json!([PROJECT]))).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    // another type attached: no new project
    check(&f, &attached(json!(["other:Facet"]))).unwrap();
    // a dependency type attached outside the project room: its room is checked as on create
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.room("room-o", "room-projects");
    f.dependency("d", "s1", "s2", 0);
    f.state.borrow_mut().objects.get_mut("d").unwrap().room = "room-o".into();
    let mut dep = tx(DEPENDENCY, "d", &["attach"]);
    dep["changed"][0]["attached"] = json!([DEPENDENCY]);
    assert_eq!(
        error_id(&check(&f, &dep).unwrap_err()),
        "projects.foreign_room"
    );
    check(&f, &tx(DEPENDENCY, "d", &["update"])).unwrap();
}

#[test]
fn a_new_project_without_a_named_writer_is_refused() {
    let f = Fake::new();
    let p = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "Alpha", "projectManager": "me" }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    for by in [json!([]), Value::Null] {
        let mut h = tx(PROJECT, &p, &["create"]);
        h["changed"][0]["by"] = by.clone();
        let e = check(&f, &h).unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{by}");
    }
    // an update without `by` checks the rooms only
    let mut h = tx(PROJECT, &p, &["update"]);
    h["changed"][0]["by"] = json!([]);
    check(&f, &h).unwrap();
}

#[test]
fn every_operation_that_writes_as_the_carrier_checks_the_caller_first() {
    for (op, params) in [
        (
            "addStep",
            json!({ "project": "p", "name": "x", "start": "2026-12-10", "finish": "2026-12-11" }),
        ),
        (
            "addDependency",
            json!({ "predecessor": "s1", "successor": "s2" }),
        ),
        ("moveStep", json!({ "step": "s1", "project": "q" })),
        ("removeStep", json!({ "id": "s1" })),
        ("fileItem", json!({ "item": "doc", "target": "p" })),
        ("fileItem", json!({ "item": "doc", "target": "s1" })),
    ] {
        let f = Fake::new();
        f.project(&[
            ("s1", "2026-12-01", "2026-12-05", "planned"),
            ("s2", "2026-12-06", "2026-12-08", "planned"),
        ]);
        f.project_named("q", "active");
        f.put("room-dms", room_obj("room-root"));
        f.put(
            "doc",
            obj(DOCUMENT, "room-dms", json!({ "title": "Offer" })),
        );
        // the caller reads everything but writes neither the project nor its steps
        f.state.borrow_mut().read_only =
            BTreeSet::from(["p".to_string(), "s1".to_string(), "s2".to_string()]);
        let e = dispatch(&f.caller(), op, &params).unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{op}: {e}");
        assert!(
            f.orders().is_empty(),
            "{op}: nothing written, as the carrier neither"
        );
    }
    // reopenProject and repairAccess ask membership in `manager` or projects:admin first; see
    // reopen_project_only_for_the_manager_group_or_an_admin and repair_access_only_for_an_admin
}

// ---------- removing, rights, versions, status ----------

#[test]
fn remove_refused_without_delete_on_the_step() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.state.borrow_mut().read_only.insert("s1".into());
    assert_eq!(
        error_id(&dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap_err()),
        "projects.not_permitted"
    );
    assert!(f.exists("s1") && f.orders().is_empty());
}

#[test]
fn file_item_needs_write_on_item_and_target() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.put(
        "doc",
        obj(DOCUMENT, "room-dms", json!({ "title": "Offer" })),
    );
    f.state.borrow_mut().read_only.insert("doc".into());
    assert_eq!(
        error_id(
            &dispatch(
                &f.caller(),
                "fileItem",
                &json!({ "item": "doc", "target": "s1" })
            )
            .unwrap_err()
        ),
        "projects.not_permitted"
    );
    f.state.borrow_mut().read_only = BTreeSet::from(["s1".to_string()]);
    assert_eq!(
        error_id(
            &dispatch(
                &f.caller(),
                "fileItem",
                &json!({ "item": "doc", "target": "s1" })
            )
            .unwrap_err()
        ),
        "projects.not_permitted"
    );
    assert_eq!(f.obj("doc").room, "room-dms");
    assert!(f.orders().is_empty(), "nothing is written");
}

#[test]
fn expected_versions_go_to_the_callers_order() {
    let f = Fake::new();
    f.project(&[]);
    dispatch(&f.caller(), "addStep", &json!({ "project": "p", "name": "Build", "start": "2026-12-01", "finish": "2026-12-05", "expectVersions": { "p": 7 } })).unwrap();
    let (carrier, ops) = f.orders()[0].clone();
    assert!(!carrier);
    assert_eq!(ops["expectVersions"], json!({ "p": 7 }));
    assert_eq!(ops["ops"][0]["op"], json!("create"));
}

#[test]
fn expected_versions_of_objects_not_written_are_refused() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    let e = dispatch(
        &f.caller(),
        "addDependency",
        &json!({ "predecessor": "s1", "successor": "s2", "expectVersions": { "p": 3 } }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.bad_params");
    assert!(hint(&e).contains("s1, s2"), "{e}");
    assert!(f.orders().is_empty());
    // fileItem on an item that is already filed and in place writes nothing
    f.put("doc", obj(DOCUMENT, "room-s1", json!({ "title": "Plan" })));
    f.link("dms:Document.concerns", "doc", "s1");
    let e = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "doc", "target": "s1", "expectVersions": { "doc": 2 } }),
    )
    .unwrap_err();
    assert!(hint(&e).contains("writes nothing"), "{e}");
}

// ---------- access: groups, memberships, assignments, archive ----------

/// A project made by `createProject` with `me` as its manager and `ann` as a member, and a step
/// made by `addStep` with `lee` as its lead; returns (project, step).
fn built(f: &Fake) -> (String, String) {
    for who in ["ann", "lee"] {
        f.put(who, obj("base:PersonAccount", "room-root", json!({})));
    }
    let p = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "Alpha", "projectManager": "me", "projectMembers": ["ann"] }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    let s = dispatch(
        &f.caller(),
        "addStep",
        &json!({ "project": p, "name": "Build", "start": "2026-12-01", "finish": "2026-12-05", "stepLead": "lee" }),
    )
    .unwrap()["step"]
        .as_str()
        .unwrap()
        .to_string();
    (p, s)
}

/// As `built`: earlier builds named manager and members at `projectManager` and
/// `projectMembers`; those derive from the seats now, so a project is built the one way.
fn built_legacy(f: &Fake) -> (String, String) {
    built(f)
}

#[test]
fn add_step_seats_its_lead_and_the_seats_that_follow_it() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let room = f.refs(&s, "room")[0].clone();
    let read = f.refs(&s, "attachedRoom")[0].clone();
    let project_room = f.refs(&p, "room")[0].clone();
    // the rooms have their kinds
    assert_eq!(f.room_kind(&room).as_deref(), Some("projects:step"));
    assert_eq!(f.room_kind(&read).as_deref(), Some("projects:stepAttached"));
    // the seat `lead` of the step room, with the profile `lead` there; the kernel derives
    // `stepLead`
    let lead = f.find(&s, "lead").expect("seat lead");
    assert_eq!(f.obj(&lead).room, room);
    assert_eq!(f.members(&lead), vec!["lee"]);
    assert_eq!(
        f.assignments(&lead),
        vec![("projects:lead".to_string(), room.clone())]
    );
    assert_eq!(f.refs(&s, "stepLead"), vec!["lee"]);
    // the lead reads the step's attachments and the project's plan
    assert_eq!(f.seat_holders_of(&read, "informed"), vec!["lee"]);
    assert!(
        f.seat_holders_of(&project_room, "participants")
            .contains(&"lee".to_string())
    );
    // the step lies of its own in the project room only
    let own = f.obj(&s).placements();
    assert_eq!(own, f.refs(&p, "room"));
}

#[test]
fn the_derived_references_are_written_by_the_kernel_only() {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.put("bo", obj("base:PersonAccount", "room-root", json!({})));
    assert_eq!(f.refs(&p, "projectManager"), vec!["me"]);
    assert_eq!(f.refs(&p, "projectMembers"), vec!["ann"]);
    for ops in [
        json!([{ "op": "link", "reference": "projects:Project.projectMembers", "from": p, "to": "bo" }]),
        json!([{ "op": "link", "reference": "projects:Step.stepLead", "from": s, "to": "bo" }]),
        json!([{ "op": "unlink", "id": s, "end": "stepLead", "target": "lee" }]),
    ] {
        let e = f.caller().order(&ops).unwrap_err();
        assert_eq!(error_id(&e), "attribute.derived", "{ops}");
    }
    // nobody seats by hand: the seats are filled by the module's operations only
    let room = f.refs(&p, "room")[0].clone();
    let e = f
        .caller()
        .order(&json!([{ "op": "seat", "room": room, "seat": "members", "holder": "bo" }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "seat.operation_only");
}

#[test]
fn a_legacy_archived_status_counts_as_archived_and_reopen_lifts_it() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let blocked = |f: &Fake| blocked(f, &p);
    // the deprecated status of an earlier build still counts while no state type is attached
    // (only the module's account still writes it); nothing protects the project until the
    // repair queue converts it
    f.caller()
        .system()
        .unwrap()
        .order(
            &json!([{ "op": "update", "id": p, "types": { PROJECT: { "status": "archived" } } }]),
        )
        .unwrap();
    assert!(!blocked(&f));
    let st = op(&f, "projectState", json!({ "project": p })).unwrap();
    assert_eq!(st["state"], json!("archived"), "{st}");
    assert!(st.get("protectionLifted").is_none(), "{st}");
    // the manager reopens it; the legacy value goes
    f.state.borrow_mut().read_only.insert(p.clone());
    let out = dispatch(&f.caller(), "reopenProject", &json!({ "project": p })).unwrap();
    assert_eq!(
        out,
        json!({ "project": p, "states": [], "changed": true, "reopened": true })
    );
    assert!(!blocked(&f));
    assert_eq!(f.refs(&room, "parent"), vec!["room-projects"]);
    assert_eq!(f.attr(&p, PROJECT, "status"), Value::Null);
    let again = dispatch(&f.caller(), "reopenProject", &json!({ "project": p })).unwrap();
    assert_eq!(again["reopened"], json!(false));
    // a status is no longer given
    let e = dispatch(
        &f.caller(),
        "reopenProject",
        &json!({ "project": p, "status": "planned" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.bad_params");
}

#[test]
fn reopen_project_only_for_the_manager_group_or_an_admin() {
    let f = Fake::new();
    let (p, _) = built_legacy(&f);
    f.caller()
        .system()
        .unwrap()
        .order(
            &json!([{ "op": "update", "id": p, "types": { PROJECT: { "status": "archived" } } }]),
        )
        .unwrap();
    // `me` leaves the seat manager (any holder may)
    let room = f.refs(&p, "room")[0].clone();
    f.caller()
        .order(&json!([{ "op": "unseat", "room": room, "seat": "manager", "holder": "me" }]))
        .unwrap();
    let e = dispatch(&f.caller(), "reopenProject", &json!({ "project": p })).unwrap_err();
    assert_eq!(
        (error_id(&e), status(&e)),
        ("projects.not_permitted".into(), 404)
    );
    let e = dispatch(
        &f.caller(),
        "reopenProject",
        &json!({ "project": p, "status": "archived" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.bad_params");
    f.admin();
    dispatch(&f.caller(), "reopenProject", &json!({ "project": p })).unwrap();
}

#[test]
fn move_step_moves_the_lead_between_the_participants() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let q = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "Beta", "projectManager": "me" }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    let (pr, qr) = (f.refs(&p, "room")[0].clone(), f.refs(&q, "room")[0].clone());
    assert!(
        f.seat_holders_of(&pr, "participants")
            .contains(&"lee".to_string())
    );
    dispatch(&f.caller(), "moveStep", &json!({ "step": s, "project": q })).unwrap();
    assert!(
        !f.seat_holders_of(&pr, "participants")
            .contains(&"lee".to_string())
    );
    assert!(
        f.seat_holders_of(&qr, "participants")
            .contains(&"lee".to_string())
    );
    // the step keeps its lead
    assert_eq!(f.refs(&s, "stepLead"), vec!["lee"]);
    assert_eq!(f.obj(&s).placements(), f.refs(&q, "room"));
}

/// A step's lead carried into another project sits on its `participants`: a role assignment there.
/// An account that writes the target project (a profile on its room, no party) but does not
/// manage it moves no step with a lead there, not even its own lead into a project that lets a
/// lead hand over; with no lead the move is free, and a manager of both projects moves it.
#[test]
fn move_step_carrying_a_lead_needs_the_right_to_assign_roles_in_the_target() {
    for (lead, hand_over) in [("zed", false), ("bob", true)] {
        let f = Fake::new();
        let (p, _) = built(&f);
        let pr = f.refs(&p, "room")[0].clone();
        if hand_over {
            f.set(&p, PROJECT, "leadMayHandOver", json!(true));
        }
        person(&f, "bob");
        person(&f, "zed");
        f.state.borrow_mut().caller_as = Some("bob".into());
        let q = dispatch(
            &f.caller(),
            "createProject",
            &json!({ "name": "Own", "projectManager": "bob" }),
        )
        .unwrap()["project"]
            .as_str()
            .unwrap()
            .to_string();
        let s = dispatch(
            &f.caller(),
            "addStep",
            &json!({ "project": q, "name": "Carry", "start": "2026-12-01", "finish": "2026-12-02", "stepLead": lead }),
        )
        .unwrap()["step"]
            .as_str()
            .unwrap()
            .to_string();
        let e = dispatch(&f.caller(), "moveStep", &json!({ "step": s, "project": p })).unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
        assert!(e.contains("assignRoles"), "{e}");
        assert_eq!(f.refs(&s, "stepProject"), vec![q.clone()]);
        assert!(
            !f.seat_holders_of(&pr, "participants")
                .contains(&lead.to_string())
        );
        // without a lead the step carries nobody: write on both projects is enough
        let s2 = dispatch(
            &f.caller(),
            "addStep",
            &json!({ "project": q, "name": "Free", "start": "2026-12-01", "finish": "2026-12-02" }),
        )
        .unwrap()["step"]
            .as_str()
            .unwrap()
            .to_string();
        dispatch(
            &f.caller(),
            "moveStep",
            &json!({ "step": s2, "project": p }),
        )
        .unwrap();
        assert_eq!(f.refs(&s2, "stepProject"), vec![p.clone()]);
        // past the operation, relinking directly (placed by the clerk, as moveStep does):
        // settleAccess refuses the same
        f.caller()
            .clerk()
            .unwrap()
            .order(&json!([{ "op": "place", "id": s, "room": pr }]))
            .unwrap();
        let e = f
            .caller()
            .order(&json!([
                { "op": "unlink", "id": s, "end": "stepProject", "target": q },
                { "op": "link", "reference": "projects:Step.stepProject", "from": s, "to": p },
            ]))
            .unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    }
    // the manager of both projects moves a step with its lead
    let f = Fake::new();
    let (p, s) = built(&f);
    let q = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "Beta", "projectManager": "me" }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    dispatch(&f.caller(), "moveStep", &json!({ "step": s, "project": q })).unwrap();
    let qr = f.refs(&q, "room")[0].clone();
    assert!(
        f.seat_holders_of(&qr, "participants")
            .contains(&"lee".to_string())
    );
    assert_ne!(f.refs(&s, "stepProject"), vec![p]);
}

#[test]
fn deleting_past_the_operations_is_refused_and_the_operations_delete() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let e = f
        .caller()
        .order(&json!([{ "op": "delete", "id": s }]))
        .unwrap_err();
    assert_eq!(
        (error_id(&e), status(&e)),
        ("projects.use_operation".into(), 409)
    );
    assert!(hint(&e).contains("removeStep"), "{e}");
    let lead = f.find(&s, "lead").unwrap();
    let step_room = f.refs(&s, "room")[0].clone();
    dispatch(&f.caller(), "removeStep", &json!({ "id": s })).unwrap();
    // the seat ends with the step room
    assert!(!f.exists(&s) && !f.exists(&lead) && !f.exists(&step_room));
    let room = f.refs(&p, "room")[0].clone();
    let mut part = f.seat_holders_of(&room, "participants");
    part.sort();
    assert_eq!(part, vec!["ann", "me"], "the lead left participants");
}

#[test]
fn delete_project_is_refused_for_everyone() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.admin();
    // the caller as an administrator of projects, and the module's own account
    let caller = f.caller();
    let sys = caller.system().unwrap();
    for host in [&caller as &dyn Host, sys.as_ref()] {
        let e = host
            .order(&json!([{ "op": "delete", "id": p }]))
            .unwrap_err();
        assert_eq!(
            (error_id(&e), status(&e)),
            ("projects.not_deletable".into(), 409)
        );
        assert!(hint(&e).contains("closeProject"), "{e}");
    }
    // also once every group of the project is gone, and while it is archived
    for g in ["participants", "members", "manager"] {
        f.delete(&f.find(&p, g).unwrap());
    }
    f.set(&p, PROJECT, "status", json!("archived"));
    let e = dispatch(
        &f.caller(),
        "guardDelete",
        &json!({ "phase": "before", "on": "delete", "type": PROJECT, "id": p }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_deletable");
    assert!(f.exists(&p));
    // there is no operation to remove a project any more
    let e = dispatch(&f.caller(), "removeProject", &json!({ "id": p })).unwrap_err();
    assert_eq!(error_id(&e), "projects.unknown_operation");
}

#[test]
fn check_plan_refuses_a_step_or_dependency_placed_outside_the_project_room() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.room("room-o", "room-projects");
    // a placement of the rule in the step room is fine, one of its own elsewhere is not
    f.state
        .borrow_mut()
        .objects
        .get_mut("s1")
        .unwrap()
        .rule
        .push("room-s1".into());
    let hook = tx(STEP, "s1", &["create"]);
    check(&f, &hook).unwrap();
    f.place("s1", "room-o");
    assert_eq!(
        error_id(&check(&f, &hook).unwrap_err()),
        "projects.foreign_room"
    );
    f.dependency("d", "s1", "s2", 0);
    f.state.borrow_mut().objects.get_mut("d").unwrap().room = "room-o".into();
    let e = check(&f, &tx(DEPENDENCY, "d", &["create"])).unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_room");
}

#[test]
fn projects_admin_counts_only_unmasked_and_at_or_above_the_project() {
    let f = Fake::new();
    let (p, _) = built_legacy(&f);
    let (q, _) = built_legacy(&f);
    f.put("bob", obj("base:PersonAccount", "room-root", json!({})));
    let x = party_id(&f, &p, KEY_MANAGER, "me");
    relink(&f, &x, "projects:Party.who", "bob");
    let created = tx(PROJECT, &p, &["create"]);
    assert!(check(&f, &created).is_err());
    // admin at another project's room, and a masked copy at projects, do not count
    let other = f.refs(&q, "room")[0].clone();
    for (id, room, attrs) in [
        (
            "asg-x",
            other.as_str(),
            json!({ "profile": "projects:admin" }),
        ),
        (
            "asg-m",
            "room-projects",
            json!({ "profile": "projects:admin", "mask": "read" }),
        ),
    ] {
        f.put(id, obj("base:Assignment", room, attrs));
        f.link("base:Assignment.holder", id, "me");
        assert!(check(&f, &created).is_err(), "{id}");
    }
    f.admin();
    check(&f, &created).unwrap();
}

#[test]
fn only_the_manager_or_an_admin_names_members_and_manager_and_members_name_leads() {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.put("eve", obj("base:PersonAccount", "room-root", json!({})));
    let manager = f.find(&p, "manager").unwrap();
    let lead = f.find(&s, "lead").unwrap();
    // ann is a member: no say over who takes part
    f.state.borrow_mut().caller_as = Some("ann".into());
    let member = role_of(&f, KEY_MEMBER);
    let e = f
        .caller()
        .order(&party(&f, &p, &member, Some("eve")))
        .unwrap_err();
    assert_eq!(
        (error_id(&e), status(&e)),
        ("projects.not_permitted".into(), 404)
    );
    assert_eq!(f.members(&manager), vec!["me"]);
    // but a member who writes the step names a step's lead
    set_lead(&f, &s, Some("eve")).unwrap();
    assert_eq!(f.members(&lead), vec!["eve"]);
    // a member who only reads the step does not, neither through setStepLead nor the seat
    f.state.borrow_mut().read_only.insert(s.clone());
    let e = set_lead(&f, &s, Some("ann")).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    let step_room = f.refs(&s, "room")[0].clone();
    let e = dispatch(
        &f.caller(),
        "setStepLead",
        &json!({ "room": step_room, "seat": "lead", "holder": "ann", "change": "seat" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert_eq!(f.members(&lead), vec!["eve"]);
    f.state.borrow_mut().read_only.remove(&s);
    // someone outside the project does not, not even through a new step
    f.put("bob", obj("base:PersonAccount", "room-root", json!({})));
    f.state.borrow_mut().caller_as = Some("bob".into());
    let e = set_lead(&f, &s, Some("lee")).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    let e = dispatch(
        &f.caller(),
        "addStep",
        &json!({ "project": p, "name": "T", "start": "2026-12-01", "finish": "2026-12-02", "stepLead": "bob" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}

#[test]
fn a_lead_hands_over_only_where_the_project_allows_it() {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.put("eve", obj("base:PersonAccount", "room-root", json!({})));
    let lead = f.find(&s, "lead").unwrap();
    f.state.borrow_mut().caller_as = Some("lee".into());
    // missing, then false: the lead is not asked
    for setting in [None, Some(false)] {
        if let Some(v) = setting {
            f.set(&p, PROJECT, "leadMayHandOver", json!(v));
        }
        let e = set_lead(&f, &s, Some("eve")).unwrap_err();
        assert_eq!(
            (error_id(&e), status(&e)),
            ("projects.not_permitted".into(), 404),
            "{setting:?}"
        );
        let e = set_lead(&f, &s, None).unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted");
    }
    assert_eq!(f.members(&lead), vec!["lee"]);
    // true: the current lead names the next one, in one call
    f.set(&p, PROJECT, "leadMayHandOver", json!(true));
    set_lead(&f, &s, Some("eve")).unwrap();
    assert_eq!(f.members(&lead), vec!["eve"]);
    assert_eq!(f.refs(&s, "stepLead"), vec!["eve"]);
    // the former lead has no say any more
    let e = set_lead(&f, &s, Some("lee")).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    // a lead hands over only its own step, not who takes part in the project
    f.state.borrow_mut().caller_as = Some("eve".into());
    let member = role_of(&f, KEY_MEMBER);
    let e = f
        .caller()
        .order(&party(&f, &p, &member, Some("eve")))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    set_lead(&f, &s, Some("lee")).unwrap();
}

/// `setStepLead` as the caller.
fn set_lead(f: &Fake, step: &str, lead: Option<&str>) -> Result<Value, String> {
    dispatch(
        &f.caller(),
        "setStepLead",
        &json!({ "step": step, "lead": lead }),
    )
}

#[test]
fn set_step_lead_replaces_the_lead_and_the_seats_that_follow_it() {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.put("bo", obj("base:PersonAccount", "room-root", json!({})));
    let room = f.refs(&p, "room")[0].clone();
    let read = f.refs(&s, "attachedRoom")[0].clone();
    let out = set_lead(&f, &s, Some("bo")).unwrap();
    assert_eq!(out["lead"], "bo");
    assert_eq!(f.refs(&s, "stepLead"), vec!["bo"]);
    assert_eq!(f.seat_holders_of(&read, "informed"), vec!["bo"]);
    // the new lead reads the plan; the old one, who led nothing else, no longer does
    let part = f.seat_holders_of(&room, "participants");
    assert!(part.contains(&"bo".to_string()), "{part:?}");
    assert!(!part.contains(&"lee".to_string()), "{part:?}");
    // nobody leads the step
    set_lead(&f, &s, None).unwrap();
    assert!(f.refs(&s, "stepLead").is_empty());
    assert!(f.seat_holders_of(&read, "informed").is_empty());
    assert!(
        !f.seat_holders_of(&room, "participants")
            .contains(&"bo".to_string())
    );
    // the manager and the member keep their seats
    let part = f.seat_holders_of(&room, "participants");
    assert!(part.contains(&"me".to_string()) && part.contains(&"ann".to_string()));
    // only an account or a group leads
    f.put("doc", obj(DOCUMENT, "room-root", json!({})));
    let e = set_lead(&f, &s, Some("doc")).unwrap_err();
    assert_eq!(error_id(&e), "projects.party_needs_account");
}

#[test]
fn a_manager_who_left_the_seat_still_manages_and_nobody_else_claims_the_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    // the manager leaves its seat (any holder may)
    f.state.borrow_mut().caller_as = Some("me".into());
    f.caller()
        .order(&json!([{ "op": "unseat", "room": room, "seat": "manager", "holder": "me" }]))
        .unwrap();
    assert!(f.seat_holders_of(&room, "manager").is_empty());
    // the empty seat opens nothing: the manager party still names the manager
    f.state.borrow_mut().caller_as = Some("ann".into());
    let x = party_id(&f, &p, KEY_MANAGER, "me");
    let e = f
        .caller()
        .order(
            &json!([{ "op": "link", "reference": "projects:Party.who", "from": x, "to": "ann", "replace": true }]),
        )
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert!(e.contains("assignRoles"), "{e}");
    assert!(f.seat_holders_of(&room, "manager").is_empty());
    // the manager hands over as before, and the seat follows the parties again
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    f.state.borrow_mut().caller_as = Some("me".into());
    f.caller()
        .order(&json!([{ "op": "unseat", "room": room, "seat": "manager", "holder": "me" }]))
        .unwrap();
    op(&f, "handOverProject", json!({ "project": p, "to": "ann" })).unwrap();
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["ann"]);
    assert_eq!(f.refs(&p, "projectManager"), vec!["ann"]);
}

#[test]
fn removing_someone_who_does_not_lead_the_step_changes_nothing() {
    let f = Fake::new();
    let (_, s) = built(&f);
    let lead = f.find(&s, "lead").unwrap();
    let room = f.refs(&s, "room")[0].clone();
    let out = dispatch(
        &f.caller(),
        "setStepLead",
        &json!({ "room": room, "seat": "lead", "holder": "ann", "change": "unseat" }),
    )
    .unwrap();
    assert_eq!(out, json!({ "step": s, "lead": "lee" }));
    assert_eq!(f.members(&lead), vec!["lee"]);
    // the lead itself is removed
    dispatch(
        &f.caller(),
        "setStepLead",
        &json!({ "room": room, "seat": "lead", "holder": "lee", "change": "unseat" }),
    )
    .unwrap();
    assert!(f.members(&lead).is_empty());
}

#[test]
fn a_seat_operation_call_needs_a_holder_to_seat_and_a_known_change() {
    let f = Fake::new();
    let (_, s) = built(&f);
    let lead = f.find(&s, "lead").unwrap();
    let room = f.refs(&s, "room")[0].clone();
    // the frame leaves `holder` out when the operation would pick one; setStepLead picks nobody
    let e = dispatch(
        &f.caller(),
        "setStepLead",
        &json!({ "room": room, "seat": "lead", "change": "seat" }),
    )
    .unwrap_err();
    assert!(
        e.contains("projects.bad_params") && e.contains("holder"),
        "{e}"
    );
    // `change` is `seat` or `unseat`, nothing else
    let e = dispatch(
        &f.caller(),
        "setStepLead",
        &json!({ "room": room, "seat": "lead", "holder": "ann", "change": "add" }),
    )
    .unwrap_err();
    assert!(
        e.contains("projects.bad_params") && e.contains("change"),
        "{e}"
    );
    assert_eq!(f.members(&lead), vec!["lee"]);
}

#[test]
fn with_the_manager_seat_empty_nobody_but_the_manager_party_names_a_lead() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let lead = f.find(&s, "lead").unwrap();
    f.state.borrow_mut().caller_as = Some("me".into());
    f.caller()
        .order(&json!([{ "op": "unseat", "room": room, "seat": "manager", "holder": "me" }]))
        .unwrap();
    assert!(f.seat_holders_of(&room, "manager").is_empty());
    // bob takes no part: the empty seat lets nobody through, whatever bob writes
    f.put("bob", obj("base:PersonAccount", "room-root", json!({})));
    f.state.borrow_mut().caller_as = Some("bob".into());
    f.state.borrow_mut().read_only.insert(p.clone());
    let e = set_lead(&f, &s, Some("bob")).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    f.state.borrow_mut().read_only.remove(&p);
    f.state.borrow_mut().read_only.insert(s.clone());
    let e = set_lead(&f, &s, Some("bob")).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert_eq!(f.members(&lead), vec!["lee"]);
    // writing both is not enough either: the manager party still names the manager
    f.state.borrow_mut().read_only.remove(&s);
    let e = set_lead(&f, &s, Some("bob")).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert_eq!(f.members(&lead), vec!["lee"]);
    // the manager, off its seat, still names the lead
    f.state.borrow_mut().caller_as = Some("me".into());
    set_lead(&f, &s, Some("bob")).unwrap();
    assert_eq!(f.members(&lead), vec!["bob"]);
}

// ---------- sections and the write budget ----------

/// Where the writes stand: the orders so far, and what the kernel ended with deletions.
fn mark(f: &Fake) -> (usize, usize) {
    (f.orders().len(), f.state.borrow().cascade)
}

/// The writes since `mark`: one per operation of the carrier's orders but a `hold` (it writes
/// nothing), and every object and placement the kernel ended with what those deleted.
fn writes(f: &Fake, mark: (usize, usize)) -> usize {
    let ops: usize = f.orders()[mark.0..]
        .iter()
        .filter(|(carrier, _)| *carrier)
        .map(|(_, ops)| ops_of(ops).iter().filter(|o| o["op"] != "hold").count())
        .sum();
    ops + f.state.borrow().cascade - mark.1
}

/// Calls `op` with `params` until it answers `done`; returns the answers. Each call stays within
/// the budget (`slack` for what one unit may reserve beyond it).
fn until_done(f: &Fake, op: &str, params: Value, slack: usize) -> Vec<Value> {
    let mut answers: Vec<Value> = vec![];
    let mut params = params;
    for _ in 0..200 {
        let before = mark(f);
        let out = dispatch(&f.caller(), op, &params).unwrap();
        let w = writes(f, before);
        assert!(w <= BUDGET + slack, "{op}: {w} writes in one call");
        answers.push(out.clone());
        if out["done"] == true {
            return answers;
        }
        if !out["cursor"].is_null() {
            params["cursor"] = out["cursor"].clone();
        } else if let Some(m) = params.as_object_mut() {
            m.remove("cursor");
        }
    }
    panic!("{op} never done");
}

#[test]
fn remove_step_works_in_sections_and_the_step_goes_last() {
    let f = Fake::new();
    f.project(&[("s0", "2026-12-01", "2026-12-02", "planned")]);
    for i in 1..=60 {
        f.step(
            &format!("t{i:02}"),
            "p",
            "2026-12-03",
            "2026-12-04",
            "planned",
        );
        f.dependency(&format!("d{i:02}"), "s0", &format!("t{i:02}"), 0);
    }
    f.state.borrow_mut().objects.get_mut("s0").unwrap().version = Some(3);
    let params = json!({ "id": "s0", "expectVersions": { "s0": 3, "d01": 1 } });
    let first = dispatch(&f.caller(), "removeStep", &params).unwrap();
    assert_eq!(first["done"], json!(false));
    assert_eq!(
        first["removedDependencies"],
        json!(BUDGET / DEPENDENCY_COST)
    );
    assert!(first["deletedRoom"].is_null());
    assert!(f.exists("s0") && f.exists("room-s0"), "the step goes last");
    let (_, ops) = f.orders()[0].clone();
    assert_eq!(
        ops["expectVersions"],
        json!({ "d01": 1 }),
        "only what this call writes"
    );
    let mut params = params;
    params["cursor"] = first["cursor"].clone();
    let rest = until_done(&f, "removeStep", params, 0);
    let last = rest.last().unwrap();
    assert_eq!(last["deletedRoom"], json!("room-s0"));
    assert_eq!(
        rest.iter()
            .map(|a| a["removedDependencies"].as_u64().unwrap())
            .sum::<u64>(),
        (60 - BUDGET / DEPENDENCY_COST) as u64
    );
    assert!(!f.exists("s0") && !f.exists("room-s0") && !f.exists("att-s0"));
    assert!((1..=60).all(|i| !f.exists(&format!("d{i:02}")) && f.exists(&format!("t{i:02}"))));
    // deleting a dependency changes the step's version: the calls with the cursor leave the
    // caller's entries out; the order that deletes the step expects it as that call read it
    assert!(first["cursor"].as_str().unwrap().ends_with(":continue"));
    let (_, ops) = f.orders().last().unwrap().clone();
    assert_eq!(ops["expectVersions"], json!({ "s0": 3 }), "{ops}");
}

#[test]
fn a_remove_step_cursor_of_the_callers_own_making_is_refused() {
    let g = Fake::new();
    g.project(&[("s1", "2026-12-01", "2026-12-02", "planned")]);
    let e = dispatch(
        &g.caller(),
        "removeStep",
        &json!({ "id": "s1", "cursor": "later" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.bad_params");
}

#[test]
fn remove_step_refuses_live_references_first_and_frozen_ones_do_not_count() {
    let f = Fake::new();
    f.admin();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    // a frozen item that concerns the step does not keep it: frozen references do not count
    let mut signed = obj(DOCUMENT, "room-dms", json!({ "title": "Signed" }));
    signed.frozen = true;
    f.put("signed", signed);
    f.link("dms:Document.concerns", "signed", "s1");
    // a live document that concerns it does not either: `concerns` is weak
    f.put(
        "memo",
        obj(DOCUMENT, "room-dms", json!({ "title": "Memo" })),
    );
    f.link("dms:Document.concerns", "memo", "s1");
    // a live reference that protects does, and the kernel would refuse the order at its end
    f.put(
        "offer",
        obj("other:Record", "room-dms", json!({ "title": "Offer" })),
    );
    f.link("other:Record.about", "offer", "s1");
    let e = dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap_err();
    assert_eq!(
        (error_id(&e), status(&e)),
        ("projects.referenced".into(), 409),
    );
    assert!(hint(&e).contains("cancelled"), "{e}");
    let p = &serde_json::from_str::<Value>(&e).unwrap()["params"];
    assert_eq!(
        p["blockers"],
        json!([{ "object": "offer", "type": "other:Record", "field": "about", "target": "s1" }])
    );
    assert_eq!(
        (p["total"].clone(), p["more_hidden"].clone()),
        (json!(1), json!(false))
    );
    assert!(f.orders().is_empty(), "nothing written");
    f.unlink("offer", "about", "s1");
    dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap();
    assert!(!f.exists("s1"));
    assert!(f.refs("memo", "concerns").is_empty(), "the weak link ended");
}

#[test]
fn remove_step_says_that_hidden_items_point_at_the_step_without_naming_them() {
    let f = Fake::new();
    f.admin();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.put(
        "t1",
        obj("other:Record", "room-dms", json!({ "title": "Call" })),
    );
    f.link("other:Record.about", "t1", "s1");
    f.state.borrow_mut().hidden.insert("t1".into());
    let e = dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.referenced");
    let p = &serde_json::from_str::<Value>(&e).unwrap()["params"];
    assert_eq!(p["blockers"], json!([]));
    assert_eq!(p["more_hidden"], json!(true));
    assert!(f.orders().is_empty());
}

/// A task assigned to the group of the seat `lead` (a weak reference from `tasks` 0.8.0-alpha.8
/// on) keeps the step from nothing: the removal goes on, the assignee link ends with the group, and the last
/// call counts the tasks that lost it.
#[test]
fn remove_step_counts_the_tasks_that_lose_the_group_lead_as_assignee() {
    let f = Fake::new();
    let (_, s1) = built(&f);
    let lead = f.find(&s1, LEAD).expect("the step's group lead");
    for t in ["t1", "t2"] {
        f.put(t, obj(TASK, "room-dms", json!({ "title": t })));
        f.link("tasks:Task.assignees", t, &lead);
    }
    let out = dispatch(&f.caller(), "removeStep", &json!({ "id": s1 })).unwrap();
    assert_eq!(out["done"], json!(true), "{out}");
    assert_eq!(out["unassignedTasks"], json!(2));
    assert!(!f.exists(&s1) && !f.exists(&lead));
    assert!(f.refs("t1", "assignees").is_empty() && f.refs("t2", "assignees").is_empty());
}

#[test]
fn the_check_after_the_deletes_asks_about_the_whole_order() {
    // the group lead the caller does not read: the first check leaves it out, the check after the
    // deletes finds what points at it all the same, and names only the step
    let f = Fake::new();
    let (_, s1) = built(&f);
    let lead = f.find(&s1, LEAD).expect("the step's group lead");
    f.put(
        "t1",
        obj("other:Record", "room-dms", json!({ "title": "Review" })),
    );
    f.link("other:Record.about", "t1", &lead);
    f.state.borrow_mut().hidden.insert(lead.clone());
    let e = dispatch(&f.caller(), "removeStep", &json!({ "id": s1 })).unwrap_err();
    assert_eq!(error_id(&e), "projects.referenced", "{e}");
    let p = &serde_json::from_str::<Value>(&e).unwrap()["params"];
    assert_eq!(p["blockers"][0]["object"], json!("t1"), "{p}");
    assert_eq!(p["ids"], json!([s1]));
}

#[test]
fn a_task_with_subtasks_of_other_tasks_is_not_taken_off_before_a_delete() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    person(&f, "ann");
    open_task_on(&f, &costs);
    // a task of someone else is an occurrence of the folder's task as a series: its `series` is
    // that task's data
    f.put("sub", obj(TASK, "room-dms", json!({ "title": "Next" })));
    f.link("tasks:Task.series", "sub", &costs);
    let e = op(&f, "removeArea", json!({ "id": costs })).unwrap_err();
    assert_eq!(
        (error_id(&e), status(&e)),
        ("projects.task_linked".into(), 409)
    );
    let params = &serde_json::from_str::<Value>(&e).unwrap()["params"];
    assert_eq!(params["ends"], json!(["occurrences"]));
    assert!(f.exists(&costs) && f.refs("sub", "series") == vec![costs.clone()]);
}

// ---------- repairAccess ----------

fn repair(f: &Fake, params: Value) -> Result<Value, String> {
    dispatch(&f.caller(), "repairAccess", &params)
}

/// `repairAccess` for one project as an administrator of projects, until it is done.
fn repair_as_admin(f: &Fake, p: &str) -> Value {
    f.admin();
    let mut params = json!({ "project": p });
    for _ in 0..20 {
        let out = repair(f, params.clone()).unwrap();
        if out["done"] == true {
            return out;
        }
        params["cursor"] = out["cursor"].clone();
    }
    panic!("repairAccess did not end");
}

/// The group `archived` version 0.8 kept for an archived project: in the project room, named
/// `projects:<project>:archived`, with the block assigned at the project room and its area rooms
/// and the project's people as members.
fn legacy_archive_group(f: &Fake, p: &str) -> String {
    let room = f.refs(p, "room")[0].clone();
    let g = format!("grp-archived-{p}");
    f.put(
        &g,
        obj(
            "base:Group",
            &room,
            json!({ "name": format!("projects:{p}:archived") }),
        ),
    );
    let mut rooms = vec![room.clone()];
    for a in f.refs(p, "areas") {
        rooms.extend(f.refs(&a, "room"));
    }
    for (i, r) in rooms.iter().enumerate() {
        let a = format!("asg-archived-{p}-{i}");
        f.put(
            &a,
            obj(
                "base:Assignment",
                r,
                json!({ "profile": "projects:archived" }),
            ),
        );
        f.link("base:Assignment.holder", &a, &g);
    }
    for who in ["me", "ann"] {
        if f.exists(who) {
            f.member_of(who, &g);
        }
    }
    g
}

#[test]
fn repair_access_only_for_an_admin() {
    let f = Fake::new();
    let (p, _) = built(&f);
    // the manager is no administrator
    for params in [json!({ "project": p }), json!({})] {
        let e = repair(&f, params).unwrap_err();
        assert_eq!(
            (error_id(&e), status(&e)),
            ("projects.not_permitted".into(), 404)
        );
    }
    f.admin();
    let out = repair(&f, json!({ "project": p })).unwrap();
    assert_eq!(
        out,
        json!({ "done": true, "cursor": null, "created": 0, "ended": 0, "moved": 0, "strandedItems": 0, "orphanRooms": 0, "kindsGiven": 0, "failed": 0, "failedItems": [] }),
        "a project the hooks built needs nothing"
    );
}

#[test]
fn repair_access_seats_a_lead_again_where_it_left_a_seat_that_follows_the_lead() {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.admin();
    let read = f.refs(&s, "attachedRoom")[0].clone();
    let room = f.refs(&p, "room")[0].clone();
    // the lead leaves the seats that follow its lead (any holder may)
    f.state.borrow_mut().caller_as = Some("lee".into());
    f.caller()
        .order(&json!([
            { "op": "unseat", "room": read, "seat": "informed", "holder": "lee" },
            { "op": "unseat", "room": room, "seat": "participants", "holder": "lee" },
        ]))
        .unwrap();
    f.state.borrow_mut().caller_as = None;
    let n = f.orders().len();
    repair(&f, json!({ "project": p, "count": true })).unwrap();
    assert_eq!(f.orders().len(), n, "counting writes nothing");
    let out = repair(&f, json!({ "project": p })).unwrap();
    assert_eq!(out["done"], json!(true));
    assert_eq!(f.seat_holders_of(&read, "informed"), vec!["lee"]);
    assert!(
        f.seat_holders_of(&room, "participants")
            .contains(&"lee".to_string())
    );
    // the lead itself is the seat: it stays as it is
    assert_eq!(f.refs(&s, "stepLead"), vec!["lee"]);
    let again = repair(&f, json!({ "project": p })).unwrap();
    assert_eq!(
        (
            again["created"].clone(),
            again["ended"].clone(),
            again["moved"].clone()
        ),
        (json!(0), json!(0), json!(0))
    );
}

#[test]
fn the_upgrade_queues_a_project_afresh_whatever_an_earlier_needs_repair_left() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.admin();
    let caller = f.caller();
    let sys = caller.system().unwrap();
    sys.order(&json!([{ "op": "attach", "id": p, "type": NEEDS_REPAIR, "values": {
        "repairReason": "by hand", "failures": 4, "lastError": "old", "attemptAt": "2026-01-01T00:00:00Z",
        "position": "s:x", "findingState": "failed" } }]))
    .unwrap();
    sys.order(&json!([{ "op": "detach", "id": p, "type": NEEDS_REPAIR }]))
        .unwrap();
    // the stand-in brings the old values back, as the kernel does
    sys.order(&json!([{ "op": "attach", "id": p, "type": NEEDS_REPAIR,
        "values": { "repairReason": "again" } }]))
        .unwrap();
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "failures"), json!(4));
    sys.order(&json!([{ "op": "detach", "id": p, "type": NEEDS_REPAIR }]))
        .unwrap();
    let params = json!({ "on": "upgrade", "module": "projects", "from": "0.5.0", "to": "0.6.0" });
    dispatch(&f.caller(), "upgradeAccess", &params).unwrap();
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "repairReason"), json!("upgrade"));
    for k in [
        "failures",
        "lastError",
        "attemptAt",
        "position",
        "findingState",
    ] {
        assert_eq!(f.attr(&p, NEEDS_REPAIR, k), Value::Null, "{k}");
    }
}

#[test]
fn a_call_cut_in_the_core_goes_on_and_finishes() {
    use super::repair::{HARD_UP_AT, TIME_UP_AT};
    // a project of 0.5.0 converted already and one that fits: the core is all that is left, and
    // with the time up at once each call still gets through it
    let f = Fake::new();
    let (p, _) = built(&f);
    f.admin();
    f.caller()
        .system()
        .unwrap()
        .order(&attach(NEEDS_REPAIR, &p))
        .unwrap();
    TIME_UP_AT.with(|c| c.set(Some(0)));
    HARD_UP_AT.with(|c| c.set(Some(0)));
    let mut params = json!({ "project": p });
    let mut done = false;
    for _ in 0..50 {
        let out = repair(&f, params.clone()).unwrap();
        if out["done"] == true {
            done = true;
            break;
        }
        assert!(
            !out["cursor"].is_null(),
            "a call stopped in the core: {out}"
        );
        params["cursor"] = out["cursor"].clone();
    }
    assert!(done, "repairAccess done");
    // the queue the same: every run gets on, and the project leaves the queue
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    f.caller()
        .system()
        .unwrap()
        .order(&attach(NEEDS_REPAIR, &p))
        .unwrap();
    let runs = drain_until(&f, |_| false);
    TIME_UP_AT.with(|c| c.set(None));
    HARD_UP_AT.with(|c| c.set(None));
    assert!(!f.obj(&p).has(NEEDS_REPAIR), "done: {runs:?}");
}

#[test]
fn a_call_that_only_reads_is_cut_at_the_hard_limit_and_goes_on_from_its_position() {
    use super::repair::{HARD_UP_AT, TIME_UP_AT};
    let setup = || {
        let f = Fake::new();
        let (p, _) = built(&f);
        for i in 0..1 {
            op(
                &f,
                "addStep",
                json!({ "project": p, "name": format!("S{i}"), "start": "2026-12-06", "finish": "2026-12-07" }),
            )
            .unwrap();
        }
        f.admin();
        (f, p)
    };
    // the project fits: one call reads it all and is done
    let (f, p) = setup();
    let before = mark(&f);
    let r0 = f.state.borrow().reads;
    let out = repair(&f, json!({ "project": p })).unwrap();
    let r1 = f.state.borrow().reads;
    assert_eq!(out["done"], json!(true), "{out} calls {}", r1 - r0);
    assert_eq!(writes(&f, before), 0, "nothing to write");
    // past the time limit with nothing written, the units go on up to the hard limit, then the
    // call stops with a position, and the calls after it go on from there
    let (f, p) = setup();
    TIME_UP_AT.with(|c| c.set(Some(0)));
    HARD_UP_AT.with(|c| c.set(Some(30)));
    let mut params = json!({ "project": p });
    let mut calls = 0;
    let done = loop {
        calls += 1;
        let out = repair(&f, params.clone()).unwrap();
        if out["done"] == true || calls > 100 {
            break out["done"] == true;
        }
        assert!(
            !out["cursor"].is_null(),
            "call {calls} stopped with a position"
        );
        params["cursor"] = out["cursor"].clone();
    };
    TIME_UP_AT.with(|c| c.set(None));
    HARD_UP_AT.with(|c| c.set(None));
    assert!(done, "done");
    assert!(calls > 1, "the hard limit cut the reading");
}

#[test]
fn time_running_out_within_a_unit_never_cuts_it_between_its_reserved_writes() {
    use super::repair::TIME_UP_AT;
    for at in [0, 5, 10, 20, 30, 40, 60, 80, 120] {
        let f = Fake::new();
        let (p, s) = built(&f);
        f.admin();
        // the step's room hung elsewhere and the step placed there: one unit, placement and room
        f.room("room-o", "room-projects");
        let step_room = f.refs(&s, "room")[0].clone();
        f.rehang(&step_room, "room-o");
        f.place(&s, "room-o");
        let room = f.refs(&p, "room")[0].clone();
        TIME_UP_AT.with(|c| c.set(Some(at)));
        let mut params = json!({ "project": p });
        let mut done = false;
        for _ in 0..50 {
            let out = repair(&f, params.clone());
            let out = out.unwrap_or_else(|e| panic!("time up at {at}: {e}"));
            // after every call: both written or neither
            let hung = f.refs(&step_room, "parent") == vec![room.clone()];
            let placed = !f.obj(&s).placements().contains(&"room-o".to_string());
            assert_eq!(hung, placed, "time up at {at}: the unit was cut in two");
            if out["done"] == true {
                done = true;
                break;
            }
            params["cursor"] = out["cursor"].clone();
        }
        TIME_UP_AT.with(|c| c.set(None));
        assert!(done, "time up at {at}: never done");
        assert_eq!(f.refs(&step_room, "parent"), vec![room.clone()]);
        assert_eq!(f.obj(&s).placements(), vec![room]);
    }
}

#[test]
fn repair_access_ends_what_is_too_much_and_sets_rooms_and_placements_right() {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.admin();
    f.put("eve", obj("base:PersonAccount", "room-root", json!({})));
    let room = f.refs(&p, "room")[0].clone();
    // a member nobody named
    f.seat(&room, "members", "eve").unwrap();
    // the step room hung elsewhere by hand, the step placed elsewhere too
    f.room("room-o", "room-projects");
    let step_room = f.refs(&s, "room")[0].clone();
    f.rehang(&step_room, "room-o");
    f.place(&s, "room-o");
    // an item at attachments without the module's own placement in the read room
    f.put(
        "doc",
        obj(DOCUMENT, "room-dms", json!({ "title": "Offer" })),
    );
    f.link("projects:Project.attachments", &p, "doc");
    let counted = repair(&f, json!({ "project": p, "count": true })).unwrap();
    let out = repair(&f, json!({ "project": p })).unwrap();
    for k in ["created", "ended", "moved"] {
        assert_eq!(counted[k], out[k], "{k}");
    }
    assert_eq!(
        (
            out["created"].clone(),
            out["ended"].clone(),
            out["moved"].clone()
        ),
        (json!(0), json!(0), json!(3))
    );
    assert_eq!(f.seat_holders_of(&room, "members"), vec!["ann"]);
    assert_eq!(f.refs(&step_room, "parent"), vec![room.clone()]);
    assert_eq!(f.obj(&s).placements(), vec![room.clone()]);
    let read = f.refs(&p, "attachedRoom")[0].clone();
    assert!(f.obj("doc").placements().contains(&read));
    // the room left behind lies outside the project: no orphan of it
    assert_eq!(out["orphanRooms"], json!(0));
    let again = repair(&f, json!({ "project": p })).unwrap();
    assert_eq!(
        (
            again["created"].clone(),
            again["ended"].clone(),
            again["moved"].clone()
        ),
        (json!(0), json!(0), json!(0))
    );
}

#[test]
fn repair_access_seats_parties_made_past_the_hooks() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.admin();
    // sixty member parties made past the hooks, none seated
    let member = role_of(&f, KEY_MEMBER);
    let room = f.refs(&p, "room")[0].clone();
    let read = f.refs(&p, "attachedRoom")[0].clone();
    f.state.borrow_mut().hooks = false;
    for i in 0..60 {
        let who = format!("m{i:02}");
        f.put(&who, obj("base:PersonAccount", "room-root", json!({})));
        let x = format!("party-{who}");
        f.put(&x, obj(PARTY, &room, json!({})));
        f.link("projects:Party.partyProject", &x, &p);
        f.link("projects:Party.role", &x, &member);
        f.link("projects:Party.who", &x, &who);
    }
    f.state.borrow_mut().hooks = true;
    // counting seats nobody
    repair(&f, json!({ "project": p, "count": true })).unwrap();
    assert_eq!(f.seat_holders_of(&room, "members").len(), 1);
    until_done(&f, "repairAccess", json!({ "project": p }), 200);
    assert_eq!(f.seat_holders_of(&room, "members").len(), 61);
    assert_eq!(f.seat_holders_of(&read, "informed").len(), 62);
    assert_eq!(f.refs(&p, "projectMembers").len(), 61);
    // a holder who left a seat is seated again; one the parties do not name is unseated
    f.caller()
        .system()
        .unwrap()
        .order(&json!([
            { "op": "unseat", "room": room, "seat": "members", "holder": "m00" },
            { "op": "seat", "room": room, "seat": "members", "holder": "lee" },
        ]))
        .unwrap();
    until_done(&f, "repairAccess", json!({ "project": p }), 200);
    let held = f.seat_holders_of(&room, "members");
    assert!(held.contains(&"m00".to_string()));
    assert!(!held.contains(&"lee".to_string()));
    // a second run changes nothing
    let out = repair(&f, json!({ "project": p })).unwrap();
    assert_eq!(
        (
            out["created"].clone(),
            out["ended"].clone(),
            out["moved"].clone()
        ),
        (json!(0), json!(0), json!(0))
    );
}

#[test]
fn repair_access_leaves_out_a_project_whose_room_has_no_kind() {
    let f = Fake::new();
    f.admin();
    f.project(&[]);
    f.state
        .borrow_mut()
        .objects
        .get_mut("room-p")
        .unwrap()
        .attrs
        .get_mut("base:Room")
        .unwrap()
        .remove("kind");
    let out = repair(&f, json!({ "project": "p" })).unwrap();
    assert_eq!(out["failed"], json!(1));
    assert_eq!(
        out["failedItems"][0]["errorId"],
        json!("projects.room_without_kind")
    );
    // left out before anything was written: the room has no kind still, no room "General"
    assert_eq!(f.room_kind("room-p"), None);
    assert!(f.refs("p", "generalRoom").is_empty());
}

#[test]
fn repair_access_without_a_project_counts_only() {
    let f = Fake::new();
    f.admin();
    f.project(&[]);
    // a project without its room, one whose room has no kind (an earlier build), a room without
    // a project, an item stranded in attached
    f.put(
        "bare",
        obj(
            PROJECT,
            "room-projects",
            json!({ "name": "Bare", "status": "active" }),
        ),
    );
    f.project_named("old", "active");
    f.state
        .borrow_mut()
        .objects
        .get_mut("room-old")
        .unwrap()
        .attrs
        .get_mut("base:Room")
        .unwrap()
        .remove("kind");
    f.room("room-left", "room-projects");
    f.put(
        "stray",
        obj(DOCUMENT, "room-attached", json!({ "title": "Old" })),
    );
    let n = f.orders().len();
    let out = repair(&f, json!({})).unwrap();
    assert_eq!(f.orders().len(), n);
    assert_eq!(out["withoutSeats"], json!(2));
    let mut items: Vec<String> = serde_json::from_value(out["items"].clone()).unwrap();
    items.sort();
    assert_eq!(items, vec!["bare", "old"]);
    assert_eq!(out["orphanRooms"], json!(1));
    assert_eq!(out["strandedItems"], json!(1));
    assert_eq!(out["done"], json!(true));
}

#[test]
fn a_step_removed_leaves_its_stray_where_repair_counts_it() {
    let f = Fake::new();
    f.admin();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.put("only", obj(DOCUMENT, "att-s1", json!({ "title": "Note" })));
    dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap();
    assert_eq!(f.placed("only"), vec!["room-attached"]);
    assert_eq!(repair(&f, json!({})).unwrap()["strandedItems"], json!(1));
}

// ---------- upgradeAccess ----------

/// Runs the lifecycle hook the way the kernel does: again with `state` and `section` while it
/// answers `more`. Returns the last answer and the number of sections; `stop_after` ends the run
/// early, as a restart would.
fn upgrade(f: &Fake, stop_after: Option<usize>) -> (Value, usize) {
    let mut params =
        json!({ "on": "upgrade", "module": "projects", "from": "0.4.0", "to": "0.5.0" });
    for section in 0..1000 {
        let before = mark(f);
        let out = dispatch(&f.caller(), "upgradeAccess", &params).unwrap();
        let w = writes(f, before);
        assert!(w <= BUDGET + 8, "section {section}: {w} writes");
        if out["more"] != true || stop_after == Some(section + 1) {
            return (out, section + 1);
        }
        params["state"] = out["state"].clone();
        params["section"] = json!(section + 1);
    }
    panic!("the upgrade never ends");
}

/// Moves the stand-in's clock on by `secs` seconds.
fn later(f: &Fake, secs: i64) {
    let now = Handle {
        fake: f,
        carrier: true,
        clerk: false,
        made: Default::default(),
        protected: Default::default(),
    }
    .now();
    let t = chrono::DateTime::parse_from_rfc3339(&now).unwrap() + chrono::Duration::seconds(secs);
    f.state.borrow_mut().clock = Some(t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
}

/// Runs the schedule `repairQueue` as the kernel does, once a minute, as the module's account; a
/// run with an error is taken back whole (the stand-in restores its objects). Stops after the run
/// `stop` accepts, or when no project waits. Returns the runs.
fn drain_until(
    f: &Fake,
    stop: impl Fn(&Result<Value, String>) -> bool,
) -> Vec<Result<Value, String>> {
    let mut runs = vec![];
    for k in 0..2000u32 {
        // one run each minute of the schedule, at a varying second within it (the kernel's pass
        // comes every 20 s, and a pass may run late)
        next_minute(f, i64::from(k * 37 % 60));
        let (objects, next, protected) = {
            let st = f.state.borrow();
            (
                st.objects.clone(),
                st.next,
                (st.protected.clone(), st.protected_by.clone()),
            )
        };
        let sys = Handle {
            fake: f,
            carrier: true,
            clerk: false,
            made: Default::default(),
            protected: Default::default(),
        };
        let refused = f.state.borrow().refused_orders;
        let calls = f.state.borrow().reads;
        f.commit();
        let out = dispatch(&sys, "repairQueue", &json!({}));
        f.commit();
        // a refused order aborts the run, whatever the module answers; a run past the time limit
        // ends with module.timeout
        let out = match out {
            Ok(_) if f.state.borrow().refused_orders > refused => Err(kernel_error(
                "order.aborted",
                json!({ "after": "a refused order" }),
            )),
            _ if f.state.borrow().reads - calls > RUN_CALLS_MAX => {
                Err(kernel_error("module.timeout", json!({})))
            }
            out => out,
        };
        {
            let mut st = f.state.borrow_mut();
            if out.is_err() {
                st.objects = objects;
                st.next = next;
                st.protected = protected.0;
                st.protected_by = protected.1;
            }
            // as the kernel's generator: three failed runs in a row and it rests
            const PASSING: [&str; 5] = [
                "lock.held",
                "lock.expired",
                "version.changed",
                "order.retry",
                "tenant.busy",
            ];
            match &out {
                Ok(_) => st.generator_failures = 0,
                Err(e) if PASSING.contains(&error_id(e).as_str()) => {}
                Err(_) => {
                    st.generator_failures += 1;
                    if st.generator_failures >= 3 {
                        st.generator_resting = true;
                    }
                }
            }
            assert!(
                !st.generator_resting,
                "the generator rests after three failed runs: {out:?}"
            );
        }
        let end = out.as_ref().is_ok_and(|o| o["project"].is_null());
        let stopped = stop(&out);
        if !end {
            runs.push(out);
        }
        if end || stopped {
            return runs;
        }
    }
    panic!("the queue never empties");
}

#[test]
fn a_project_hung_out_between_mark_and_work_is_passed_over_and_the_schedule_never_rests() {
    let f = Fake::new();
    f.admin();
    let (p, _) = built(&f);
    let caller = f.caller();
    caller
        .system()
        .unwrap()
        .order(&attach(NEEDS_REPAIR, &p))
        .unwrap();
    // the first run marks the attempt
    let runs = drain_until(&f, |_| true);
    assert_eq!(runs[0].as_ref().unwrap()["phase"], "marked");
    // the tenant administrator hangs the project room outside `projects`
    f.put("room-out", room_obj("room-root"));
    let room = f.refs(&p, "room")[0].clone();
    f.rehang(&room, "room-out");
    // every later run passes it over without writing (drain_until asserts the generator never
    // rests: three failed runs in a row would stop the queue for every project)
    for _ in 0..5 {
        let refused = f.state.borrow().refused_orders;
        assert!(drain_until(&f, |_| true).is_empty(), "no project worked on");
        assert_eq!(f.state.borrow().refused_orders, refused, "nothing refused");
    }
    let sys = Handle {
        fake: &f,
        carrier: true,
        clerk: false,
        made: Default::default(),
        protected: Default::default(),
    };
    let out = dispatch(&sys, "repairQueue", &json!({})).unwrap();
    assert_eq!(out["project"], Value::Null);
    assert_eq!(out["outOfReach"][0]["project"], json!(p));
    assert_eq!(out["outOfReach"][0]["errorId"], "projects.out_of_reach");
    // retryRepair says so before it writes
    let e = dispatch(&f.caller(), "retryRepair", &json!({ "project": p })).unwrap_err();
    assert_eq!(error_id(&e), "projects.out_of_reach");
    // hung back, the old mark counts as a failed attempt, and the queue goes on to the end
    f.rehang(&room, "room-projects");
    drain(&f);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

#[test]
fn more_than_a_page_of_projects_out_of_reach_does_not_starve_one_in_reach() {
    let f = Fake::new();
    f.admin();
    f.put("room-out", room_obj("room-root"));
    let caller = f.caller();
    let sys = caller.system().unwrap();
    // 60 projects whose rooms hang outside, all before the one in reach by ID
    for i in 0..60 {
        let (id, room) = (format!("!a{i:03}"), format!("room-a{i:03}"));
        f.room(&room, "room-out");
        f.put(&id, obj(PROJECT, &room, json!({ "name": id })));
        f.link("projects:Project.room", &id, &room);
        f.state
            .borrow_mut()
            .objects
            .get_mut(&id)
            .unwrap()
            .types
            .push((NEEDS_REPAIR.into(), false));
        f.set(&id, NEEDS_REPAIR, "repairReason", json!("test"));
    }
    let (p, _) = built(&f);
    assert!(
        p.as_str() > "!a059",
        "the reachable project comes last by ID"
    );
    sys.order(&attach(NEEDS_REPAIR, &p)).unwrap();
    let h = Handle {
        fake: &f,
        carrier: true,
        clerk: false,
        made: Default::default(),
        protected: Default::default(),
    };
    let out = dispatch(&h, "repairQueue", &json!({})).unwrap();
    assert_eq!(out["project"], json!(p), "{out}");
    assert_eq!(out["phase"], "marked");
    // with nothing in reach, the answer counts what it passed over
    {
        let mut st = f.state.borrow_mut();
        let o = st.objects.get_mut(&p).unwrap();
        o.types.retain(|(t, _)| t != NEEDS_REPAIR);
        o.attrs.remove(NEEDS_REPAIR);
    }
    let out = dispatch(&h, "repairQueue", &json!({})).unwrap();
    assert_eq!(out["project"], Value::Null);
    assert_eq!(out["outOfReachCount"], json!(60));
    assert_eq!(out["outOfReach"].as_array().unwrap().len(), MAX_LISTED);
    assert_eq!(out["more"], false);
}

#[test]
fn the_stand_in_lets_the_schedule_rest_after_three_failed_runs() {
    let f = Fake::new();
    f.admin();
    let (p, _) = built(&f);
    f.caller()
        .system()
        .unwrap()
        .order(&attach(NEEDS_REPAIR, &p))
        .unwrap();
    f.state.borrow_mut().generator_failures = 2;
    // a run that fails: a broken read of the project
    f.state.borrow_mut().broken_reads.insert(p.clone());
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drain_until(&f, |_| true)));
    assert!(
        out.is_err(),
        "the third failure in a row rests the generator"
    );
    assert!(f.state.borrow().generator_resting);
}

/// Sets the stand-in's clock to `second` within the next minute.
fn next_minute(f: &Fake, second: i64) {
    let now = Handle {
        fake: f,
        carrier: true,
        clerk: false,
        made: Default::default(),
        protected: Default::default(),
    }
    .now();
    let t = chrono::DateTime::parse_from_rfc3339(&now)
        .unwrap()
        .timestamp();
    let next = (t.div_euclid(60) + 1) * 60 + second;
    let t = chrono::DateTime::from_timestamp(next, 0).unwrap();
    f.state.borrow_mut().clock = Some(t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
}

#[test]
fn an_attempt_counts_by_minutes_so_a_failed_run_is_always_followed_by_one_that_ends_well() {
    use super::repair::{Attempt, attempt};
    assert_eq!(
        attempt("2026-12-01T10:00:59Z", "2026-12-01T10:00:59Z"),
        Attempt::Wait
    );
    assert_eq!(
        attempt("2026-12-01T10:00:59Z", "2026-12-01T10:01:00Z"),
        Attempt::Work
    );
    assert_eq!(
        attempt("2026-12-01T10:00:00Z", "2026-12-01T10:01:59Z"),
        Attempt::Work
    );
    assert_eq!(
        attempt("2026-12-01T10:00:59Z", "2026-12-01T10:02:00Z"),
        Attempt::Stale
    );
    assert_eq!(attempt("bad", "2026-12-01T10:02:00Z"), Attempt::Stale);
    // a mark written late in its minute, and a work run that fails every time: each failed run is
    // followed by one that counts it, up to the limit, and the generator never rests
    let f = Fake::new();
    f.admin();
    let (p, s) = built(&f);
    // as in the test of a run taken back: the unit writes the step's read room, then fails
    let read = f.refs(&s, "attachedRoom")[0].clone();
    f.unlink(&s, "attachedRoom", &read);
    f.caller()
        .system()
        .unwrap()
        .order(&attach(NEEDS_REPAIR, &p))
        .unwrap();
    next_minute(&f, 58);
    let sys = Handle {
        fake: &f,
        carrier: true,
        clerk: false,
        made: Default::default(),
        protected: Default::default(),
    };
    assert_eq!(
        dispatch(&sys, "repairQueue", &json!({})).unwrap()["phase"],
        "marked"
    );
    let step_room = f.refs(&s, "room")[0].clone();
    f.state
        .borrow_mut()
        .broken_reads
        .insert(format!("seats:{step_room}"));
    let runs = drain_until(&f, |r| r.as_ref().is_ok_and(|o| o["phase"] == "given_up"));
    let mut errs_in_a_row = 0;
    for r in &runs {
        errs_in_a_row = if r.is_err() { errs_in_a_row + 1 } else { 0 };
        assert!(errs_in_a_row < 2, "two failed runs in a row: {runs:?}");
    }
    assert!(
        runs.iter().any(|r| r.is_err()),
        "the work runs fail: {runs:?}"
    );
}

/// Host calls one run of the schedule may make in the stand-in before it ends with
/// `module.timeout`: the kernel gives module code 10 s per call, the reads and the hooks of its
/// writes included, and a call takes the kernel some milliseconds (the 0.5.0 project with 160
/// members once made 3600 calls and more per run, and ran into the limit).
const RUN_CALLS_MAX: usize = 1000;

#[test]
fn naming_an_account_in_a_project_costs_the_same_however_many_projects_it_is_in() {
    let f = Fake::new();
    let make = |f: &Fake| {
        let before = f.state.borrow().reads;
        dispatch(
            &f.caller(),
            "createProject",
            &json!({ "name": "P", "projectManager": "me", "projectMembers": ["ann"] }),
        )
        .unwrap();
        f.state.borrow().reads - before
    };
    f.put("ann", obj("base:PersonAccount", "room-root", json!({})));
    let early: Vec<usize> = (0..3).map(|_| make(&f)).collect();
    for _ in 0..300 {
        make(&f);
    }
    let late = make(&f);
    eprintln!("reads of createProject: first {early:?}, after 300 projects {late}");
    assert!(
        late <= early[2] + 20,
        "{late} reads after 300 projects, {} before",
        early[2]
    );
}

/// `drain_until` the queue is empty; the answers of the runs that did not fail.
fn drain(f: &Fake) -> Vec<Value> {
    drain_until(f, |_| false)
        .into_iter()
        .filter_map(Result::ok)
        .collect()
}

/// Stock as 0.4.0 left it (IDs differ from the local names of orders, which the fake resolves): projects without read rooms or groups, one without any room, a step
/// moved to another project with its step room still below the old project's room and itself
/// still lying there, a step without a step room, a dependency in the old room, a step room of a
/// deleted step, and a document filed into a project room.
#[test]
fn the_upgrade_leaves_out_a_project_out_of_reach_and_never_holds_the_module() {
    let f = Fake::new();
    stock_040(&f);
    // a project whose room hangs outside `projects`, first by ID
    f.put("room-out", room_obj("room-root"));
    f.room("room-a", "room-out");
    f.put(
        "a",
        obj(
            PROJECT,
            "room-a",
            json!({ "name": "A", "status": "active" }),
        ),
    );
    f.link("projects:Project.room", "a", "room-a");
    let params = json!({ "on": "upgrade", "module": "projects", "from": "0.5.0", "to": "0.6.0" });
    let out = dispatch(&f.caller(), "upgradeAccess", &params).unwrap();
    assert_eq!(out["failed"], json!(1), "{out}");
    assert_eq!(
        out["failedItems"],
        json!([{ "project": "a", "errorId": "projects.out_of_reach" }])
    );
    assert!(!f.obj("a").has(NEEDS_REPAIR));
    assert!(f.obj("q").has(NEEDS_REPAIR), "the others are queued");
}

#[test]
fn the_upgrade_reports_roles_it_may_not_create_and_goes_on() {
    let f = Fake::new();
    stock_040(&f);
    // the catalog lacks the module's roles, and the module's account may not create them
    let roles: Vec<String> = f
        .state
        .borrow()
        .objects
        .iter()
        .filter(|(_, o)| o.has(ROLE_KIND))
        .map(|(id, _)| id.clone())
        .collect();
    for r in &roles {
        f.state.borrow_mut().objects.remove(r);
    }
    f.state.borrow_mut().roles_closed = true;
    let params = json!({ "on": "upgrade", "module": "projects", "from": "0.5.0", "to": "0.6.0" });
    let out = dispatch(&f.caller(), "upgradeAccess", &params).unwrap();
    assert_eq!(out["roles"]["created"], json!(0), "{out}");
    assert_eq!(
        out["roles"]["missing"],
        json!([
            "projects:manager",
            "projects:member",
            "projects:contributor"
        ])
    );
    assert!(
        f.obj("q").has(NEEDS_REPAIR),
        "the projects are queued all the same"
    );
    // allowed again: the next upgrade creates them
    f.state.borrow_mut().roles_closed = false;
    let out = dispatch(&f.caller(), "upgradeAccess", &params).unwrap();
    assert_eq!(out["roles"]["created"], json!(3));
    assert_eq!(out["roles"]["missing"], json!([]));
    assert_eq!(out["roles"]["outside"], json!([]));
}

#[test]
fn the_upgrade_passes_projects_of_0_5_0_without_their_general_room_and_the_repair_makes_it() {
    // 0.5.0 knew no room "General": its projects lack `generalRoom` until the repair makes it
    let f = Fake::new();
    f.admin();
    let (p, _) = built(&f);
    let general = f.refs(&p, "generalRoom")[0].clone();
    f.unlink(&p, "generalRoom", &general);
    // the kernel would refuse the upgrade's NeedsRepair if `generalRoom` were required
    upgrade(&f, None);
    assert!(f.obj(&p).has(NEEDS_REPAIR), "queued for the repair");
    repair(&f, json!({ "project": p })).unwrap();
    assert_eq!(f.refs(&p, "generalRoom").len(), 1);
    // the fake counts required ends as the kernel does: a project without its room (no build
    // makes one) takes no NeedsRepair
    let room = f.refs(&p, "room")[0].clone();
    f.unlink(&p, "room", &room);
    let caller = f.caller();
    let e = caller
        .system()
        .unwrap()
        .order(&attach(NEEDS_REPAIR, &p))
        .unwrap_err();
    assert!(e.contains("cardinality.violated"), "{e}");
}

#[test]
fn every_state_type_with_a_by_end_is_taken_off_with_its_link() {
    // the kernel keeps no link of a type an object no longer carries (`reference.type_lost`)
    for t in [ON_HOLD, ARCHIVED, CANCELLED] {
        let ops = state::detach_ops(t, "p");
        let end = state::by_end(t).unwrap();
        assert_eq!(
            ops[0],
            json!({ "op": "unlink", "id": "p", "end": end }),
            "{t}"
        );
        assert_eq!(ops[1]["op"], "detach", "{t}");
    }
    assert_eq!(state::detach_ops(NEEDS_REPAIR, "p").len(), 1);
}

fn stock_040(f: &Fake) {
    for who in ["ann", "lee"] {
        f.put(who, obj("base:PersonAccount", "room-root", json!({})));
    }
    f.room("room-p0", "room-projects");
    f.put(
        "p0",
        obj(
            PROJECT,
            "room-p0",
            json!({ "name": "Old", "status": "done" }),
        ),
    );
    f.link("projects:Project.room", "p0", "room-p0");
    f.room("room-q", "room-projects");
    f.put(
        "q",
        obj(
            PROJECT,
            "room-q",
            json!({ "name": "Q", "status": "active" }),
        ),
    );
    f.link("projects:Project.room", "q", "room-q");
    // the rooms carry their kinds (a tenant of 0.4.0 has none and refuses the upgrade; the stand-in
    // gives them, so that the queue's work on such a stock can be followed), and the manager and
    // the member are parties, made past the hooks
    for (room, kind) in [
        ("room-p0", "projects:project"),
        ("room-q", "projects:project"),
    ] {
        f.set(room, "base:Room", "kind", json!(kind));
    }
    for (who, key) in [("ann", KEY_MEMBER), ("me", KEY_MANAGER)] {
        let role = role_of(f, key);
        let x = format!("party-q-{who}");
        f.put(&x, obj(PARTY, "room-q", json!({})));
        f.link("projects:Party.partyProject", &x, "q");
        f.link("projects:Party.role", &x, &role);
        f.link("projects:Party.who", &x, who);
    }
    f.room("room-s1", "room-p0");
    f.set("room-s1", "base:Room", "kind", json!("projects:step"));
    f.put(
        "s1",
        obj(STEP, "room-p0", json!({ "name": "S1", "start": "2026-12-01", "finish": "2026-12-02", "status": "planned" })),
    );
    f.link("projects:Step.stepProject", "s1", "q");
    f.link("projects:Step.room", "s1", "room-s1");
    f.seat("room-s1", "lead", "lee").unwrap();
    f.put(
        "s2",
        obj(STEP, "room-q", json!({ "name": "S2", "start": "2026-12-03", "finish": "2026-12-04", "status": "planned" })),
    );
    f.link("projects:Step.stepProject", "s2", "q");
    f.dependency("dep", "s1", "s2", 0);
    f.state.borrow_mut().objects.get_mut("dep").unwrap().room = "room-p0".into();
    // a project of 0.4.0 whose room was never placed below `projects` as later builds do: it
    // lies in the module room itself (the project room is required in every version)
    f.room("room-pr", "room-projects");
    f.set("room-pr", "base:Room", "kind", json!("projects:project"));
    f.put(
        "pr",
        obj(
            PROJECT,
            "room-projects",
            json!({ "name": "R", "status": "planned" }),
        ),
    );
    f.link("projects:Project.room", "pr", "room-pr");
    f.room("room-gone", "room-q");
    f.put("filed", obj(DOCUMENT, "room-q", json!({ "title": "Spec" })));
}

/// The state every project and step has after the upgrade.
fn assert_upgraded(f: &Fake) {
    for p in ["p0", "pr", "q"] {
        let room = f.refs(p, "room")[0].clone();
        let read = f.refs(p, "attachedRoom")[0].clone();
        assert_eq!(f.refs(&room, "parent"), vec!["room-projects"], "{p}");
        assert_eq!(f.refs(&read, "parent"), vec!["room-attached"], "{p}");
        assert_eq!(f.obj(p).placements(), vec![room.clone()], "{p}");
        assert_eq!(
            f.room_kind(&room).as_deref(),
            Some("projects:project"),
            "{p}"
        );
    }
    let (room_q, read_q) = (
        f.refs("q", "room")[0].clone(),
        f.refs("q", "attachedRoom")[0].clone(),
    );
    assert_eq!(f.seat_holders_of(&room_q, "members"), vec!["ann"]);
    assert_eq!(f.seat_holders_of(&room_q, "manager"), vec!["me"]);
    for s in ["s1", "s2"] {
        let room = f.refs(s, "room")[0].clone();
        assert_eq!(f.refs(&room, "parent"), vec![room_q.clone()], "{s}");
        let read = f.refs(s, "attachedRoom")[0].clone();
        assert_eq!(f.refs(&read, "parent"), vec![read_q.clone()], "{s}");
        assert_eq!(f.obj(s).placements(), vec![room_q.clone()], "{s}");
    }
    assert!(
        f.seat_holders_of(&room_q, "participants")
            .contains(&"lee".to_string())
    );
    assert_eq!(f.refs("s1", "room"), vec!["room-s1"], "the step room stays");
    assert_eq!(f.seat_holders_of("room-s1", "lead"), vec!["lee"]);
    assert_eq!(f.refs("s1", "stepLead"), vec!["lee"]);
    assert_eq!(f.obj("dep").placements(), vec![room_q]);
}

#[test]
fn upgrade_access_queues_every_project_and_the_schedule_converts_and_reconciles_them() {
    let f = Fake::new();
    stock_040(&f);
    let (out, _) = upgrade(&f, None);
    assert_eq!(out["projects"], json!(3));
    assert_eq!(out["queued"], json!(3));
    for p in ["p0", "pr", "q"] {
        assert_eq!(
            f.attr(p, NEEDS_REPAIR, "repairReason"),
            json!("upgrade from before 0.5.0"),
            "{p}"
        );
        assert!(
            f.refs(p, "attachedRoom").is_empty(),
            "the upgrade itself only queues"
        );
    }
    let runs = drain(&f);
    assert!(runs.iter().all(|r| r["phase"] != "failed"), "{runs:?}");
    assert_upgraded(&f);
    for p in ["p0", "pr", "q"] {
        assert!(!f.obj(p).has(NEEDS_REPAIR), "{p}");
        assert_eq!(f.attr(p, PROJECT, "status"), Value::Null, "{p}");
    }
    // the manager and the member are seated; the kernel derives the references from the seats
    assert_eq!(f.refs("q", "projectManager"), vec!["me"]);
    assert_eq!(f.refs("q", "projectMembers"), vec!["ann"]);
    assert_eq!(f.refs("q", "parties").len(), 2);
    // the document filed into the project room lies in "General"
    assert_eq!(f.obj("filed").placements(), f.refs("q", "generalRoom"));
    // a second upgrade queues them again, and the queue changes nothing else
    let n = f.state.borrow().objects.len();
    upgrade(&f, None);
    drain(&f);
    assert_eq!(f.state.borrow().objects.len(), n);
}

#[test]
fn upgrade_access_goes_in_sections_and_cut_short_and_run_again_ends_in_the_same_state() {
    let f = Fake::new();
    for i in 0..(BUDGET + 10) {
        f.project_named(&format!("p{i:03}"), "active");
    }
    let (first, _) = upgrade(&f, Some(1));
    assert_eq!(first["more"], json!(true));
    // a newer version starts the hooks from the beginning
    let (out, _) = upgrade(&f, None);
    assert_eq!(out["projects"], json!(BUDGET + 10));
    assert_eq!(
        out["queued"].as_u64().unwrap() + out["alreadyQueued"].as_u64().unwrap(),
        (BUDGET + 10) as u64
    );
    assert!(out["alreadyQueued"].as_u64().unwrap() > 0);
}

/// A canonical picture of the stand-in's objects, for comparing two runs.
fn picture(f: &Fake) -> String {
    let st = f.state.borrow();
    let mut out = String::new();
    for (id, o) in &st.objects {
        let mut types: Vec<&String> = o.types.iter().map(|(t, _)| t).collect();
        types.sort();
        let mut attrs = o.attrs.clone();
        if let Some(a) = attrs.get_mut(NEEDS_REPAIR) {
            a.remove("attemptAt");
        }
        let mut refs: Vec<(String, Vec<String>)> = o
            .refs
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| {
                let mut v = v.clone();
                v.sort();
                (k.clone(), v)
            })
            .collect();
        refs.sort();
        let mut rooms = o.placements();
        rooms.sort();
        out.push_str(&format!(
            "{id} {types:?} {rooms:?} {attrs:?} {refs:?} {}\n",
            o.frozen
        ));
    }
    out
}

#[test]
fn a_queue_run_taken_back_and_run_again_ends_in_the_same_state() {
    let clean = Fake::new();
    stock_040(&clean);
    upgrade(&clean, None);
    drain(&clean);
    let f = Fake::new();
    stock_040(&f);
    upgrade(&f, None);
    // a refused order in the middle of q's work: the kernel takes back the whole run
    f.state.borrow_mut().broken_writes.insert("dep".into());
    let runs = drain_until(&f, |r| r.is_err());
    assert!(runs.last().unwrap().is_err());
    f.state.borrow_mut().broken_writes.clear();
    let runs = drain(&f);
    // the run after the one taken back lies two minutes after the mark: it counts the attempt,
    // and the next works again
    assert_eq!(runs[0]["phase"], "failed", "{runs:?}");
    assert_eq!(runs[0]["failures"], json!(1));
    assert!(runs[1..].iter().all(|r| r["phase"] != "failed"), "{runs:?}");
    assert_upgraded(&f);
    assert!(!f.obj("q").has(NEEDS_REPAIR));
    // the same objects, rooms, links and values as a run without the break
    assert_eq!(picture(&f), picture(&clean));
}

/// Links `n` documents at the project's `attachments` past the hooks, none placed in its read
/// room: the repair places each, one write a piece.
fn unplaced_attachments(f: &Fake, p: &str, n: usize) -> Vec<String> {
    (0..n)
        .map(|i| {
            let d = format!("doc{i:03}");
            f.put(&d, obj(DOCUMENT, "room-dms", json!({ "title": d })));
            f.link("projects:Project.attachments", p, &d);
            d
        })
        .collect()
}

#[test]
fn a_queue_run_cut_short_by_the_budget_goes_on_from_its_position() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let docs = unplaced_attachments(&f, &p, 250);
    let params = json!({ "on": "upgrade", "module": "projects", "from": "0.5.0", "to": "0.6.0" });
    dispatch(&f.caller(), "upgradeAccess", &params).unwrap();
    let runs = drain(&f);
    assert!(
        runs.iter().filter(|r| r["phase"] == "section").count() > 1,
        "{runs:?}"
    );
    assert!(runs.iter().all(|r| r["phase"] != "failed"), "{runs:?}");
    let read = f.refs(&p, "attachedRoom")[0].clone();
    assert!(docs.iter().all(|d| f.obj(d).placements().contains(&read)));
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

#[test]
fn the_queue_counts_failures_over_two_runs_and_leaves_the_project_to_people_at_the_limit() {
    let f = Fake::new();
    stock_040(&f);
    f.admin();
    upgrade(&f, None);
    f.state.borrow_mut().broken_writes.insert("dep".into());
    drain(&f);
    // every attempt of q was taken back; each counted at the next run, up to the limit
    assert_eq!(f.attr("q", NEEDS_REPAIR, "failures"), json!(FAILURE_LIMIT));
    assert!(
        f.attr("q", NEEDS_REPAIR, "lastError")
            .as_str()
            .unwrap()
            .contains("did not finish")
    );
    assert_eq!(f.attr("q", NEEDS_REPAIR, "attemptAt"), Value::Null);
    // the finding: a task part with the role projects:admin, one point
    assert!(f.obj("q").has(TASK));
    assert_eq!(f.attr("q", TASK, "role"), json!("projects:admin"));
    assert_eq!(f.attr("q", TASK, "status"), json!("open"));
    assert!(
        f.attr("q", TASK, "description")["content"]
            .as_str()
            .unwrap()
            .starts_with("- [repair] ")
    );
    // the others are done
    assert!(!f.obj("p0").has(NEEDS_REPAIR) && !f.obj("pr").has(NEEDS_REPAIR));
    // the queue leaves q alone now
    assert!(drain(&f).is_empty());
    // mended and put back by an administrator, it is repaired and the finding goes
    f.state.borrow_mut().broken_writes.clear();
    let out = dispatch(&f.caller(), "retryRepair", &json!({ "project": "q" })).unwrap();
    assert_eq!(out["queued"], json!(true));
    drain(&f);
    assert!(!f.obj("q").has(NEEDS_REPAIR));
    assert!(!f.obj("q").has(TASK), "no point left: the finding goes");
    assert_upgraded(&f);
}

#[test]
fn repair_access_ends_what_the_queue_gave_up_on() {
    let f = Fake::new();
    stock_040(&f);
    f.admin();
    upgrade(&f, None);
    f.state.borrow_mut().broken_writes.insert("dep".into());
    drain(&f);
    assert!(f.obj("q").has(TASK));
    f.state.borrow_mut().broken_writes.clear();
    until_done(&f, "repairAccess", json!({ "project": "q" }), 40);
    assert!(!f.obj("q").has(NEEDS_REPAIR) && !f.obj("q").has(TASK));
}

#[test]
fn retry_repair_is_for_administrators() {
    let f = Fake::new();
    f.project_named("q", "active");
    let e = dispatch(&f.caller(), "retryRepair", &json!({ "project": "q" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    f.admin();
    let out = dispatch(&f.caller(), "retryRepair", &json!({ "project": "q" })).unwrap();
    assert_eq!(out["queued"], json!(false));
}

#[test]
fn retry_repair_asks_the_right_of_repair_access_an_invited_agent_too() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let (q, _) = built(&f);
    for x in [&p, &q] {
        f.caller()
            .system()
            .unwrap()
            .order(&attach(NEEDS_REPAIR, x))
            .unwrap();
    }
    let retry = |f: &Fake, x: &str| dispatch(&f.caller(), "retryRepair", &json!({ "project": x }));
    // a person without the right: the manager, a member
    for who in [None, Some("ann")] {
        f.state.borrow_mut().caller_as = who.map(String::from);
        let e = retry(&f, &p).unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{who:?}");
    }
    // an agent invited read only, then one with a copy of projects:admin
    invited_agent_with_admin(&f, "reader", Some("read"));
    let e = retry(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    invited_agent_with_admin(&f, "agent", None);
    assert_eq!(retry(&f, &p).unwrap()["queued"], json!(true));
    // an administrator of one project: that project only
    person(&f, "local");
    let room = f.refs(&p, "room")[0].clone();
    f.put(
        "asg-local",
        obj(
            "base:Assignment",
            &room,
            json!({ "profile": "projects:admin" }),
        ),
    );
    f.link("base:Assignment.holder", "asg-local", "local");
    f.state.borrow_mut().caller_as = Some("local".into());
    assert_eq!(retry(&f, &p).unwrap()["queued"], json!(true));
    let e = retry(&f, &q).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}

#[test]
fn conversion_of_an_archived_project_that_is_on_hold_keeps_both_types() {
    let f = Fake::new();
    f.project_named("q", "archived");
    // OnHold attached before the project was archived by its status
    f.state
        .borrow_mut()
        .objects
        .get_mut("q")
        .unwrap()
        .types
        .push((ON_HOLD.into(), false));
    f.set("q", ON_HOLD, "heldSince", json!("2026-11-01T00:00:00Z"));
    upgrade_from(&f, "0.5.0", "0.6.0").unwrap();
    drain(&f);
    assert!(f.obj("q").has(ARCHIVED) && f.obj("q").has(ON_HOLD));
    assert!(f.attr("q", ARCHIVED, "archivedAt").is_string());
    assert_eq!(f.attr("q", PROJECT, "status"), Value::Null);
}

#[test]
fn conversion_turns_each_status_into_its_type() {
    let f = Fake::new();
    for (p, st) in [
        ("a", "on_hold"),
        ("b", "cancelled"),
        ("c", "archived"),
        ("d", "done"),
    ] {
        f.project_named(p, st);
    }
    upgrade_from(&f, "0.5.0", "0.6.0").unwrap();
    drain(&f);
    assert!(f.obj("a").has(ON_HOLD));
    assert!(f.obj("b").has(CANCELLED));
    assert!(f.obj("c").has(ARCHIVED));
    assert!(STATE_TYPES_ALL.iter().all(|t| !f.obj("d").has(t)));
    for p in ["a", "b", "c", "d"] {
        assert_eq!(f.attr(p, PROJECT, "status"), Value::Null, "{p}");
        assert!(!f.obj(p).has(NEEDS_REPAIR), "{p}");
    }
}

#[test]
fn conversion_reports_a_removal_in_progress_as_finding() {
    let f = Fake::new();
    f.project_named("q", "active");
    f.set("q", PROJECT, "removal", json!("r:2"));
    upgrade_from(&f, "0.5.0", "0.6.0").unwrap();
    drain(&f);
    assert_eq!(f.attr("q", PROJECT, "removal"), Value::Null);
    assert!(f.obj("q").has(ARCHIVED));
    assert!(f.exists("q"), "the removal is not continued");
    assert_eq!(f.attr("q", TASK, "role"), json!("projects:admin"));
    assert!(
        f.attr("q", TASK, "description")["content"]
            .as_str()
            .unwrap()
            .starts_with("- [removal] ")
    );
    assert!(!f.obj("q").has(NEEDS_REPAIR));
    // the finding stays for people: the repair took off only its own point
    assert!(f.obj("q").has(TASK));
}

#[test]
fn the_upgrade_leaves_out_closed_projects_and_names_those_not_converted() {
    let f = Fake::new();
    let (p, _) = closable(&f);
    archive_for_good(&f, &p).unwrap();
    f.project_named("old", "archived");
    f.state.borrow_mut().objects.get_mut("old").unwrap().frozen = true;
    let n = f.orders().len();
    let out = upgrade_from(&f, "0.5.0", "0.6.0").unwrap();
    assert_eq!(out["closed"], json!(2));
    assert_eq!(out["queued"], json!(0));
    assert_eq!(out["closedUnconverted"], json!(["old"]));
    assert!(!f.obj(&p).has(NEEDS_REPAIR) && !f.obj("old").has(NEEDS_REPAIR));
    // nothing written but the catalog of roles
    assert!(
        f.orders()[n..]
            .iter()
            .all(|(_, ops)| !ops.to_string().contains(NEEDS_REPAIR))
    );
}

#[test]
fn every_operation_of_the_manifest_is_known_and_none_removes_a_project() {
    let manifest = include_str!("../../../i3cm/module.ts");
    // projects are never deleted: no operation for it, and the module's account may not either
    let system = &manifest[manifest.find("{ name: \"system\"").unwrap()..];
    let system = &system[..system.find("] },").unwrap()];
    for line in system.lines().filter(|l| l.contains("sign:")) {
        assert!(
            !(line.contains("\"delete\"")
                && (line.contains("\"projects:Project\"") || line.contains("\"*\""))),
            "{line}"
        );
    }
    let start = manifest.find("export const operations").unwrap();
    let section = &manifest[start..start + manifest[start..].find("];").unwrap()];
    let names: Vec<String> = section
        .split("name: \"")
        .skip(1)
        .map(|part| part.split('"').next().unwrap().to_string())
        .collect();
    assert!(names.len() >= 16, "{names:?}");
    assert!(!names.iter().any(|n| n == "removeProject"), "{names:?}");
    for name in names {
        let f = Fake::new();
        if let Err(e) = dispatch(&f.caller(), &name, &json!({})) {
            assert_ne!(error_id(&e), "projects.unknown_operation", "{name}");
        }
    }
}

/// A copy of a project (the kernel's `clone`) creates its parts with the caller's rights, the
/// project folder among them: the profiles that create every part of a project (the
/// administrator's, the module's account) create project folders; the planner, who creates
/// projects only, does not (`guardFolder` refuses every other create of the type).
#[test]
fn only_the_profiles_that_create_every_part_create_project_folders() {
    let manifest = include_str!("../../../i3cm/module.ts");
    let start = manifest.find("export const profiles").unwrap();
    let section = &manifest[start..start + manifest[start..].find("\n];").unwrap()];
    let mut checked = 0;
    for profile in section.split("\n  { name: \"").skip(1) {
        let name = profile.split('"').next().unwrap();
        let creates = |t: &str| {
            profile.lines().any(|l| {
                l.contains("sign: \"+\"")
                    && l.contains("\"create\"")
                    && l.contains(&format!("\"{t}\""))
            })
        };
        let every_part = [
            "projects:Project",
            "projects:Step",
            "projects:Dependency",
            "projects:Party",
            "projects:Folder",
        ]
        .iter()
        .all(|t| creates(t));
        if creates("projects:ProjectFolder") {
            checked += 1;
            assert!(every_part, "{name}");
        }
        if name == "planner" {
            assert!(creates("projects:Project") && !creates("projects:ProjectFolder"));
        }
    }
    // admin and the module's account `system`
    assert_eq!(checked, 2);
}

// ---------- checks before placing, failures, sections ----------

#[test]
fn attaching_waits_for_the_read_room() {
    let f = Fake::new();
    f.project(&[]);
    f.put(
        "bare",
        obj(STEP, "room-p", json!({ "name": "Bare", "start": "2026-12-01", "finish": "2026-12-02", "status": "planned" })),
    );
    f.put(
        "doc",
        obj(DOCUMENT, "room-dms", json!({ "title": "Offer" })),
    );
    f.link("projects:Step.attachments", "bare", "doc");
    let e = settle_attachments(&f, STEP, "bare", "link", "doc").unwrap_err();
    assert_eq!(
        (error_id(&e), status(&e)),
        ("projects.no_read_room".into(), 409)
    );
}

#[test]
fn building_a_step_checks_what_was_attached_before() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.put(
        "doc",
        obj(DOCUMENT, "room-dms", json!({ "title": "Secret" })),
    );
    f.state.borrow_mut().no_read.insert("doc".into());
    let room = f.refs(&p, "room")[0].clone();
    // the stand-in does not run settleAttachments, as a kernel would not for a step without a
    // read room before this round's check; building the step catches it
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "t", "room": room, "types": { STEP: { "name": "T", "start": "2026-12-01", "finish": "2026-12-02", "status": "planned" } } },
            { "op": "link", "reference": "projects:Step.attachments", "from": "t", "to": "doc" },
            { "op": "link", "reference": "projects:Step.stepProject", "from": "t", "to": p },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}

#[test]
fn repair_places_only_documents_and_tasks() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.admin();
    f.put("odd", obj("base:Note", "room-dms", json!({})));
    f.link("projects:Project.attachments", &p, "odd");
    let out = repair(&f, json!({ "project": p })).unwrap();
    assert_eq!(out["moved"], json!(0));
    assert_eq!(f.obj("odd").placements(), vec!["room-dms"]);
}

#[test]
fn create_project_takes_lead_may_hand_over() {
    let f = Fake::new();
    let p = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "A", "projectManager": "me", "leadMayHandOver": true }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(f.attr(&p, PROJECT, "leadMayHandOver"), json!(true));
    let e = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "B", "projectManager": "me", "leadMayHandOver": "yes" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.bad_params");
}

#[test]
fn repair_leaves_out_a_project_whose_room_hangs_outside_projects() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.admin();
    let room = f.refs(&p, "room")[0].clone();
    f.put("room-out", room_obj("room-root"));
    f.rehang(&room, "room-out");
    let n = mark(&f);
    // an administrator of all projects may run it, but the module's account cannot move the room
    let out = repair(&f, json!({ "project": p })).unwrap();
    assert_eq!(out["done"], json!(true));
    assert_eq!(out["failed"], json!(1));
    assert_eq!(
        out["failedItems"][0]["errorId"],
        json!("projects.out_of_reach")
    );
    assert_eq!(writes(&f, n), 0, "nothing written");
    assert_eq!(f.refs(&room, "parent"), vec!["room-out"]);
}

#[test]
fn the_queue_leaves_out_projects_and_steps_out_of_reach_and_leaves_them_to_people() {
    let f = Fake::new();
    stock_040(&f);
    // the step room of s1 and the room of a further project x hang outside projects
    f.project_named("x", "active");
    f.put("room-out", room_obj("room-root"));
    f.rehang("room-s1", "room-out");
    f.rehang("room-x", "room-out");
    let out = upgrade_result(&f).unwrap();
    // x the module's account does not reach: the upgrade leaves it out and lists it, so that it
    // never holds the module; q's step is out of reach, and the queue leaves q to people
    assert_eq!(
        out["failedItems"],
        json!([{ "project": "x", "errorId": "projects.out_of_reach" }])
    );
    assert!(!f.obj("x").has(NEEDS_REPAIR));
    {
        let p = "q";
        assert_eq!(
            f.attr(p, NEEDS_REPAIR, "failures"),
            json!(FAILURE_LIMIT),
            "{p}"
        );
        assert_eq!(
            f.attr(p, NEEDS_REPAIR, "lastError"),
            json!("projects.out_of_reach"),
            "{p}"
        );
        assert_eq!(f.attr(p, TASK, "role"), json!("projects:admin"), "{p}");
    }
    assert_eq!(f.refs("room-s1", "parent"), vec!["room-out"]);
    assert_eq!(f.refs("room-x", "parent"), vec!["room-out"]);
    assert!(
        f.seat_group("room-x", "members").is_none(),
        "nothing of x's access written"
    );
    // the rest of q is reconciled
    assert_eq!(f.seat_holders_of("room-q", "members"), vec!["ann"]);
    assert_eq!(f.refs("s2", "attachedRoom").len(), 1);
    assert!(
        f.refs("s1", "attachedRoom").is_empty(),
        "nothing of s1 written"
    );
    assert!(!f.obj("p0").has(NEEDS_REPAIR));
}

#[test]
fn a_step_that_breaks_a_rule_is_left_out_and_reported() {
    let f = Fake::new();
    stock_040(&f);
    // a step that ends before it starts: writing its rooms would set off the schedule check
    f.put(
        "bad",
        obj(STEP, "room-q", json!({ "name": "Bad", "start": "2026-12-09", "finish": "2026-12-01", "status": "planned" })),
    );
    f.link("projects:Step.stepProject", "bad", "q");
    upgrade_result(&f).unwrap();
    assert_eq!(
        f.attr("q", NEEDS_REPAIR, "lastError"),
        json!("projects.schedule_violated")
    );
    assert!(f.refs("bad", "room").is_empty(), "left as it was");
    assert_upgraded(&f);
}

#[test]
fn repair_of_a_large_project_goes_in_sections_and_ends() {
    let f = Fake::new();
    f.admin();
    f.project(&[]);
    for i in 0..40 {
        let s = format!("s{i:02}");
        f.step(&s, "p", "2026-12-01", "2026-12-02", "planned");
        let d = format!("doc{i:02}");
        f.put(&d, obj(DOCUMENT, "room-dms", json!({ "title": d })));
        f.link("projects:Step.attachments", &s, &d);
    }
    let answers = until_done(&f, "repairAccess", json!({ "project": "p" }), 0);
    assert!(answers.len() > 2, "{}", answers.len());
    for i in 0..40 {
        let s = format!("s{i:02}");
        assert_eq!(f.refs(&s, "attachedRoom"), vec![format!("att-{s}")], "{s}");
        assert!(
            f.obj(&format!("doc{i:02}"))
                .placements()
                .contains(&format!("att-{s}"))
        );
    }
    let counted = repair(&f, json!({ "project": "p", "count": true })).unwrap();
    let again = until_done(&f, "repairAccess", json!({ "project": "p" }), 0);
    for k in ["created", "ended", "moved"] {
        assert_eq!(counted[k], json!(0), "{k}");
        assert_eq!(
            again.iter().map(|a| a[k].as_u64().unwrap()).sum::<u64>(),
            0,
            "{k}"
        );
    }
}

// ---------- interrupted removals, cursors, upgrade errors ----------

#[test]
fn the_first_call_of_a_removal_checks_every_expected_version() {
    let f = Fake::new();
    f.admin();
    f.project(&[("s1", "2026-12-01", "2026-12-02", "planned")]);
    f.state.borrow_mut().objects.get_mut("s1").unwrap().version = Some(7);
    f.state.borrow_mut().objects.get_mut("p").unwrap().version = Some(4);
    // removeStep: the first call would only move items, but the step's version is checked
    f.put("only", obj(DOCUMENT, "room-s1", json!({ "title": "Note" })));
    let e = dispatch(
        &f.caller(),
        "removeStep",
        &json!({ "id": "s1", "expectVersions": { "s1": 6 } }),
    )
    .unwrap_err();
    assert_eq!((error_id(&e), status(&e)), ("version.changed".into(), 409));
    assert!(f.orders().is_empty(), "nothing written");
    // the version as read passes
    dispatch(
        &f.caller(),
        "removeStep",
        &json!({ "id": "s1", "expectVersions": { "s1": 7 } }),
    )
    .unwrap();
}

#[test]
fn a_repair_cursor_stays_in_its_project() {
    let f = Fake::new();
    f.admin();
    f.project(&[("s1", "2026-12-01", "2026-12-02", "planned")]);
    f.project_named("q", "active");
    f.step("t1", "q", "2026-12-01", "2026-12-02", "planned");
    for cursor in ["t:t1|", "s:t1", "k:t1|r|", "k:q|o|0", "p"] {
        let e = repair(&f, json!({ "project": "p", "cursor": cursor })).unwrap_err();
        assert_eq!(error_id(&e), "projects.bad_params", "{cursor}");
    }
    repair(&f, json!({ "project": "p", "cursor": "s:s1" })).unwrap();
}

/// Runs the upgrade to its end, or to the error that ends it.
fn upgrade_result(f: &Fake) -> Result<Value, String> {
    upgrade_from(f, "0.4.0", "0.5.0")
}

/// Runs the upgrade from `from` to `to` to its end, and then the repair queue until it is empty.
fn upgrade_from(f: &Fake, from: &str, to: &str) -> Result<Value, String> {
    let mut params = json!({ "on": "upgrade", "module": "projects", "from": from, "to": to });
    for section in 0..1000 {
        let out = dispatch(&f.caller(), "upgradeAccess", &params)?;
        if out["more"] != true {
            drain(f);
            return Ok(out);
        }
        params["state"] = out["state"].clone();
        params["section"] = json!(section + 1);
    }
    panic!("the upgrade never ends");
}

#[test]
fn an_upgrade_leaves_out_a_project_it_cannot_read() {
    let f = Fake::new();
    stock_040(&f);
    f.state.borrow_mut().broken_reads.insert("p0".into());
    let out = upgrade_result(&f).unwrap();
    assert_eq!(out["failed"], json!(1));
    assert_eq!(out["failedItems"][0]["project"], json!("p0"));
    assert_eq!(out["failedItems"][0]["errorId"], json!("store.unavailable"));
    assert_eq!(
        f.seat_holders_of("room-q", "members"),
        vec!["ann"],
        "the others go on"
    );
}

#[test]
fn attaching_to_a_project_without_a_read_room_names_repair() {
    let f = Fake::new();
    f.project(&[]);
    f.unlink("p", "attachedRoom", "att-p");
    f.put(
        "doc",
        obj(DOCUMENT, "room-dms", json!({ "title": "Offer" })),
    );
    f.link("projects:Project.attachments", "p", "doc");
    let e = settle_attachments(&f, PROJECT, "p", "link", "doc").unwrap_err();
    assert_eq!(error_id(&e), "projects.no_read_room");
    assert!(hint(&e).contains("repairAccess"), "{e}");
}

// ---------- local names, cost per call ----------

#[test]
fn the_stand_in_refuses_a_local_name_used_twice() {
    let f = Fake::new();
    let create = json!([{ "op": "create", "ref": "x", "room": "room-projects", "types": { "base:Group": { "name": "one" } } }]);
    f.caller().order(&create).unwrap();
    let again = json!([{ "op": "create", "ref": "x", "room": "room-projects", "types": { "base:Group": { "name": "two" } } }]);
    let e = f.caller().order(&again).unwrap_err();
    assert_eq!(error_id(&e), "order.duplicate_ref");
}

#[test]
fn local_names_are_the_modules_and_never_used_twice() {
    let f = Fake::new();
    // each builds rooms, groups, memberships and assignments in nested orders and hooks
    built(&f);
    built(&f);
    let st = f.state.borrow();
    assert!(st.locals.len() > 20, "{}", st.locals.len());
    assert!(st.locals.iter().all(|l| l.starts_with("projects:")));
}

/// The reads of adding one step at the end of a chain, with the hooks the kernel then runs.
fn add_step_reads(f: &Fake, p: &str, last: &mut Option<String>, n: usize) -> usize {
    // one step after the other, two days each
    let day = |k: usize| {
        (chrono::NaiveDate::from_ymd_opt(2027, 1, 1).unwrap() + chrono::Duration::days(k as i64))
            .to_string()
    };
    let (start, finish) = (day(2 * n), day(2 * n + 1));
    let before = f.reads();
    let step = dispatch(
        &f.caller(),
        "addStep",
        &json!({ "project": p, "name": format!("S{n}"), "start": start, "finish": finish, "stepLead": "lee" }),
    )
    .unwrap()["step"]
        .as_str()
        .unwrap()
        .to_string();
    check(f, &tx(STEP, &step, &["create", "link"])).unwrap();
    if let Some(prev) = last.as_deref() {
        let d = dispatch(
            &f.caller(),
            "addDependency",
            &json!({ "predecessor": prev, "successor": step }),
        )
        .unwrap()["dependency"]
            .as_str()
            .unwrap()
            .to_string();
        check(f, &tx(DEPENDENCY, &d, &["create"])).unwrap();
    }
    *last = Some(step);
    f.reads() - before
}

#[test]
fn adding_a_step_costs_the_same_in_a_small_and_a_large_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let mut last = None;
    let mut costs = vec![];
    for n in 0..300 {
        costs.push(add_step_reads(&f, &p, &mut last, n));
    }
    let (early, late) = (costs[10], costs[299]);
    assert!(
        late <= early,
        "reads per step: {early} at 10 steps, {late} at 300"
    );
    assert_eq!(f.refs(&p, "steps").len(), 301);
}

/// Calls a removal along its cursor; each call within the budget of reads and writes.
fn remove_in_calls(f: &Fake, op: &str, id: &str) -> usize {
    let mut params = json!({ "id": id });
    for calls in 1..10_000 {
        let (reads, orders) = (f.reads(), f.orders().len());
        let out = dispatch(&f.caller(), op, &params).unwrap();
        let writes: usize = f.orders()[orders..]
            .iter()
            .map(|(_, o)| o.as_array().map_or(1, Vec::len))
            .sum();
        let read = f.reads() - reads;
        assert!(read <= READ_BUDGET + 40, "call {calls}: {read} reads");
        assert!(writes <= BUDGET, "call {calls}: {writes} writes");
        if out["done"] == true {
            return calls;
        }
        params["cursor"] = out["cursor"].clone();
    }
    panic!("the removal never ends");
}

#[test]
fn removing_a_step_with_many_dependencies_stays_within_the_budget() {
    let f = Fake::new();
    let steps: Vec<String> = (0..301).map(|i| format!("s{i:03}")).collect();
    let list: Vec<(&str, &str, &str, &str)> = steps
        .iter()
        .map(|s| (s.as_str(), "2026-12-01", "2026-12-02", "planned"))
        .collect();
    f.project(&list);
    for (i, step) in steps.iter().enumerate().skip(1) {
        f.dependency(&format!("d{i:03}"), "s000", step, 0);
    }
    remove_in_calls(&f, "removeStep", "s000");
    assert!(!f.exists("s000") && !f.exists("d300"));
    assert!(f.exists("s300"));
}

#[test]
fn set_step_lead_is_refused_at_a_closed_project_and_checks_its_parameters() {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.put("bo", obj("base:PersonAccount", "room-root", json!({})));
    for (params, id) in [
        (json!({}), "projects.bad_params"),
        (json!({ "step": s, "lead": 7 }), "projects.bad_params"),
        (
            json!({ "step": s, "lead": "nobody-here" }),
            "projects.bad_params",
        ),
    ] {
        let e = dispatch(&f.caller(), "setStepLead", &params).unwrap_err();
        assert_eq!(error_id(&e), id, "{params}");
    }
    // the kernel's route for a seat's operation names the room, the seat and the holder
    let room = f.refs(&s, "room")[0].clone();
    dispatch(
        &f.caller(),
        "setStepLead",
        &json!({ "room": room, "seat": "lead", "holder": "bo", "change": "seat" }),
    )
    .unwrap();
    assert_eq!(f.refs(&s, "stepLead"), vec!["bo"]);
    dispatch(
        &f.caller(),
        "setStepLead",
        &json!({ "room": room, "seat": "lead", "holder": "bo", "change": "unseat" }),
    )
    .unwrap();
    assert!(f.refs(&s, "stepLead").is_empty());
    // closed: refused before anything is written
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    archive_for_good(&f, &p).unwrap();
    let n = f.orders().len();
    let e = set_lead(&f, &s, Some("bo")).unwrap_err();
    assert_eq!(error_id(&e), "projects.frozen");
    assert_eq!(f.orders().len(), n);
}

#[test]
fn an_empty_lead_seat_opens_the_step_to_nobody_but_the_manager_and_members() {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.put("bob", obj("base:PersonAccount", "room-root", json!({})));
    f.set(&p, PROJECT, "leadMayHandOver", json!(true));
    // the manager takes the lead away; bob is no one in the project
    set_lead(&f, &s, None).unwrap();
    f.state.borrow_mut().caller_as = Some("bob".into());
    let e = set_lead(&f, &s, Some("bob")).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}

// ---------- removals: cursors, rooms read again, reach ----------

#[test]
fn remove_step_with_a_skipped_cursor_deletes_nothing_that_lies_only_in_its_rooms() {
    for phase in ["continue", "move:1:"] {
        let f = Fake::new();
        f.project(&[
            ("s1", "2026-12-01", "2026-12-05", "planned"),
            ("s2", "2026-12-06", "2026-12-08", "planned"),
        ]);
        f.dependency("d12", "s1", "s2", 0);
        f.put(
            "note",
            obj(DOCUMENT, "room-s2", json!({ "title": "Only here" })),
        );
        let e = dispatch(
            &f.caller(),
            "removeStep",
            &json!({ "id": "s2", "cursor": cursor(&f, "s2", phase) }),
        )
        .unwrap_err();
        assert_eq!(error_id(&e), "projects.rooms_not_empty", "{phase}");
        let params = &serde_json::from_str::<Value>(&e).unwrap()["params"];
        assert_eq!(params["items"], json!(["note"]), "{phase}");
        assert!(
            f.exists("note") && f.exists("s2") && f.exists("d12"),
            "{phase}"
        );
        assert!(f.orders().is_empty(), "{phase}: nothing written");
    }
    // a move cursor of the step room moves first: nothing is lost
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.put(
        "note",
        obj(DOCUMENT, "room-s1", json!({ "title": "Only here" })),
    );
    let out = until_done(
        &f,
        "removeStep",
        json!({ "id": "s1", "cursor": cursor(&f, "s1", "move:0:") }),
        0,
    );
    assert_eq!(out.last().unwrap()["done"], json!(true));
    assert_eq!(f.placed("note"), vec!["room-p"]);
}

#[test]
fn remove_step_moves_child_rooms_beyond_one_listing() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    for i in 0..5 {
        f.room(&format!("sub{i}"), "room-s1");
    }
    f.state.borrow_mut().rooms_cap = Some(2);
    let out = until_done(&f, "removeStep", json!({ "id": "s1" }), 0);
    assert_eq!(out.last().unwrap()["done"], json!(true));
    for i in 0..5 {
        assert_eq!(f.refs(&format!("sub{i}"), "parent"), vec!["room-p"]);
    }
}

#[test]
fn removals_refuse_rooms_outside_projects_before_they_write() {
    let f = Fake::new();
    f.admin();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.put("room-out", room_obj("room-root"));
    f.rehang("room-s1", "room-out");
    for (op, id) in [("removeStep", "s1")] {
        let mut params = json!({ "id": id });
        let e = loop {
            match dispatch(&f.caller(), op, &params) {
                Ok(out) => params["cursor"] = out["cursor"].clone(),
                Err(e) => break e,
            }
        };
        assert_eq!(error_id(&e), "projects.out_of_reach", "{op}");
        assert_eq!(status(&e), 409);
    }
    assert!(f.exists("s1") && f.exists("room-s1"));
    assert!(f.orders().is_empty());
    assert_eq!(f.attr("p", PROJECT, "status"), json!("active"));
}

#[test]
fn repair_leaves_out_the_attachments_of_a_step_out_of_reach() {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.admin();
    let read = f.refs(&s, "attachedRoom")[0].clone();
    f.put("room-out", room_obj("room-root"));
    f.rehang(&read, "room-out");
    f.put(
        "doc",
        obj(DOCUMENT, "room-dms", json!({ "title": "Offer" })),
    );
    f.link("projects:Step.attachments", &s, "doc");
    let out = repair(&f, json!({ "project": p })).unwrap();
    assert_eq!(out["done"], json!(true));
    assert_eq!(out["failed"], json!(1), "{out}");
    assert_eq!(out["failedItems"][0]["step"], json!(s));
    assert_eq!(
        f.placed("doc"),
        vec!["room-dms"],
        "not placed into the step's read room"
    );
}

#[test]
fn the_upgrade_links_what_concerns_a_project_or_step_at_its_attachments() {
    let f = Fake::new();
    stock_040(&f);
    // members of 0.4.0 read what is linked through concerns
    f.put(
        "minutes",
        obj(DOCUMENT, "room-dms", json!({ "title": "Minutes" })),
    );
    f.concern("minutes", "q");
    f.put(
        "call",
        obj(TASK, "room-tasks", json!({ "subject": "Call" })),
    );
    f.concern("call", "s2");
    upgrade_result(&f).unwrap();
    assert_eq!(f.refs("q", "attachments"), vec!["minutes"]);
    assert_eq!(f.refs("s2", "attachments"), vec!["call"]);
    let (read_q, read_s2) = (
        f.refs("q", "attachedRoom")[0].clone(),
        f.refs("s2", "attachedRoom")[0].clone(),
    );
    assert!(f.placed("minutes").contains(&read_q));
    assert!(f.placed("call").contains(&read_s2));
    // a second run changes nothing
    f.admin();
    let n = mark(&f);
    repair(&f, json!({ "project": "q" })).unwrap();
    assert_eq!(writes(&f, n), 0);
}

#[test]
fn a_later_upgrade_does_not_turn_concerns_links_into_attachments() {
    let f = Fake::new();
    stock_040(&f);
    upgrade_result(&f).unwrap();
    f.put(
        "minutes",
        obj(DOCUMENT, "room-dms", json!({ "title": "Minutes" })),
    );
    f.concern("minutes", "q");
    upgrade_from(&f, "0.5.0", "0.5.1").unwrap();
    assert!(f.refs("q", "attachments").is_empty());
    assert_eq!(f.placed("minutes"), vec!["room-dms"]);
}

#[test]
fn a_step_room_with_more_than_one_listing_is_emptied_of_what_lies_elsewhere_then_deleted() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    for i in 0..12 {
        let d = format!("filed{i:02}");
        f.put(&d, obj(DOCUMENT, "room-dms", json!({ "title": d })));
        f.place(&d, "room-s1");
    }
    f.state.borrow_mut().objects_cap = Some(5);
    let answers = until_done(&f, "removeStep", json!({ "id": "s1" }), 0);
    assert!(answers.len() > 1);
    assert!(!f.exists("s1") && !f.exists("room-s1"));
    for i in 0..12 {
        assert_eq!(f.placed(&format!("filed{i:02}")), vec!["room-dms"]);
    }
    // one that lies only there among them is refused, and nothing of it is lost
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    for i in 0..12 {
        let d = format!("filed{i:02}");
        f.put(&d, obj(DOCUMENT, "room-dms", json!({ "title": d })));
        f.place(&d, "room-s1");
    }
    f.put(
        "zz-only",
        obj(DOCUMENT, "room-s1", json!({ "title": "Only here" })),
    );
    f.state.borrow_mut().objects_cap = Some(5);
    // skipping the move: the item that lies only there is found once the room has shrunk
    let mut params = json!({ "id": "s1", "cursor": cursor(&f, "s1", "continue") });
    let e = loop {
        match dispatch(&f.caller(), "removeStep", &params) {
            Ok(out) => params["cursor"] = out["cursor"].clone(),
            Err(e) => break e,
        }
    };
    assert_eq!(error_id(&e), "projects.rooms_not_empty");
    assert!(f.exists("zz-only") && f.exists("s1"));
}

// ---------- removals: the object changed between two calls ----------

/// A step with 60 dependencies: its removal takes several calls.
fn step_with_many_dependencies() -> Fake {
    let f = Fake::new();
    f.project(&[("s0", "2026-12-01", "2026-12-02", "planned")]);
    for i in 1..=60 {
        let t = format!("t{i:02}");
        f.step(&t, "p", "2026-12-03", "2026-12-04", "planned");
        f.dependency(&format!("d{i:02}"), "s0", &t, 0);
    }
    f
}

#[test]
fn a_resumed_remove_step_refuses_when_the_step_changed_since_the_previous_call() {
    for what in ["name", "finish", "status", "progress", "lead"] {
        let f = step_with_many_dependencies();
        let first = dispatch(&f.caller(), "removeStep", &json!({ "id": "s0" })).unwrap();
        assert_eq!(first["done"], json!(false), "{what}");
        match what {
            "name" => f.set("s0", STEP, "name", json!("Renamed")),
            "finish" => f.set("s0", STEP, "finish", json!("2026-12-09")),
            "status" => f.set("s0", STEP, "status", json!("active")),
            "progress" => f.set("s0", STEP, "progress", json!(40)),
            _ => {
                f.put("bo", obj("base:PersonAccount", "room-root", json!({})));
                f.link("projects:Step.stepLead", "s0", "bo");
            }
        }
        let n = f.orders().len();
        let e = dispatch(
            &f.caller(),
            "removeStep",
            &json!({ "id": "s0", "cursor": first["cursor"] }),
        )
        .unwrap_err();
        assert_eq!(
            (error_id(&e), status(&e)),
            ("version.changed".into(), 409),
            "{what}"
        );
        let params = &serde_json::from_str::<Value>(&e).unwrap()["params"];
        assert_eq!(params["id"], json!("s0"), "{what}");
        assert_ne!(params["expected"], params["current"], "{what}");
        assert_eq!(f.orders().len(), n, "{what}: nothing written");
        assert!(
            f.exists("s0") && f.exists("room-s0") && f.exists("d60"),
            "{what}"
        );
        // started again without cursor, the removal goes through
        let out = until_done(&f, "removeStep", json!({ "id": "s0" }), 0);
        assert_eq!(out.last().unwrap()["done"], json!(true), "{what}");
        assert!(!f.exists("s0"), "{what}");
    }
}

#[test]
fn a_resumed_remove_step_is_not_stopped_by_its_own_writes() {
    let f = step_with_many_dependencies();
    // more to move than one call moves, so that the move and the deletion take calls of their own
    for i in 0..BUDGET + 5 {
        f.put(
            &format!("note{i}"),
            obj(DOCUMENT, "room-s0", json!({ "title": "Only here" })),
        );
    }
    let out = until_done(&f, "removeStep", json!({ "id": "s0" }), 0);
    assert!(out.len() >= 3, "several calls: {}", out.len());
    let phases: Vec<&str> = out
        .iter()
        .filter_map(|a| a["cursor"].as_str())
        .map(|c| c.split_once(':').unwrap().1)
        .collect();
    assert!(
        phases.iter().any(|p| p.starts_with("move:")) && phases.contains(&"continue"),
        "{phases:?}"
    );
    let marks: BTreeSet<&str> = out
        .iter()
        .filter_map(|a| a["cursor"].as_str())
        .map(|c| c.split_once(':').unwrap().0)
        .collect();
    assert_eq!(marks.len(), 1, "one mark for the whole removal: {marks:?}");
    assert!(!f.exists("s0"));
}

#[test]
fn a_remove_step_cursor_without_its_mark_or_with_another_one_is_refused() {
    let f = step_with_many_dependencies();
    for c in ["continue", "move:0:", "check:s0:0:", "xyz:continue"] {
        let e = dispatch(
            &f.caller(),
            "removeStep",
            &json!({ "id": "s0", "cursor": c }),
        )
        .unwrap_err();
        assert_eq!(error_id(&e), "projects.bad_params", "{c}");
    }
    // a mark of the caller's own making: refused unless it is the step's mark now
    let e = dispatch(
        &f.caller(),
        "removeStep",
        &json!({ "id": "s0", "cursor": "0123456789abcdef:continue" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "version.changed");
    assert!(f.orders().is_empty());
    let out = dispatch(
        &f.caller(),
        "removeStep",
        &json!({ "id": "s0", "cursor": cursor(&f, "s0", "continue") }),
    )
    .unwrap();
    assert_eq!(out["removedDependencies"], json!(BUDGET / DEPENDENCY_COST));
}

/// A person account `id`.
fn person(f: &Fake, id: &str) {
    f.put(id, obj("base:PersonAccount", "room-root", json!({})));
}

/// `n` documents lying in `room-dms` and placed in `room` as well.
fn shared_in(f: &Fake, prefix: &str, room: &str, n: usize) {
    if !f.exists("room-dms") {
        f.put("room-dms", room_obj("room-root"));
    }
    for i in 0..n {
        let d = format!("{prefix}{i:03}");
        f.put(&d, obj(DOCUMENT, "room-dms", json!({ "title": d })));
        f.place(&d, room);
    }
}

#[test]
fn placements_that_end_with_a_step_room_count_against_the_budget() {
    // 200 items in the step room and 200 in its read room that also lie elsewhere: deleting the
    // rooms would end 400 placements in one order
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    shared_in(&f, "a", "room-s1", 200);
    shared_in(&f, "b", "att-s1", 200);
    let out = until_done(&f, "removeStep", json!({ "id": "s1" }), 0);
    assert!(
        out.len() > 8,
        "the placements are ended over calls: {}",
        out.len()
    );
    assert!(!f.exists("s1") && !f.exists("room-s1") && !f.exists("att-s1"));
    for i in 0..200 {
        assert_eq!(f.placed(&format!("a{i:03}")), vec!["room-dms"]);
        assert_eq!(f.placed(&format!("b{i:03}")), vec!["room-dms"]);
    }
}

#[test]
fn a_few_placements_end_with_the_rooms_in_the_same_call() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    shared_in(&f, "a", "room-s1", 10);
    let out = dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap();
    assert_eq!(out["done"], json!(true));
    assert_eq!(f.orders().len(), 1);
    assert_eq!(f.placed("a009"), vec!["room-dms"]);
}

#[test]
fn the_mark_reads_ends_of_more_than_100_targets_in_full_and_ignores_their_order() {
    let setup = || {
        let f = step_with_many_dependencies();
        shared_in(&f, "x", "room-dms", 150);
        for i in 0..150 {
            f.link("projects:Step.attachments", "s0", &format!("x{i:03}"));
        }
        let first = dispatch(&f.caller(), "removeStep", &json!({ "id": "s0" })).unwrap();
        assert_eq!(first["done"], json!(false));
        (f, first)
    };
    // listed the other way round: the same step
    let (f, first) = setup();
    f.state
        .borrow_mut()
        .objects
        .get_mut("s0")
        .unwrap()
        .refs
        .get_mut("attachments")
        .unwrap()
        .reverse();
    dispatch(
        &f.caller(),
        "removeStep",
        &json!({ "id": "s0", "cursor": first["cursor"] }),
    )
    .unwrap();
    // a change beyond the first 100 targets the view lists
    let (f, first) = setup();
    f.unlink("s0", "attachments", "x149");
    let e = dispatch(
        &f.caller(),
        "removeStep",
        &json!({ "id": "s0", "cursor": first["cursor"] }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "version.changed");
}

#[test]
fn a_resumed_removal_refuses_changed_references_of_the_step() {
    for what in ["stepProject", "attachments"] {
        let f = step_with_many_dependencies();
        f.project_named("q", "active");
        shared_in(&f, "x", "room-dms", 1);
        let first = dispatch(&f.caller(), "removeStep", &json!({ "id": "s0" })).unwrap();
        if what == "stepProject" {
            f.unlink("s0", "stepProject", "p");
            f.link("projects:Step.stepProject", "s0", "q");
        } else {
            f.link("projects:Step.attachments", "s0", "x000");
        }
        let e = dispatch(
            &f.caller(),
            "removeStep",
            &json!({ "id": "s0", "cursor": first["cursor"] }),
        )
        .unwrap_err();
        assert_eq!(error_id(&e), "version.changed", "{what}");
    }
}

#[test]
fn a_remove_step_cursor_of_the_check_of_an_earlier_build_checks_again() {
    let f = Fake::new();
    f.project(&[("s0", "2026-12-01", "2026-12-02", "planned")]);
    f.put(
        "c1",
        obj("other:Record", "room-dms", json!({ "title": "c1" })),
    );
    f.link("other:Record.about", "c1", "s0");
    let c = cursor(&f, "s0", "check:s0:1:40");
    let e = dispatch(
        &f.caller(),
        "removeStep",
        &json!({ "id": "s0", "cursor": c }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.referenced");
    assert!(f.orders().is_empty());
    f.unlink("c1", "about", "s0");
    let out = dispatch(
        &f.caller(),
        "removeStep",
        &json!({ "id": "s0", "cursor": c }),
    )
    .unwrap();
    assert_eq!(out["done"], json!(true), "{out}");
}

#[test]
fn version_changed_carries_the_objects_as_the_kernel_does() {
    // a mark that differs
    let f = step_with_many_dependencies();
    f.state.borrow_mut().objects.get_mut("s0").unwrap().version = Some(9);
    let first = dispatch(&f.caller(), "removeStep", &json!({ "id": "s0" })).unwrap();
    f.set("s0", STEP, "name", json!("Renamed"));
    let e = dispatch(
        &f.caller(),
        "removeStep",
        &json!({ "id": "s0", "cursor": first["cursor"] }),
    )
    .unwrap_err();
    let params = &serde_json::from_str::<Value>(&e).unwrap()["params"];
    let o = &params["objects"][0];
    assert_eq!(o["id"], json!("s0"));
    assert_eq!(o["expected"], params["expected"]);
    assert_eq!(o["current"], params["current"]);
    assert_eq!(o["version"], json!(9));
    assert_eq!(o["object"]["id"], json!("s0"));
    // a version that differs: numbers in `objects`, strings beside it
    let f = step_with_many_dependencies();
    f.state.borrow_mut().objects.get_mut("s0").unwrap().version = Some(5);
    let e = dispatch(
        &f.caller(),
        "removeStep",
        &json!({ "id": "s0", "expectVersions": { "s0": 4 } }),
    )
    .unwrap_err();
    let params = &serde_json::from_str::<Value>(&e).unwrap()["params"];
    assert_eq!(
        (params["expected"].clone(), params["current"].clone()),
        (json!("4"), json!("5"))
    );
    let o = &params["objects"][0];
    assert_eq!(
        (o["expected"].clone(), o["current"].clone()),
        (json!(4), json!(5))
    );
    assert_eq!(o["object"]["id"], json!("s0"));
}

#[test]
fn the_orders_that_write_the_step_expect_it_as_the_call_read_it() {
    /// The orders with `expectVersions`; each names only objects it updates or deletes.
    fn guarded(f: &Fake, id: &str) -> Vec<Value> {
        let mut out = vec![];
        for (_, o) in f.orders() {
            let Some(m) = o["expectVersions"].as_object() else {
                continue;
            };
            let ops = o["ops"].as_array().unwrap();
            for k in m.keys() {
                assert!(
                    ops.iter()
                        .any(|op| op["id"] == json!(k)
                            && (op["op"] == "update" || op["op"] == "delete")),
                    "{k} is expected but not written: {o}"
                );
            }
            if let Some(v) = m.get(id) {
                out.push(v.clone());
            }
        }
        out
    }
    let f = step_with_many_dependencies();
    f.state.borrow_mut().objects.get_mut("s0").unwrap().version = Some(7);
    for i in 0..BUDGET + 5 {
        f.put(
            &format!("note{i}"),
            obj(DOCUMENT, "room-s0", json!({ "title": "Only here" })),
        );
    }
    let out = until_done(&f, "removeStep", json!({ "id": "s0" }), 0);
    assert!(out.len() >= 3);
    assert_eq!(
        guarded(&f, "s0"),
        vec![json!(7)],
        "only the order that deletes the step"
    );
}

#[test]
fn the_stand_in_refuses_a_later_order_that_expects_a_version_an_earlier_one_wrote() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.state.borrow_mut().objects.get_mut("p").unwrap().version = Some(3);
    let caller = f.caller();
    let sys = caller.system().unwrap();
    let order = json!({
        "ops": [{ "op": "update", "id": "p", "types": { PROJECT: { "name": "A" } } }],
        "expectVersions": { "p": 3 },
    });
    sys.order(&order).unwrap();
    let e = sys.order(&order).unwrap_err();
    assert_eq!(error_id(&e), "version.changed");
    // an entry for an object the order does not write is not compared
    sys.order(&json!({
        "ops": [{ "op": "update", "id": "s1", "types": { STEP: { "name": "B" } } }],
        "expectVersions": { "p": 1 },
    }))
    .unwrap();
}

// ---------- state: state types and computed progress ----------

/// The state types the project carries, in rank order.
fn state_types(f: &Fake, id: &str) -> Vec<&'static str> {
    let o = f.obj(id);
    [ON_HOLD, CANCELLED, ARCHIVED]
        .into_iter()
        .filter(|t| o.has(t))
        .collect()
}

fn op(f: &Fake, name: &str, params: Value) -> Result<Value, String> {
    f.commit();
    // as the kernel: a call that fails keeps none of its orders; the stand-in takes back only the
    // protection of rooms, which an operation lifts before its other writes
    let before = {
        let st = f.state.borrow();
        (st.protected.clone(), st.protected_by.clone())
    };
    let out = dispatch(&f.caller(), name, &params);
    if out.is_err() {
        let mut st = f.state.borrow_mut();
        st.protected = before.0;
        st.protected_by = before.1;
    }
    f.commit();
    out
}

/// `archiveProject` as a client calls it: once, and again where the first call answers
/// `pending: true` (it lifted the protection; the second call freezes). The answer of the last call.
fn archive_for_good(f: &Fake, p: &str) -> Result<Value, String> {
    let first = op(f, "archiveProject", json!({ "project": p }))?;
    if first["pending"] == true {
        return op(f, "archiveProject", json!({ "project": p }));
    }
    Ok(first)
}

/// Whether the project room is protected against writing (a completed project).
fn blocked(f: &Fake, p: &str) -> bool {
    let room = f.refs(p, "room")[0].clone();
    f.state.borrow().protected.contains(&room)
}

fn attach(t: &str, id: &str) -> Value {
    let at = match t {
        ON_HOLD => "heldSince",
        CANCELLED => "cancelledAt",
        ARCHIVED => "archivedAt",
        _ => "repairReason",
    };
    if t == NEEDS_REPAIR {
        let values = super::repair::fresh_needs_repair(NOW);
        return json!([{ "op": "attach", "id": id, "type": t, "values": values }]);
    }
    json!([{ "op": "attach", "id": id, "type": t, "values": { at: NOW } }])
}

fn detach(t: &str, id: &str) -> Value {
    json!([{ "op": "detach", "id": id, "type": t }])
}

#[test]
fn hold_attaches_on_hold_and_resume_takes_it_off() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let out = op(
        &f,
        "holdProject",
        json!({ "project": p, "reason": "waiting for the permit" }),
    )
    .unwrap();
    assert_eq!(
        out,
        json!({ "project": p, "states": ["on_hold"], "changed": true })
    );
    assert_eq!(state_types(&f, &p), vec![ON_HOLD]);
    assert_eq!(f.attr(&p, ON_HOLD, "heldSince"), json!(NOW));
    assert_eq!(
        f.attr(&p, ON_HOLD, "holdReason"),
        json!("waiting for the permit")
    );
    assert_eq!(f.refs(&p, "heldBy"), vec!["me"]);
    // written as the module's account, after the check
    assert!(f.orders().last().unwrap().0);
    let n = f.orders().len();
    let again = op(&f, "holdProject", json!({ "project": p })).unwrap();
    assert_eq!(again["changed"], json!(false));
    assert_eq!(f.orders().len(), n);
    let out = op(&f, "resumeProject", json!({ "project": p })).unwrap();
    assert_eq!(out, json!({ "project": p, "states": [], "changed": true }));
    assert!(state_types(&f, &p).is_empty());
    assert!(f.refs(&p, "heldBy").is_empty());
    let again = op(&f, "resumeProject", json!({ "project": p })).unwrap();
    assert_eq!(again["changed"], json!(false));
}

/// The records of who attached a state type are `@weak`: deleting the account they name is not
/// refused, the link ends, the state type stays, and the operations that take it off work with an
/// empty `by` end.
#[test]
fn an_account_named_as_who_held_cancelled_or_archived_is_deleted_and_the_link_ends() {
    let f = Fake::new();
    let (p, _) = built(&f);
    // swaps the account at the `by` end for `who` and deletes `who` in an order of its own
    let delete_who = |end: &str, reference: &str, who: &str| {
        person(&f, who);
        f.unlink(&p, end, "me");
        f.link(reference, &p, who);
        let sys = f.caller();
        let sys = sys.system().unwrap();
        let b = sys.blockers(&[who.to_string()]).unwrap();
        assert_eq!(b["blockers"], json!([]), "{b}");
        sys.order(&json!([{ "op": "delete", "id": who }])).unwrap();
        assert!(!f.exists(who));
        assert!(f.refs(&p, end).is_empty(), "the link at {end} ended");
    };
    op(&f, "holdProject", json!({ "project": p })).unwrap();
    delete_who("heldBy", "projects:OnHold.heldBy", "ann2");
    assert!(f.obj(&p).has(ON_HOLD), "the state type stays");
    let out = op(&f, "resumeProject", json!({ "project": p })).unwrap();
    assert_eq!(out["changed"], json!(true));
    assert!(!f.obj(&p).has(ON_HOLD));
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    delete_who("archivedBy", "projects:Archived.archivedBy", "ann3");
    assert!(f.obj(&p).has(ARCHIVED));
    let out = op(&f, "reopenProject", json!({ "project": p })).unwrap();
    assert_eq!(out["changed"], json!(true));
    assert!(!f.obj(&p).has(ARCHIVED));
    op(&f, "cancelProject", json!({ "project": p })).unwrap();
    delete_who("cancelledBy", "projects:Cancelled.cancelledBy", "ann4");
    assert!(
        f.obj(&p).has(CANCELLED),
        "a cancelled project stays cancelled"
    );
}

/// Taking a state type off unlinks every link at its `by` end, none an error: an end the kernel
/// emptied (a weak link ended with its account) is taken off all the same.
#[test]
fn detach_ops_unlink_the_by_end_without_naming_a_target() {
    assert_eq!(
        super::state::detach_ops(ON_HOLD, "p"),
        vec![
            json!({ "op": "unlink", "id": "p", "end": "heldBy" }),
            json!({ "op": "detach", "id": "p", "type": ON_HOLD }),
        ]
    );
    assert_eq!(
        super::state::detach_ops(NEEDS_REPAIR, "p"),
        vec![json!({ "op": "detach", "id": "p", "type": NEEDS_REPAIR })]
    );
    let f = Fake::new();
    let (p, _) = built(&f);
    op(&f, "holdProject", json!({ "project": p })).unwrap();
    f.unlink(&p, "heldBy", "me");
    let clerk = f.caller();
    let clerk = clerk.clerk().unwrap();
    clerk
        .order(&Value::Array(super::state::detach_ops(ON_HOLD, &p)))
        .unwrap();
    assert!(!f.obj(&p).has(ON_HOLD));
}

#[test]
fn on_hold_only_on_an_open_project() {
    for (by, present) in [("cancelProject", "cancelled"), ("closeProject", "archived")] {
        let f = Fake::new();
        let (p, _) = built(&f);
        op(&f, by, json!({ "project": p })).unwrap();
        let e = op(&f, "holdProject", json!({ "project": p })).unwrap_err();
        assert_eq!(
            (error_id(&e), status(&e)),
            ("projects.state_conflict".into(), 409),
            "{by}"
        );
        assert!(e.contains(present), "{e}");
        // the direct way is refused alike, by the hook (a completed project by the kernel's
        // protection first)
        let e = f.caller().order(&attach(ON_HOLD, &p)).unwrap_err();
        let want = if by == "closeProject" {
            "room.protected"
        } else {
            "projects.state_conflict"
        };
        assert_eq!(error_id(&e), want, "{by}");
        assert!(!f.obj(&p).has(ON_HOLD));
    }
}

#[test]
fn cancelled_is_never_taken_off() {
    let f = Fake::new();
    let (p, _) = built(&f);
    op(
        &f,
        "cancelProject",
        json!({ "project": p, "reason": "no budget" }),
    )
    .unwrap();
    assert_eq!(f.attr(&p, CANCELLED, "cancelReason"), json!("no budget"));
    assert_eq!(f.refs(&p, "cancelledBy"), vec!["me"]);
    // not by the manager, an administrator, nor the module's account
    let e = f.caller().order(&detach(CANCELLED, &p)).unwrap_err();
    assert_eq!(
        (error_id(&e), status(&e)),
        ("projects.cancel_final".into(), 409)
    );
    f.admin();
    let e = f.caller().order(&detach(CANCELLED, &p)).unwrap_err();
    assert_eq!(error_id(&e), "projects.cancel_final");
    let e = f
        .caller()
        .system()
        .unwrap()
        .order(&detach(CANCELLED, &p))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.cancel_final");
    assert_eq!(state_types(&f, &p), vec![CANCELLED]);
    // cancelling stops nobody from writing: no block, the room stays below projects
    assert!(!blocked(&f, &p));
}

#[test]
fn cancel_ends_a_hold_and_is_refused_at_an_archived_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    op(&f, "holdProject", json!({ "project": p })).unwrap();
    let out = op(&f, "cancelProject", json!({ "project": p })).unwrap();
    assert_eq!(out["states"], json!(["cancelled"]));
    assert_eq!(state_types(&f, &p), vec![CANCELLED]);
    let f = Fake::new();
    let (p, _) = built(&f);
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    let e = op(&f, "cancelProject", json!({ "project": p })).unwrap_err();
    assert_eq!(error_id(&e), "projects.state_conflict");
    // directly, the kernel's protection of the completed project refuses it first
    let e = f.caller().order(&attach(CANCELLED, &p)).unwrap_err();
    assert_eq!(error_id(&e), "room.protected");
}

#[test]
fn complete_protects_the_project_room_and_leaves_it_below_projects() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let out = op(
        &f,
        "closeProject",
        json!({ "project": p, "reason": "finished" }),
    )
    .unwrap();
    assert_eq!(
        out,
        json!({ "project": p, "states": ["archived"], "changed": true })
    );
    assert_eq!(state_types(&f, &p), vec![ARCHIVED]);
    assert_eq!(f.attr(&p, ARCHIVED, "archivedAt"), json!(NOW));
    assert_eq!(f.refs(&p, "archivedBy"), vec!["me"]);
    assert!(blocked(&f, &p));
    assert_eq!(f.refs(&room, "parent"), vec!["room-projects"]);
    // only the project room: its read room stays open, and no group `archived` is made
    let read = f.refs(&p, "attachedRoom")[0].clone();
    assert!(!f.state.borrow().protected.contains(&read));
    assert!(f.find(&p, "archived").is_none());
    // the view names the protection, for everyone
    assert_eq!(f.caller().get(&p).unwrap()["protectedBy"], json!(room));
    // the deprecated status stays empty
    assert_eq!(f.attr(&p, PROJECT, "status"), Value::Null);
    // archiving again changes nothing
    let again = op(&f, "closeProject", json!({ "project": p })).unwrap();
    assert_eq!(again["changed"], json!(false));
    // the manager may archive directly as well: the hooks do the same
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    f.caller().order(&attach(ARCHIVED, &p)).unwrap();
    assert!(blocked(&f, &p));
    assert_eq!(f.refs(&room, "parent"), vec!["room-projects"]);
}

#[test]
fn reopen_undoes_both() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    op(&f, "holdProject", json!({ "project": p })).unwrap();
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    // the protection stops the manager's own writes, taking Archived off directly included
    let e = f.caller().order(&detach(ARCHIVED, &p)).unwrap_err();
    assert_eq!(error_id(&e), "room.protected");
    let out = op(&f, "reopenProject", json!({ "project": p })).unwrap();
    assert_eq!(
        out,
        json!({ "project": p, "states": ["on_hold"], "changed": true, "reopened": true })
    );
    assert!(!blocked(&f, &p));
    assert_eq!(f.refs(&room, "parent"), vec!["room-projects"]);
    // on hold stays
    assert_eq!(state_types(&f, &p), vec![ON_HOLD]);
}

#[test]
fn state_overlays_progress_in_rank_order() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "active"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    let state = |f: &Fake| op(f, "projectState", json!({ "project": "p" })).unwrap();
    assert_eq!(
        state(&f),
        json!({ "project": "p", "progress": "active", "state": "active", "states": [], "needsRepair": false })
    );
    let sys = |f: &Fake, ops: Value| f.caller().system().unwrap().order(&ops).unwrap();
    sys(&f, attach(ON_HOLD, "p"));
    assert_eq!(state(&f)["state"], json!("on_hold"));
    // on hold and cancelled together only from the deprecated status of an earlier build
    f.set("p", PROJECT, "status", json!("cancelled"));
    assert_eq!(state(&f)["state"], json!("cancelled"));
    sys(&f, attach(ARCHIVED, "p"));
    // completed: its project room protected (the module's account protects at the end of the
    // run that attached it)
    f.state.borrow_mut().protected.insert("room-p".into());
    let out = state(&f);
    assert_eq!(out["state"], json!("archived"));
    assert_eq!(out["states"], json!(["on_hold", "cancelled", "archived"]));
    // the progress below stays as the steps have it
    assert_eq!(out["progress"], json!("active"));
    f.state.borrow_mut().objects.get_mut("p").unwrap().frozen = true;
    assert_eq!(state(&f)["state"], json!("closed"));
}

#[test]
fn progress_is_planned_active_done_or_none_from_the_steps() {
    // by reading the steps (IDs the filters cannot be asked for)
    for (steps, want) in [
        (&[][..], "none"),
        (&["planned", "cancelled"][..], "planned"),
        (&["cancelled"][..], "planned"),
        (&["done", "planned"][..], "active"),
        (&["active"][..], "active"),
        (&["done", "cancelled"][..], "done"),
    ] {
        let f = Fake::new();
        let named: Vec<(String, &str)> = steps
            .iter()
            .enumerate()
            .map(|(i, s)| (format!("s{i}"), *s))
            .collect();
        let rows: Vec<(&str, &str, &str, &str)> = named
            .iter()
            .map(|(id, s)| (id.as_str(), "2026-12-01", "2026-12-02", *s))
            .collect();
        f.project(&rows);
        let out = op(&f, "projectState", json!({ "project": "p" })).unwrap();
        assert_eq!(out["progress"], json!(want), "{steps:?}");
        assert_eq!(out["state"], json!(want), "{steps:?}");
    }
    // through the named filters, one query each, whatever the number of steps
    let f = Fake::new();
    let (p, s) = built(&f);
    let progress =
        |f: &Fake| op(f, "projectState", json!({ "project": p })).unwrap()["progress"].clone();
    assert_eq!(progress(&f), json!("planned"));
    f.set(&s, STEP, "status", json!("active"));
    assert_eq!(progress(&f), json!("active"));
    f.set(&s, STEP, "status", json!("done"));
    let before = f.reads();
    assert_eq!(progress(&f), json!("done"));
    assert!(f.reads() - before <= 4, "{}", f.reads() - before);
    // nothing is stored
    assert_eq!(f.attr(&p, PROJECT, "status"), Value::Null);
}

#[test]
fn guard_state_lets_manager_and_admin_change_state_at_an_archived_project() {
    let f = Fake::new();
    let (p, _) = built_legacy(&f);
    op(&f, "holdProject", json!({ "project": p })).unwrap();
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    // the protection stops the manager's direct writes; the operations go on, as the module's
    // account: resuming a completed project reopens it, and takes the hold off as well
    f.state.borrow_mut().read_only.insert(p.clone());
    let out = op(&f, "resumeProject", json!({ "project": p })).unwrap();
    assert_eq!(out["reopened"], json!(true), "{out}");
    assert!(state_types(&f, &p).is_empty());
    assert!(!blocked(&f, &p));
    f.state.borrow_mut().read_only.remove(&p);
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    f.state.borrow_mut().read_only.insert(p.clone());
    // an administrator of projects who manages nothing does the same (the seat left by hand: the
    // protection keeps every seat as it is)
    let room = f.refs(&p, "room")[0].clone();
    f.unseat(&room, "manager", "me").unwrap();
    let e = op(&f, "reopenProject", json!({ "project": p })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    f.admin();
    op(&f, "reopenProject", json!({ "project": p })).unwrap();
    assert!(state_types(&f, &p).is_empty());
    assert!(!blocked(&f, &p));
}

#[test]
fn a_direct_state_change_needs_the_manager_or_an_admin() {
    let f = Fake::new();
    let (p, _) = built(&f);
    // ann is a member: they read the project, and where the profiles let them write, the hook refuses
    f.state.borrow_mut().caller_as = Some("ann".into());
    for t in [ON_HOLD, CANCELLED, ARCHIVED] {
        let e = f.caller().order(&attach(t, &p)).unwrap_err();
        assert_eq!(
            (error_id(&e), status(&e)),
            ("projects.not_permitted".into(), 404),
            "{t}"
        );
    }
    assert!(state_types(&f, &p).is_empty());
    // the operations write as the caller, so the same hook refuses them
    for name in ["holdProject", "cancelProject", "closeProject"] {
        let e = op(&f, name, json!({ "project": p })).unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{name}");
    }
    assert!(state_types(&f, &p).is_empty());
    // with nothing to take off, they are refused all the same: only who could take it off is
    // told that nothing changes
    for name in ["resumeProject", "reopenProject"] {
        let e = op(&f, name, json!({ "project": p })).unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{name}");
    }
    // the manager may; taking it off directly the kernel refuses while `heldBy` names who held
    // it (`reference.type_lost`): resumeProject unlinks it in the same order, as the clerk
    f.state.borrow_mut().caller_as = None;
    f.caller().order(&attach(ON_HOLD, &p)).unwrap();
    assert_eq!(f.refs(&p, "heldBy"), vec!["me".to_string()]);
    let e = f.caller().order(&detach(ON_HOLD, &p)).unwrap_err();
    assert_eq!(error_id(&e), "integrity.violated");
    assert!(e.contains("reference.type_lost"), "{e}");
    assert!(f.obj(&p).has(ON_HOLD));
    op(&f, "resumeProject", json!({ "project": p })).unwrap();
    assert!(!f.obj(&p).has(ON_HOLD));
    assert!(f.refs(&p, "heldBy").is_empty());
}

#[test]
fn the_tenant_administrator_takes_needs_repair_off_as_documented() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.caller()
        .system()
        .unwrap()
        .order(&attach(NEEDS_REPAIR, &p))
        .unwrap();
    // a caller with base:admin and no projects:admin: it keeps the catalog of roles
    f.state.borrow_mut().tenant_admin = true;
    f.caller().order(&detach(NEEDS_REPAIR, &p)).unwrap();
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    // taking it off only: attaching it stays with an administrator of projects
    let e = f.caller().order(&attach(NEEDS_REPAIR, &p)).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}

#[test]
fn needs_repair_attached_by_hand_names_every_attribute() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.admin();
    let e = f
        .caller()
        .order(&json!([{ "op": "attach", "id": p, "type": NEEDS_REPAIR,
            "values": { "repairReason": "by hand" } }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.needs_repair_incomplete");
    assert!(e.contains("position"), "{e}");
    f.caller().order(&attach(NEEDS_REPAIR, &p)).unwrap();
    assert!(f.obj(&p).has(NEEDS_REPAIR));
}

#[test]
fn guard_state_refuses_needs_repair_without_admin() {
    let f = Fake::new();
    let (p, _) = built(&f);
    // not even the manager
    let e = f.caller().order(&attach(NEEDS_REPAIR, &p)).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert!(e.contains("administrator"), "{e}");
    f.admin();
    f.caller().order(&attach(NEEDS_REPAIR, &p)).unwrap();
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    assert_eq!(
        op(&f, "projectState", json!({ "project": p })).unwrap()["needsRepair"],
        json!(true)
    );
    f.caller().order(&detach(NEEDS_REPAIR, &p)).unwrap();
    // the module's account (a repair run) may as well
    let sys = |ops: Value| f.caller().system().unwrap().order(&ops);
    sys(attach(NEEDS_REPAIR, &p)).unwrap();
    sys(detach(NEEDS_REPAIR, &p)).unwrap();
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

#[test]
fn a_state_type_is_never_given_with_a_new_object() {
    let f = Fake::new();
    for t in [ON_HOLD, CANCELLED, ARCHIVED, NEEDS_REPAIR] {
        let e = f
            .caller()
            .system()
            .unwrap()
            .order(&json!([{ "op": "create", "ref": format!("x-{t}"), "room": "projects", "types": { PROJECT: { "name": "X" }, t: {} } }]))
            .unwrap_err();
        assert_eq!(
            (error_id(&e), status(&e)),
            ("projects.state_on_create".into(), 409),
            "{t}"
        );
    }
}

#[test]
fn a_legacy_status_counts_as_its_state_type_until_an_operation_takes_it_off() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.set(&p, PROJECT, "status", json!("on_hold"));
    assert_eq!(
        op(&f, "projectState", json!({ "project": p })).unwrap()["states"],
        json!(["on_hold"])
    );
    assert_eq!(
        op(&f, "holdProject", json!({ "project": p })).unwrap()["changed"],
        json!(false)
    );
    // cancelling ends the hold, the legacy value included
    op(&f, "cancelProject", json!({ "project": p })).unwrap();
    assert_eq!(f.attr(&p, PROJECT, "status"), Value::Null);
    assert_eq!(state_types(&f, &p), vec![CANCELLED]);
    // a legacy cancelled project takes no hold, directly neither
    let f = Fake::new();
    let (p, _) = built(&f);
    f.set(&p, PROJECT, "status", json!("cancelled"));
    let e = f.caller().order(&attach(ON_HOLD, &p)).unwrap_err();
    assert_eq!(error_id(&e), "projects.state_conflict");
    // resuming takes a legacy hold off
    let f = Fake::new();
    let (p, _) = built(&f);
    f.set(&p, PROJECT, "status", json!("on_hold"));
    op(&f, "resumeProject", json!({ "project": p })).unwrap();
    assert_eq!(f.attr(&p, PROJECT, "status"), Value::Null);
    assert!(state_types(&f, &p).is_empty());
}

#[test]
fn the_deprecated_status_is_not_written_past_the_state_rules() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let write = |f: &Fake, v: Value| {
        f.caller()
            .order(&json!([{ "op": "update", "id": p, "types": { PROJECT: { "status": v } } }]))
    };
    // no new value, by anyone but the module's account; the manager neither
    for v in ["archived", "on_hold", "cancelled", "active"] {
        let e = write(&f, json!(v)).unwrap_err();
        assert_eq!(
            (error_id(&e), status(&e)),
            ("projects.status_deprecated".into(), 409),
            "{v}"
        );
    }
    let e = f
        .caller()
        .order(&json!([{ "op": "create", "ref": "n", "room": "projects", "types": { PROJECT: { "name": "N", "status": "planned" } } }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.status_deprecated");
    // clearing: cancelled never, archived and on hold by the manager or an admin only
    f.set(&p, PROJECT, "status", json!("cancelled"));
    let e = write(&f, Value::Null).unwrap_err();
    assert_eq!(error_id(&e), "projects.cancel_final");
    let e = f
        .caller()
        .system()
        .unwrap()
        .order(&json!([{ "op": "update", "id": p, "types": { PROJECT: { "status": null } } }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.cancel_final");
    for v in ["archived", "on_hold"] {
        f.set(&p, PROJECT, "status", json!(v));
        f.state.borrow_mut().caller_as = Some("ann".into());
        let e = write(&f, Value::Null).unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{v}");
        f.state.borrow_mut().caller_as = None;
        write(&f, Value::Null).unwrap();
        assert_eq!(f.attr(&p, PROJECT, "status"), Value::Null);
    }
    // other attributes are written as before
    f.caller()
        .order(&json!([{ "op": "update", "id": p, "types": { PROJECT: { "name": "Renamed" } } }]))
        .unwrap();
}

#[test]
fn cancelled_is_not_attached_directly_to_a_project_on_hold() {
    let f = Fake::new();
    let (p, _) = built(&f);
    op(&f, "holdProject", json!({ "project": p })).unwrap();
    let e = f.caller().order(&attach(CANCELLED, &p)).unwrap_err();
    assert_eq!(error_id(&e), "projects.state_conflict");
    assert!(e.contains("cancelProject"), "{e}");
    // the operation ends the hold first, as the clerk with `heldBy` (the kernel keeps no link of
    // a type taken off), and then cancels as the caller
    f.forget_writes();
    op(&f, "cancelProject", json!({ "project": p })).unwrap();
    assert_eq!(state_types(&f, &p), vec![CANCELLED]);
    assert_eq!(
        f.own_writes(),
        vec![
            ("clerk", vec!["unlink".to_string(), "detach".to_string()]),
            ("caller", vec!["attach".to_string()])
        ]
    );
    assert!(f.refs(&p, "heldBy").is_empty());
    // who cancelled is linked by the hook
    assert_eq!(f.refs(&p, "cancelledBy"), vec!["me"]);
}

#[test]
fn a_project_whose_steps_are_all_cancelled_counts_as_planned() {
    // through the named filters (the project's ID is a UUID)
    let f = Fake::new();
    let (p, s) = built(&f);
    f.set(&s, STEP, "status", json!("cancelled"));
    let out = op(&f, "projectState", json!({ "project": p })).unwrap();
    assert_eq!(out["progress"], json!("planned"));
    assert_eq!(out["state"], json!("planned"));
}

#[test]
fn writing_the_stored_status_again_passes() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.set(&p, PROJECT, "status", json!("archived"));
    // a client that sends the whole project back with the value it read
    f.state.borrow_mut().caller_as = Some("ann".into());
    f.caller()
        .order(&json!([{ "op": "update", "id": p, "types": { PROJECT: { "name": "Alpha", "status": "archived" } } }]))
        .unwrap();
    // clearing what is empty already, too
    f.set(&p, PROJECT, "status", Value::Null);
    f.caller()
        .order(&json!([{ "op": "update", "id": p, "types": { PROJECT: { "status": null } } }]))
        .unwrap();
    // a different value is still refused
    let e = f
        .caller()
        .order(&json!([{ "op": "update", "id": p, "types": { PROJECT: { "status": "on_hold" } } }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.status_deprecated");
}

#[test]
fn the_module_account_clears_a_legacy_cancelled_once_the_type_hangs() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.set(&p, PROJECT, "status", json!("cancelled"));
    let sys = |ops: Value| f.caller().system().unwrap().order(&ops);
    let clear = json!([{ "op": "update", "id": p, "types": { PROJECT: { "status": null } } }]);
    // without the type, not even the module's account
    let e = sys(clear.clone()).unwrap_err();
    assert_eq!(error_id(&e), "projects.cancel_final");
    // converting: attach Cancelled, then clear the value, in one order
    let mut ops = attach(CANCELLED, &p).as_array().unwrap().clone();
    ops.extend(clear.as_array().unwrap().clone());
    sys(Value::Array(ops)).unwrap();
    assert_eq!(f.attr(&p, PROJECT, "status"), Value::Null);
    assert_eq!(state_types(&f, &p), vec![CANCELLED]);
    // anyone else still may not clear it
    f.set(&p, PROJECT, "status", json!("cancelled"));
    let e = f.caller().order(&clear).unwrap_err();
    assert_eq!(error_id(&e), "projects.cancel_final");
}

// ---------- parties and roles ----------

/// The role with `key` in the catalog, created with the module's roles if missing.
fn role_of(f: &Fake, key: &str) -> String {
    let caller = f.caller();
    let sys = caller.system().unwrap();
    parties::module_role(sys.as_ref(), key)
        .or_else(|_| parties::find_role(sys.as_ref(), key).map(|r| r.unwrap()))
        .unwrap()
}

/// A role of the tenant, created by the module's account.
fn tenant_role(f: &Fake, key: &str, access: &str, values: Value) -> String {
    let mut v = json!({ "key": key, "label": key, "access": access });
    for (k, x) in values.as_object().unwrap() {
        v[k] = x.clone();
    }
    let caller = f.caller();
    let out = caller
        .system()
        .unwrap()
        .order(&json!([{ "op": "create", "ref": format!("role-{key}"), "room": "projects/roles", "types": { ROLE_KIND: v } }]))
        .unwrap();
    out[format!("role-{key}").as_str()]
        .as_str()
        .unwrap()
        .to_string()
}

/// The operations that add a party of `role` to project `p` in its room, filled with `who`.
fn party(f: &Fake, p: &str, role: &str, who: Option<&str>) -> Value {
    let room = f.refs(p, "room")[0].clone();
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let x = format!(
        "party-{}",
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let mut ops = vec![
        json!({ "op": "create", "ref": x, "room": room, "types": { PARTY: {} } }),
        json!({ "op": "link", "reference": "projects:Party.partyProject", "from": x, "to": p }),
        json!({ "op": "link", "reference": "projects:Party.role", "from": x, "to": role }),
    ];
    if let Some(w) = who {
        ops.push(json!({ "op": "link", "reference": "projects:Party.who", "from": x, "to": w }));
    }
    Value::Array(ops)
}

/// The parties of `p` as (role key, who).
fn party_list(f: &Fake, p: &str) -> Vec<(String, Option<String>)> {
    f.refs(p, "parties")
        .iter()
        .map(|x| {
            let role = f.refs(x, "role")[0].clone();
            let key = f
                .attr(&role, ROLE_KIND, "key")
                .as_str()
                .unwrap()
                .to_string();
            (key, f.refs(x, "who").first().cloned())
        })
        .collect()
}

/// `checkParties` as the kernel runs it, on the end state, as the module's first carrier.
fn check_parties_of(f: &Fake, p: &str) -> Result<Value, String> {
    let caller = f.caller();
    let sys = caller.system().unwrap();
    // as the kernel after a change of parties: the project as their whole, and the parties
    dispatch(sys.as_ref(), "checkParties", &tx(PROJECT, p, &["part"]))?;
    let changed: Vec<Value> = f
        .refs(p, "parties")
        .iter()
        .map(|x| json!({ "id": x, "kinds": ["create"], "deleted": false, "by": ["me", CARRIER] }))
        .collect();
    dispatch(
        sys.as_ref(),
        "checkParties",
        &json!({ "phase": "transaction", "type": PARTY, "changed": changed, "page": 0, "pages": 1 }),
    )
}

/// The party of `p` in `key` naming `who`.
fn party_id(f: &Fake, p: &str, key: &str, who: &str) -> String {
    let role = role_of(f, key);
    f.refs(p, "parties")
        .into_iter()
        .find(|x| {
            f.refs(x, "role") == vec![role.clone()] && f.refs(x, "who") == vec![who.to_string()]
        })
        .unwrap()
}

/// `built`, with the manager named by a party of its own rather than the default party.
fn built_named(f: &Fake) -> (String, String) {
    let (p, s) = built(f);
    let manager = role_of(f, KEY_MANAGER);
    f.caller()
        .order(&party(f, &p, &manager, Some("me")))
        .unwrap();
    assert_eq!(
        party_list(f, &p)
            .iter()
            .filter(|(k, _)| k == KEY_MANAGER)
            .count(),
        1
    );
    (p, s)
}

#[test]
fn setup_roles_puts_the_module_roles_into_the_catalog_once() {
    let f = Fake::new();
    let caller = f.caller();
    let sys = caller.system().unwrap();
    assert_eq!(
        dispatch(sys.as_ref(), "setupRoles", &json!({ "on": "activate" })).unwrap()["created"],
        json!(3)
    );
    assert_eq!(
        dispatch(sys.as_ref(), "setupRoles", &json!({ "on": "activate" })).unwrap()["created"],
        json!(0)
    );
    let manager = role_of(&f, KEY_MANAGER);
    assert_eq!(f.obj(&manager).room, "room-roles");
    assert_eq!(f.attr(&manager, ROLE_KIND, "access"), json!("write"));
    assert_eq!(f.attr(&manager, ROLE_KIND, "cardinality"), json!("one"));
    assert_eq!(f.attr(&manager, ROLE_KIND, "minimum"), json!(1));
    assert_eq!(
        f.attr(&role_of(&f, KEY_MEMBER), ROLE_KIND, "access"),
        json!("read")
    );
    assert_eq!(
        f.attr(&role_of(&f, KEY_CONTRIBUTOR), ROLE_KIND, "access"),
        json!("write")
    );
}

#[test]
fn create_without_manager_makes_the_creator_manager() {
    // directly: a create in the room projects
    let f = Fake::new();
    let out = f
        .caller()
        .order(&json!([{ "op": "create", "ref": "n", "room": "projects", "types": { PROJECT: { "name": "N" } } }]))
        .unwrap();
    let p = out["n"].as_str().unwrap().to_string();
    assert_eq!(
        party_list(&f, &p),
        vec![(KEY_MANAGER.to_string(), Some("me".to_string()))]
    );
    let x = f.refs(&p, "parties")[0].clone();
    assert_eq!(f.attr(&x, PARTY, "byDefault"), json!(true));
    assert_eq!(f.members(&f.find(&p, "manager").unwrap()), vec!["me"]);
    check_parties_of(&f, &p).unwrap();
    check(&f, &tx(PROJECT, &p, &["create"])).unwrap();
    // through the operation, naming no manager
    let p = op(&f, "createProject", json!({ "name": "O" })).unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        party_list(&f, &p),
        vec![(KEY_MANAGER.to_string(), Some("me".to_string()))]
    );
    check_parties_of(&f, &p).unwrap();
    // naming another manager replaces the default party
    f.put("bob", obj("base:PersonAccount", "room-root", json!({})));
    let p = op(
        &f,
        "createProject",
        json!({ "name": "P", "projectManager": "bob" }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        party_list(&f, &p),
        vec![(KEY_MANAGER.to_string(), Some("bob".to_string()))]
    );
    assert_eq!(f.members(&f.find(&p, "manager").unwrap()), vec!["bob"]);
    check_parties_of(&f, &p).unwrap();
    // and the creator then does not manage it: the manager rule refuses unless an administrator
    assert!(check(&f, &tx(PROJECT, &p, &["create"])).is_err());
    // the module's account creating a project gets no default party
    let caller = f.caller();
    let out = caller
        .system()
        .unwrap()
        .order(&json!([{ "op": "create", "ref": "q", "room": "projects", "types": { PROJECT: { "name": "Q" } } }]))
        .unwrap();
    assert!(f.refs(out["q"].as_str().unwrap(), "parties").is_empty());
}

#[test]
fn check_parties_wants_exactly_one_manager() {
    let f = Fake::new();
    let (p, _) = built_named(&f);
    check_parties_of(&f, &p).unwrap();
    let manager = role_of(&f, KEY_MANAGER);
    // a second manager party (none of them a default one) stands beside the first
    f.caller()
        .order(&party(&f, &p, &manager, Some("ann")))
        .unwrap();
    let e = check_parties_of(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.manager_count");
    assert_eq!(status(&e), 409);
    // a manager party left empty is no manager
    let f = Fake::new();
    let (p, _) = built_named(&f);
    let x = party_id(&f, &p, KEY_MANAGER, "me");
    f.caller()
        .order(&json!([{ "op": "unlink", "id": x, "end": "who", "target": "me" }]))
        .unwrap();
    let e = check_parties_of(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.manager_count");
    assert!(f.members(&f.find(&p, "manager").unwrap()).is_empty());
}

#[test]
fn party_with_access_needs_an_account() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.put(
        "pat",
        obj("base:Person", "room-root", json!({ "lastName": "Doe" })),
    );
    let member = role_of(&f, KEY_MEMBER);
    f.caller()
        .order(&party(&f, &p, &member, Some("pat")))
        .unwrap();
    let e = check_parties_of(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.party_needs_account");
    assert_eq!(status(&e), 422);
    // a person without an account takes a role without access
    let f = Fake::new();
    let (p, _) = built(&f);
    f.put(
        "pat",
        obj("base:Person", "room-root", json!({ "lastName": "Doe" })),
    );
    let client = tenant_role(&f, "tenant:client", "none", json!({}));
    f.caller()
        .order(&party(&f, &p, &client, Some("pat")))
        .unwrap();
    check_parties_of(&f, &p).unwrap();
    // and gets no group for it
    assert!(f.find(&p, &format!("role-{client}")).is_none());
    // a group may fill a role with access
    let member = role_of(&f, KEY_MEMBER);
    f.put(
        "team",
        obj("base:Group", "room-root", json!({ "name": "team" })),
    );
    f.caller()
        .order(&party(&f, &p, &member, Some("team")))
        .unwrap();
    check_parties_of(&f, &p).unwrap();
    assert_eq!(
        f.members(&f.find(&p, "members").unwrap()),
        vec!["ann", "team"]
    );
}

#[test]
fn granting_a_role_with_access_needs_rights_grant() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let member = role_of(&f, KEY_MEMBER);
    // ann is a member, not the manager: they may not name a member
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = f
        .caller()
        .order(&party(&f, &p, &member, Some("lee")))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    // an unfilled role and a role without access grant nothing, so they need no right to grant
    f.caller().order(&party(&f, &p, &member, None)).unwrap();
    f.put("pat", obj("base:Person", "room-root", json!({})));
    let client = tenant_role(&f, "tenant:client", "none", json!({}));
    f.caller()
        .order(&party(&f, &p, &client, Some("pat")))
        .unwrap();
    // filling the empty member party is granting
    let x = f
        .refs(&p, "parties")
        .into_iter()
        .find(|x| f.refs(x, "role") == vec![member.clone()] && f.refs(x, "who").is_empty())
        .unwrap();
    let e = f
        .caller()
        .order(
            &json!([{ "op": "link", "reference": "projects:Party.who", "from": x, "to": "lee" }]),
        )
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    // the fake keeps a refused order's earlier writes; undo the link it made
    f.unlink(&x, "who", "lee");
    // the manager may, and so may an administrator of projects
    f.state.borrow_mut().caller_as = None;
    f.caller()
        .order(
            &json!([{ "op": "link", "reference": "projects:Party.who", "from": x, "to": "lee" }]),
        )
        .unwrap();
    assert_eq!(
        f.members(&f.find(&p, "members").unwrap()),
        vec!["ann", "lee"]
    );
}

#[test]
fn empty_who_is_an_unfilled_role_and_gives_no_access() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let members = f.find(&p, "members").unwrap();
    let member = role_of(&f, KEY_MEMBER);
    f.caller().order(&party(&f, &p, &member, None)).unwrap();
    assert_eq!(f.members(&members), vec!["ann"]);
    check_parties_of(&f, &p).unwrap();
    let x = f
        .refs(&p, "parties")
        .into_iter()
        .find(|x| f.refs(x, "who").is_empty())
        .unwrap();
    f.caller()
        .order(
            &json!([{ "op": "link", "reference": "projects:Party.who", "from": x, "to": "lee" }]),
        )
        .unwrap();
    assert_eq!(f.members(&members), vec!["ann", "lee"]);
    // emptied again, the role gives no access again
    f.caller()
        .order(&json!([{ "op": "unlink", "id": x, "end": "who", "target": "lee" }]))
        .unwrap();
    assert_eq!(f.members(&members), vec!["ann"]);
    // an unfilled party is deleted directly
    f.caller()
        .order(&json!([{ "op": "delete", "id": x }]))
        .unwrap();
}

#[test]
fn role_access_write_gives_contributor_in_general_room() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let general = f.refs(&p, "generalRoom")[0].clone();
    let read = f.refs(&p, "attachedRoom")[0].clone();
    let contributor = role_of(&f, KEY_CONTRIBUTOR);
    f.caller()
        .order(&party(&f, &p, &contributor, Some("lee")))
        .unwrap();
    assert_eq!(f.seat_holders_of(&general, "editors"), vec!["lee"]);
    let w = f.seat_group(&general, "editors").unwrap();
    assert_eq!(
        f.assignments(&w),
        vec![("projects:contributor".to_string(), general.clone())]
    );
    // a contributor reads the project room as a member, and the read room
    let mut members = f.seat_holders_of(&room, "members");
    members.sort();
    assert_eq!(members, vec!["ann", "lee"]);
    assert!(
        f.seat_holders_of(&read, "informed")
            .contains(&"lee".to_string())
    );
    assert!(
        f.seat_holders_of(&room, "participants")
            .contains(&"lee".to_string())
    );
    // a tenant role with access write sits the same way
    let site = tenant_role(&f, "tenant:site", "write", json!({}));
    person(&f, "kim");
    f.caller()
        .order(&party(&f, &p, &site, Some("kim")))
        .unwrap();
    assert!(
        f.seat_holders_of(&general, "editors")
            .contains(&"kim".to_string())
    );
}

#[test]
fn widest_access_wins_for_a_person_in_two_roles() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let contributor = role_of(&f, KEY_CONTRIBUTOR);
    f.caller()
        .order(&party(&f, &p, &contributor, Some("ann")))
        .unwrap();
    let room = f.refs(&p, "room")[0].clone();
    let general = f.refs(&p, "generalRoom")[0].clone();
    // ann reads as a member and writes as a contributor: the rights of both seats add up
    assert_eq!(f.seat_holders_of(&room, "members"), vec!["ann"]);
    assert_eq!(f.seat_holders_of(&general, "editors"), vec!["ann"]);
    check_parties_of(&f, &p).unwrap();
    // taking one role away leaves the other
    let x = party_id(&f, &p, KEY_CONTRIBUTOR, "ann");
    f.caller()
        .order(&json!([{ "op": "unlink", "id": x, "end": "who", "target": "ann" }, { "op": "delete", "id": x }]))
        .unwrap();
    assert!(f.seat_holders_of(&general, "editors").is_empty());
    assert_eq!(f.seat_holders_of(&room, "members"), vec!["ann"]);
}

#[test]
fn manager_change_is_delete_old_create_new_in_one_order() {
    let f = Fake::new();
    let (p, _) = built_named(&f);
    let old = party_id(&f, &p, KEY_MANAGER, "me");
    // a filled party is emptied before it is deleted
    let e = f
        .caller()
        .order(&json!([{ "op": "delete", "id": old }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.party_filled");
    // an administrator changes the manager in one order: empty and delete the old party, add a new one
    f.admin();
    let manager = role_of(&f, KEY_MANAGER);
    let mut ops = vec![
        json!({ "op": "unlink", "id": old, "end": "who", "target": "me" }),
        json!({ "op": "delete", "id": old }),
    ];
    ops.extend(
        party(&f, &p, &manager, Some("lee"))
            .as_array()
            .unwrap()
            .clone(),
    );
    f.caller().order(&Value::Array(ops)).unwrap();
    check_parties_of(&f, &p).unwrap();
    assert_eq!(f.members(&f.find(&p, "manager").unwrap()), vec!["lee"]);
    let caller = f.caller();
    let sys = caller.system().unwrap();
    assert!(access::manages(sys.as_ref(), "lee", &p).unwrap());
    assert!(
        f.refs(&p, "parties")
            .iter()
            .all(|x| f.refs(x, "who") != vec!["me".to_string()])
    );
}

#[test]
fn the_manager_hands_the_project_over_with_hand_over_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    // the default party of the creator is kept, its who relinked and its default mark ended
    let x = f
        .refs(&p, "parties")
        .into_iter()
        .find(|x| f.attr(x, PARTY, "byDefault") == json!(true))
        .unwrap();
    // a member may not hand over
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = op(&f, "handOverProject", json!({ "project": p, "to": "ann" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    f.state.borrow_mut().caller_as = None;
    // the kernel rolls the refused order back; the stand-in does not
    for w in f.refs(&x, "who") {
        f.unlink(&x, "who", &w);
    }
    f.link("projects:Party.who", &x, "me");
    // only to an account or group
    f.put("pat", obj("base:Person", "room-root", json!({})));
    let e = op(&f, "handOverProject", json!({ "project": p, "to": "pat" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.party_needs_account");
    let out = op(&f, "handOverProject", json!({ "project": p, "to": "lee" })).unwrap();
    assert_eq!(out["party"], json!(x));
    assert_eq!(f.refs(&x, "who"), vec!["lee"]);
    // one order, the next `who` linked with `replace`: the kernel checks the maximum of an end at
    // each link and ends the earlier one in the same step
    let order = f
        .orders()
        .into_iter()
        .rev()
        .map(|(_, ops)| ops)
        .find(|ops| {
            ops.as_array().is_some_and(|l| {
                l.iter()
                    .any(|o| o["op"] == "link" && o["from"] == json!(x) && o["to"] == "lee")
            })
        })
        .unwrap();
    let ops = order.as_array().unwrap();
    assert!(
        ops.iter()
            .any(|o| o["op"] == "link" && o["to"] == "lee" && o["replace"] == true),
        "{order}"
    );
    assert!(!ops.iter().any(|o| o["op"] == "unlink"), "{order}");
    assert_eq!(f.attr(&x, PARTY, "byDefault"), Value::Null);
    assert_eq!(f.members(&f.find(&p, "manager").unwrap()), vec!["lee"]);
    check_parties_of(&f, &p).unwrap();
    // the old manager no longer may
    let e = op(&f, "handOverProject", json!({ "project": p, "to": "me" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    // the kernel derives the manager from the seat
    assert_eq!(f.refs(&p, "projectManager"), vec!["lee"]);
}

#[test]
fn a_link_that_replaces_the_role_moves_the_membership() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let contributor = role_of(&f, KEY_CONTRIBUTOR);
    let member = role_of(&f, KEY_MEMBER);
    f.caller()
        .order(&party(&f, &p, &contributor, Some("lee")))
        .unwrap();
    let general = f.refs(&p, "generalRoom")[0].clone();
    assert_eq!(f.seat_holders_of(&general, "editors"), vec!["lee"]);
    let x = party_id(&f, &p, KEY_CONTRIBUTOR, "lee");
    // the kernel does not replace a single target: linking a second role keeps the first one
    // (and refuses the order at its end), and the module refuses it at the link
    // (`projects.one_role`). An order unlinks the old role first; here its hook is left out, and
    // the hook of the link alone moves the seats
    relink(&f, &x, "projects:Party.role", &member);
    dispatch(
        &f.caller(),
        "settleAccess",
        &json!({ "phase": "after", "on": "link", "type": PARTY, "id": x, "end": "role", "other": member }),
    )
    .unwrap();
    assert!(f.seat_holders_of(&general, "editors").is_empty());
    let mut m = f.members(&f.find(&p, "members").unwrap());
    m.sort();
    assert_eq!(m, vec!["ann", "lee"]);
}

/// With `replace`, a role changes in one link: the guard lets the second role through (the kernel
/// ends the first), the seats follow, and a plain second link is refused at the link.
#[test]
fn a_role_changes_with_a_link_that_replaces_the_old_one() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let contributor = role_of(&f, KEY_CONTRIBUTOR);
    let member = role_of(&f, KEY_MEMBER);
    f.caller()
        .order(&party(&f, &p, &contributor, Some("lee")))
        .unwrap();
    let general = f.refs(&p, "generalRoom")[0].clone();
    let x = party_id(&f, &p, KEY_CONTRIBUTOR, "lee");
    let e = f
        .caller()
        .order(
            &json!([{ "op": "link", "reference": "projects:Party.role", "from": x, "to": member }]),
        )
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.one_role", "{e}");
    assert_eq!(f.refs(&x, "role"), vec![contributor.clone()]);
    // someone without a party may not change it either way
    person(&f, "bob");
    f.state.borrow_mut().caller_as = Some("bob".into());
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "projects:Party.role", "from": x, "to": member, "replace": true }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    assert!(e.contains("\"art\":\"assignRoles\""), "{e}");
    f.state.borrow_mut().caller_as = None;
    // the fake keeps a refused order's writes (the check of who may assign roles runs after the
    // link); undo them
    relink(&f, &x, "projects:Party.role", &contributor);
    f.caller()
        .order(&json!([{ "op": "link", "reference": "projects:Party.role", "from": x, "to": member, "replace": true }]))
        .unwrap();
    assert_eq!(f.refs(&x, "role"), vec![member.clone()]);
    assert!(f.seat_holders_of(&general, "editors").is_empty());
    let mut m = f.members(&f.find(&p, "members").unwrap());
    m.sort();
    assert_eq!(m, vec!["ann", "lee"]);
}

/// A manager party filled by `replace` (as `handOverProject` writes it): the unlink the link
/// makes is judged with the new who in place, so the manager hands over; a party's project is not
/// moved so while the party is filled.
#[test]
fn a_who_replaced_hands_over_and_a_project_replaced_is_refused() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let (q, _) = built(&f);
    let mgr = manager_party(&f, &p);
    let room = f.refs(&p, "room")[0].clone();
    let e = f
        .caller()
        .order(
            &json!([{ "op": "link", "reference": "projects:Party.who", "from": mgr, "to": "lee" }]),
        )
        .unwrap_err();
    assert!(e.contains("cardinality.violated"), "{e}");
    f.caller()
        .order(&json!([{ "op": "link", "reference": "projects:Party.who", "from": mgr, "to": "lee", "replace": true }]))
        .unwrap();
    assert_eq!(f.refs(&mgr, "who"), vec!["lee"]);
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["lee"]);
    let x = party_id(&f, &p, KEY_MEMBER, "ann");
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "projects:Party.partyProject", "from": x, "to": q, "replace": true }]))
        .unwrap_err();
    assert!(
        ["projects.party_filled", "projects.end_set"].contains(&error_id(&e).as_str()),
        "{e}"
    );
    assert_eq!(f.refs(&x, "partyProject"), vec![p.clone()]);
}

#[test]
fn a_filled_party_does_not_move_to_another_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let (q, _) = built(&f);
    let x = party_id(&f, &p, KEY_MEMBER, "ann");
    let e = f
        .caller()
        .order(&json!([{ "op": "unlink", "id": x, "end": "partyProject", "target": p }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.party_filled");
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "projects:Party.partyProject", "from": x, "to": q }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.party_filled");
    // emptied first, it still stays: a party's project is set once
    let e = f
        .caller()
        .order(&json!([
            { "op": "unlink", "id": x, "end": "who", "target": "ann" },
            { "op": "unlink", "id": x, "end": "partyProject", "target": p },
            { "op": "link", "reference": "projects:Party.partyProject", "from": x, "to": q },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.end_set");
    assert_eq!(f.refs(&x, "partyProject"), vec![p.clone()]);
}

#[test]
fn check_parties_on_a_party_checks_its_project_and_reads_only() {
    let f = Fake::new();
    let (p, _) = built_named(&f);
    let manager = role_of(&f, KEY_MANAGER);
    f.caller()
        .order(&party(&f, &p, &manager, Some("ann")))
        .unwrap();
    let x = party_id(&f, &p, KEY_MANAGER, "ann");
    let caller = f.caller();
    let sys = caller.system().unwrap();
    let e = dispatch(sys.as_ref(), "checkParties", &tx(PARTY, &x, &["link"])).unwrap_err();
    assert_eq!(error_id(&e), "projects.manager_count");
    // without the catalog the check passes and writes nothing
    let f = Fake::new();
    let (p, _) = built_legacy(&f);
    for x in f.refs(&p, "parties") {
        f.delete(&x);
    }
    for r in [KEY_MANAGER, KEY_MEMBER, KEY_CONTRIBUTOR] {
        let id = role_of(&f, r);
        f.delete(&id);
    }
    let before = f.orders().len();
    check_parties_of(&f, &p).unwrap();
    assert_eq!(f.orders().len(), before);
}

#[test]
fn a_role_that_parties_have_is_not_deleted() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let site = tenant_role(&f, "tenant:site", "read", json!({}));
    f.caller()
        .order(&party(&f, &p, &site, Some("lee")))
        .unwrap();
    f.admin();
    let e = f
        .caller()
        .order(&json!([{ "op": "delete", "id": site }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.role_in_use");
}

#[test]
fn create_project_names_only_accounts_the_caller_reads() {
    let f = Fake::new();
    let e = op(
        &f,
        "createProject",
        json!({ "name": "A", "projectMembers": ["ghost"] }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.bad_params");
    assert!(f.orders().is_empty());
}

#[test]
fn roles_keep_their_access_once_used_and_the_module_roles_their_rules() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.admin();
    let member = role_of(&f, KEY_MEMBER);
    let update = |id: &str, v: Value| {
        f.caller()
            .order(&json!([{ "op": "update", "id": id, "types": { ROLE_KIND: v } }]))
    };
    assert_eq!(
        error_id(&update(&member, json!({ "access": "write" })).unwrap_err()),
        "projects.module_role"
    );
    assert_eq!(
        error_id(&update(&member, json!({ "minimum": 2 })).unwrap_err()),
        "projects.module_role"
    );
    update(&member, json!({ "label": "Team member" })).unwrap();
    let e = f
        .caller()
        .order(&json!([{ "op": "delete", "id": member }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.module_role");
    // a tenant role: its access is fixed once a party has it
    let site = tenant_role(&f, "tenant:site", "read", json!({}));
    update(&site, json!({ "access": "write" })).unwrap();
    f.caller()
        .order(&party(&f, &p, &site, Some("lee")))
        .unwrap();
    let e = update(&site, json!({ "access": "read" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.role_in_use");
    update(&site, json!({ "label": "Site lead", "access": "write" })).unwrap();
}

#[test]
fn check_parties_counts_cardinality_and_minimum_of_every_role() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.put("pat", obj("base:Person", "room-root", json!({})));
    f.put("kim", obj("base:Person", "room-root", json!({})));
    let client = tenant_role(
        &f,
        "tenant:client",
        "none",
        json!({ "cardinality": "one", "minimum": 1 }),
    );
    // every project needs a filled client now
    let e = check_parties_of(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.role_minimum");
    // an unfilled one does not count
    f.caller().order(&party(&f, &p, &client, None)).unwrap();
    assert_eq!(
        error_id(&check_parties_of(&f, &p).unwrap_err()),
        "projects.role_minimum"
    );
    let x = f
        .refs(&p, "parties")
        .into_iter()
        .find(|x| f.refs(x, "who").is_empty())
        .unwrap();
    f.caller()
        .order(
            &json!([{ "op": "link", "reference": "projects:Party.who", "from": x, "to": "pat" }]),
        )
        .unwrap();
    check_parties_of(&f, &p).unwrap();
    // at most one client
    f.caller()
        .order(&party(&f, &p, &client, Some("kim")))
        .unwrap();
    assert_eq!(
        error_id(&check_parties_of(&f, &p).unwrap_err()),
        "projects.role_cardinality"
    );
}

#[test]
fn hand_over_project_passes_expect_versions_of_the_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let e = op(
        &f,
        "handOverProject",
        json!({ "project": p, "to": "lee", "expectVersions": { "lee": 1 } }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.bad_params");
    let before = f.orders().len();
    let mut expect = Map::new();
    expect.insert(p.clone(), json!(4));
    op(
        &f,
        "handOverProject",
        json!({ "project": p, "to": "lee", "expectVersions": expect }),
    )
    .unwrap();
    let orders = f.orders();
    assert_eq!(orders[before].1["expectVersions"], Value::Object(expect));
}

// ---------- areas ----------

/// An area `name` of `p`, created by the caller.
fn area(f: &Fake, p: &str, name: &str) -> String {
    let room = f.refs(p, "room")[0].clone();
    let x = format!("area-{name}");
    let ops = vec![
        json!({ "op": "create", "ref": x, "room": room, "types": { AREA: { "name": name } } }),
        json!({ "op": "link", "reference": "projects:Area.areaProject", "from": x, "to": p }),
    ];
    let out = f.caller().order(&Value::Array(ops)).unwrap();
    out[x.as_str()].as_str().unwrap().to_string()
}

/// An entry giving `role` the access `access` in `folder`, created by the caller.
fn entry(f: &Fake, folder: &str, role: &str, access: &str) -> Result<String, String> {
    let room = f.refs(folder, "room")[0].clone();
    let x = format!("entry-{folder}-{role}");
    let out = f.caller().order(&json!([
        { "op": "create", "ref": x, "room": room, "types": { AREA_ACCESS: { "access": access } } },
        { "op": "link", "reference": "projects:AreaAccess.accessArea", "from": x, "to": folder },
        { "op": "link", "reference": "projects:AreaAccess.accessRole", "from": x, "to": role },
    ]))?;
    Ok(out[x.as_str()].as_str().unwrap().to_string())
}

/// A party of `role` for `folder` of `p`, filled with `who`.
fn area_party(f: &Fake, p: &str, folder: &str, role: &str, who: &str) -> Value {
    let mut ops = party(f, p, role, Some(who)).as_array().unwrap().clone();
    let x = ops[0]["ref"].clone();
    ops.insert(
        3,
        json!({ "op": "link", "reference": "projects:Party.area", "from": x, "to": folder }),
    );
    Value::Array(ops)
}

/// The profiles `holder` holds at `room`.
fn profiles_at(f: &Fake, holder: &str, room: &str) -> Vec<String> {
    let mut out: Vec<String> = f
        .assignments(holder)
        .into_iter()
        .filter(|(_, r)| r == room)
        .map(|(p, _)| p)
        .collect();
    out.sort();
    out
}

#[test]
fn project_gets_a_general_room_below_the_project_room() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let general = f.refs(&p, "generalRoom")[0].clone();
    assert_eq!(f.refs(&general, "parent"), vec![room]);
    assert_eq!(f.attr(&general, "base:Room", "name"), json!("General"));
    // a document filed into the project lands in General
    f.put(
        "doc",
        obj(DOCUMENT, "room-root", json!({ "title": "Offer" })),
    );
    let out = op(&f, "fileItem", json!({ "item": "doc", "target": p })).unwrap();
    assert_eq!(out["room"], json!(general));
    assert!(f.obj("doc").placements().contains(&general));
}

#[test]
fn area_gets_a_flat_room_below_the_areas_room() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let offers = area(&f, &p, "Offers");
    for x in [&costs, &offers] {
        let r = f.refs(x, "room")[0].clone();
        // side by side below projects/folders, never below the project room
        assert_eq!(f.refs(&r, "parent"), vec!["room-folders"], "{x}");
        assert_eq!(f.room_kind(&r).as_deref(), Some("projects:area"), "{x}");
        // the area lies in its room of its own, and in the project's rooms as a part
        assert!(f.obj(x).placements().contains(&r), "{x}");
    }
    // the manager reaches every area; the members read there as in the project
    let r = f.refs(&offers, "room")[0].clone();
    assert_eq!(f.seat_holders_of(&r, "manager"), vec!["me"]);
    assert_eq!(f.seat_holders_of(&r, "informed"), vec!["ann"]);
    assert!(f.seat_holders_of(&r, "editors").is_empty());
    // an area stays in its project
    let e = f
        .caller()
        .order(&json!([{ "op": "unlink", "id": costs, "end": "areaProject", "target": p }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.area_moves");
}

#[test]
fn area_access_narrows_and_widens_per_role_without_inheritance() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let offers = area(&f, &p, "Offers");
    let member = role_of(&f, KEY_MEMBER);
    let costs_room = f.refs(&costs, "room")[0].clone();
    let offers_room = f.refs(&offers, "room")[0].clone();
    let room = f.refs(&p, "room")[0].clone();
    // the manager sits in every area
    for r in [&costs_room, &offers_room] {
        assert_eq!(f.seat_holders_of(r, "manager"), vec!["me"]);
    }
    // narrower: the members do not read the costs; another area inherits nothing of it
    let narrow = entry(&f, &costs, &member, "none").unwrap();
    assert!(f.seat_holders_of(&costs_room, "informed").is_empty());
    assert_eq!(f.seat_holders_of(&offers_room, "informed"), vec!["ann"]);
    // the project room still reads as before: an entry only takes away what it gave
    assert_eq!(f.seat_holders_of(&room, "members"), vec!["ann"]);
    // wider: a role without access in the project writes in the area
    let auditor = tenant_role(&f, "tenant:auditor", "none", json!({}));
    person(&f, "kim");
    f.caller()
        .order(&party(&f, &p, &auditor, Some("kim")))
        .unwrap();
    assert!(f.seat_holders_of(&costs_room, "editors").is_empty());
    entry(&f, &costs, &auditor, "write").unwrap();
    assert_eq!(f.seat_holders_of(&costs_room, "editors"), vec!["kim"]);
    assert!(
        !f.seat_holders_of(&offers_room, "editors")
            .contains(&"kim".to_string())
    );
    // it reaches that area only: no seat of the project room
    for seat in ["members", "participants", "manager"] {
        assert!(
            !f.seat_holders_of(&room, seat).contains(&"kim".to_string()),
            "{seat}"
        );
    }
    // plus rights only, and each area's own entry counts there
    entry(&f, &offers, &member, "read").unwrap();
    assert_eq!(f.seat_holders_of(&offers_room, "informed"), vec!["ann"]);
    // a seat is a role: whoever writes in an area sits on `editors` only, not on `informed`
    assert!(f.seat_holders_of(&costs_room, "informed").is_empty());
    assert_eq!(f.seat_holders_of(&costs_room, "editors"), vec!["kim"]);
    assert!(f.find(&p, "archived").is_none());
    // an entry changes through the hooks: unlinked and deleted, the access comes back
    f.caller()
        .order(&json!([
            { "op": "unlink", "id": narrow, "end": "accessArea", "target": costs },
            { "op": "delete", "id": narrow },
        ]))
        .unwrap();
    assert_eq!(f.seat_holders_of(&costs_room, "informed"), vec!["ann"]);
    assert_eq!(f.seat_holders_of(&costs_room, "editors"), vec!["kim"]);
}

#[test]
fn a_role_moving_between_read_and_write_in_an_area_changes_its_seat() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let member = role_of(&f, KEY_MEMBER);
    let r = f.refs(&costs, "room")[0].clone();
    assert_eq!(f.seat_holders_of(&r, "informed"), vec!["ann"]);
    assert!(f.seat_holders_of(&r, "editors").is_empty());
    // read to write: off `informed`, onto `editors`, in one order, the unseat first
    let orders = f.orders().len();
    let e = entry(&f, &costs, &member, "write").unwrap();
    assert!(f.seat_holders_of(&r, "informed").is_empty());
    assert_eq!(f.seat_holders_of(&r, "editors"), vec!["ann"]);
    let ops: Vec<Value> = f.orders()[orders..]
        .iter()
        .flat_map(|(_, o)| o.as_array().cloned().unwrap_or_default())
        .filter(|o| (o["op"] == "seat" || o["op"] == "unseat") && o["room"] == json!(r))
        .collect();
    assert_eq!(ops.len(), 2, "{ops:?}");
    assert_eq!(ops[0]["op"], "unseat");
    assert_eq!(ops[0]["seat"], "informed");
    assert_eq!(ops[1]["op"], "seat");
    assert_eq!(ops[1]["seat"], "editors");
    // and back: off `editors`, onto `informed`
    f.caller()
        .order(&json!([{ "op": "update", "id": e, "types": { "projects:AreaAccess": { "access": "read" } } }]))
        .unwrap();
    assert_eq!(f.seat_holders_of(&r, "informed"), vec!["ann"]);
    assert!(f.seat_holders_of(&r, "editors").is_empty());
}

/// Who of `people` sits on which seat of the area room `r`: each on exactly one of `informed`
/// and `editors` (never none, never both); answers how many sit on `editors`.
fn one_seat_each(f: &Fake, r: &str, people: &[String]) -> usize {
    let informed = f.seat_holders_of(r, "informed");
    let editors = f.seat_holders_of(r, "editors");
    for w in people {
        let n = usize::from(informed.contains(w)) + usize::from(editors.contains(w));
        assert_eq!(n, 1, "{w} sits on {n} seats of {r}");
    }
    people.iter().filter(|w| editors.contains(w)).count()
}

/// Whether every unseat of `informed` at `r` that the orders since `from` wrote went in the same
/// order as the holder's seat on `editors` there (a move up is written whole).
fn moves_written_whole(f: &Fake, from: usize, r: &str) {
    for (_, o) in &f.orders()[from..] {
        let ops = o.as_array().cloned().unwrap_or_default();
        let at = |op: &str, seat: &str| -> BTreeSet<String> {
            ops.iter()
                .filter(|x| x["op"] == op && x["room"] == json!(r) && x["seat"] == seat)
                .filter_map(|x| x["holder"].as_str().map(str::to_string))
                .collect()
        };
        assert_eq!(at("unseat", "informed"), at("seat", "editors"), "{o}");
    }
}

/// A role of 40 people promoted from read to write in an area in one order: each moves from
/// `informed` to `editors` as one change, the unseat and the seat together. Where the time of the
/// call cuts the writes (the kernel slower than the estimate), the moves left go to the queue as a
/// whole: nobody is left without a seat of the room, and the queue moves the rest.
#[test]
fn a_promotion_of_40_people_leaves_nobody_without_a_seat() {
    use super::seats::{CALL_ELAPSED_MS, WRITE_MS_PER_OP};
    let f = Fake::new();
    let members = uuid_people(&f, 31, 40);
    let p = project_with(&f, "Promote", &members);
    let a = area(&f, &p, "All");
    let r = f.refs(&a, "room")[0].clone();
    assert_eq!(one_seat_each(&f, &r, &members), 0);
    let member = role_of(&f, KEY_MEMBER);
    let n = f.orders().len();
    CALL_ELAPSED_MS.with(|c| c.set(Some(0)));
    WRITE_MS_PER_OP.with(|c| c.set(Some(100)));
    let x = entry(&f, &a, &member, "write");
    WRITE_MS_PER_OP.with(|c| c.set(None));
    CALL_ELAPSED_MS.with(|c| c.set(None));
    x.unwrap();
    moves_written_whole(&f, n, &r);
    // 27 moves fit the 3 s of seats (110 ms each), the writes stop after 15 (1 s a chunk of 5)
    let moved = one_seat_each(&f, &r, &members);
    assert!(moved > 0 && moved < 40, "{moved}");
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    // the queue moves the rest, whole as well, and nobody is ever without a seat
    let n = f.orders().len();
    drain_until(&f, |_| {
        one_seat_each(&f, &r, &members);
        false
    });
    moves_written_whole(&f, n, &r);
    assert_eq!(one_seat_each(&f, &r, &members), 40);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// A promotion takes nobody's access, so it does not count against the unseats of one change
/// (`UNSEAT_MAX`): 100 people go from read to write in an area without `projects.too_large`; the
/// moves past the weight of one change go to the queue whole. The way back, from write to read,
/// takes write away from 100 people and is refused as before.
#[test]
fn a_promotion_of_100_people_is_not_refused_and_the_way_back_is() {
    let f = Fake::new();
    let members = uuid_people(&f, 32, 100);
    let p = project_with(&f, "Promote", &members);
    let a = area(&f, &p, "All");
    let r = f.refs(&a, "room")[0].clone();
    let member = role_of(&f, KEY_MEMBER);
    let n = f.orders().len();
    let x = entry(&f, &a, &member, "write").unwrap();
    moves_written_whole(&f, n, &r);
    // 750 + 45 x (85 + 160) = 11 775: 45 moves at once
    assert_eq!(one_seat_each(&f, &r, &members), 45);
    drain_until(&f, |_| {
        one_seat_each(&f, &r, &members);
        false
    });
    assert_eq!(one_seat_each(&f, &r, &members), 100);
    let e = f
        .caller()
        .order(
            &json!([{ "op": "update", "id": x, "types": { AREA_ACCESS: { "access": "read" } } }]),
        )
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.too_large", "{e}");
    let params = &serde_json::from_str::<Value>(&e).unwrap()["params"];
    assert_eq!(params["unseats"], json!(100));
}

/// kim, in a read role in 110 areas, gets a role with write: a move up in each area room. The
/// change moves as many as its time takes; the rest goes to the queue whole, also where the queue
/// reads the areas in a sweep, so that kim sits on one seat of every area room after every run.
#[test]
fn a_promotion_in_110_areas_never_leaves_a_room_without_the_seat() {
    use super::seats::{CALL_ELAPSED_MS, REPAIR_ELAPSED_MS};
    for sweep in [false, true] {
        let f = Fake::new();
        person(&f, "kim");
        let p = project_with(&f, "Wide", &[]);
        let member = role_of(&f, KEY_MEMBER);
        let contributor = role_of(&f, KEY_CONTRIBUTOR);
        f.caller()
            .order(&party(&f, &p, &member, Some("kim")))
            .unwrap();
        let rooms: Vec<String> = (0..110)
            .map(|i| {
                let a = area(&f, &p, &format!("A{i}"));
                f.refs(&a, "room")[0].clone()
            })
            .collect();
        let kim = vec!["kim".to_string()];
        let on_editors = || -> usize { rooms.iter().map(|r| one_seat_each(&f, r, &kim)).sum() };
        assert_eq!(on_editors(), 0);
        let x = party_id(&f, &p, KEY_MEMBER, "kim");
        let n = f.orders().len();
        CALL_ELAPSED_MS.with(|c| c.set(Some(0)));
        let out = f
            .caller()
            .order(&json!([{ "op": "link", "reference": "projects:Party.role",
            "from": x, "to": contributor, "replace": true }]));
        CALL_ELAPSED_MS.with(|c| c.set(None));
        out.unwrap();
        for r in &rooms {
            moves_written_whole(&f, n, r);
        }
        let now = on_editors();
        assert!(now > 0 && now < 110, "{now}");
        // "General" at once: it is a room of the project
        let general = f.refs(&p, "generalRoom")[0].clone();
        assert_eq!(f.seat_holders_of(&general, "editors"), kim);
        assert!(f.obj(&p).has(NEEDS_REPAIR));
        if sweep {
            set_needs_repair(&f, &p, json!({ "unseatsLeft": 1000 }));
        }
        REPAIR_ELAPSED_MS.with(|c| c.set(Some(0)));
        let n = f.orders().len();
        let runs = drain_until(&f, |_| {
            on_editors();
            false
        });
        REPAIR_ELAPSED_MS.with(|c| c.set(None));
        assert!(runs.iter().all(Result::is_ok), "{runs:?}");
        // more than one run: the moves went in parts
        assert!(runs.len() > 2, "{}", runs.len());
        for r in &rooms {
            moves_written_whole(&f, n, r);
        }
        assert_eq!(on_editors(), 110, "sweep {sweep}");
        assert!(!f.obj(&p).has(NEEDS_REPAIR));
    }
}

/// The way down holds its seat back with its unseat: kim, a contributor in 80 areas, gets a role
/// that reads. Where the change's time leaves the unseat of `editors` to the queue, the seat on
/// `informed` waits with it (kim keeps writing there until the queue moves the seat), so kim never
/// sits on both; where the unseat went, the seat on `informed` may follow later.
#[test]
fn a_demotion_left_to_the_queue_keeps_its_seat_with_its_unseat() {
    use super::seats::CALL_ELAPSED_MS;
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Down", 80);
    let member = role_of(&f, KEY_MEMBER);
    CALL_ELAPSED_MS.with(|c| c.set(Some(0)));
    let out = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "projects:Party.role",
        "from": x, "to": member, "replace": true }]));
    CALL_ELAPSED_MS.with(|c| c.set(None));
    out.unwrap();
    let kim = "kim".to_string();
    let (mut kept, mut moved) = (0, 0);
    for r in &rooms {
        let informed = f.seat_holders_of(r, "informed").contains(&kim);
        let editors = f.seat_holders_of(r, "editors").contains(&kim);
        assert!(!(informed && editors), "{r}: both");
        if editors {
            kept += 1;
        } else {
            moved += 1;
        }
    }
    assert!(kept > 0 && moved > 0, "{kept} {moved}");
    drain_until(&f, |_| false);
    for r in &rooms {
        assert_eq!(f.seat_holders_of(r, "informed"), vec![kim.clone()]);
        assert!(f.seat_holders_of(r, "editors").is_empty());
    }
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// ann in a role that reads (member) and one that writes in an area (an auditor, through an
/// entry) sits on `editors` there; the write party emptied, ann moves to `informed`.
#[test]
fn a_write_party_removed_moves_its_holder_from_editors_to_informed() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let r = f.refs(&costs, "room")[0].clone();
    let auditor = tenant_role(&f, "tenant:auditor", "none", json!({}));
    f.caller()
        .order(&party(&f, &p, &auditor, Some("ann")))
        .unwrap();
    entry(&f, &costs, &auditor, "write").unwrap();
    let ann = vec!["ann".to_string()];
    assert_eq!(one_seat_each(&f, &r, &ann), 1);
    let x = party_id(&f, &p, "tenant:auditor", "ann");
    f.caller()
        .order(&json!([{ "op": "unlink", "id": x, "end": "who", "target": "ann" }]))
        .unwrap();
    assert_eq!(one_seat_each(&f, &r, &ann), 0);
}

/// The manager sits on `manager` of an area room only, also when a party of a role with access
/// names the manager as well.
#[test]
fn the_manager_sits_on_the_manager_seat_of_an_area_only() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let r = f.refs(&costs, "room")[0].clone();
    let manager = f.seat_holders_of(&r, "manager");
    assert_eq!(manager.len(), 1);
    let me = manager[0].clone();
    let contributor = role_of(&f, KEY_CONTRIBUTOR);
    f.caller()
        .order(&party(&f, &p, &contributor, Some(&me)))
        .unwrap();
    assert_eq!(f.seat_holders_of(&r, "manager"), vec![me.clone()]);
    assert!(!f.seat_holders_of(&r, "editors").contains(&me));
    assert!(!f.seat_holders_of(&r, "informed").contains(&me));
}

#[test]
fn someone_in_a_read_and_a_write_role_sits_among_the_editors_of_an_area_only() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let r = f.refs(&costs, "room")[0].clone();
    let auditor = tenant_role(&f, "tenant:auditor", "none", json!({}));
    f.caller()
        .order(&party(&f, &p, &auditor, Some("ann")))
        .unwrap();
    entry(&f, &costs, &auditor, "write").unwrap();
    // ann is a member (read) and an auditor (write in the costs): one seat there, the wider
    assert!(f.seat_holders_of(&r, "informed").is_empty());
    assert_eq!(f.seat_holders_of(&r, "editors"), vec!["ann"]);
}

#[test]
fn area_entry_needs_the_right_to_grant_and_stays_at_its_area() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let other = area(&f, &p, "Other");
    let member = role_of(&f, KEY_MEMBER);
    let x = entry(&f, &costs, &member, "none").unwrap();
    // deleting a linked entry would skip the hooks
    let e = f
        .caller()
        .order(&json!([{ "op": "delete", "id": x }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.entry_linked");
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "projects:AreaAccess.accessArea", "from": x, "to": other }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.area_moves");
    // someone who is not the manager may not widen access
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = entry(&f, &other, &member, "write").unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}

#[test]
fn area_only_person_sees_the_area_not_the_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let offers = area(&f, &p, "Offers");
    let auditor = tenant_role(&f, "tenant:auditor", "read", json!({}));
    person(&f, "kim");
    f.caller()
        .order(&area_party(&f, &p, &costs, &auditor, "kim"))
        .unwrap();
    let costs_room = f.refs(&costs, "room")[0].clone();
    let offers_room = f.refs(&offers, "room")[0].clone();
    // the area, read as the role gives it, and no other area
    assert!(
        f.seat_holders_of(&costs_room, "informed")
            .contains(&"kim".to_string())
    );
    assert!(
        !f.seat_holders_of(&offers_room, "informed")
            .contains(&"kim".to_string())
    );
    // and nothing of the project
    let room = f.refs(&p, "room")[0].clone();
    let read = f.refs(&p, "attachedRoom")[0].clone();
    for (r, seat) in [
        (&room, "members"),
        (&room, "participants"),
        (&read, "informed"),
    ] {
        assert!(
            !f.seat_holders_of(r, seat).contains(&"kim".to_string()),
            "{seat}"
        );
    }
    // the area lies in its room, where kim reads it
    assert!(f.obj(&costs).placements().contains(&costs_room));
    // unlinking the person ends the seat
    let party = area_party_id(&f, &p, &costs);
    f.caller()
        .order(&json!([{ "op": "unlink", "id": party, "end": "who", "target": "kim" }]))
        .unwrap();
    assert!(
        !f.seat_holders_of(&costs_room, "informed")
            .contains(&"kim".to_string())
    );
}

#[test]
fn area_party_never_manager() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let manager = role_of(&f, KEY_MANAGER);
    f.caller()
        .order(&area_party(&f, &p, &costs, &manager, "ann"))
        .unwrap();
    let e = check_parties_of(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.area_manager");
}

#[test]
fn area_party_of_another_project_is_refused() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let (q, _) = built(&f);
    let foreign = area(&f, &q, "Costs");
    let member = role_of(&f, KEY_MEMBER);
    f.caller()
        .order(&area_party(&f, &p, &foreign, &member, "ann"))
        .unwrap();
    let e = check_parties_of(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.area_foreign");
}

#[test]
fn area_party_with_access_needs_an_account() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let member = role_of(&f, KEY_MEMBER);
    f.put("acme", obj("base:Organization", "room-root", json!({})));
    f.caller()
        .order(&area_party(&f, &p, &costs, &member, "acme"))
        .unwrap();
    let e = check_parties_of(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.party_needs_account");
}

#[test]
fn check_parties_counts_cardinality_only_without_area() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let lawyer = tenant_role(
        &f,
        "tenant:lawyer",
        "read",
        json!({ "cardinality": "one", "minimum": 1 }),
    );
    person(&f, "kim");
    // a folder party alone does not fill the minimum of the project
    f.caller()
        .order(&area_party(&f, &p, &costs, &lawyer, "kim"))
        .unwrap();
    let e = check_parties_of(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.role_minimum");
    // a party in the project fills it, and the folder party does not count against one
    f.caller()
        .order(&party(&f, &p, &lawyer, Some("lee")))
        .unwrap();
    check_parties_of(&f, &p).unwrap();
    let room = f.refs(&p, "room")[0].clone();
    let mut m = f.seat_holders_of(&room, "members");
    m.sort();
    assert_eq!(m, vec!["ann", "lee"]);
}

#[test]
fn area_contents_are_never_part_of_the_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let r = f.refs(&costs, "room")[0].clone();
    f.put(
        "bill",
        obj(DOCUMENT, "room-root", json!({ "title": "Bill" })),
    );
    f.place("bill", &r);
    // nothing links the document to the folder or the project: it lies in the room only
    assert!(f.refs("bill", "areaProject").is_empty());
    assert!(!f.refs(&p, "parties").contains(&"bill".to_string()));
    let caller = f.caller();
    let sys = caller.system().unwrap();
    let rooms = rooms_of(&sys.get("bill").unwrap());
    assert!(!rooms.contains(&f.refs(&p, "room")[0]));
    assert!(rooms.contains(&r));
}

#[test]
fn remove_area_refuses_content_unless_moved_to_general() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let r = f.refs(&costs, "room")[0].clone();
    let general = f.refs(&p, "generalRoom")[0].clone();
    let auditor = tenant_role(&f, "tenant:auditor", "read", json!({}));
    person(&f, "kim");
    f.caller()
        .order(&area_party(&f, &p, &costs, &auditor, "kim"))
        .unwrap();
    f.put("bill", obj(DOCUMENT, &r, json!({ "title": "Bill" })));
    // a plain delete skips the room and the groups
    let e = f
        .caller()
        .order(&json!([{ "op": "delete", "id": costs }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.use_operation");
    // content is refused without moveContent
    let e = op(&f, "removeArea", json!({ "id": costs })).unwrap_err();
    assert_eq!(error_id(&e), "projects.area_not_empty");
    assert!(f.exists(&costs));
    let e = op(
        &f,
        "removeArea",
        json!({ "id": costs, "moveContent": "yes" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.bad_params");
    // with it, the content moves to General in the same order
    let out = op(
        &f,
        "removeArea",
        json!({ "id": costs, "moveContent": true }),
    )
    .unwrap();
    assert_eq!(out["moved"], json!(1));
    assert!(f.obj("bill").placements().contains(&general));
    assert!(!f.exists(&costs));
    assert!(!f.exists(&r));
    // the area's parties and groups are gone with it
    assert!(
        f.refs(&p, "parties")
            .iter()
            .all(|x| f.refs(x, "area").is_empty())
    );
    assert!(f.find(&costs, &format!("role-{auditor}")).is_none());
}

#[test]
fn remove_area_is_for_the_manager_and_not_in_an_archived_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = op(&f, "removeArea", json!({ "id": costs })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    f.state.borrow_mut().caller_as = None;
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    let e = op(&f, "removeArea", json!({ "id": costs })).unwrap_err();
    assert_eq!(error_id(&e), "projects.completed");
    // and expectVersions names the folder only
    op(&f, "reopenProject", json!({ "project": p })).unwrap();
    let e = op(
        &f,
        "removeArea",
        json!({ "id": costs, "expectVersions": { p.clone(): 1 } }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.bad_params");
}

#[test]
fn upgrade_moves_project_room_content_to_general() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let general = f.refs(&p, "generalRoom")[0].clone();
    f.put("old", obj(DOCUMENT, &room, json!({ "title": "Old" })));
    upgrade_from(&f, "0.5.0", "0.6.0").unwrap();
    assert_eq!(f.obj("old").placements(), vec![general]);
}

/// The party of `p` named for `folder`.
fn area_party_id(f: &Fake, p: &str, folder: &str) -> String {
    f.refs(p, "parties")
        .into_iter()
        .find(|x| f.refs(x, "area") == vec![folder.to_string()])
        .unwrap()
}

/// The group of a folder's party lies in the folder room, listed by the kernel with its supertype
/// `base:Carrier`: it is the folder's structure, not content, so a folder with a party and nothing
/// else is removed without `moveContent`, and with it nothing moves.
#[test]
fn remove_area_counts_the_tasks_of_its_seats() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let auditor = tenant_role(&f, "tenant:auditor", "read", json!({}));
    person(&f, "kim");
    f.caller()
        .order(&area_party(&f, &p, &costs, &auditor, "kim"))
        .unwrap();
    let r = f.refs(&costs, "room")[0].clone();
    let g = f.seat_group(&r, "informed").unwrap();
    f.put("t1", obj(TASK, "room-dms", json!({ "title": "Audit" })));
    f.link("tasks:Task.assignees", "t1", &g);
    let out = op(&f, "removeArea", json!({ "id": costs })).unwrap();
    assert_eq!(out["moved"], json!(0));
    assert_eq!(out["unassignedTasks"], json!(1));
    assert!(!f.exists(&costs) && !f.exists(&g) && !f.exists(&r));
    assert!(f.refs("t1", "assignees").is_empty());
}

/// The folder's own group stays its structure when another module attaches a type to it
/// (`tasks:Tray` on an assignee); a group someone else made in the folder room is refused, also
/// with `moveContent`, and nothing is written.
#[test]
fn remove_area_refuses_a_group_that_is_no_seat() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let auditor = tenant_role(&f, "tenant:auditor", "read", json!({}));
    person(&f, "kim");
    f.caller()
        .order(&area_party(&f, &p, &costs, &auditor, "kim"))
        .unwrap();
    let r = f.refs(&costs, "room")[0].clone();
    let g = f.seat_group(&r, "informed").unwrap();
    f.put(
        "alien",
        obj(
            "base:Group",
            &r,
            json!({ "name": "auditors of the tenant" }),
        ),
    );
    let n = f.orders().len();
    for params in [
        json!({ "id": costs }),
        json!({ "id": costs, "moveContent": true }),
    ] {
        let e = op(&f, "removeArea", params).unwrap_err();
        assert_eq!(error_id(&e), "projects.area_not_empty", "{e}");
        let p = &serde_json::from_str::<Value>(&e).unwrap()["params"];
        assert_eq!(p["groups"], json!(["alien"]));
        assert_eq!(p["content"], json!(0), "the seats are no content");
    }
    assert_eq!(f.orders().len(), n, "nothing written");
    f.delete("alien");
    let out = op(&f, "removeArea", json!({ "id": costs })).unwrap();
    assert_eq!(out["moved"], json!(0));
    // the seats end with the room
    assert!(!f.exists(&costs) && !f.exists(&r) && !f.exists(&g));
}

/// The count of tasks that lose a group as assignee stops at 200 per group, and a failed read
/// makes it unknown (`null`) without stopping the removal.
#[test]
fn the_count_of_unassigned_tasks_is_capped_and_never_fails_the_removal() {
    let f = Fake::new();
    let (_, s1) = built(&f);
    let lead = f.find(&s1, LEAD).expect("the step's group lead");
    for i in 0..201 {
        let t = format!("t{i:03}");
        f.put(&t, obj(TASK, "room-dms", json!({ "title": t })));
        f.link("tasks:Task.assignees", &t, &lead);
    }
    let out = dispatch(&f.caller(), "removeStep", &json!({ "id": s1 })).unwrap();
    assert_eq!(out["done"], json!(true), "{out}");
    assert_eq!(out["unassignedTasks"], json!(200));
    assert_eq!(out["unassignedTasksCapped"], json!(true));
    assert!(!f.exists(&s1));

    let f = Fake::new();
    let (_, s1) = built(&f);
    let lead = f.find(&s1, LEAD).expect("the step's group lead");
    f.put("t1", obj(TASK, "room-dms", json!({ "title": "t1" })));
    f.link("tasks:Task.assignees", "t1", &lead);
    f.state
        .borrow_mut()
        .broken_ends
        .insert((lead.clone(), "assignedTasks".into()));
    let out = dispatch(&f.caller(), "removeStep", &json!({ "id": s1 })).unwrap();
    assert_eq!(out["done"], json!(true), "{out}");
    assert_eq!(out["unassignedTasks"], Value::Null);
    assert!(out.get("unassignedTasksCapped").is_none());
    assert!(!f.exists(&s1) && !f.exists(&lead));
}

#[test]
fn area_party_unlinked_from_its_area_takes_its_role_in_the_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let auditor = tenant_role(&f, "tenant:auditor", "read", json!({}));
    person(&f, "kim");
    f.caller()
        .order(&area_party(&f, &p, &costs, &auditor, "kim"))
        .unwrap();
    let room = f.refs(&p, "room")[0].clone();
    assert!(
        !f.seat_holders_of(&room, "members")
            .contains(&"kim".to_string())
    );
    let x = area_party_id(&f, &p, &costs);
    f.caller()
        .order(&json!([{ "op": "unlink", "id": x, "end": "area", "target": costs }]))
        .unwrap();
    // a party without an area takes its role in the whole project
    assert!(
        f.seat_holders_of(&room, "members")
            .contains(&"kim".to_string())
    );
}

#[test]
fn area_party_moved_to_another_area_leaves_the_old_seat() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let other = area(&f, &p, "Other");
    let auditor = tenant_role(&f, "tenant:auditor", "read", json!({}));
    person(&f, "kim");
    f.caller()
        .order(&area_party(&f, &p, &costs, &auditor, "kim"))
        .unwrap();
    let (cr, or) = (
        f.refs(&costs, "room")[0].clone(),
        f.refs(&other, "room")[0].clone(),
    );
    let x = area_party_id(&f, &p, &costs);
    f.caller()
        .order(&json!([
            { "op": "unlink", "id": x, "end": "area", "target": costs },
            { "op": "link", "reference": "projects:Party.area", "from": x, "to": other },
        ]))
        .unwrap();
    assert!(
        !f.seat_holders_of(&cr, "informed")
            .contains(&"kim".to_string())
    );
    assert!(
        f.seat_holders_of(&or, "informed")
            .contains(&"kim".to_string())
    );
    // completed, the protection reaches the area rooms as well (they lie below
    // projects/folders, not below the project room); kim keeps the seat
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    assert!(f.state.borrow().protected.contains(&or));
    assert!(f.state.borrow().protected.contains(&cr));
    assert!(
        f.seat_holders_of(&or, "informed")
            .contains(&"kim".to_string())
    );
    op(&f, "reopenProject", json!({ "project": p })).unwrap();
    assert!(!f.state.borrow().protected.contains(&or));
}

#[test]
fn area_party_given_another_role_takes_the_seats_of_the_new_one() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let auditor = tenant_role(&f, "tenant:auditor", "read", json!({}));
    let clerk = tenant_role(&f, "tenant:clerk", "write", json!({}));
    person(&f, "kim");
    f.caller()
        .order(&area_party(&f, &p, &costs, &auditor, "kim"))
        .unwrap();
    let r = f.refs(&costs, "room")[0].clone();
    assert!(
        f.seat_holders_of(&r, "informed")
            .contains(&"kim".to_string())
    );
    let x = area_party_id(&f, &p, &costs);
    // a second role beside the first is refused: the old one is unlinked first
    let e = f
        .caller()
        .order(&json!([
            { "op": "link", "reference": "projects:Party.role", "from": x, "to": clerk },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.one_role", "{e}");
    f.caller()
        .order(&json!([
            { "op": "unlink", "id": x, "end": "role", "target": auditor },
            { "op": "link", "reference": "projects:Party.role", "from": x, "to": clerk },
        ]))
        .unwrap();
    // write in the area: kim moves from `informed` to `editors` (a seat is a role)
    assert!(
        !f.seat_holders_of(&r, "informed")
            .contains(&"kim".to_string())
    );
    assert_eq!(f.seat_holders_of(&r, "editors"), vec!["kim"]);
    // and back to read: off `editors`, onto `informed`
    f.caller()
        .order(&json!([
            { "op": "unlink", "id": x, "end": "role", "target": clerk },
            { "op": "link", "reference": "projects:Party.role", "from": x, "to": auditor },
        ]))
        .unwrap();
    assert!(
        f.seat_holders_of(&r, "informed")
            .contains(&"kim".to_string())
    );
    assert!(f.seat_holders_of(&r, "editors").is_empty());
}

#[test]
fn a_group_archived_of_an_earlier_version_ends_when_the_status_goes() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let update = json!({ "phase": "after", "on": "update", "type": PROJECT, "id": p });
    // a project 0.8 archived by its deprecated status, with its group
    let g = legacy_archive_group(&f, &p);
    f.set(&p, PROJECT, "status", json!("archived"));
    dispatch(&f.caller(), "settleAccess", &update).unwrap();
    assert!(
        f.exists(&g),
        "the group stays while the project is archived"
    );
    f.set(&p, PROJECT, "status", Value::Null);
    dispatch(&f.caller(), "settleAccess", &update).unwrap();
    assert!(
        f.exists(&g),
        "ended by the repair, which also converts the status"
    );
    repair_as_admin(&f, &p);
    assert!(!f.exists(&g));
}

#[test]
fn repair_counts_no_orphan_for_general_and_seats_area_rooms_again() {
    let f = Fake::new();
    f.admin();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let general = f.refs(&p, "generalRoom")[0].clone();
    f.put("doc", obj(DOCUMENT, &general, json!({ "title": "Offer" })));
    let out = repair(&f, json!({ "project": p, "count": true })).unwrap();
    assert_eq!(out["orphanRooms"], json!(0), "{out}");
    // the manager left the area's seat: a repair seats it again
    let r = f.refs(&costs, "room")[0].clone();
    f.unseat(&r, "manager", "me").unwrap();
    assert!(f.seat_holders_of(&r, "manager").is_empty());
    repair(&f, json!({ "project": p })).unwrap();
    assert_eq!(f.seat_holders_of(&r, "manager"), vec!["me"]);
}

#[test]
fn remove_step_moves_step_content_to_general() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let step_room = f.refs(&s, "room")[0].clone();
    let general = f.refs(&p, "generalRoom")[0].clone();
    f.put(
        "note",
        obj(DOCUMENT, &step_room, json!({ "title": "Note" })),
    );
    dispatch(&f.caller(), "removeStep", &json!({ "id": s })).unwrap();
    assert_eq!(f.obj("note").placements(), vec![general]);
}

#[test]
fn remove_area_only_ends_the_placement_of_what_lies_elsewhere_too() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let r = f.refs(&costs, "room")[0].clone();
    let general = f.refs(&p, "generalRoom")[0].clone();
    shared_in(&f, "shared", &r, 1);
    let out = op(
        &f,
        "removeArea",
        json!({ "id": costs, "moveContent": true }),
    )
    .unwrap();
    assert_eq!(out["moved"], json!(0));
    let rooms = f.obj("shared000").placements();
    assert!(rooms.contains(&"room-dms".to_string()));
    assert!(!rooms.contains(&general) && !rooms.contains(&r));
}

// ---------- folders ----------

/// A folder `name` in the project folder of `p`, or below `parent`, created by the caller in the
/// project room (with its type and `base:Folder`, as the kernel takes a folder of a folder type).
fn folder_in(f: &Fake, p: &str, name: &str, parent: Option<&str>) -> String {
    let top = f.refs(p, "projectFolder")[0].clone();
    let room = f.refs(p, "room")[0].clone();
    let x = format!("folder-{name}");
    let out = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": x, "room": room, "types": { FOLDER: { "name": name } } },
            { "op": "link", "reference": "base:Folder.parent", "from": x, "to": parent.unwrap_or(&top) },
        ]))
        .unwrap();
    out[x.as_str()].as_str().unwrap().to_string()
}

#[test]
fn create_project_makes_its_project_folder_in_the_project_room() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let pf = f.refs(&p, "projectFolder");
    assert_eq!(pf.len(), 1, "one project folder");
    let pf = pf[0].clone();
    let o = f.obj(&pf);
    assert!(o.has(PROJECT_FOLDER) && o.has(folders::BASE_FOLDER));
    assert_eq!(f.attr(&pf, STRUCTURE_TYPE, "name"), json!("Alpha"));
    assert_eq!(f.refs(&pf, "project"), vec![p.clone()]);
    // a part of the project: it lies where the project lies
    let room = f.refs(&p, "room")[0].clone();
    assert!(f.placed(&pf).contains(&room));
    // a project update builds no second one
    dispatch(
        &f.caller(),
        "settleAccess",
        &json!({ "phase": "after", "on": "update", "type": PROJECT, "id": p }),
    )
    .unwrap();
    assert_eq!(f.refs(&p, "projectFolder"), vec![pf.clone()]);
    // it belongs to its project: neither deleted nor unlinked nor hung below another folder
    let other = folder_in(&f, &p, "Other", None);
    for ops in [
        json!([{ "op": "delete", "id": pf }]),
        json!([{ "op": "unlink", "id": pf, "end": "project", "target": p }]),
        json!([{ "op": "link", "reference": "base:Folder.parent", "from": pf, "to": other }]),
    ] {
        let e = f.caller().order(&ops).unwrap_err();
        assert_eq!(error_id(&e), "projects.folder_fixed", "{ops}");
    }
    assert!(f.exists(&pf));
    // removeFolder takes folders in it only
    let e = op(&f, "removeFolder", json!({ "id": pf })).unwrap_err();
    assert_eq!(error_id(&e), "projects.wrong_type");
}

#[test]
fn folders_hang_below_the_project_folder_of_their_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let (q, _) = built(&f);
    let costs = folder_in(&f, &p, "Costs", None);
    let offers = folder_in(&f, &p, "Offers", Some(&costs));
    let top = f.refs(&p, "projectFolder")[0].clone();
    assert_eq!(f.refs(&costs, "parent"), vec![top]);
    assert_eq!(f.refs(&offers, "parent"), vec![costs.clone()]);
    // parts of the project folder: they lie in the project room, without a room of their own
    let room = f.refs(&p, "room")[0].clone();
    for x in [&costs, &offers] {
        assert!(f.placed(x).contains(&room), "{x}");
        assert!(f.refs(x, "room").is_empty(), "{x}");
    }
    // they stay with their project
    let foreign = f.refs(&q, "projectFolder")[0].clone();
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "base:Folder.parent", "from": offers, "to": foreign }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_moves");
    let e = f
        .caller()
        .order(&json!([{ "op": "unlink", "id": offers, "end": "parent", "target": costs }]))
        .unwrap_err();
    // a move links the new parent before the old one goes: the only parent unlinked leaves the
    // folder in no room, which the kernel refuses
    assert_eq!(error_id(&e), "object.last_room");
    // the manager renames them; a member neither renames nor moves them
    f.caller()
        .order(&json!([{ "op": "update", "id": costs, "types": { "base:Structure": { "name": "Kosten" } } }]))
        .unwrap();
    assert_eq!(f.attr(&costs, STRUCTURE_TYPE, "name"), json!("Kosten"));
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = f
        .caller()
        .order(&json!([{ "op": "update", "id": costs, "types": { "base:Structure": { "name": "Mine" } } }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    let top = f.refs(&p, "projectFolder")[0].clone();
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "base:Folder.parent", "from": offers, "to": top }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}

#[test]
fn a_default_area_places_the_folder_in_the_area_and_file_item_follows_it() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let (q, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let area_room = f.refs(&costs, "room")[0].clone();
    let offers = folder_in(&f, &p, "Offers", None);
    let drafts = folder_in(&f, &p, "Drafts", Some(&offers));
    // only an area of the same project, named by the manager
    let foreign = area(&f, &q, "Board");
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "projects:Folder.defaultArea", "from": offers, "to": foreign }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.area_foreign");
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "projects:Folder.defaultArea", "from": offers, "to": costs }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    f.state.borrow_mut().caller_as = None;
    f.caller()
        .order(&json!([{ "op": "link", "reference": "projects:Folder.defaultArea", "from": offers, "to": costs }]))
        .unwrap();
    // the rule places the folder in the area room, its sub-folder goes along as a part
    assert!(f.placed(&offers).contains(&area_room));
    assert!(f.placed(&drafts).contains(&area_room));
    // filed into the folder, a document lands in the area room
    f.put(
        "bill",
        obj(DOCUMENT, "room-root", json!({ "title": "Bill" })),
    );
    let out = op(
        &f,
        "fileItem",
        json!({ "item": "bill", "target": p, "folder": offers }),
    )
    .unwrap();
    assert_eq!(out["filed"], json!(true), "{out}");
    assert_eq!(out["room"], json!(area_room));
    assert_eq!(f.refs(&offers, "items"), vec!["bill".to_string()]);
    assert!(f.obj("bill").placements().contains(&area_room));
    // filed again: nothing new
    let out = op(
        &f,
        "fileItem",
        json!({ "item": "bill", "target": p, "folder": offers }),
    )
    .unwrap();
    assert_eq!(out["filed"], json!(false), "{out}");
    // into a folder without an area, for a step: the step room, as before
    f.put(
        "memo",
        obj(DOCUMENT, "room-root", json!({ "title": "Memo" })),
    );
    let plain = folder_in(&f, &p, "Plain", None);
    let out = op(
        &f,
        "fileItem",
        json!({ "item": "memo", "target": s, "folder": plain }),
    )
    .unwrap();
    assert_eq!(out["room"], json!(f.refs(&s, "room")[0]));
    assert_eq!(f.refs(&plain, "items"), vec!["memo".to_string()]);
    // without a folder nothing is filed
    f.put(
        "note",
        obj(DOCUMENT, "room-root", json!({ "title": "Note" })),
    );
    let out = op(&f, "fileItem", json!({ "item": "note", "target": p })).unwrap();
    assert!(out.get("filed").is_none(), "{out}");
}

#[test]
fn file_item_checks_the_folder_and_the_area() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let (q, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let area_room = f.refs(&costs, "room")[0].clone();
    let offers = folder_in(&f, &p, "Offers", None);
    let foreign = f.refs(&q, "projectFolder")[0].clone();
    f.put(
        "bill",
        obj(DOCUMENT, "room-root", json!({ "title": "Bill" })),
    );
    let e = op(
        &f,
        "fileItem",
        json!({ "item": "bill", "target": p, "folder": foreign }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_foreign");
    let e = op(
        &f,
        "fileItem",
        json!({ "item": "bill", "target": p, "folder": 7 }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.bad_params");
    // write on the folder
    f.state.borrow_mut().read_only.insert(offers.clone());
    let e = op(
        &f,
        "fileItem",
        json!({ "item": "bill", "target": p, "folder": offers }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    f.state.borrow_mut().read_only.remove(&offers);
    // an area of another project, and an area for someone who does not manage the project
    let board = area(&f, &q, "Board");
    let e = op(
        &f,
        "fileItem",
        json!({ "item": "bill", "target": p, "area": board }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.area_foreign");
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = op(
        &f,
        "fileItem",
        json!({ "item": "bill", "target": p, "area": costs }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    f.state.borrow_mut().caller_as = None;
    assert!(f.refs(&offers, "items").is_empty());
    // the manager names the area
    let out = op(
        &f,
        "fileItem",
        json!({ "item": "bill", "target": p, "area": costs, "folder": offers }),
    )
    .unwrap();
    assert_eq!(out["room"], json!(area_room));
    assert_eq!(f.refs(&offers, "items"), vec!["bill".to_string()]);
}

#[test]
fn only_the_manager_unlinks_a_default_area_and_the_folder_keeps_its_type() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let offers = folder_in(&f, &p, "Offers", None);
    let link = json!([{ "op": "link", "reference": "projects:Folder.defaultArea", "from": offers, "to": costs }]);
    f.caller().order(&link).unwrap();
    // a member (a contributor would write the folder for filing) neither unlinks nor detaches
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = f
        .caller()
        .order(&json!([{ "op": "unlink", "id": offers, "end": "defaultArea", "target": costs }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    f.state.borrow_mut().caller_as = None;
    assert_eq!(f.refs(&offers, "defaultArea"), vec![costs.clone()]);
    // the type stays, also for the manager: a plain base:Folder would escape every guard
    let e = f
        .caller()
        .order(&json!([{ "op": "detach", "id": offers, "type": FOLDER }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_type_fixed");
    assert!(f.obj(&offers).has(FOLDER));
    // the manager unlinks it; the rule's placement ends
    let r = f.refs(&costs, "room")[0].clone();
    f.caller()
        .order(&json!([{ "op": "unlink", "id": offers, "end": "defaultArea", "target": costs }]))
        .unwrap();
    assert!(!f.placed(&offers).contains(&r));
}

#[test]
fn a_plain_folder_does_not_hang_in_a_project_and_other_folders_pass() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let top = f.refs(&p, "projectFolder")[0].clone();
    let room = f.refs(&p, "room")[0].clone();
    // as the kernel's route for sub-folders makes one: a plain base:Folder linked to its parent
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "x", "room": room, "types": { "base:Folder": { "name": "Loose" } } },
            { "op": "link", "reference": "base:Folder.parent", "from": "x", "to": top },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_plain");
    // folders outside the projects' folders are not the module's business
    let out = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "a", "room": "room-dms", "types": { "base:Folder": { "name": "A" } } },
            { "op": "create", "ref": "b", "room": "room-dms", "types": { "base:Folder": { "name": "B" } } },
            { "op": "link", "reference": "base:Folder.parent", "from": "b", "to": "a" },
        ]))
        .unwrap();
    let (a, b) = (
        out["a"].as_str().unwrap().to_string(),
        out["b"].as_str().unwrap().to_string(),
    );
    assert_eq!(f.refs(&b, "parent"), vec![a.clone()]);
    f.caller()
        .order(
            &json!([{ "op": "update", "id": a, "types": { "base:Structure": { "name": "A2" } } }]),
        )
        .unwrap();
    assert_eq!(f.attr(&a, STRUCTURE_TYPE, "name"), json!("A2"));
}

#[test]
fn a_new_folder_is_hung_in_by_the_manager_and_lies_in_the_project_room() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let top = f.refs(&p, "projectFolder")[0].clone();
    let general = f.refs(&p, "generalRoom")[0].clone();
    // a local name of its own per order: the fake keeps them across the orders of one test
    let new_folder = |room: &str, x: &str| {
        json!([
            { "op": "create", "ref": x, "room": room, "types": { FOLDER: { "name": "New" } } },
            { "op": "link", "reference": "base:Folder.parent", "from": x, "to": top },
        ])
    };
    // created elsewhere than in the project room
    let e = f.caller().order(&new_folder(&general, "x1")).unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_room");
    // by someone who does not manage the project
    let room = f.refs(&p, "room")[0].clone();
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = f.caller().order(&new_folder(&room, "x2")).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    f.state.borrow_mut().caller_as = None;
    f.caller().order(&new_folder(&room, "x3")).unwrap();
    assert_eq!(f.refs(&top, "children").len(), 1);
}

/// The type the kernel's route for sub-folders (`POST /v1/folders/{id}/children`) gives a new
/// sub-folder of `parent` when the caller names none: the type the parent's folder type names in
/// `children` (the project folder: `projects:Folder`), else the most specific of the parent's own
/// folder types (given, not implied), else `base:Folder`.
fn route_default_type(f: &Fake, parent: &str) -> String {
    let own: Vec<String> = f
        .obj(parent)
        .types
        .iter()
        .filter(|(t, implied)| {
            !implied && [PROJECT_FOLDER, FOLDER, folders::BASE_FOLDER].contains(&t.as_str())
        })
        .map(|(t, _)| t.clone())
        .collect();
    if own.iter().any(|t| t == PROJECT_FOLDER) {
        return FOLDER.to_string();
    }
    own.iter()
        .find(|t| *t != folders::BASE_FOLDER)
        .or(own.first())
        .cloned()
        .unwrap_or_else(|| folders::BASE_FOLDER.to_string())
}

/// As the kernel's route for sub-folders makes one: a folder of type `ty` (`None`: the route's
/// default, [`route_default_type`]) lying of its own in a room of the parent, linked at `parent`
/// in the same order. The room: where the parent lies of its own first, then where it lies
/// through its whole, placements by rules last. Once linked, the kernel (and the fake) end the new
/// folder's own placement in the rooms it lies in through the parent.
fn route_sub_folder(
    f: &Fake,
    parent: &str,
    name: &str,
    ty: Option<&str>,
) -> Result<String, String> {
    let room = match f.obj(parent).placements().first() {
        Some(r) => r.clone(),
        None => {
            // the first whole up the chain that lies somewhere of its own
            let st = f.state.borrow();
            let wholes = st.wholes();
            let mut at = parent.to_string();
            let mut found = None;
            for _ in 0..WHOLE_DEPTH {
                let Some(w) = wholes.get(&at).and_then(|w| w.first()).cloned() else {
                    break;
                };
                if let Some(r) = st
                    .objects
                    .get(&w)
                    .and_then(|o| o.placements().first().cloned())
                {
                    found = Some(r);
                    break;
                }
                at = w;
            }
            drop(st);
            found.unwrap_or_else(|| f.placed(parent)[0].clone())
        }
    };
    let ty = ty
        .map(String::from)
        .unwrap_or_else(|| route_default_type(f, parent));
    let t: &str = &ty;
    let x = format!("sub-{name}");
    let out = f.caller().order(&json!([
        { "op": "create", "ref": x, "room": room, "types": { t: { "name": name } } },
        { "op": "link", "reference": "base:Folder.parent", "from": x, "to": parent },
    ]))?;
    Ok(out[x.as_str()].as_str().unwrap().to_string())
}

/// The route with the type named (`"type"` in its body).
fn sub_folder(f: &Fake, parent: &str, name: &str, ty: &str) -> Result<String, String> {
    route_sub_folder(f, parent, name, Some(ty))
}

#[test]
fn the_sub_folder_route_makes_folders_of_the_project_at_every_level() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let top = f.refs(&p, "projectFolder")[0].clone();
    let room = f.refs(&p, "room")[0].clone();
    // below the project folder the route's default type is projects:Folder (`children` of the
    // project folder's type): a folder of the project, in the project room where the project
    // folder lies through its project; once linked it lies there through its whole only
    assert_eq!(route_default_type(&f, &top), FOLDER);
    let costs = route_sub_folder(&f, &top, "Costs", None).unwrap();
    assert!(f.obj(&costs).has(FOLDER));
    assert!(f.obj(&costs).placements().is_empty());
    assert!(f.placed(&costs).contains(&room));
    // naming the project folder's type is refused, with a hint to name projects:Folder
    let e = sub_folder(&f, &top, "Second", PROJECT_FOLDER).unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_fixed");
    let hint = serde_json::from_str::<Value>(&e).unwrap()["hint"].clone();
    assert!(hint.as_str().unwrap().contains("projects:Folder"), "{hint}");
    assert_eq!(f.refs(&top, "children").len(), 1);
    // a default area places it, and every level below it, in the area room as well
    let costs_area = area(&f, &p, "Costs");
    let area_room = f.refs(&costs_area, "room")[0].clone();
    f.caller()
        .order(&json!([{ "op": "link", "reference": "projects:Folder.defaultArea", "from": costs, "to": costs_area }]))
        .unwrap();
    assert!(f.placed(&costs).contains(&area_room));
    // below it the route's default is projects:Folder, level after level, deeper than the four
    // levels rights once reached through wholes. No parent from here down lies in a room of its
    // own, so the route creates the new folder where the parent lies through its whole: the
    // project room, where the project lies of its own
    let mut chain = vec![costs.clone()];
    for i in 0..6 {
        let parent = chain.last().unwrap().clone();
        assert!(f.obj(&parent).placements().is_empty(), "{parent}");
        assert_eq!(route_default_type(&f, &parent), FOLDER);
        let x = route_sub_folder(&f, &parent, &format!("L{i}"), None).unwrap();
        chain.push(x);
    }
    let deepest = chain.last().unwrap().clone();
    for x in &chain {
        // every level carries projects:Folder itself, so a right on that type covers its folder
        // part without the kernel's one level through `parent`
        assert!(f.obj(x).has(FOLDER), "{x}");
        assert_eq!(
            folders::project_of_folder(&f.caller(), x)
                .unwrap()
                .as_deref(),
            Some(p.as_str()),
            "{x}"
        );
        assert!(f.obj(x).placements().is_empty(), "{x}");
        assert!(f.placed(x).contains(&room), "{x}");
        assert!(f.placed(x).contains(&area_room), "{x}");
    }
    // a further sub-folder of the folder that names the area, made in the area room by a plain
    // order: it lies there through its parent, so its own placement ends as well
    let late = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "late", "room": area_room, "types": { FOLDER: { "name": "Late" } } },
            { "op": "link", "reference": "base:Folder.parent", "from": "late", "to": costs },
        ]))
        .unwrap()["late"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(f.obj(&late).placements().is_empty());
    assert!(f.placed(&late).contains(&room) && f.placed(&late).contains(&area_room));
    // a room the parent does not lie in stays refused: another area's room
    let offers = area(&f, &p, "Offers");
    let offers_room = f.refs(&offers, "room")[0].clone();
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "stray", "room": offers_room, "types": { FOLDER: { "name": "Stray" } } },
            { "op": "link", "reference": "base:Folder.parent", "from": "stray", "to": deepest },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_room");
    // a plain folder (`"type": "base:Folder"`) stays out at any depth
    let e = sub_folder(&f, &deepest, "Loose", folders::BASE_FOLDER).unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_plain");
    let hint = serde_json::from_str::<Value>(&e).unwrap()["hint"].clone();
    assert!(hint.as_str().unwrap().contains("projects:Folder"), "{hint}");
    // only the manager hangs a new folder in, at any depth. In the kernel a member without
    // `create` on projects:Folder is refused before the hook (`rights.denied`); the hook's answer
    // is for one who may create folders there but does not manage the project
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = route_sub_folder(&f, &deepest, "Mine", None).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}

#[test]
fn no_plain_folder_gets_into_a_project_with_a_folder_hung_in_later() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let top = f.refs(&p, "projectFolder")[0].clone();
    let room = f.refs(&p, "room")[0].clone();
    let id_of = |out: &Value, x: &str| out[x].as_str().unwrap().to_string();
    // a plain folder below a projects:Folder that is in no project yet: refused at once, as that
    // folder may be hung in later
    let out = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "orphan", "room": room, "types": { FOLDER: { "name": "Orphan" } } },
        ]))
        .unwrap();
    let orphan = id_of(&out, "orphan");
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "y", "room": room, "types": { "base:Folder": { "name": "Y" } } },
            { "op": "link", "reference": "base:Folder.parent", "from": "y", "to": orphan },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_plain");
    // a plain folder with a plain sub-folder gets projects:Folder attached, then is hung in:
    // refused, naming the plain sub-folder
    let out = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "b", "room": room, "types": { "base:Folder": { "name": "B" } } },
            { "op": "create", "ref": "c", "room": room, "types": { "base:Folder": { "name": "C" } } },
            { "op": "link", "reference": "base:Folder.parent", "from": "c", "to": "b" },
        ]))
        .unwrap();
    let (b, c) = (id_of(&out, "b"), id_of(&out, "c"));
    f.caller()
        .order(&json!([{ "op": "attach", "id": b, "type": FOLDER, "values": {} }]))
        .unwrap();
    let hang = |x: &str| json!([{ "op": "link", "reference": "base:Folder.parent", "from": x, "to": top }]);
    let e = f.caller().order(&hang(&b)).unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_plain");
    assert_eq!(
        serde_json::from_str::<Value>(&e).unwrap()["params"]["id"],
        json!(c)
    );
    assert!(f.refs(&top, "children").is_empty());
    // without the plain sub-folder both hang in
    f.caller()
        .order(&json!([{ "op": "delete", "id": c }]))
        .unwrap();
    f.caller().order(&hang(&b)).unwrap();
    f.caller().order(&hang(&orphan)).unwrap();
    assert_eq!(f.refs(&top, "children").len(), 2);
}

#[test]
fn remove_area_counts_a_folder_placed_there_of_its_own_as_content() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let r = f.refs(&costs, "room")[0].clone();
    let mut loose = obj("base:Folder", &r, json!({ "name": "Loose" }));
    folder_shape(&mut loose);
    f.put("loose", loose);
    let e = op(&f, "removeArea", json!({ "id": costs })).unwrap_err();
    assert_eq!(error_id(&e), "projects.area_not_empty");
}

#[test]
fn the_fake_runs_guard_folder_as_module_ts_wires_it() {
    let hooks = folder_guard_hooks();
    for (t, on, end) in [
        ("base:Folder", "link", Some("parent")),
        (PROJECT_FOLDER, "create", None),
        (PROJECT_FOLDER, "link", Some("project")),
        (PROJECT_FOLDER, "unlink", Some("project")),
        (PROJECT_FOLDER, "unlink", Some("parent")),
        (PROJECT_FOLDER, "update", None),
        (PROJECT_FOLDER, "delete", None),
        (FOLDER, "unlink", Some("parent")),
        (FOLDER, "update", None),
        (FOLDER, "link", Some("defaultArea")),
        (FOLDER, "unlink", Some("defaultArea")),
        (FOLDER, "delete", None),
        (PROJECT_FOLDER, "link", Some("of")),
        (PROJECT_FOLDER, "unlink", Some("of")),
        (FOLDER, "link", Some("of")),
        (FOLDER, "unlink", Some("of")),
    ] {
        assert!(
            hooks
                .iter()
                .any(|(a, b, c)| a == t && b == on && c.as_deref() == end),
            "{t} {on} {end:?} in {hooks:?}"
        );
    }
    assert_eq!(hooks.len(), 16, "{hooks:?}");
    // on base:Folder only `link parent`: a held module would otherwise stop every module's folders
    assert_eq!(
        hooks.iter().filter(|(t, _, _)| t == "base:Folder").count(),
        1
    );
}

#[test]
fn an_upgrade_from_before_0_8_is_refused_while_the_tenant_has_projects() {
    let f = Fake::new();
    let caller = f.caller();
    // no project: installs
    for to in [Some("0.8.0-alpha.1"), None] {
        let mut params = json!({ "on": "upgrade", "module": "projects", "from": "0.7.0" });
        if let Some(to) = to {
            params["to"] = json!(to);
        }
        dispatch(&caller, "upgradeAccess", &params).unwrap();
    }
    built(&f);
    for to in [Some("0.8.0-alpha.1"), Some("0.8.0"), None] {
        let mut params = json!({ "on": "upgrade", "module": "projects", "from": "0.7.0" });
        if let Some(to) = to {
            params["to"] = json!(to);
        }
        let e = dispatch(&caller, "upgradeAccess", &params).unwrap_err();
        assert_eq!(
            (error_id(&e), status(&e)),
            ("projects.upgrade_unsupported".into(), 409)
        );
    }
    // every pre-release of 0.8.0 kept groups or seats that 0.8.0 no longer declares (`readers`,
    // `writers`), which the kernel neither updates nor lists: refused as well, also to the next
    // pre-release, and the last pre-release to the release
    for (from, to) in [
        ("0.8.0-alpha.1", "0.8.0"),
        ("v0.8.0-alpha.1", "0.8.0"),
        ("0.8.0-alpha", "0.8.0"),
        ("0.8.0-alpha.2", "0.8.0"),
        ("0.8.0-alpha.3", "0.8.0-alpha.4"),
        ("0.8.0-alpha.4", "0.8.0"),
        ("0.8.0-alpha.4", "v0.8.0"),
        ("0.8.0-alpha.10", "0.8.1"),
        ("0.8.0-beta.1", "0.8.0"),
        ("0.8.0-rc.1+build.7", "0.8.0"),
    ] {
        let params = json!({ "on": "upgrade", "module": "projects", "from": from, "to": to });
        let e = dispatch(&caller, "upgradeAccess", &params).unwrap_err();
        assert_eq!(
            error_id(&e),
            "projects.upgrade_unsupported",
            "{from} -> {to}"
        );
    }
    // without `to`, an upgrade from a pre-release counts as one to this version
    let params = json!({ "on": "upgrade", "module": "projects", "from": "0.8.0-alpha.3" });
    let e = dispatch(&caller, "upgradeAccess", &params).unwrap_err();
    assert_eq!(error_id(&e), "projects.upgrade_unsupported");
    // the same version installed again is no upgrade
    for (from, to) in [
        ("0.8.0-alpha.4", "0.8.0-alpha.4"),
        ("v0.8.0-alpha.4", "0.8.0-alpha.4"),
        ("0.7.0", "0.7.0"),
    ] {
        let params = json!({ "on": "upgrade", "module": "projects", "from": from, "to": to });
        dispatch(&caller, "upgradeAccess", &params).unwrap();
    }
    // from the release on, and to a version before 0.8.0, the upgrade goes on as before
    for (from, to) in [
        ("0.8.0", "0.8.1"),
        ("v0.8.0", "0.9.0"),
        ("0.8.1", "0.8.2"),
        ("0.5.0", "0.6.0"),
    ] {
        let params = json!({ "on": "upgrade", "module": "projects", "from": from, "to": to });
        dispatch(&caller, "upgradeAccess", &params).unwrap();
    }
}

/// The version comparison of the upgrade guard: a pre-release of 0.8.0 comes before 0.8.0.
#[test]
fn every_pre_release_of_0_8_0_comes_before_the_release() {
    use super::repair::before_final;
    for v in [
        "0.7.9",
        "0.8.0-alpha",
        "0.8.0-alpha.1",
        "0.8.0-alpha.4",
        "v0.8.0-alpha.4",
        "0.8.0-beta.2",
        "0.8.0-rc.1+x",
    ] {
        assert!(before_final(Some(v)), "{v}");
    }
    for v in [
        "0.8.0",
        "v0.8.0",
        "0.8.0+build.1",
        "0.8.1",
        "0.8.1-alpha.1",
        "0.9.0",
        "1.0.0",
        "x",
    ] {
        assert!(!before_final(Some(v)), "{v}");
    }
    assert!(!before_final(None));
}

#[test]
fn remove_area_releases_the_folders_that_name_it() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let r = f.refs(&costs, "room")[0].clone();
    let offers = folder_in(&f, &p, "Offers", None);
    f.caller()
        .order(&json!([{ "op": "link", "reference": "projects:Folder.defaultArea", "from": offers, "to": costs }]))
        .unwrap();
    assert!(f.placed(&offers).contains(&r));
    // the folder is no content of the area: removed without moveContent
    op(&f, "removeArea", json!({ "id": costs })).unwrap();
    assert!(!f.exists(&costs) && !f.exists(&r));
    assert!(f.exists(&offers));
    assert!(f.refs(&offers, "defaultArea").is_empty());
    assert!(!f.placed(&offers).contains(&r));
    assert!(f.placed(&offers).contains(&f.refs(&p, "room")[0]));
}

#[test]
fn a_folder_hung_in_below_a_folder_in_an_area_room_keeps_no_own_placement_there() {
    for move_content in [false, true] {
        let f = Fake::new();
        let (p, _) = built(&f);
        let room = f.refs(&p, "room")[0].clone();
        let general = f.refs(&p, "generalRoom")[0].clone();
        let costs = area(&f, &p, "Costs");
        let r = f.refs(&costs, "room")[0].clone();
        let offers = folder_in(&f, &p, "Offers", None);
        f.caller()
            .order(&json!([{ "op": "link", "reference": "projects:Folder.defaultArea", "from": offers, "to": costs }]))
            .unwrap();
        // an existing folder, made in the area room in an order of its own and hung in below the
        // folder that names the area later: the kernel ends its own placement there as well,
        // since it lies there through its parent now. It follows its parent into the project
        // room, which needs `place` there: no profile of people holds it, the module's account does
        let out = f
            .caller()
            .order(&json!([
                { "op": "create", "ref": "old", "room": r, "types": { FOLDER: { "name": "Old" } } },
            ]))
            .unwrap();
        let old = out["old"].as_str().unwrap().to_string();
        let hang =
            json!([{ "op": "link", "reference": "base:Folder.parent", "from": old, "to": offers }]);
        let e = f.caller().order(&hang).unwrap_err();
        assert_eq!(error_id(&e), "rights.denied", "{e}");
        f.caller().system().unwrap().order(&hang).unwrap();
        assert!(f.obj(&old).placements().is_empty());
        let deep = route_sub_folder(&f, &old, "Deep", None).unwrap();
        // a folder of its own in the area room, a part of nothing, stays content
        let mut loose = obj("base:Folder", &r, json!({ "name": "Loose" }));
        folder_shape(&mut loose);
        f.put("loose", loose);
        if !move_content {
            let e = op(&f, "removeArea", json!({ "id": costs })).unwrap_err();
            assert_eq!(error_id(&e), "projects.area_not_empty");
            // only the loose one counts
            assert_eq!(
                serde_json::from_str::<Value>(&e).unwrap()["params"]["content"],
                json!(1)
            );
            f.caller()
                .order(&json!([{ "op": "delete", "id": "loose" }]))
                .unwrap();
        }
        let out = op(
            &f,
            "removeArea",
            json!({ "id": costs, "moveContent": move_content }),
        )
        .unwrap();
        assert!(!f.exists(&costs) && !f.exists(&r));
        assert_eq!(out["moved"], json!(if move_content { 1 } else { 0 }));
        for x in [&offers, &old, &deep] {
            assert!(f.exists(x), "{x}");
            let placed = f.placed(x);
            assert!(placed.contains(&room), "{x} {placed:?}");
            assert!(!placed.contains(&general), "{x} {placed:?}");
            assert!(!placed.contains(&r), "{x} {placed:?}");
        }
        if move_content {
            assert_eq!(f.obj("loose").placements(), vec![general.clone()]);
        }
    }
}

#[test]
fn remove_area_counts_a_folder_whose_parent_lies_outside_the_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let r = f.refs(&costs, "room")[0].clone();
    // a plain folder of another module, its parent outside the project: it lies elsewhere
    // through its whole, yet is content of the area
    f.put("room-dms", room_obj("room-root"));
    let mut outer = obj("base:Folder", "room-dms", json!({ "name": "Outer" }));
    folder_shape(&mut outer);
    f.put("outer", outer);
    let mut inner = obj("base:Folder", &r, json!({ "name": "Inner" }));
    folder_shape(&mut inner);
    f.put("inner", inner);
    f.link("base:Folder.parent", "inner", "outer");
    assert!(
        folders::project_of_folder(&f.caller(), "inner")
            .unwrap()
            .is_none()
    );
    let e = op(&f, "removeArea", json!({ "id": costs })).unwrap_err();
    assert_eq!(error_id(&e), "projects.area_not_empty");
    assert_eq!(
        serde_json::from_str::<Value>(&e).unwrap()["params"]["content"],
        json!(1)
    );
    assert!(f.exists(&costs) && f.exists(&r));
    assert!(f.obj("inner").placements().contains(&r));
}

/// A `projects:Folder` `root` in `room`, in no project, with `subs` `projects:Folder`s below it,
/// four per folder, as the kernel would hold them (built without orders).
fn folder_tree(f: &Fake, room: &str, root: &str, subs: usize) {
    let mk = |id: &str| {
        let mut o = obj(FOLDER, room, json!({ "name": id }));
        folder_shape(&mut o);
        f.put(id, o);
    };
    mk(root);
    let mut ids = vec![root.to_string()];
    for i in 1..=subs {
        let x = format!("{root}-{i}");
        mk(&x);
        f.link("base:Folder.parent", &x, &ids[(i - 1) / 4]);
        ids.push(x);
    }
}

#[test]
fn a_folder_hung_in_brings_at_most_the_bound_of_sub_folders_along() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let top = f.refs(&p, "projectFolder")[0].clone();
    let room = f.refs(&p, "room")[0].clone();
    let max = folders::MAX_SUB_FOLDERS;
    assert_eq!(max, 200);
    let hang = |x: &str| json!([{ "op": "link", "reference": "base:Folder.parent", "from": x, "to": top }]);
    // exactly the bound: hangs in
    folder_tree(&f, &room, "fits", max);
    f.caller().order(&hang("fits")).unwrap();
    assert_eq!(
        folders::project_of_folder(&f.caller(), &format!("fits-{max}"))
            .unwrap()
            .as_deref(),
        Some(p.as_str())
    );
    // one more: refused, nothing hangs in
    folder_tree(&f, &room, "big", max + 1);
    let e = f.caller().order(&hang("big")).unwrap_err();
    assert_eq!(error_id(&e), "projects.too_many_folders");
    assert_eq!(
        serde_json::from_str::<Value>(&e).unwrap()["params"]["max"],
        json!(max)
    );
    assert_eq!(f.refs(&top, "children"), vec!["fits".to_string()]);
}

#[test]
fn a_folder_moved_within_its_project_takes_at_most_the_bound_of_sub_folders_along() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let top = f.refs(&p, "projectFolder")[0].clone();
    let room = f.refs(&p, "room")[0].clone();
    let max = folders::MAX_SUB_FOLDERS;
    folder_tree(&f, &room, "big", max);
    f.caller()
        .order(
            &json!([{ "op": "link", "reference": "base:Folder.parent", "from": "big", "to": top }]),
        )
        .unwrap();
    let g = folder_in(&f, &p, "G", None);
    let mv = |_from: &str, to: &str| {
        json!([
            { "op": "link", "reference": "base:Folder.parent", "from": "big", "to": to, "replace": true },
        ])
    };
    // exactly the bound: moves
    f.caller().order(&mv(&top, &g)).unwrap();
    assert_eq!(f.refs("big", "parent"), vec![g.clone()]);
    // one more below it (the route hangs sub-folders in one at a time): the move is refused
    let mut o = obj(FOLDER, &room, json!({ "name": "extra" }));
    folder_shape(&mut o);
    f.put("extra", o);
    f.link("base:Folder.parent", "extra", &format!("big-{max}"));
    let e = f.caller().order(&mv(&g, &top)).unwrap_err();
    assert_eq!(error_id(&e), "projects.too_many_folders", "{e}");
    assert_eq!(
        serde_json::from_str::<Value>(&e).unwrap()["params"]["max"],
        json!(max)
    );
}

#[test]
fn remove_folder_deletes_its_sub_folders_and_keeps_what_they_file() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = folder_in(&f, &p, "Costs", None);
    let offers = folder_in(&f, &p, "Offers", Some(&costs));
    f.put(
        "bill",
        obj(DOCUMENT, "room-root", json!({ "title": "Bill" })),
    );
    op(
        &f,
        "fileItem",
        json!({ "item": "bill", "target": p, "folder": offers }),
    )
    .unwrap();
    // a member may not
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = op(&f, "removeFolder", json!({ "id": costs })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    f.state.borrow_mut().caller_as = None;
    let out = op(&f, "removeFolder", json!({ "id": costs })).unwrap();
    assert_eq!(out["folder"], json!(costs));
    assert_eq!(out["project"], json!(p));
    assert!(!f.exists(&costs) && !f.exists(&offers));
    assert!(f.exists("bill"));
    // the manager deletes a folder directly as well
    let plain = folder_in(&f, &p, "Plain", None);
    f.caller()
        .order(&json!([{ "op": "delete", "id": plain }]))
        .unwrap();
    assert!(!f.exists(&plain));
}

#[test]
fn remove_folder_deletes_at_most_its_bound_of_sub_folders() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let top = f.refs(&p, "projectFolder")[0].clone();
    let room = f.refs(&p, "room")[0].clone();
    let max = folders::MAX_REMOVED_FOLDERS;
    assert_eq!(max, 150);
    assert!(
        max < folders::MAX_SUB_FOLDERS,
        "a delete is bounded below a move"
    );
    let hang = |x: &str| json!([{ "op": "link", "reference": "base:Folder.parent", "from": x, "to": top }]);
    // one more than the bound: refused, nothing deleted
    folder_tree(&f, &room, "big", max + 1);
    f.caller().order(&hang("big")).unwrap();
    let e = op(&f, "removeFolder", json!({ "id": "big" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.too_large", "{e}");
    assert_eq!(status(&e), 409);
    assert_eq!(
        serde_json::from_str::<Value>(&e).unwrap()["params"]["max"],
        json!(max)
    );
    assert!(f.exists("big") && f.exists(&format!("big-{}", max + 1)));
    // exactly the bound: deleted with all its sub-folders
    folder_tree(&f, &room, "fits", max);
    f.caller().order(&hang("fits")).unwrap();
    op(&f, "removeFolder", json!({ "id": "fits" })).unwrap();
    assert!(!f.exists("fits") && !f.exists(&format!("fits-{max}")));
}

#[test]
fn clone_project_copies_the_project_folder_with_its_folders_without_items() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let offers = folder_in(&f, &p, "Offers", None);
    let drafts = folder_in(&f, &p, "Drafts", Some(&offers));
    f.caller()
        .order(&json!([{ "op": "link", "reference": "projects:Folder.defaultArea", "from": offers, "to": costs }]))
        .unwrap();
    f.put(
        "bill",
        obj(DOCUMENT, "room-root", json!({ "title": "Bill" })),
    );
    op(
        &f,
        "fileItem",
        json!({ "item": "bill", "target": p, "folder": drafts }),
    )
    .unwrap();
    let c = copy_of(&f, &p, json!({})).unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    let source_top = f.refs(&p, "projectFolder")[0].clone();
    let top = f.refs(&c, "projectFolder");
    assert_eq!(top.len(), 1, "one project folder, the cloned one");
    let top = top[0].clone();
    assert_ne!(top, source_top);
    let room = f.refs(&c, "room")[0].clone();
    // the folders came along, in the copy's project room of their own, without items or area
    let copied = f.refs(&top, "children");
    assert_eq!(copied.len(), 1);
    let c_offers = copied[0].clone();
    assert_ne!(c_offers, offers);
    assert_eq!(f.attr(&c_offers, STRUCTURE_TYPE, "name"), json!("Offers"));
    assert!(f.refs(&c_offers, "defaultArea").is_empty());
    let c_drafts = f.refs(&c_offers, "children");
    assert_eq!(c_drafts.len(), 1);
    assert!(f.refs(&c_drafts[0], "items").is_empty());
    for x in [&top, &c_offers, &c_drafts[0]] {
        assert_eq!(f.obj(x).placements(), vec![room.clone()], "{x}");
    }
    // the source keeps its folders and what they file
    assert_eq!(f.refs(&drafts, "items"), vec!["bill".to_string()]);
    assert_eq!(f.refs(&offers, "defaultArea"), vec![costs]);
}

// ---------- rights from profiles and rooms: operations as comfort ----------

/// The order a client sends to name `who` in role `key` of project `p`, as `createProject` does.
fn party_order(f: &Fake, p: &str, key: &str, who: &str, tag: &str) -> Value {
    let role = role_of(f, key);
    let x = format!("direct-party-{tag}");
    json!([
        { "op": "create", "ref": x, "sameRoomsAs": p, "types": { PARTY: {} } },
        { "op": "link", "reference": "projects:Party.partyProject", "from": x, "to": p },
        { "op": "link", "reference": "projects:Party.role", "from": x, "to": role },
        { "op": "link", "reference": "projects:Party.who", "from": x, "to": who },
    ])
}

#[test]
fn direct_create_in_projects_room_works_for_a_planner() {
    let f = Fake::new();
    f.put("ann", obj("base:PersonAccount", "room-root", json!({})));
    let out = f
        .caller()
        .order(&json!([{ "op": "create", "ref": "direct-p", "room": "projects", "types": { PROJECT: { "name": "Direct" } } }]))
        .unwrap();
    let p = out["direct-p"].as_str().unwrap().to_string();
    // the hooks build what createProject builds: rooms, groups, the creator as manager
    let room = f.refs(&p, "room")[0].clone();
    assert_eq!(f.placed(&p), vec![room.clone()]);
    assert_eq!(f.refs(&room, "parent"), vec!["room-projects"]);
    assert_eq!(f.refs(&p, "generalRoom").len(), 1);
    assert_eq!(f.members(&f.find(&p, "manager").unwrap()), vec!["me"]);
    check(&f, &tx(PROJECT, &p, &["create"])).unwrap();
    // and the new manager names a member directly, the order createProject writes
    f.caller()
        .order(&party_order(&f, &p, KEY_MEMBER, "ann", "ann"))
        .unwrap();
    assert_eq!(f.members(&f.find(&p, "members").unwrap()), vec!["ann"]);
    check_parties_of(&f, &p).unwrap();
    assert!(
        f.state
            .borrow()
            .writes
            .iter()
            .all(|(w, d, _)| *w == "caller" || (*w == "system" && *d > 0)),
        "nobody but the caller writes outside hooks"
    );
}

/// Runs `call` against a fresh project (manager `me`, member `ann`, step `s` led by `lee`) as
/// `who`, with the project read only for anyone but its manager; returns whether it went through.
fn as_caller(who: &str, call: impl Fn(&Fake, &str, &str) -> Result<Value, String>) -> bool {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.put("bot", obj("base:AgentAccount", "room-root", json!({})));
    if who != "me" {
        f.state.borrow_mut().read_only.insert(p.clone());
        f.state.borrow_mut().caller_as = Some(who.into());
    }
    call(&f, &p, &s).is_ok()
}

#[test]
fn comfort_operations_do_no_more_than_the_caller_may() {
    type Call = Box<dyn Fn(&Fake, &str, &str) -> Result<Value, String>>;
    // (name, the operation, the same change written directly)
    let pairs: Vec<(&str, Call, Call)> = vec![
        (
            "addStep",
            Box::new(|f, p, _| {
                op(
                    f,
                    "addStep",
                    json!({ "project": p, "name": "Two", "start": "2026-12-06", "finish": "2026-12-07" }),
                )
            }),
            Box::new(|f, p, _| {
                f.caller().order(&json!([
                    { "op": "create", "ref": "direct-s", "sameRoomsAs": p, "types": { STEP: { "name": "Two", "start": "2026-12-06", "finish": "2026-12-07", "status": "planned" } } },
                    { "op": "link", "reference": "projects:Step.stepProject", "from": "direct-s", "to": p },
                ]))
            }),
        ),
        (
            "addDependency",
            Box::new(|f, p, s| {
                let t = op(
                    f,
                    "addStep",
                    json!({ "project": p, "name": "Two", "start": "2026-12-06", "finish": "2026-12-07" }),
                );
                let t = match t {
                    Ok(v) => v["step"].as_str().unwrap().to_string(),
                    Err(_) => {
                        let caller = f.caller();
                        let sys = caller.system().unwrap();
                        let out = sys.order(&json!([
                            { "op": "create", "ref": "fixture-s", "sameRoomsAs": p, "types": { STEP: { "name": "Two", "start": "2026-12-06", "finish": "2026-12-07", "status": "planned" } } },
                            { "op": "link", "reference": "projects:Step.stepProject", "from": "fixture-s", "to": p },
                        ]))?;
                        out["fixture-s"].as_str().unwrap().to_string()
                    }
                };
                op(
                    f,
                    "addDependency",
                    json!({ "predecessor": s, "successor": t }),
                )
            }),
            Box::new(|f, p, s| {
                let caller = f.caller();
                let sys = caller.system().unwrap();
                let out = sys.order(&json!([
                    { "op": "create", "ref": "fixture-t", "sameRoomsAs": p, "types": { STEP: { "name": "Two", "start": "2026-12-06", "finish": "2026-12-07", "status": "planned" } } },
                    { "op": "link", "reference": "projects:Step.stepProject", "from": "fixture-t", "to": p },
                ]))?;
                let t = out["fixture-t"].as_str().unwrap().to_string();
                f.caller().order(&json!([
                    { "op": "create", "ref": "direct-d", "sameRoomsAs": p, "types": { DEPENDENCY: { "kind": "finish_start", "lag": 0 } } },
                    { "op": "link", "reference": "projects:Dependency.successor", "from": "direct-d", "to": t },
                    { "op": "link", "reference": "projects:Dependency.predecessor", "from": "direct-d", "to": s },
                ]))
            }),
        ),
        (
            "holdProject",
            Box::new(|f, p, _| op(f, "holdProject", json!({ "project": p }))),
            Box::new(|f, p, _| f.caller().order(&attach(ON_HOLD, p))),
        ),
        (
            "cancelProject",
            Box::new(|f, p, _| op(f, "cancelProject", json!({ "project": p }))),
            Box::new(|f, p, _| f.caller().order(&attach(CANCELLED, p))),
        ),
        (
            "closeProject",
            Box::new(|f, p, _| op(f, "closeProject", json!({ "project": p }))),
            Box::new(|f, p, _| f.caller().order(&attach(ARCHIVED, p))),
        ),
        (
            "handOverProject",
            Box::new(|f, p, _| op(f, "handOverProject", json!({ "project": p, "to": "bot" }))),
            Box::new(|f, p, _| {
                let x = parties::parties(f.caller().system()?.as_ref(), p)?
                    .into_iter()
                    .find(|(_, r, _)| r.as_deref() == Some(role_of(f, KEY_MANAGER).as_str()))
                    .unwrap()
                    .0;
                f.caller().order(&json!([
                    { "op": "link", "reference": "projects:Party.who", "from": x, "to": "bot", "replace": true },
                ]))
            }),
        ),
    ];
    for (name, by_op, direct) in &pairs {
        // the manager: both ways go through
        assert!(
            as_caller("me", by_op),
            "{name}: the operation, as the manager"
        );
        assert!(as_caller("me", direct), "{name}: directly, as the manager");
        // a member who may not write the project: both ways are refused
        assert!(
            !as_caller("ann", by_op),
            "{name}: the operation, as a member"
        );
        assert!(!as_caller("ann", direct), "{name}: directly, as a member");
    }
    // filing: the operation as the caller with write on project and item; without write on the
    // project it is refused, and placing directly is refused to everyone but the module's clerk
    for who in ["me", "ann"] {
        let f = Fake::new();
        let (p, _) = built(&f);
        f.put("doc1", obj(DOCUMENT, "room-root", json!({})));
        if who == "ann" {
            f.state.borrow_mut().read_only.insert(p.clone());
            f.state.borrow_mut().caller_as = Some("ann".into());
        }
        let general = f.refs(&p, "generalRoom")[0].clone();
        let e = f
            .caller()
            .order(&json!([{ "op": "place", "id": "doc1", "room": general }]))
            .unwrap_err();
        assert_eq!(error_id(&e), "rights.denied", "{who}");
        f.forget_writes();
        let out = op(&f, "fileItem", json!({ "item": "doc1", "target": p }));
        assert_eq!(out.is_ok(), who == "me", "{who}: {out:?}");
        if who == "me" {
            assert_eq!(
                f.own_writes(),
                vec![
                    ("caller", vec!["link".to_string()]),
                    ("clerk", vec!["place".to_string()]),
                ]
            );
        } else {
            assert!(f.own_writes().iter().all(|(w, _)| *w == "caller"));
        }
    }
}

#[test]
fn agent_with_manager_role_may_grant_access() {
    // an agent account a tenant administrator made (not one a person invited) and named manager:
    // nothing in the module asks whether the caller is a person
    let f = Fake::new();
    let (p, s) = built(&f);
    f.put("bot", obj("base:AgentAccount", "room-root", json!({})));
    op(&f, "handOverProject", json!({ "project": p, "to": "bot" })).unwrap();
    assert_eq!(f.members(&f.find(&p, "manager").unwrap()), vec!["bot"]);
    f.state.borrow_mut().caller_as = Some("bot".into());
    // it names a member in a role with access, directly and through createProject's way
    f.put("kim", obj("base:PersonAccount", "room-root", json!({})));
    f.caller()
        .order(&party_order(&f, &p, KEY_MEMBER, "kim", "kim"))
        .unwrap();
    assert!(
        f.members(&f.find(&p, "members").unwrap())
            .contains(&"kim".to_string())
    );
    // it names a step's lead, puts the project on hold and back, and archives it
    f.put("max", obj("base:PersonAccount", "room-root", json!({})));
    set_lead(&f, &s, Some("max")).unwrap();
    assert_eq!(f.members(&f.find(&s, LEAD).unwrap()), vec!["max"]);
    op(&f, "holdProject", json!({ "project": p })).unwrap();
    assert_eq!(f.refs(&p, "heldBy"), vec!["bot"], "who put it on hold");
    // it resumes, archives and reopens through the operations as a person would: nothing asks
    // whether the caller is a person
    op(&f, "resumeProject", json!({ "project": p })).unwrap();
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    assert!(blocked(&f, &p));
    op(&f, "reopenProject", json!({ "project": p })).unwrap();
    assert!(!blocked(&f, &p));
    // and hands the project on to a person, in its own order
    op(&f, "handOverProject", json!({ "project": p, "to": "kim" })).unwrap();
    assert_eq!(f.members(&f.find(&p, "manager").unwrap()), vec!["kim"]);
    check_parties_of(&f, &p).unwrap();
    // now it is no manager any more, and the hooks refuse it what they refuse anyone else
    let e = f
        .caller()
        .order(&party_order(&f, &p, KEY_MEMBER, "max", "max"))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}

#[test]
fn reopen_acts_as_the_clerk_only_after_checking_the_caller() {
    let f = Fake::new();
    let (p, _) = built(&f);
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    assert_eq!(f.refs(&p, "archivedBy"), vec!["me"]);
    // a member: refused before anything is written
    f.state.borrow_mut().caller_as = Some("ann".into());
    f.forget_writes();
    for name in ["reopenProject", "resumeProject"] {
        let r = op(&f, name, json!({ "project": p }));
        if name == "reopenProject" {
            assert_eq!(error_id(&r.unwrap_err()), "projects.not_permitted");
        }
    }
    assert!(f.own_writes().is_empty());
    // taking off Archived directly is refused by the kernel's protection, whoever asks
    let e = f.caller().order(&detach(ARCHIVED, &p)).unwrap_err();
    assert_eq!(error_id(&e), "room.protected");
    // the manager: the protection stops its own writes, so the clerk lifts it and takes the type
    // off, in one order
    f.state.borrow_mut().caller_as = None;
    f.forget_writes();
    op(&f, "reopenProject", json!({ "project": p })).unwrap();
    assert_eq!(
        f.own_writes()
            .into_iter()
            .filter(|(w, _)| *w == "clerk")
            .collect::<Vec<_>>(),
        vec![(
            "clerk",
            vec![
                "unprotect".to_string(),
                "unlink".to_string(),
                "detach".to_string()
            ]
        )]
    );
    assert!(!blocked(&f, &p));
    assert!(f.refs(&p, "archivedBy").is_empty());
}

#[test]
fn moving_a_step_into_or_out_of_an_archived_project_is_refused_also_directly() {
    // also for an administrator of projects, whom the block of an archived project does not stop
    for archived in ["p", "q"] {
        let f = Fake::new();
        f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
        f.project_named("q", "active");
        f.admin();
        f.set(archived, PROJECT, "status", json!("archived"));
        let e = op(&f, "moveStep", json!({ "step": "s1", "project": "q" })).unwrap_err();
        assert_eq!(error_id(&e), "projects.completed", "{archived}");
        assert!(f.own_writes().is_empty(), "{archived}");
        // the hook refuses the same change written directly
        let e = if archived == "p" {
            guard(&f, STEP, "unlink", "s1", "stepProject", "p")
        } else {
            guard(&f, STEP, "link", "s1", "stepProject", "q")
        };
        assert_eq!(
            error_id(&e.unwrap_err()),
            "projects.completed",
            "{archived}"
        );
    }
    // a new step, without rooms yet, is still linked to an archived project by an administrator
    let f = Fake::new();
    f.project_named("q", "archived");
    f.admin();
    f.put("fresh", obj(STEP, "room-q", json!({ "name": "fresh" })));
    guard(&f, STEP, "link", "fresh", "stepProject", "q").unwrap();
}

#[test]
fn linking_another_who_replaces_the_earlier_one_after_the_check() {
    // a kernel that does not check the maximum of an end at the link
    let f = Fake::new();
    f.state.borrow_mut().old_kernel = true;
    let (p, _) = built(&f);
    let x = party_id(&f, &p, KEY_MEMBER, "ann");
    f.put("kim", obj("base:PersonAccount", "room-root", json!({})));
    // a member may not name someone in a role with access: refused before the earlier who goes
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = f
        .caller()
        .order(
            &json!([{ "op": "link", "reference": "projects:Party.who", "from": x, "to": "kim" }]),
        )
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    f.state.borrow_mut().caller_as = None;
    // the fake keeps a refused order's earlier writes; undo the link it made
    f.unlink(&x, "who", "kim");
    assert_eq!(f.refs(&x, "who"), vec!["ann"]);
    // the manager may: kim replaces ann in one link
    f.caller()
        .order(
            &json!([{ "op": "link", "reference": "projects:Party.who", "from": x, "to": "kim" }]),
        )
        .unwrap();
    assert_eq!(f.refs(&x, "who"), vec!["kim"]);
    assert_eq!(f.members(&f.find(&p, "members").unwrap()), vec!["kim"]);
    check_parties_of(&f, &p).unwrap();
}

#[test]
fn operations_ask_only_for_the_carriers_they_declare() {
    // as module.ts declares them: no carrier, or the clerk; `system` only in hooks
    let declared: &[(&str, &[&str])] = &[
        ("createProject", &["system"]),
        ("addStep", &[]),
        ("addDependency", &[]),
        ("holdProject", &[]),
        ("cancelProject", &["clerk"]),
        ("closeProject", &[]),
        ("resumeProject", &["clerk"]),
        ("reopenProject", &["clerk"]),
        ("archiveProject", &["clerk"]),
        ("handOverProject", &["clerk"]),
        ("fileItem", &["clerk"]),
        ("moveStep", &["clerk"]),
    ];
    for (name, carriers) in declared {
        let f = Fake::new();
        let (p, s) = built(&f);
        f.project_named("q", "active");
        f.put("doc1", obj(DOCUMENT, "room-root", json!({})));
        let t = op(
            &f,
            "addStep",
            json!({ "project": p, "name": "Two", "start": "2026-12-06", "finish": "2026-12-07" }),
        )
        .unwrap()["step"]
            .as_str()
            .unwrap()
            .to_string();
        // cancelling a project on hold: the clerk ends the hold
        if *name == "cancelProject" {
            op(&f, "holdProject", json!({ "project": p })).unwrap();
        }
        if *name == "resumeProject" || *name == "reopenProject" {
            op(&f, "holdProject", json!({ "project": p })).unwrap();
            op(&f, "closeProject", json!({ "project": p })).unwrap();
        }
        if *name == "archiveProject" {
            op(&f, "closeProject", json!({ "project": p })).unwrap();
        }
        let params = match *name {
            "createProject" => json!({ "name": "Beta", "projectMembers": ["ann"] }),
            "addStep" => {
                json!({ "project": p, "name": "Three", "start": "2026-12-08", "finish": "2026-12-09" })
            }
            "addDependency" => json!({ "predecessor": s, "successor": t }),
            "handOverProject" => json!({ "project": p, "to": "lee" }),
            "fileItem" => json!({ "item": "doc1", "target": p }),
            "moveStep" => json!({ "step": t, "project": "q" }),
            _ => json!({ "project": p }),
        };
        f.state.borrow_mut().handles.clear();
        op(&f, name, params).unwrap_or_else(|e| panic!("{name}: {e}"));
        let asked: BTreeSet<&str> = f
            .state
            .borrow()
            .handles
            .iter()
            .filter(|(_, d)| *d == 0)
            .map(|(c, _)| *c)
            .collect();
        let want: BTreeSet<&str> = carriers.iter().copied().collect();
        assert_eq!(asked, want, "{name}");
    }
}

#[test]
fn the_clerk_takes_off_and_updates_only_in_reopen_resume_and_close() {
    // every operation the clerk serves, and the state operations around them: outside
    // reopenProject and resumeProject the clerk only places, and it freezes only in archiveProject
    let f = Fake::new();
    let (p, s) = built(&f);
    f.project_named("q", "active");
    f.put("doc1", obj(DOCUMENT, "room-root", json!({})));
    let calls: Vec<(&str, Value)> = vec![
        (
            "createProject",
            json!({ "name": "Beta", "projectMembers": ["ann"] }),
        ),
        (
            "addStep",
            json!({ "project": p, "name": "Two", "start": "2026-12-06", "finish": "2026-12-07" }),
        ),
        ("fileItem", json!({ "item": "doc1", "target": p })),
        ("fileItem", json!({ "item": "doc1", "target": s })),
        ("holdProject", json!({ "project": p })),
        ("closeProject", json!({ "project": p })),
        ("resumeProject", json!({ "project": p })),
        ("reopenProject", json!({ "project": p })),
        ("holdProject", json!({ "project": p })),
        ("resumeProject", json!({ "project": p })),
        ("cancelProject", json!({ "project": p })),
        ("handOverProject", json!({ "project": p, "to": "lee" })),
    ];
    for (name, params) in calls {
        f.forget_writes();
        op(&f, name, params).unwrap_or_else(|e| panic!("{name}: {e}"));
        for (who, ops) in f.own_writes() {
            if who != "clerk" {
                continue;
            }
            for o in ops {
                let ok = o == "place"
                    || (["reopenProject", "resumeProject", "cancelProject"].contains(&name)
                        && (o == "unlink" || o == "detach" || o == "update"))
                    || (["reopenProject", "resumeProject"].contains(&name) && o == "unprotect");
                assert!(ok, "{name}: the clerk wrote {o}");
            }
        }
    }
    // moving a step: the clerk places it, nothing else
    let t = op(
        &f,
        "addStep",
        json!({ "project": "q", "name": "Three", "start": "2026-12-06", "finish": "2026-12-07" }),
    );
    if let Ok(t) = t {
        let t = t["step"].as_str().unwrap().to_string();
        f.forget_writes();
        op(&f, "moveStep", json!({ "step": t, "project": p })).ok();
        for (who, ops) in f.own_writes() {
            if who == "clerk" {
                assert!(ops.iter().all(|o| o == "place"), "moveStep: {ops:?}");
            }
        }
    }
    // archiving for good: the clerk lifts the protection and queues the freeze (first call), then
    // freezes the project and protects it again (second call), and nothing else (the reopening
    // above queued the project: the repair ends first)
    f.admin();
    repair_as_admin(&f, &p);
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    f.forget_writes();
    archive_for_good(&f, &p).unwrap();
    let clerk: Vec<String> = f
        .own_writes()
        .into_iter()
        .filter(|(who, _)| *who == "clerk")
        .flat_map(|(_, ops)| ops)
        .collect();
    assert_eq!(
        clerk.first().map(String::as_str),
        Some("unprotect"),
        "{clerk:?}"
    );
    assert_eq!(
        clerk.last().map(String::as_str),
        Some("protect"),
        "{clerk:?}"
    );
    assert_eq!(
        clerk
            .iter()
            .filter(|o| *o != "protect" && *o != "unprotect")
            .collect::<Vec<_>>(),
        vec!["update", "attach", "update", "detach", "freeze"]
    );
    // a finding: settleFinding takes it off as the module's account, never as the clerk, and
    // the clerk then only freezes
    let clerk_ops = |f: &Fake| -> Vec<Value> {
        f.state
            .borrow()
            .writes
            .iter()
            .filter(|(who, d, _)| *who == "clerk" && *d == 0)
            .flat_map(|(_, _, ops)| {
                let list = if ops.is_object() { &ops["ops"] } else { ops };
                list.as_array().cloned().unwrap_or_default()
            })
            .collect()
    };
    let (p2, _) = closable(&f);
    finding_on(&f, &p2, "open", "- [removal] Archived instead.");
    f.forget_writes();
    op(&f, "settleFinding", json!({ "project": p2 })).unwrap();
    op(&f, "retryRepair", json!({ "project": p2 })).unwrap();
    assert!(clerk_ops(&f).is_empty(), "{:?}", clerk_ops(&f));
    assert!(!f.obj(&p2).has(TASK));
    archive_for_good(&f, &p2).unwrap();
    let ops: Vec<Value> = clerk_ops(&f)
        .into_iter()
        .filter(|o| o["op"] == "freeze")
        .collect();
    assert_eq!(ops.len(), 1, "{ops:?}");
    assert_eq!(ops[0]["id"], json!(p2));
}

// ---------- closing: an archived project frozen for good ----------

/// Every freeze written so far, as (who wrote it, the object).
fn freezes(f: &Fake) -> Vec<(&'static str, String)> {
    f.state
        .borrow()
        .writes
        .iter()
        .flat_map(|(who, _, ops)| {
            let list = if ops.is_object() { &ops["ops"] } else { ops };
            list.as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|o| o["op"] == "freeze")
                .map(move |o| (*who, o["id"].as_str().unwrap().to_string()))
        })
        .collect()
}

/// A project with two steps, a dependency, parties and a folder with an entry, archived.
fn closable(f: &Fake) -> (String, Vec<String>) {
    let (p, s) = built(f);
    let t = op(
        f,
        "addStep",
        json!({ "project": p, "name": "Test", "start": "2026-12-06", "finish": "2026-12-08" }),
    )
    .unwrap()["step"]
        .as_str()
        .unwrap()
        .to_string();
    let d = op(
        f,
        "addDependency",
        json!({ "predecessor": s, "successor": t }),
    )
    .unwrap()["dependency"]
        .as_str()
        .unwrap()
        .to_string();
    let costs = area(f, &p, "Costs");
    let member = role_of(f, KEY_MEMBER);
    let e = entry(f, &costs, &member, "none").unwrap();
    let offers = folder_in(f, &p, "Offers", None);
    op(f, "closeProject", json!({ "project": p })).unwrap();
    let mut parts = vec![s, t, d, costs, e, offers];
    parts.extend(f.refs(&p, "parties"));
    parts.extend(f.refs(&p, "projectFolder"));
    (p, parts)
}

#[test]
fn archive_project_freezes_project_parties_steps_dependencies_areas() {
    let f = Fake::new();
    let (p, parts) = closable(&f);
    assert!(
        parts.len() >= 7,
        "steps, dependency, area, entry, folders, parties: {parts:?}"
    );
    let out = archive_for_good(&f, &p).unwrap();
    assert_eq!(out["closed"], json!(true));
    assert_eq!(out["changed"], json!(true));
    assert!(f.obj(&p).frozen);
    for x in &parts {
        assert!(f.obj(x).frozen, "{x} is frozen with the project");
    }
    // the clerk froze the project, nothing else; rooms and groups stay alive
    assert_eq!(freezes(&f), vec![("clerk", p.clone())]);
    let room = f.refs(&p, "room")[0].clone();
    assert!(!f.obj(&room).frozen);
    assert!(!f.obj(&f.find(&p, "manager").unwrap()).frozen);
    // the state says so; closing again changes nothing
    assert_eq!(
        op(&f, "projectState", json!({ "project": p })).unwrap()["state"],
        json!("closed")
    );
    let again = archive_for_good(&f, &p).unwrap();
    assert_eq!(again["changed"], json!(false));
    assert_eq!(freezes(&f).len(), 1);
    // the clerk protected it again after freezing: nothing is placed elsewhere either
    assert!(blocked(&f, &p));
    let caller = f.caller();
    let sys = caller.system().unwrap();
    let e = sys
        .order(&json!([{ "op": "place", "id": p, "room": "room-archive" }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "room.protected");
}

#[test]
fn archive_project_only_when_archived() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let e = archive_for_good(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.state_conflict");
    assert!(!f.obj(&p).frozen);
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    // only the manager or an administrator of projects
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = archive_for_good(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    f.state.borrow_mut().caller_as = None;
    assert!(freezes(&f).is_empty());
    // a project an earlier build left in its old form stays open: frozen, it would keep that form
    let f = Fake::new();
    let (p, _) = built(&f);
    f.set(&p, PROJECT, "status", json!("active"));
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    let e = archive_for_good(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_converted");
    assert!(freezes(&f).is_empty());
}

#[test]
fn frozen_project_takes_no_needs_repair() {
    // work still to do holds the project open
    let f = Fake::new();
    let (p, _) = closable(&f);
    let room = f.refs(&p, "room")[0].clone();
    // queued while the protection was lifted for a run (as the queue does), then protected again
    f.state.borrow_mut().protected.remove(&room);
    f.caller()
        .system()
        .unwrap()
        .order(&attach(NEEDS_REPAIR, &p))
        .unwrap();
    f.state.borrow_mut().protected.insert(room);
    let e = archive_for_good(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_freezable");
    assert_eq!(status(&e), 409, "as the error table says");
    assert!(!f.obj(&p).frozen);
    assert!(blocked(&f, &p), "the failed call keeps the protection");
    // once closed, nothing is attached: no NeedsRepair (the protection refuses it first; lifted,
    // guardState says why)
    let f = Fake::new();
    let (p, _) = closable(&f);
    archive_for_good(&f, &p).unwrap();
    let caller = f.caller();
    let s = caller.system().unwrap();
    let e = s.order(&attach(NEEDS_REPAIR, &p)).unwrap_err();
    assert_eq!(error_id(&e), "room.protected");
    let room = f.refs(&p, "room")[0].clone();
    f.state.borrow_mut().protected.remove(&room);
    // a handle made after the lift (as the kernel, each handle keeps the protection it read)
    let caller = f.caller();
    let s = caller.system().unwrap();
    let e = s.order(&attach(NEEDS_REPAIR, &p)).unwrap_err();
    assert_eq!(error_id(&e), "projects.frozen", "guardState says why");
    // nor taken off, even by the module's account
    let e = s.order(&detach(ARCHIVED, &p)).unwrap_err();
    assert_eq!(error_id(&e), "projects.frozen");
}

#[test]
fn a_closed_project_refuses_reopening_and_further_work() {
    let f = Fake::new();
    let (p, parts) = closable(&f);
    archive_for_good(&f, &p).unwrap();
    f.admin();
    let e = op(&f, "reopenProject", json!({ "project": p })).unwrap_err();
    assert_eq!(error_id(&e), "projects.frozen");
    f.put("doc1", obj(DOCUMENT, "room-root", json!({})));
    for target in [&p, &parts[0]] {
        let e = op(&f, "fileItem", json!({ "item": "doc1", "target": target })).unwrap_err();
        assert_eq!(error_id(&e), "projects.frozen");
    }
    // everything else the kernel refuses
    let steps = f.refs(&p, "steps");
    assert!(
        op(
            &f,
            "addStep",
            json!({ "project": p, "name": "Late", "start": "2026-12-10", "finish": "2026-12-11" }),
        )
        .is_err()
    );
    assert_eq!(f.refs(&p, "steps"), steps);
    // the module says why before it asks for the right, which the freeze takes away
    let e = op(&f, "handOverProject", json!({ "project": p, "to": "lee" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.frozen");
    // what a closed project points to is no longer kept by it: references held by frozen
    // objects do not count, so a party's `who` may be deleted
    f.caller()
        .system()
        .unwrap()
        .order(&json!([{ "op": "delete", "id": "ann" }]))
        .unwrap();
    assert!(!f.exists("ann"));
}

#[test]
fn a_closed_project_on_hold_is_not_resumed() {
    let f = Fake::new();
    let (p, _) = built(&f);
    op(&f, "holdProject", json!({ "project": p })).unwrap();
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    archive_for_good(&f, &p).unwrap();
    let e = op(&f, "resumeProject", json!({ "project": p })).unwrap_err();
    assert_eq!(error_id(&e), "projects.frozen");
    assert_eq!(state_types(&f, &p), vec![ON_HOLD, ARCHIVED]);
}

#[test]
fn remove_step_refuses_a_closed_project_in_every_call_before_it_writes() {
    let f = Fake::new();
    let (p, parts) = closable(&f);
    let s = parts[0].clone();
    // something that lies only in the step's room: the moving would place it elsewhere
    let room = f.refs(&s, "room")[0].clone();
    f.put("doc1", obj(DOCUMENT, &room, json!({})));
    archive_for_good(&f, &p).unwrap();
    // an administrator of projects who takes no part: the block stops everyone taking part
    outside_admin(&f);
    let before = f.orders().len();
    let phases = [
        None,
        Some(format!("check:{s}:0:")),
        Some("move:0:".to_string()),
        Some("continue".to_string()),
    ];
    for phase in phases {
        let mut params = json!({ "id": s });
        if let Some(ph) = &phase {
            params["cursor"] = json!(cursor(&f, &s, ph));
        }
        let e = op(&f, "removeStep", params).unwrap_err();
        assert_eq!(error_id(&e), "projects.frozen", "{phase:?}");
    }
    assert_eq!(f.orders().len(), before, "nothing written, nothing tried");
    assert_eq!(f.placed("doc1"), vec![room]);
    assert!(f.exists(&s) && f.obj(&s).frozen);
    // a completed project that is not closed: its protection stops everyone, an administrator of
    // projects outside it too
    let f = Fake::new();
    let (_, parts) = closable(&f);
    outside_admin(&f);
    let e = op(&f, "removeStep", json!({ "id": parts[1] })).unwrap_err();
    assert_eq!(error_id(&e), "projects.completed", "{e}");
    assert_eq!(status(&e), 409);
    assert!(f.exists(&parts[1]) && f.exists(&parts[2]));
}

#[test]
fn repair_at_a_closed_project_changes_no_seat_and_keeps_the_block() {
    let f = Fake::new();
    let (p, parts) = closable(&f);
    let costs = parts[3].clone();
    archive_for_good(&f, &p).unwrap();
    f.admin();
    f.put("eve", obj("base:PersonAccount", "room-root", json!({})));
    let room = f.refs(&p, "room")[0].clone();
    let area_room = f.refs(&costs, "room")[0].clone();
    // ann left her seat, the manager the area's; someone nobody named sits among the members
    f.unseat(&room, "members", "ann").unwrap();
    f.unseat(&area_room, "manager", "me").unwrap();
    f.seat(&room, "members", "eve").unwrap();
    let counted = repair(&f, json!({ "project": p, "count": true })).unwrap();
    let out = repair(&f, json!({ "project": p })).unwrap();
    for k in ["created", "ended"] {
        assert_eq!(counted[k], out[k], "{k}");
    }
    assert_eq!(out["done"], json!(true));
    assert_eq!(
        (out["created"].clone(), out["ended"].clone()),
        (json!(0), json!(0)),
        "{out}"
    );
    // the access ends through what an administrator keeps there: the seats stay as they are
    assert_eq!(f.seat_holders_of(&room, "members"), vec!["eve"]);
    assert!(f.seat_holders_of(&area_room, "manager").is_empty());
    // the block stays: it takes rights away
    assert!(blocked(&f, &p));
    // the upgrade leaves it out
    let up = upgrade_result(&f).unwrap();
    assert_eq!(
        (up["closed"].clone(), up["queued"].clone()),
        (json!(1), json!(0)),
        "{up}"
    );
    assert_eq!(f.seat_holders_of(&room, "members"), vec!["eve"]);
}

#[test]
fn a_type_of_another_module_the_clerk_cannot_freeze_keeps_the_project_open() {
    let f = Fake::new();
    let (p, _) = closable(&f);
    let foreign = |f: &Fake, on: bool| {
        let mut st = f.state.borrow_mut();
        let types = &mut st.objects.get_mut(&p).unwrap().types;
        types.retain(|(t, _)| t != "other:Label");
        if on {
            types.push(("other:Label".into(), false));
        }
    };
    foreign(&f, true);
    let e = archive_for_good(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_freezable");
    assert!(!f.obj(&p).frozen);
    assert!(blocked(&f, &p), "the failed call keeps the protection");
    // taken off again, the project closes
    foreign(&f, false);
    archive_for_good(&f, &p).unwrap();
    assert!(f.obj(&p).frozen);
}

#[test]
fn only_archive_project_freezes_and_parts_never_alone() {
    // whoever holds `freeze` (an administrator of the tenant) meets guardFreeze
    let f = Fake::new();
    let (p, parts) = closable(&f);
    f.state.borrow_mut().may_freeze = true;
    let caller = f.caller();
    // under the protection of the completed project the kernel refuses every freeze first
    let e = caller
        .order(&json!([{ "op": "freeze", "id": p }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "room.protected");
    // lifted, guardFreeze speaks (to a handle made after the lift)
    f.state.borrow_mut().protected.clear();
    let caller = f.caller();
    let e = caller
        .order(&json!([{ "op": "freeze", "id": p }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.use_operation");
    for x in &parts {
        let e = caller
            .order(&json!([{ "op": "freeze", "id": x }]))
            .unwrap_err();
        assert_eq!(error_id(&e), "projects.freeze_with_project", "{x}");
    }
    let role = role_of(&f, KEY_MEMBER);
    let e = caller
        .order(&json!([{ "op": "freeze", "id": role }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.role_frozen");
    assert!(parts.iter().chain([&p, &role]).all(|x| !f.obj(x).frozen));
    // the manager holds `freeze` for archiveProject, and does not freeze the project directly
    // (the module's account passes: it finishes archiving in the repair queue)
    f.state.borrow_mut().may_freeze = false;
    let e = caller
        .order(&json!([{ "op": "freeze", "id": p }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.use_operation");
    assert!(!f.obj(&p).frozen);
    // the manager's `freeze` on the project reaches its parts, as every right on a whole does:
    // the hook refuses freezing them alone
    for x in &parts {
        let e = caller
            .order(&json!([{ "op": "freeze", "id": x }]))
            .unwrap_err();
        assert_eq!(error_id(&e), "projects.freeze_with_project", "{x}");
        assert!(!f.obj(x).frozen, "{x}");
    }
    // a member holds no `freeze`
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = f
        .caller()
        .order(&json!([{ "op": "freeze", "id": p }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "rights.denied");
}

// ---------- rights of profiles, for people and agents alike ----------

/// A person `adm` who holds projects:admin and takes part in no project, acting as the caller.
fn outside_admin(f: &Fake) {
    person(f, "adm");
    f.put(
        "asg-adm",
        obj(
            "base:Assignment",
            "room-projects",
            json!({ "profile": "projects:admin" }),
        ),
    );
    f.link("base:Assignment.holder", "asg-adm", "adm");
    f.state.borrow_mut().caller_as = Some("adm".into());
}

/// An agent a person invited, holding a copy of that person's projects:admin (`mask` `read` for
/// an agent invited read only), and acting as the caller from now on.
fn invited_agent_with_admin(f: &Fake, id: &str, mask: Option<&str>) {
    f.put(id, obj("base:AgentAccount", "room-root", json!({})));
    let mut attrs = json!({ "profile": "projects:admin", "origin": "agentCopy" });
    if let Some(m) = mask {
        attrs["mask"] = json!(m);
    }
    let a = format!("asg-{id}");
    f.put(&a, obj("base:Assignment", "room-projects", attrs));
    f.link("base:Assignment.holder", &a, id);
    f.state.borrow_mut().caller_as = Some(id.into());
}

#[test]
fn archive_project_for_whoever_holds_freeze_an_invited_agent_too() {
    let f = Fake::new();
    let (p, _) = closable(&f);
    // a person without the right: refused before anything is written
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = archive_for_good(&f, &p).unwrap_err();
    assert_eq!(
        (error_id(&e), status(&e)),
        ("projects.not_permitted".into(), 404)
    );
    // an agent invited read only holds the copy with the mask: no `freeze`
    invited_agent_with_admin(&f, "reader", Some("read"));
    let e = archive_for_good(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert!(freezes(&f).is_empty() && !f.obj(&p).frozen);
    // an agent with a copy of projects:admin holds `freeze`: the clerk freezes the project
    invited_agent_with_admin(&f, "agent", None);
    let out = archive_for_good(&f, &p).unwrap();
    assert_eq!(out["closed"], json!(true));
    assert!(f.obj(&p).frozen);
    assert_eq!(freezes(&f), vec![("clerk", p.clone())]);
}

#[test]
fn the_manager_closes_a_completed_project_though_may_answers_no() {
    let f = Fake::new();
    let (p, _) = closable(&f);
    assert!(blocked(&f, &p));
    let caller = f.caller();
    // under the protection `may` answers `false` to everyone: the operation reads the manager's
    // role as the clerk
    assert!(
        !caller.may(&p, "freeze").unwrap(),
        "the protection answers no"
    );
    archive_for_good(&f, &p).unwrap();
    assert_eq!(freezes(&f), vec![("clerk", p.clone())]);
}

#[test]
fn reopen_and_resume_for_the_manager_or_an_admin_an_invited_agent_too() {
    let f = Fake::new();
    let (p, _) = built(&f);
    op(&f, "holdProject", json!({ "project": p })).unwrap();
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    f.forget_writes();
    // a person without the right
    f.state.borrow_mut().caller_as = Some("ann".into());
    for name in ["resumeProject", "reopenProject"] {
        let e = op(&f, name, json!({ "project": p })).unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{name}");
    }
    assert!(f.own_writes().is_empty());
    // an agent with a copy of projects:admin: the clerk lifts the protection and takes the types
    // off; resuming a completed project reopens it
    invited_agent_with_admin(&f, "agent", None);
    let out = op(&f, "resumeProject", json!({ "project": p })).unwrap();
    assert_eq!(out["reopened"], json!(true), "{out}");
    assert!(state_types(&f, &p).is_empty());
    assert!(!blocked(&f, &p));
    let again = op(&f, "reopenProject", json!({ "project": p })).unwrap();
    assert_eq!(again["reopened"], json!(false));
    // the system account queued the project in the hook; the rest is the clerk's
    assert!(
        f.own_writes()
            .iter()
            .all(|(w, _)| *w == "clerk" || *w == "system"),
        "{:?}",
        f.own_writes()
    );
}

#[test]
fn remove_step_and_area_for_whoever_holds_delete_an_invited_agent_too() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let costs = area(&f, &p, "Costs");
    // a person without the right (a member)
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = op(&f, "removeStep", json!({ "id": s })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    let e = op(&f, "removeArea", json!({ "id": costs })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert!(f.exists(&s) && f.exists(&costs));
    // an agent invited read only
    invited_agent_with_admin(&f, "reader", Some("read"));
    let e = op(&f, "removeStep", json!({ "id": s })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    // an agent with a copy of projects:admin
    invited_agent_with_admin(&f, "agent", None);
    remove_in_calls(&f, "removeStep", &s);
    assert!(!f.exists(&s));
    op(&f, "removeArea", json!({ "id": costs })).unwrap();
    assert!(!f.exists(&costs));
}

#[test]
fn the_protection_of_a_completed_project_stops_removing_for_the_manager() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let costs = area(&f, &p, "Costs");
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    let e = op(&f, "removeStep", json!({ "id": s })).unwrap_err();
    assert_eq!(error_id(&e), "projects.completed");
    let e = op(&f, "removeArea", json!({ "id": costs })).unwrap_err();
    assert_eq!(error_id(&e), "projects.completed");
    assert!(f.exists(&s) && f.exists(&costs));
}

#[test]
fn repair_access_for_whoever_holds_create_on_role_kinds_an_invited_agent_too() {
    let f = Fake::new();
    let (p, _) = built(&f);
    // a person without the right: the manager, a member
    for who in [None, Some("ann")] {
        f.state.borrow_mut().caller_as = who.map(String::from);
        for params in [json!({ "project": p }), json!({})] {
            let e = repair(&f, params).unwrap_err();
            assert_eq!(error_id(&e), "projects.not_permitted", "{who:?}");
        }
    }
    // an agent invited read only
    invited_agent_with_admin(&f, "reader", Some("read"));
    let e = repair(&f, json!({ "project": p })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    // an agent with a copy of projects:admin
    invited_agent_with_admin(&f, "agent", None);
    let out = repair(&f, json!({ "project": p })).unwrap();
    assert_eq!(out["done"], json!(true));
    assert_eq!(
        out["created"],
        json!(0),
        "a project the hooks built needs nothing"
    );
    repair(&f, json!({})).unwrap();
}

#[test]
fn steps_and_areas_are_deleted_only_through_the_operations() {
    // the manager holds `delete` on steps and folders for removeStep and removeFolder; a direct
    // delete is refused also where the step has no lead or the folder no room
    let f = Fake::new();
    let (p, s) = built(&f);
    let costs = area(&f, &p, "Costs");
    let lead = f.find(&s, LEAD).unwrap();
    let room = f.refs(&costs, "room")[0].clone();
    {
        let mut st = f.state.borrow_mut();
        st.objects.remove(&lead);
        st.objects.get_mut(&costs).unwrap().refs.remove("room");
    }
    assert!(f.find(&s, LEAD).is_none() && f.refs(&costs, "room").is_empty());
    let caller = f.caller();
    for (x, operation) in [(&s, "projects:removeStep"), (&costs, "projects:removeArea")] {
        assert!(
            caller.may(x, "delete").unwrap(),
            "the manager holds delete on {x}"
        );
        let e = caller
            .order(&json!([{ "op": "delete", "id": x }]))
            .unwrap_err();
        assert_eq!(error_id(&e), "projects.use_operation", "{x}");
        let v: Value = serde_json::from_str(&e).unwrap();
        assert_eq!(v["params"]["operation"], json!(operation));
        assert!(f.exists(x));
    }
    assert!(f.exists(&room));
}

#[test]
fn remove_step_also_needs_write_on_the_project() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.state.borrow_mut().read_only.insert("p".into());
    let e = dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert!(f.exists("s1") && f.orders().is_empty());
}

#[test]
fn an_administrator_of_one_project_repairs_that_project_only() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let (q, _) = built(&f);
    person(&f, "local");
    let room = f.refs(&p, "room")[0].clone();
    f.put(
        "asg-local",
        obj(
            "base:Assignment",
            &room,
            json!({ "profile": "projects:admin" }),
        ),
    );
    f.link("base:Assignment.holder", "asg-local", "local");
    f.state.borrow_mut().caller_as = Some("local".into());
    assert!(
        !f.caller()
            .may("room-roles", "create@projects:RoleKind")
            .unwrap()
    );
    let out = repair(&f, json!({ "project": p })).unwrap();
    assert_eq!(out["done"], json!(true));
    for params in [json!({ "project": q }), json!({})] {
        let e = repair(&f, params.clone()).unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{params}");
    }
}

#[test]
fn check_plan_lets_the_module_account_repair_a_project_whose_room_drifted() {
    let f = Fake::new();
    f.project(&[]);
    f.put("room-dms", room_obj("room-root"));
    relink(&f, "p", "projects:Project.room", "room-dms");
    let by_module = |kinds: Value, attached: Value, detached: Value| {
        json!({ "phase": "transaction", "type": PROJECT, "changed": [{ "id": "p", "kinds": kinds,
            "attached": attached, "detached": detached, "deleted": false, "by": [CARRIER] }],
            "page": 0, "pages": 1 })
    };
    // without repair: a write of the module's account is checked like any other
    let e = check(&f, &by_module(json!(["update"]), json!([]), json!([]))).unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_room");
    // NeedsRepair attached in the order, or taken off in it
    check(
        &f,
        &by_module(json!(["attach"]), json!([NEEDS_REPAIR]), json!([])),
    )
    .unwrap();
    check(
        &f,
        &by_module(json!(["detach"]), json!([]), json!([NEEDS_REPAIR])),
    )
    .unwrap();
    // a project carrying NeedsRepair: marks, counts and the conversion pass
    f.state
        .borrow_mut()
        .objects
        .get_mut("p")
        .unwrap()
        .types
        .push((NEEDS_REPAIR.into(), false));
    f.set("p", NEEDS_REPAIR, "repairReason", json!("upgrade"));
    check(&f, &by_module(json!(["update"]), json!([]), json!([]))).unwrap();
    check(
        &f,
        &by_module(
            json!(["attach", "update", "link"]),
            json!([ARCHIVED]),
            json!([]),
        ),
    )
    .unwrap();
    // anyone else's change, or a new project, is still checked
    let e = check(&f, &tx(PROJECT, "p", &["update"])).unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_room");
    let e = check(&f, &by_module(json!(["create"]), json!([]), json!([]))).unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_room");
}

#[test]
fn a_run_two_minutes_after_the_mark_counts_it_and_the_next_one_works() {
    let f = Fake::new();
    f.project_named("q", "on_hold");
    let params = json!({ "on": "upgrade", "module": "projects", "from": "0.5.0", "to": "0.6.0" });
    dispatch(&f.caller(), "upgradeAccess", &params).unwrap();
    let sys = Handle {
        fake: &f,
        carrier: true,
        clerk: false,
        made: Default::default(),
        protected: Default::default(),
    };
    assert_eq!(
        dispatch(&sys, "repairQueue", &json!({})).unwrap()["phase"],
        json!("marked")
    );
    // a run that came late by a minute cannot tell its mark from one whose run was taken back
    later(&f, 120);
    assert_eq!(
        dispatch(&sys, "repairQueue", &json!({})).unwrap()["phase"],
        json!("failed")
    );
    // after a failure it works in smaller pieces: sections, then done, nothing failed again
    let mut phases = vec![];
    for _ in 0..20 {
        later(&f, 60);
        let phase = dispatch(&sys, "repairQueue", &json!({})).unwrap()["phase"].clone();
        phases.push(phase.clone());
        if phase == "done" {
            break;
        }
    }
    assert_eq!(phases.last(), Some(&json!("done")), "{phases:?}");
    assert!(!phases.contains(&json!("failed")), "{phases:?}");
    assert!(f.obj("q").has(ON_HOLD));
    // a mark older than the window counts as a failed attempt
    f.project_named("r", "active");
    dispatch(&f.caller(), "upgradeAccess", &params).unwrap();
    dispatch(&sys, "repairQueue", &json!({})).unwrap();
    later(&f, 2 * ATTEMPT_MINUTE_SECS);
    let out = dispatch(&sys, "repairQueue", &json!({})).unwrap();
    assert_eq!(
        (out["phase"].clone(), out["failures"].clone()),
        (json!("failed"), json!(1))
    );
}

#[test]
fn a_marked_project_comes_first_so_its_mark_does_not_grow_old() {
    let f = Fake::new();
    f.project_named("q", "active");
    let params = json!({ "on": "upgrade", "module": "projects", "from": "0.5.0", "to": "0.6.0" });
    dispatch(&f.caller(), "upgradeAccess", &params).unwrap();
    let sys = Handle {
        fake: &f,
        carrier: true,
        clerk: false,
        made: Default::default(),
        protected: Default::default(),
    };
    dispatch(&sys, "repairQueue", &json!({})).unwrap();
    // a project with a lower ID joins the queue meanwhile
    f.project_named("a", "active");
    dispatch(&f.caller(), "upgradeAccess", &params).unwrap();
    later(&f, 60);
    let out = dispatch(&sys, "repairQueue", &json!({})).unwrap();
    assert_eq!(
        (out["project"].clone(), out["phase"].clone()),
        (json!("q"), json!("done"))
    );
}

#[test]
fn the_count_at_the_limit_stands_and_the_finding_follows_in_runs_of_its_own() {
    let f = Fake::new();
    stock_040(&f);
    upgrade(&f, None);
    f.state.borrow_mut().broken_writes.insert("dep".into());
    let runs = drain(&f);
    let at = runs.iter().position(|r| r["phase"] == "given_up").unwrap();
    // the run that gave up wrote no finding; the next ones do
    assert_eq!(runs[at + 1]["phase"], json!("marked"));
    assert_eq!(runs[at + 2]["phase"], json!("finding"));
    assert_eq!(f.attr("q", NEEDS_REPAIR, "findingState"), json!("raised"));
}

#[test]
fn a_finding_that_cannot_be_written_leaves_the_count_and_says_so() {
    let f = Fake::new();
    f.project_named("q", "active");
    // a task part of someone else
    f.state
        .borrow_mut()
        .objects
        .get_mut("q")
        .unwrap()
        .types
        .push((TASK.into(), false));
    f.set("q", TASK, "subject", json!("Call the client"));
    f.state
        .borrow_mut()
        .objects
        .get_mut("q")
        .unwrap()
        .types
        .push((NEEDS_REPAIR.into(), false));
    for (k, v) in [
        ("repairReason", json!("upgrade")),
        ("failures", json!(FAILURE_LIMIT)),
        ("lastError", json!("projects.out_of_reach")),
        ("findingState", json!("pending")),
    ] {
        f.set("q", NEEDS_REPAIR, k, v);
    }
    let sys = Handle {
        fake: &f,
        carrier: true,
        clerk: false,
        made: Default::default(),
        protected: Default::default(),
    };
    let out = dispatch(&sys, "repairQueue", &json!({})).unwrap();
    assert_eq!(out["phase"], json!("finding_failed"));
    assert_eq!(f.attr("q", NEEDS_REPAIR, "failures"), json!(FAILURE_LIMIT));
    assert_eq!(f.attr("q", NEEDS_REPAIR, "findingState"), json!("failed"));
    assert!(
        f.attr("q", NEEDS_REPAIR, "lastError")
            .as_str()
            .unwrap()
            .contains("task part of someone else")
    );
    assert_eq!(
        f.attr("q", TASK, "subject"),
        json!("Call the client"),
        "left alone"
    );
    // a finding whose run was taken back: its mark grows old, and the module gives it up
    f.state
        .borrow_mut()
        .objects
        .get_mut("q")
        .unwrap()
        .types
        .retain(|(t, _)| t != TASK);
    f.set("q", NEEDS_REPAIR, "findingState", json!("pending"));
    f.set(
        "q",
        NEEDS_REPAIR,
        "attemptAt",
        json!("2026-12-24T09:00:00Z"),
    );
    let out = dispatch(&sys, "repairQueue", &json!({})).unwrap();
    assert_eq!(out["phase"], json!("finding_failed"));
    assert_eq!(f.attr("q", NEEDS_REPAIR, "failures"), json!(FAILURE_LIMIT));
    assert_eq!(
        dispatch(&sys, "repairQueue", &json!({})).unwrap()["project"],
        Value::Null
    );
}

#[test]
fn the_repair_queue_runs_only_as_the_module_account() {
    let f = Fake::new();
    f.project_named("q", "active");
    let n = f.orders().len();
    let e = dispatch(&f.caller(), "repairQueue", &json!({})).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert_eq!(f.orders().len(), n);
}

#[test]
fn after_a_failure_the_queue_works_in_smaller_pieces() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let docs = unplaced_attachments(&f, &p, 120);
    let params = json!({ "on": "upgrade", "module": "projects", "from": "0.5.0", "to": "0.6.0" });
    dispatch(&f.caller(), "upgradeAccess", &params).unwrap();
    f.set(&p, NEEDS_REPAIR, "failures", json!(2));
    let sys = Handle {
        fake: &f,
        carrier: true,
        clerk: false,
        made: Default::default(),
        protected: Default::default(),
    };
    dispatch(&sys, "repairQueue", &json!({})).unwrap();
    later(&f, 60);
    let read = f.refs(&p, "attachedRoom")[0].clone();
    let placed = |f: &Fake| {
        docs.iter()
            .filter(|d| f.obj(d).placements().contains(&read))
            .count()
    };
    let out = dispatch(&sys, "repairQueue", &json!({})).unwrap();
    assert_eq!(out["phase"], json!("section"));
    // a fifth of the budget: some of the items, not the whole list
    let made = placed(&f);
    assert!((1..120).contains(&made), "{made}");
    assert_eq!(
        f.attr(&p, NEEDS_REPAIR, "failures"),
        json!(1),
        "progress halves the count"
    );
    drain(&f);
    assert_eq!(placed(&f), 120);
}

#[test]
fn repair_access_takes_needs_repair_off_only_when_no_call_of_its_run_left_something_out() {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.admin();
    f.state
        .borrow_mut()
        .objects
        .get_mut(&p)
        .unwrap()
        .types
        .push((NEEDS_REPAIR.into(), false));
    f.set(&p, NEEDS_REPAIR, "repairReason", json!("by hand"));
    // the step's read room hangs outside projects: the run leaves the step out
    let read = f.refs(&s, "attachedRoom")[0].clone();
    f.put("room-out", room_obj("room-root"));
    f.rehang(&read, "room-out");
    until_done(&f, "repairAccess", json!({ "project": p }), 40);
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    // a cursor that carries the mark keeps it to the last call
    let out = repair(&f, json!({ "project": p, "cursor": "!s:" })).unwrap();
    assert_eq!(out["done"], json!(true));
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    f.rehang(&read, "room-attached");
    until_done(&f, "repairAccess", json!({ "project": p }), 40);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

#[test]
fn repair_access_links_concerns_for_a_project_the_old_upgrade_queued() {
    let f = Fake::new();
    stock_040(&f);
    f.admin();
    f.put(
        "minutes",
        obj(DOCUMENT, "room-dms", json!({ "title": "Minutes" })),
    );
    f.concern("minutes", "q");
    upgrade(&f, None);
    until_done(&f, "repairAccess", json!({ "project": "q" }), 40);
    assert_eq!(f.refs("q", "attachments"), vec!["minutes"]);
}

#[test]
fn a_unit_that_wrote_and_then_failed_is_taken_back_and_counted_by_its_old_mark() {
    let f = Fake::new();
    let (p, s) = built(&f);
    // the step's read room is gone: its unit writes a new one, then fails reading its seats
    let read = f.refs(&s, "attachedRoom")[0].clone();
    f.unlink(&s, "attachedRoom", &read);
    let step_room = f.refs(&s, "room")[0].clone();
    f.state
        .borrow_mut()
        .broken_reads
        .insert(format!("seats:{step_room}"));
    let params = json!({ "on": "upgrade", "module": "projects", "from": "0.5.0", "to": "0.6.0" });
    dispatch(&f.caller(), "upgradeAccess", &params).unwrap();
    let runs = drain_until(&f, |r| r.is_err());
    // the work run answers with the error: the kernel takes it back, nothing half written stays
    let last = runs.last().unwrap();
    assert!(last.is_err(), "{runs:?}");
    assert!(f.refs(&s, "attachedRoom").is_empty(), "taken back");
    // runs later than the window count it by the old mark
    later(&f, ATTEMPT_MINUTE_SECS);
    let runs = drain_until(&f, |r| r.as_ref().is_ok_and(|o| o["phase"] == "failed"));
    assert_eq!(runs.last().unwrap().as_ref().unwrap()["failures"], json!(1));
    f.state.borrow_mut().broken_reads.clear();
    drain(&f);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    assert_eq!(f.refs(&s, "attachedRoom").len(), 1);
}

const FINDING: &str = "Project needs an administrator of projects";

/// Puts the module's finding with `points` on `p`, in `status`.
fn finding_on(f: &Fake, p: &str, status: &str, points: &str) {
    f.state
        .borrow_mut()
        .objects
        .get_mut(p)
        .unwrap()
        .types
        .push((TASK.into(), false));
    for (k, v) in [
        ("subject", json!(FINDING)),
        ("status", json!(status)),
        ("role", json!("projects:admin")),
        ("origin", json!("projects")),
        ("description", json!(points)),
    ] {
        f.set(p, TASK, k, stored(TASK, k, &v));
    }
}

#[test]
fn archive_project_refuses_a_finding_until_settle_finding_takes_it_off() {
    let f = Fake::new();
    let (p, _) = closable(&f);
    finding_on(
        &f,
        &p,
        "open",
        "- [removal] An earlier build had begun to remove this project.",
    );
    let e = archive_for_good(&f, &p).unwrap_err();
    assert_eq!(
        (error_id(&e).as_str(), status(&e)),
        ("projects.open_finding", 409)
    );
    assert!(e.contains("settleFinding"), "{e}");
    assert!(!f.obj(&p).frozen);
    // tasks lets nobody close a task with a role
    let e = f
        .caller()
        .order(&json!([{ "op": "update", "id": p, "types": { TASK: { "status": "done" } } }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "tasks.status_reserved");
    // the manager may not settle it; an administrator of projects does, as the module's account
    let e = dispatch(&f.caller(), "settleFinding", &json!({ "project": p })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert!(f.obj(&p).has(TASK));
    f.admin();
    f.forget_writes();
    let out = dispatch(&f.caller(), "settleFinding", &json!({ "project": p })).unwrap();
    assert_eq!(
        out,
        json!({ "project": p, "removed": true, "points": ["removal"], "needsRepair": false })
    );
    assert!(!f.obj(&p).has(TASK));
    // the project is archived: the module's account takes the part off all the same
    assert!(f.obj(&p).has(ARCHIVED));
    assert!(
        f.own_writes().iter().all(|(who, _)| *who == "system"),
        "{:?}",
        f.own_writes()
    );
    archive_for_good(&f, &p).unwrap();
    assert!(f.obj(&p).frozen);
    // frozen, nothing is left to settle
    let e = dispatch(&f.caller(), "settleFinding", &json!({ "project": p }));
    assert_eq!(
        e.unwrap(),
        json!({ "project": p, "removed": false, "points": [], "needsRepair": false })
    );
}

#[test]
fn a_finding_with_a_changed_subject_stays_a_finding_and_settle_finding_takes_it_off() {
    let f = Fake::new();
    let (p, _) = closable(&f);
    finding_on(&f, &p, "open", "- [removal] Archived instead.");
    // the manager writes tasks in the project's room: subject and origin change, the role does not
    f.set(&p, TASK, "subject", json!("Something else"));
    f.set(&p, TASK, "origin", json!("manual"));
    let e = archive_for_good(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.open_finding");
    f.admin();
    let out = dispatch(&f.caller(), "settleFinding", &json!({ "project": p })).unwrap();
    assert_eq!(out["removed"], json!(true));
    assert_eq!(out["points"], json!(["removal"]));
    archive_for_good(&f, &p).unwrap();
}

#[test]
fn a_finding_with_an_emptied_description_is_settled_all_the_same() {
    let f = Fake::new();
    f.project_named("q", "active");
    f.admin();
    finding_on(&f, "q", "open", "- [repair] The repair queue gave up.");
    f.state
        .borrow_mut()
        .objects
        .get_mut("q")
        .unwrap()
        .types
        .push((NEEDS_REPAIR.into(), false));
    f.set("q", NEEDS_REPAIR, "failures", json!(FAILURE_LIMIT));
    f.set("q", NEEDS_REPAIR, "findingState", json!("raised"));
    f.set("q", TASK, "description", json!(""));
    let out = dispatch(&f.caller(), "settleFinding", &json!({ "project": "q" })).unwrap();
    assert_eq!(
        out,
        json!({ "project": "q", "removed": true, "points": [], "needsRepair": true })
    );
    assert!(!f.obj("q").has(TASK));
    // the repair stays open, and the queue raises no finding again
    assert!(f.obj("q").has(NEEDS_REPAIR));
    assert_eq!(f.attr("q", NEEDS_REPAIR, "findingState"), Value::Null);
}

#[test]
fn settle_finding_leaves_a_task_of_someone_else_alone() {
    let f = Fake::new();
    f.project_named("q", "active");
    f.admin();
    finding_on(&f, "q", "open", "- [repair] x");
    f.set("q", TASK, "role", json!("fibu:clerk"));
    let out = dispatch(&f.caller(), "settleFinding", &json!({ "project": "q" })).unwrap();
    assert_eq!(out["removed"], json!(false));
    assert!(f.obj("q").has(TASK));
}

#[test]
fn conversion_of_a_cancelled_project_that_is_archived_keeps_both_types() {
    let f = Fake::new();
    f.project_named("q", "cancelled");
    f.state
        .borrow_mut()
        .objects
        .get_mut("q")
        .unwrap()
        .types
        .push((ARCHIVED.into(), false));
    f.set("q", ARCHIVED, "archivedAt", json!("2026-11-01T00:00:00Z"));
    upgrade_from(&f, "0.5.0", "0.6.0").unwrap();
    // the cancellation is never lost: Cancelled beside Archived
    assert!(f.obj("q").has(ARCHIVED) && f.obj("q").has(CANCELLED));
    assert_eq!(f.attr("q", PROJECT, "status"), Value::Null);
    assert!(!f.obj("q").has(NEEDS_REPAIR));
    // reopened, it is cancelled, not live
    f.admin();
    let out = dispatch(&f.caller(), "reopenProject", &json!({ "project": "q" })).unwrap();
    assert_eq!(out["states"], json!(["cancelled"]));
    assert!(!f.obj("q").has(ARCHIVED) && f.obj("q").has(CANCELLED));
}

#[test]
fn a_new_version_puts_projects_the_queue_gave_up_on_back_into_it() {
    let f = Fake::new();
    stock_040(&f);
    upgrade(&f, None);
    f.state.borrow_mut().broken_writes.insert("dep".into());
    drain(&f);
    assert_eq!(f.attr("q", NEEDS_REPAIR, "failures"), json!(FAILURE_LIMIT));
    f.state.borrow_mut().broken_writes.clear();
    let out = upgrade_from(&f, "0.6.0", "0.6.1").unwrap();
    assert_eq!(out["requeued"], json!(1));
    assert!(
        !f.obj("q").has(NEEDS_REPAIR),
        "repaired by the queue after the upgrade"
    );
}

// ---------- cloneProject ----------

/// The copy `cloneProject` answers for `p`.
fn copy_of(f: &Fake, p: &str, params: Value) -> Result<Value, String> {
    let mut params = params;
    params["project"] = json!(p);
    op(f, "cloneProject", params)
}

#[test]
fn clone_project_copies_steps_dependencies_and_parties_with_rooms_and_groups_of_its_own() {
    let f = Fake::new();
    let (p, parts) = closable(&f);
    let (s, t, d) = (parts[0].clone(), parts[1].clone(), parts[2].clone());
    let out = copy_of(&f, &p, json!({ "name": "Alpha 2" })).unwrap();
    let c = out["project"].as_str().unwrap().to_string();
    assert_ne!(c, p);
    assert_eq!(out["from"], json!(p));
    assert_eq!(f.attr(&c, PROJECT, "name"), json!("Alpha 2"));
    // an active copy: no state types, in a project room below `projects`, not the archive
    assert!(state_types(&f, &c).is_empty(), "{:?}", state_types(&f, &c));
    let room = f.refs(&c, "room");
    assert_eq!(room.len(), 1);
    assert_ne!(room, f.refs(&p, "room"));
    assert_eq!(f.refs(&room[0], "parent"), vec!["room-projects"]);
    assert_eq!(out["room"], json!(room[0]));
    assert_eq!(f.refs(&c, "attachedRoom").len(), 1);
    assert_eq!(f.refs(&c, "generalRoom").len(), 1);
    // the same people in the same roles, through the copy's own groups
    assert_eq!(f.members(&f.find(&c, "manager").unwrap()), vec!["me"]);
    assert_eq!(f.members(&f.find(&c, "members").unwrap()), vec!["ann"]);
    assert_eq!(f.refs(&c, "parties").len(), f.refs(&p, "parties").len());
    // the steps with rooms of their own and no lead (a copy is a create like any other), the
    // dependency between the copies
    let steps = f.refs(&c, "steps");
    assert_eq!(steps.len(), 2);
    for x in &steps {
        assert!(!f.refs(&p, "steps").contains(x));
        let r = f.refs(x, "room");
        assert_eq!(r.len(), 1, "{x}");
        assert_eq!(f.refs(&r[0], "parent"), room, "below the copy's room");
        assert_eq!(f.room_kind(&r[0]).as_deref(), Some("projects:step"), "{x}");
    }
    let cs = steps
        .iter()
        .find(|x| f.attr(x, STEP, "name") == f.attr(&s, STEP, "name"))
        .unwrap();
    // the source's lead stays the source's: the copy's lead is set as for a new step
    assert_eq!(f.refs(&s, "stepLead"), vec!["lee"]);
    assert!(f.refs(cs, "stepLead").is_empty());
    let ct = steps.iter().find(|x| *x != cs).unwrap();
    assert!(f.refs(ct, "stepLead").is_empty());
    let deps = f.refs(ct, "predecessorLinks");
    assert_eq!(deps.len(), 1);
    assert_ne!(deps[0], d);
    assert_eq!(f.refs(&deps[0], "predecessor"), vec![cs.clone()]);
    // the kernel created every part in `projects`; each lies in the copy's project room now, and
    // only there of its own, where the copy's members read it
    for x in steps.iter().chain(&deps).chain(&f.refs(&c, "parties")) {
        assert_eq!(f.obj(x).placements(), room, "{x}");
    }
    let members = f.find(&c, "members").unwrap();
    assert_eq!(profiles_at(&f, &members, &room[0]), vec!["projects:member"]);
    // the end state holds: plan, rooms and the manager rule, and the parties
    check(&f, &tx(PROJECT, &c, &["create"])).unwrap();
    for x in &steps {
        check(&f, &tx(STEP, x, &["create"])).unwrap();
    }
    check(&f, &tx(DEPENDENCY, &deps[0], &["create"])).unwrap();
    check_parties_of(&f, &c).unwrap();
    // areas are not copied; the source is as it was
    assert!(f.refs(&c, "areas").is_empty());
    assert_eq!(f.refs(&p, "steps"), vec![s.clone(), t.clone()]);
    assert_eq!(state_types(&f, &p), vec![ARCHIVED]);
}

#[test]
fn clone_project_copies_a_closed_project_as_an_active_one_without_attachments() {
    let f = Fake::new();
    let (p, _) = closable(&f);
    f.put("mail", obj(DOCUMENT, "room-dms", json!({ "title": "Re" })));
    f.link("projects:Project.attachments", &p, "mail");
    archive_for_good(&f, &p).unwrap();
    let c = copy_of(&f, &p, json!({})).unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!f.obj(&c).frozen);
    assert!(state_types(&f, &c).is_empty());
    assert!(f.refs(&c, "attachments").is_empty());
    assert_eq!(f.attr(&c, PROJECT, "name"), f.attr(&p, PROJECT, "name"));
}

#[test]
fn clone_project_leaves_out_the_parties_named_for_an_area() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let auditor = tenant_role(&f, "tenant:auditor", "read", json!({}));
    person(&f, "kim");
    f.caller()
        .order(&area_party(&f, &p, &costs, &auditor, "kim"))
        .unwrap();
    let before = f.refs(&p, "parties").len();
    let c = copy_of(&f, &p, json!({})).unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(f.refs(&c, "parties").len(), before - 1);
    // the source's area keeps its party and seat
    let r = f.refs(&costs, "room")[0].clone();
    assert!(
        f.seat_holders_of(&r, "informed")
            .contains(&"kim".to_string())
    );
    assert_eq!(f.refs(&p, "parties").len(), before);
}

#[test]
fn clone_project_needs_the_manager_or_an_administrator() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = copy_of(&f, &p, json!({})).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert!(
        f.orders()
            .iter()
            .all(|(_, o)| !o.to_string().contains("\"clone\""))
    );
}

#[test]
fn clone_project_refuses_a_finding_and_a_changed_version() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.state.borrow_mut().objects.get_mut(&p).unwrap().version = Some(4);
    let e = copy_of(&f, &p, json!({ "expectVersions": { p.clone(): 3 } })).unwrap_err();
    assert_eq!(error_id(&e), "version.changed");
    finding_on(&f, &p, "open", "- [ ] check");
    let e = copy_of(&f, &p, json!({})).unwrap_err();
    assert_eq!(error_id(&e), "projects.open_finding");
}

#[test]
fn an_area_is_not_cloned_directly() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let e = f
        .caller()
        .system()
        .unwrap()
        .order(&json!([{ "op": "clone", "id": costs, "ref": "c", "room": "projects" }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "object.no_clone");
}

#[test]
fn the_fake_reads_the_clone_marks_of_the_types() {
    let m = clone_marks();
    assert!(m.not_clonable.contains(AREA) && m.not_clonable.contains(AREA_ACCESS));
    assert!(!m.not_clonable.contains(PROJECT));
    for t in [ON_HOLD, CANCELLED, ARCHIVED, NEEDS_REPAIR] {
        assert!(m.no_clone.contains(t), "{t}");
    }
    for (t, k) in [
        (PROJECT, "room"),
        (PROJECT, "generalRoom"),
        (PROJECT, "attachments"),
        (PROJECT, "removal"),
        (STEP, "attachedRoom"),
        (FOLDER, "defaultArea"),
        (folders::BASE_FOLDER, "items"),
    ] {
        assert!(
            m.fields.contains(&(t.to_string(), k.to_string())),
            "{t}.{k}"
        );
    }
}

#[test]
fn clone_project_needs_the_right_to_create_a_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.state
        .borrow_mut()
        .caller_lacks
        .insert(format!("create@{PROJECT}"));
    let e = copy_of(&f, &p, json!({})).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert!(e.contains("create@projects:Project"), "{e}");
}

#[test]
fn clone_project_refuses_a_step_whose_task_has_subtasks() {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.state
        .borrow_mut()
        .objects
        .get_mut(&s)
        .unwrap()
        .types
        .push((TASK.into(), false));
    f.set(&s, TASK, "title", json!("Review"));
    f.put(
        "sub",
        obj(TASK, "room-projects", json!({ "title": "Part" })),
    );
    f.link("tasks:Task.parent", "sub", &s);
    let e = copy_of(&f, &p, json!({})).unwrap_err();
    assert_eq!(error_id(&e), "projects.clone_has_subtasks");
    assert_eq!(status(&e), 409);
    assert!(e.contains(&s), "{e}");
}

#[test]
fn a_foreign_type_the_module_may_not_create_refuses_the_copy_by_name() {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.state
        .borrow_mut()
        .objects
        .get_mut(&s)
        .unwrap()
        .types
        .push(("tasks:Escalation".into(), false));
    f.state
        .borrow_mut()
        .create_denied
        .insert("tasks:Escalation".into());
    let e = copy_of(&f, &p, json!({})).unwrap_err();
    assert_eq!(error_id(&e), "projects.clone_refused");
    assert!(e.contains("tasks:Escalation"), "{e}");
}

#[test]
fn clone_project_copies_a_step_with_a_task_and_one_without() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let plain = op(
        &f,
        "addStep",
        json!({ "project": p, "name": "Plain", "start": "2026-12-06", "finish": "2026-12-08" }),
    )
    .unwrap()["step"]
        .as_str()
        .unwrap()
        .to_string();
    f.state
        .borrow_mut()
        .objects
        .get_mut(&s)
        .unwrap()
        .types
        .push((TASK.into(), false));
    f.set(&s, TASK, "title", json!("Review"));
    // as the kernel: only a step with a task has the task's ends
    assert_eq!(
        error_id(&f.caller().ends(&plain, "subtasks", 0, 10).unwrap_err()),
        "reference.unknown_end"
    );
    // `tasks` from 0.8.0-alpha.4: the task stays with the original
    tasks_marks_its_types(&f);
    let c = copy_of(&f, &p, json!({})).unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    let steps = f.refs(&c, "steps");
    assert_eq!(steps.len(), 2);
    assert!(steps.iter().all(|x| !f.obj(x).has(TASK)));
    assert!(f.obj(&s).has(TASK), "the original keeps its task");
}

#[test]
fn a_refusal_for_a_type_of_the_module_passes_as_the_kernel_gave_it() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.state.borrow_mut().create_denied.insert(STEP.into());
    let e = copy_of(&f, &p, json!({})).unwrap_err();
    assert_eq!(error_id(&e), "rights.denied");
}

/// As `tasks` from 0.8.0-alpha.4: its task types are `@noClone`.
fn tasks_marks_its_types(f: &Fake) {
    for t in [TASK, "tasks:Open", "tasks:Escalation", "tasks:Tray"] {
        f.state.borrow_mut().foreign_no_clone.insert(t.into());
    }
}

/// `s` carries a task (types and values).
fn task_at(f: &Fake, s: &str) {
    f.state
        .borrow_mut()
        .objects
        .get_mut(s)
        .unwrap()
        .types
        .push((TASK.into(), false));
    f.set(s, TASK, "subject", json!("Review"));
}

#[test]
fn a_copy_that_would_take_a_task_over_is_refused_naming_the_task() {
    // `tasks` before 0.8.0-alpha.4: the clone would take the task at the step along
    let f = Fake::new();
    let (p, s) = built(&f);
    task_at(&f, &s);
    let e = copy_of(&f, &p, json!({})).unwrap_err();
    assert_eq!(error_id(&e), "projects.clone_refused");
    assert!(e.contains(TASK), "{e}");
    // the same for a task at the project
    let f = Fake::new();
    let (p, _) = built(&f);
    task_at(&f, &p);
    assert_eq!(
        error_id(&copy_of(&f, &p, json!({})).unwrap_err()),
        "projects.clone_refused"
    );
}

#[test]
fn a_deadline_left_without_its_task_refuses_the_copy_naming_the_deadline() {
    // `tasks` 0.8.0-alpha.5: Task is `@noClone`, Deadline is not
    let f = Fake::new();
    let (p, s) = built(&f);
    task_at(&f, &s);
    f.state
        .borrow_mut()
        .objects
        .get_mut(&s)
        .unwrap()
        .types
        .push(("tasks:Deadline".into(), false));
    f.state.borrow_mut().foreign_no_clone.insert(TASK.into());
    let e = copy_of(&f, &p, json!({})).unwrap_err();
    assert_eq!(error_id(&e), "projects.clone_refused");
    assert!(e.contains("tasks:Deadline"), "{e}");
    // every violation the kernel named comes along
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(
        v["params"]["violations"][0]["error_id"],
        "type.precondition"
    );
}

#[test]
fn the_manager_rule_leaves_out_a_project_the_module_created() {
    let f = Fake::new();
    let (p, _) = built(&f);
    tasks_marks_its_types(&f);
    let c = copy_of(&f, &p, json!({})).unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    // the account of `tasks` wrote a part of the copy in its hook
    let by = |id: &str| {
        json!({ "phase": "transaction", "type": PROJECT, "page": 0, "pages": 1,
            "changed": [{ "id": id, "kinds": ["create", "part"], "deleted": false, "by": ["tasks-account", CARRIER] }] })
    };
    check(&f, &by(&c)).unwrap();
    // a project a person created still answers to the rule for every account that wrote it
    let e = check(&f, &by(&p)).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    // attaching `projects:Project` to an object the module created is no copy: still checked
    let attach = json!({ "phase": "transaction", "type": PROJECT, "page": 0, "pages": 1,
        "changed": [{ "id": c, "kinds": ["attach"], "attached": [PROJECT], "deleted": false, "by": ["tasks-account", CARRIER] }] });
    let e = check(&f, &attach).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}

/// A project folder is made by the module, or taken along by a clone of its project: a direct
/// create, an attach of the type to another object and a clone of the folder alone are refused.
#[test]
fn only_the_module_and_a_clone_of_the_project_make_a_project_folder() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let e = f
        .caller()
        .order(&json!([{ "op": "create", "ref": "pf", "room": room, "types": { PROJECT_FOLDER: { "name": "Mine" } } }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_fixed", "{e}");
    assert!(e.contains("\"op\":\"create\""), "{e}");
    // attached to a document of the project: refused, the document stays deletable
    f.put("d", obj(DOCUMENT, &room, json!({ "title": "d" })));
    let e = f
        .caller()
        .order(&json!([{ "op": "attach", "id": "d", "type": PROJECT_FOLDER, "values": { "name": "x" } }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_fixed", "{e}");
    assert!(!f.obj("d").has(PROJECT_FOLDER));
    // the folder alone, cloned: it would hang at the same project as a second project folder
    let top = f.refs(&p, "projectFolder")[0].clone();
    let e = f
        .caller()
        .order(&json!([{ "op": "clone", "id": top, "ref": "c", "room": "projects" }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_fixed", "{e}");
    // a direct clone of the whole project by an administrator of projects takes the folder along
    // (the manager holds no create on project folders, which only the module and administrators
    // of projects create)
    let f = Fake::new();
    let (p, _) = built(&f);
    admin_person(&f, "pat");
    f.state.borrow_mut().caller_as = Some("pat".into());
    let out = f
        .caller()
        .order(&json!([{ "op": "clone", "id": p, "ref": "c", "room": "projects" }]))
        .unwrap();
    let c = out["c"].as_str().unwrap().to_string();
    let folders = f.refs(&c, "projectFolder");
    assert_eq!(folders.len(), 1);
    assert_ne!(folders[0], f.refs(&p, "projectFolder")[0]);
}

#[test]
fn a_direct_clone_by_someone_who_may_not_assign_roles_is_refused() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = f
        .caller()
        .order(&json!([{ "op": "clone", "id": p, "ref": "c", "room": "projects" }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert!(e.contains("assignRoles"), "{e}");
}

#[test]
fn a_task_at_a_party_or_a_dependency_counts_as_well() {
    // a party with a task: the copy would take it over
    let f = Fake::new();
    let (p, _) = built(&f);
    let party = f.refs(&p, "parties")[0].clone();
    task_at(&f, &party);
    let e = copy_of(&f, &p, json!({})).unwrap_err();
    assert_eq!(error_id(&e), "projects.clone_refused");
    // a dependency whose task has subtasks: refused before the clone
    let f = Fake::new();
    let (p, s) = built(&f);
    let t = op(
        &f,
        "addStep",
        json!({ "project": p, "name": "Next", "start": "2026-12-06", "finish": "2026-12-08" }),
    )
    .unwrap()["step"]
        .as_str()
        .unwrap()
        .to_string();
    let d = op(
        &f,
        "addDependency",
        json!({ "predecessor": s, "successor": t }),
    )
    .unwrap()["dependency"]
        .as_str()
        .unwrap()
        .to_string();
    task_at(&f, &d);
    f.put(
        "sub",
        obj(TASK, "room-projects", json!({ "subject": "Part" })),
    );
    f.link("tasks:Task.parent", "sub", &d);
    let e = copy_of(&f, &p, json!({})).unwrap_err();
    assert_eq!(error_id(&e), "projects.clone_has_subtasks");
    assert!(e.contains(&d), "{e}");
}

// ---------- what an operation and its hooks read ----------
//
// The kernel's cost of a read grows with what it answers (`State::touched`): a `get` with every
// reference target, `ends` with every ID. These tests pin how that grows with the size of the
// plan, so that a hook does not read the same objects again for every dependency.

/// Reads and what they touched (`Fake::cost`).
type Cost = (usize, usize);

/// Reads and touches since `mark`.
fn cost_since(f: &Fake, mark: Cost) -> Cost {
    let (r, t) = f.cost();
    (r - mark.0, t - mark.1)
}

/// A new step before the step `s` of `p` (it ends before `s` starts).
fn step_before(f: &Fake, p: &str, i: usize) -> String {
    op(
        f,
        "addStep",
        json!({ "project": p, "name": format!("V{i}"), "start": "2026-11-01", "finish": "2026-11-02" }),
    )
    .unwrap()["step"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A project as `built` makes it, its step with `n` predecessors.
fn fan_in(f: &Fake, n: usize) -> (String, String, Vec<String>) {
    let (p, s) = built(f);
    let mut preds = vec![];
    for i in 0..n {
        let v = step_before(f, &p, i);
        op(
            f,
            "addDependency",
            json!({ "predecessor": v, "successor": s }),
        )
        .unwrap();
        preds.push(v);
    }
    (p, s, preds)
}

/// The cost of one more predecessor of `s`: of `addDependency` with its `before` hooks
/// (`guardPlan` on both ends), and of the transaction hooks the kernel runs at the end of that
/// order (`checkPlan` on the dependency and on both steps, `checkParties` on the project, which
/// gets `part`).
fn add_dependency_cost(f: &Fake, p: &str, s: &str, i: usize) -> (Cost, Cost) {
    let v = step_before(f, p, 1000 + i);
    let mark = f.cost();
    let d = op(
        f,
        "addDependency",
        json!({ "predecessor": v, "successor": s }),
    )
    .unwrap()["dependency"]
        .as_str()
        .unwrap()
        .to_string();
    let operation = cost_since(f, mark);
    let mark = f.cost();
    check(f, &tx_all(DEPENDENCY, &[(&d, &["create", "link"][..])])).unwrap();
    check(
        f,
        &tx_all(STEP, &[(s, &["link", "part"][..]), (&v, &["link"][..])]),
    )
    .unwrap();
    let caller = f.caller();
    let sys = caller.system().unwrap();
    dispatch(sys.as_ref(), "checkParties", &tx(PROJECT, p, &["part"])).unwrap();
    (operation, cost_since(f, mark))
}

#[test]
fn adding_a_dependency_reads_little_more_for_each_dependency_the_successor_has() {
    let f = Fake::new();
    let (p, s, _) = fan_in(&f, 0);
    let mut at = BTreeMap::new();
    for i in 0..=40 {
        at.insert(i, add_dependency_cost(&f, &p, &s, i));
    }
    for n in [0, 10, 20, 40] {
        let (operation, hooks) = at[&n];
        eprintln!(
            "addDependency, {n} dependencies at the successor: operation {operation:?}, transaction hooks {hooks:?} (reads, touched)"
        );
    }
    // the guard before a link at the successor, on its own (of a dependency the module reads)
    let room = f.refs(&p, "room")[0].clone();
    f.put("new", obj(DEPENDENCY, &room, json!({})));
    let mark = f.cost();
    guard(&f, DEPENDENCY, "link", "new", "successor", &s).unwrap();
    let guard_cost = cost_since(&f, mark);
    eprintln!("guardPlan at a successor with 81 dependencies: {guard_cost:?}");
    // per dependency the successor has: the operation reads no more objects, and touches the
    // successor's lists only; the transaction hooks read each dependency and predecessor about
    // once (0.7.0: 1 read and 12 touched in the operation, 5 reads and 31 touched in the hooks;
    // 0.7.1: 0 and 5, 2 and 13; at 40 dependencies the hooks 110 reads and 598 touched, the guard
    // 3 reads and 51 touched). The bounds leave about a fifth above the values measured.
    let per = |k: fn(&(Cost, Cost)) -> usize| (k(&at[&40]) - k(&at[&20])) / 20;
    assert_eq!(per(|c| c.0.0), 0, "operation reads");
    assert!(per(|c| c.0.1) <= 6, "operation touched {}", per(|c| c.0.1));
    assert!(per(|c| c.1.0) <= 2, "hook reads {}", per(|c| c.1.0));
    assert!(per(|c| c.1.1) <= 15, "hooks touched {}", per(|c| c.1.1));
    let hooks_at_40 = at[&40].1;
    assert!(
        hooks_at_40.0 <= 135 && hooks_at_40.1 <= 720,
        "hooks at 40 dependencies {hooks_at_40:?}"
    );
    // the guard reads one end of the successor, not its view with every dependency (and the
    // dependency itself without its references, whether the module's account reads it)
    assert!(guard_cost.0 <= 5 && guard_cost.1 <= 65, "{guard_cost:?}");
}

#[test]
fn cloning_a_step_with_twenty_dependencies_reads_each_object_about_once() {
    let f = Fake::new();
    let (_, s, preds) = fan_in(&f, 20);
    let (mark, orders) = (f.cost(), f.orders().len());
    let caller = f.caller();
    let sys = caller.system().unwrap();
    let out = sys
        .order(&json!([{ "op": "clone", "id": s, "ref": "c", "room": "projects" }]))
        .unwrap();
    let c = out["c"].as_str().unwrap().to_string();
    let settle = cost_since(&f, mark);
    let settle_orders = f.orders().len() - orders;
    let deps = f.refs(&c, "predecessorLinks");
    assert_eq!(deps.len(), 20);
    let mark = f.cost();
    let entries: Vec<(&str, &[&str])> =
        deps.iter().map(|d| (d.as_str(), &["create"][..])).collect();
    check(&f, &tx_all(DEPENDENCY, &entries)).unwrap();
    let on_dependencies = cost_since(&f, mark);
    let mark = f.cost();
    let mut entries: Vec<(&str, &[&str])> = vec![(c.as_str(), &["create", "part"][..])];
    entries.extend(preds.iter().map(|v| (v.as_str(), &["link"][..])));
    check(&f, &tx_all(STEP, &entries)).unwrap();
    let on_steps = cost_since(&f, mark);
    eprintln!(
        "clone of a step with 20 dependencies: settleAccess {settle:?} in {settle_orders} orders, checkPlan on the dependencies {on_dependencies:?}, on the steps {on_steps:?} (reads, touched)"
    );
    // 0.7.0: settleAccess touched 1122 in 50 orders (two per dependency), checkPlan 2947 on the
    // dependencies (each read once per dependency) and 2406 on the steps. 0.7.1: settleAccess 73
    // reads and 214 touched in 29 orders, checkPlan 64 and 166 on the dependencies, 147 and 546 on
    // the steps. The bounds leave about a fifth above these.
    assert!(settle_orders <= 30, "{settle_orders} orders");
    // 0.8.0-alpha.3: settleAccess 107 and 225 in 26 orders, as each copied dependency reads its
    // source's successor once (a copy of a dependency alone is checked as a link to the plan)
    assert!(
        settle.0 <= 130 && settle.1 <= 270,
        "settleAccess {settle:?}"
    );
    assert!(
        on_dependencies.0 <= 80 && on_dependencies.1 <= 200,
        "checkPlan on dependencies {on_dependencies:?}"
    );
    assert!(
        on_steps.0 <= 180 && on_steps.1 <= 660,
        "checkPlan on steps {on_steps:?}"
    );
}

#[test]
fn remove_step_with_seventy_dependencies_takes_calls_of_few_deletes() {
    let f = Fake::new();
    f.project(&[("s0", "2026-12-01", "2026-12-02", "planned")]);
    for i in 1..=70 {
        f.step(
            &format!("t{i:02}"),
            "p",
            "2026-12-03",
            "2026-12-04",
            "planned",
        );
        f.dependency(&format!("d{i:02}"), "s0", &format!("t{i:02}"), 0);
    }
    let out = until_done(&f, "removeStep", json!({ "id": "s0" }), 0);
    let per: Vec<u64> = out
        .iter()
        .map(|a| a["removedDependencies"].as_u64().unwrap())
        .collect();
    eprintln!(
        "removeStep with 70 dependencies: {} calls, dependencies deleted per call {per:?}",
        out.len()
    );
    assert_eq!(per.iter().sum::<u64>(), 70);
    assert!(
        per.iter().all(|n| *n as usize <= BUDGET / DEPENDENCY_COST),
        "{per:?}"
    );
    assert!(!f.exists("s0"));
}

#[test]
fn a_second_dependency_is_found_from_both_lists_without_reading_the_dependencies() {
    let f = Fake::new();
    let mut steps = vec![("v", "2026-11-01", "2026-11-02", "planned")];
    let names: Vec<String> = (0..30).map(|i| format!("x{i:02}")).collect();
    for n in &names {
        steps.push((n.as_str(), "2026-11-01", "2026-11-02", "planned"));
    }
    steps.push(("s", "2026-12-01", "2026-12-05", "planned"));
    f.project(&steps);
    // the predecessor has many successors, the successor many predecessors
    for (i, n) in names.iter().enumerate() {
        f.dependency(&format!("vx{i:02}"), "v", n, 0);
        f.dependency(&format!("xs{i:02}"), n, "s", 0);
    }
    f.dependency("vs", "v", "s", 0);
    check(&f, &tx(DEPENDENCY, "vs", &["create"])).unwrap();
    f.dependency("vs2", "v", "s", 0);
    let mark = f.cost();
    let e = check(&f, &tx(DEPENDENCY, "vs2", &["create"])).unwrap_err();
    let reads = cost_since(&f, mark).0;
    assert_eq!(error_id(&e), "projects.dependency_exists");
    assert_eq!(
        serde_json::from_str::<Value>(&e).unwrap()["params"]["dependency"],
        json!("vs")
    );
    assert!(reads < 15, "{reads} reads");
    // the operation finds it the same way
    let e = op(
        &f,
        "addDependency",
        json!({ "predecessor": "v", "successor": "s" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.dependency_exists");
}

// ---------- taking someone out of a role needs the right to assign roles ----------

/// An account that may write the project's parties (here: through no seat, as with the profile
/// `projects:manager` assigned directly at the project room) but holds no seat `manager` and does
/// not administer projects: it may not name, and it may not take anyone out either.
/// An order built from the stand-in, the member's party, the manager's party and the project.
type OrderOf = fn(&Fake, &str, &str, &str) -> Value;

#[test]
fn a_writer_without_the_seat_manager_neither_unlinks_who_nor_takes_the_project_over() {
    // each case on a project of its own: a refused order is not taken back by the stand-in
    let cases: [(&str, OrderOf); 4] = [
        // the member's party: unlinking who
        (
            "unlink who",
            |_, member, _, _| json!([{ "op": "unlink", "id": member, "end": "who", "target": "ann" }]),
        ),
        // the manager's party: unlink the manager and name oneself in one order, refused at the
        // unlink, while the seat `manager` still holds the manager
        ("take over", |_, _, mgr, _| {
            json!([
                { "op": "unlink", "id": mgr, "end": "who", "target": "me" },
                { "op": "link", "reference": "projects:Party.who", "from": mgr, "to": "bob" },
            ])
        }),
        // naming oneself alone, as before
        (
            "link who",
            |_, _, mgr, _| json!([{ "op": "link", "reference": "projects:Party.who", "from": mgr, "to": "bob", "replace": true }]),
        ),
        // the role of a filled party, unlinked and another one linked
        ("relink role", |f, member, _, _| {
            json!([
                { "op": "unlink", "id": member, "end": "role", "target": role_of(f, KEY_MEMBER) },
                { "op": "link", "reference": "projects:Party.role", "from": member, "to": role_of(f, KEY_CONTRIBUTOR) },
            ])
        }),
    ];
    for (name, ops) in cases {
        let f = Fake::new();
        let (p, _) = built(&f);
        let room = f.refs(&p, "room")[0].clone();
        person(&f, "bob");
        let member = party_id(&f, &p, KEY_MEMBER, "ann");
        let mgr_party = f
            .refs(&p, "parties")
            .into_iter()
            .find(|x| f.refs(x, "role") == vec![role_of(&f, KEY_MANAGER)])
            .unwrap();
        f.state.borrow_mut().caller_as = Some("bob".into());
        let e = f
            .caller()
            .order(&ops(&f, &member, &mgr_party, &p))
            .expect_err(name);
        f.state.borrow_mut().caller_as = None;
        assert_eq!(error_id(&e), "projects.not_permitted", "{name}: {e}");
        assert!(e.contains("\"art\":\"assignRoles\""), "{name}: {e}");
        // the seats as they were
        assert_eq!(f.seat_holders_of(&room, "manager"), vec!["me"], "{name}");
        assert_eq!(f.seat_holders_of(&room, "members"), vec!["ann"], "{name}");
    }
}

/// The role a takeover by a role swap reaches for: a role of the module, or a role of the tenant
/// without access in the project that an area entry opens an area to.
fn swap_target(f: &Fake, p: &str, key: &str) -> String {
    if key != "area" {
        return role_of(f, key);
    }
    let costs = area(f, p, "Costs");
    let r = tenant_role(f, "tenant:auditor", "none", json!({}));
    entry(f, &costs, &r, "write").unwrap();
    r
}

/// A writer without the seat `manager` names itself in a party of a role without access (free: it
/// seats nobody), then links a role with access beside it and unlinks the old one. A party has one
/// role: the link is refused at once, before any seat moves, so the stand-in never sits on
/// `manager` and cannot take the real manager out after.
#[test]
fn a_second_role_linked_beside_the_first_is_refused_before_it_seats_anyone() {
    for key in [KEY_MANAGER, KEY_MEMBER, KEY_CONTRIBUTOR, "area"] {
        let f = Fake::new();
        let (p, _) = built(&f);
        let room = f.refs(&p, "room")[0].clone();
        let visitor = tenant_role(&f, "tenant:visitor", "none", json!({}));
        let target = swap_target(&f, &p, key);
        person(&f, "bob");
        f.state.borrow_mut().caller_as = Some("bob".into());
        f.caller()
            .order(&party(&f, &p, &visitor, Some("bob")))
            .unwrap();
        let x = party_id(&f, &p, "tenant:visitor", "bob");
        let mgr_party = f
            .refs(&p, "parties")
            .into_iter()
            .find(|x| f.refs(x, "role") == vec![role_of(&f, KEY_MANAGER)])
            .unwrap();
        let e = f
            .caller()
            .order(&json!([
                { "op": "link", "reference": "projects:Party.role", "from": x, "to": target },
                { "op": "unlink", "id": x, "end": "role", "target": visitor },
                { "op": "unlink", "id": mgr_party, "end": "who", "target": "me" },
            ]))
            .unwrap_err();
        f.state.borrow_mut().caller_as = None;
        assert_eq!(error_id(&e), "projects.one_role", "{key}: {e}");
        assert_eq!(f.seat_holders_of(&room, "manager"), vec!["me"], "{key}");
        assert_eq!(f.seat_holders_of(&room, "members"), vec!["ann"], "{key}");
        assert_eq!(f.refs(&mgr_party, "who"), vec!["me"], "{key}");
    }
}

/// The same swap with the old role unlinked first: giving the filled party a role with access (in
/// the project or in an area) needs the right to assign roles, which the stand-in lacks. The manager
/// does it.
#[test]
fn giving_a_filled_party_a_role_with_access_needs_the_right_to_assign_roles() {
    for key in [KEY_MANAGER, KEY_MEMBER, KEY_CONTRIBUTOR, "area"] {
        let f = Fake::new();
        let (p, _) = built(&f);
        let room = f.refs(&p, "room")[0].clone();
        let visitor = tenant_role(&f, "tenant:visitor", "none", json!({}));
        let target = swap_target(&f, &p, key);
        person(&f, "bob");
        f.state.borrow_mut().caller_as = Some("bob".into());
        f.caller()
            .order(&party(&f, &p, &visitor, Some("bob")))
            .unwrap();
        let x = party_id(&f, &p, "tenant:visitor", "bob");
        let swap = json!([
            { "op": "unlink", "id": x, "end": "role", "target": visitor },
            { "op": "link", "reference": "projects:Party.role", "from": x, "to": target },
        ]);
        let e = f.caller().order(&swap).unwrap_err();
        f.state.borrow_mut().caller_as = None;
        assert_eq!(error_id(&e), "projects.not_permitted", "{key}: {e}");
        assert!(e.contains("\"art\":\"assignRoles\""), "{key}: {e}");
        assert_eq!(f.seat_holders_of(&room, "manager"), vec!["me"], "{key}");
        assert_eq!(f.seat_holders_of(&room, "members"), vec!["ann"], "{key}");
        if key == KEY_MANAGER {
            continue;
        }
        // the manager gives the role (on a fresh party: the stand-in does not take back)
        person(&f, "kim");
        f.caller()
            .order(&party(&f, &p, &visitor, Some("kim")))
            .unwrap();
        let y = party_id(&f, &p, "tenant:visitor", "kim");
        f.caller()
            .order(&json!([
                { "op": "unlink", "id": y, "end": "role", "target": visitor },
                { "op": "link", "reference": "projects:Party.role", "from": y, "to": target },
            ]))
            .unwrap();
    }
}

/// A party that names two roles (only past the hooks: the module refuses a second role at the
/// link) is judged by all of them, never by the first one alone: it seats for the widest, it is
/// not deleted while filled, and taking its person out needs the right to assign roles.
#[test]
fn a_party_with_two_roles_is_judged_by_all_of_them() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let general = f.refs(&p, "generalRoom")[0].clone();
    let visitor = tenant_role(&f, "tenant:visitor", "none", json!({}));
    let contributor = role_of(&f, KEY_CONTRIBUTOR);
    person(&f, "kim");
    person(&f, "bob");
    f.state.borrow_mut().hooks = false;
    f.put("party-two", obj(PARTY, &room, json!({})));
    f.link("projects:Party.partyProject", "party-two", &p);
    f.link("projects:Party.role", "party-two", &visitor);
    f.link("projects:Party.role", "party-two", &contributor);
    f.link("projects:Party.who", "party-two", "kim");
    f.state.borrow_mut().hooks = true;
    // the seats: the second role counts
    dispatch(
        &f.caller(),
        "settleAccess",
        &json!({ "phase": "after", "on": "link", "type": PARTY, "id": "party-two", "end": "who", "other": "kim" }),
    )
    .unwrap();
    assert!(
        f.seat_holders_of(&general, "editors")
            .contains(&"kim".to_string())
    );
    // not deleted while filled
    let e = f
        .caller()
        .order(&json!([{ "op": "delete", "id": "party-two" }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.party_filled", "{e}");
    // taking kim out needs the right to assign roles
    f.state.borrow_mut().caller_as = Some("bob".into());
    let e = f
        .caller()
        .order(&json!([{ "op": "unlink", "id": "party-two", "end": "who", "target": "kim" }]))
        .unwrap_err();
    f.state.borrow_mut().caller_as = None;
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
}

#[test]
fn the_manager_and_an_administrator_take_people_out_and_hand_over_in_one_order() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let member = party_id(&f, &p, KEY_MEMBER, "ann");
    // the manager takes the member out
    f.caller()
        .order(&json!([{ "op": "unlink", "id": member, "end": "who", "target": "ann" }]))
        .unwrap();
    assert!(f.seat_holders_of(&room, "members").is_empty());
    // an administrator unlinks the manager and names another one in the same order
    admin_person(&f, "bob");
    person(&f, "kim");
    let mgr_party = f
        .refs(&p, "parties")
        .into_iter()
        .find(|x| f.refs(x, "role") == vec![role_of(&f, KEY_MANAGER)])
        .unwrap();
    f.state.borrow_mut().caller_as = Some("bob".into());
    f.caller()
        .order(&json!([
            { "op": "unlink", "id": mgr_party, "end": "who", "target": "me" },
            { "op": "link", "reference": "projects:Party.who", "from": mgr_party, "to": "kim" },
        ]))
        .unwrap();
    f.state.borrow_mut().caller_as = None;
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["kim"]);
}

/// A caller who writes the step (the profile `projects:lead` assigned directly at the step room)
/// but does not read the project: refused as one who may not name the lead, not as a broken step.
#[test]
fn set_step_lead_by_a_caller_who_does_not_read_the_project_is_not_permitted() {
    let f = Fake::new();
    let (p, s) = built(&f);
    person(&f, "bob");
    f.state.borrow_mut().caller_as = Some("bob".into());
    f.state.borrow_mut().hidden.insert(p.clone());
    let e = set_lead(&f, &s, Some("ann")).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    // with the seat `manager` empty as well: the project is not written either
    f.state.borrow_mut().caller_as = Some("me".into());
    let room = f.refs(&p, "room")[0].clone();
    f.caller()
        .order(&json!([{ "op": "unseat", "room": room, "seat": "manager", "holder": "me" }]))
        .unwrap();
    f.state.borrow_mut().caller_as = Some("bob".into());
    f.state.borrow_mut().read_only.insert(p.clone());
    let e = set_lead(&f, &s, Some("ann")).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
}

/// Removing an area takes the people out whose access it is: a writer without the seat `manager`
/// (allowed to delete the area through `projects:manager` assigned directly) is refused while a
/// filled party is named for the area or a filled party of a role without access is let in by an
/// entry; an area that is nobody's only access it removes. The manager removes either.
#[test]
fn removing_an_area_that_seats_anyone_needs_the_right_to_assign_roles() {
    for how in ["party", "entry", "nobody"] {
        let f = Fake::new();
        let (p, _) = built(&f);
        let costs = area(&f, &p, "Costs");
        person(&f, "kim");
        person(&f, "bob");
        let room = f.refs(&p, "room")[0].clone();
        f.put(
            "asg-bob",
            obj(
                "base:Assignment",
                &room,
                json!({ "profile": "projects:manager" }),
            ),
        );
        f.link("base:Assignment.holder", "asg-bob", "bob");
        match how {
            "party" => {
                let auditor = tenant_role(&f, "tenant:auditor", "read", json!({}));
                f.caller()
                    .order(&area_party(&f, &p, &costs, &auditor, "kim"))
                    .unwrap();
            }
            "entry" => {
                let visitor = tenant_role(&f, "tenant:visitor", "none", json!({}));
                entry(&f, &costs, &visitor, "read").unwrap();
                f.caller()
                    .order(&party(&f, &p, &visitor, Some("kim")))
                    .unwrap();
            }
            // the members keep their access in "General": an entry for their role, or none, takes
            // nobody out
            _ => {
                entry(&f, &costs, &role_of(&f, KEY_MEMBER), "write").unwrap();
            }
        }
        f.state.borrow_mut().caller_as = Some("bob".into());
        let out = op(&f, "removeArea", json!({ "id": costs }));
        f.state.borrow_mut().caller_as = None;
        if how == "nobody" {
            out.unwrap();
            continue;
        }
        let e = out.unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{how}: {e}");
        assert!(e.contains("\"art\":\"assignRoles\""), "{how}: {e}");
        assert!(f.exists(&costs), "{how}");
        op(&f, "removeArea", json!({ "id": costs })).unwrap();
        assert!(!f.exists(&costs), "{how}");
    }
}

/// A hidden caller naming a lead it cannot read is answered the same at an open and a closed
/// project: the lead is checked before the project's state.
#[test]
fn set_step_lead_checks_the_lead_before_the_state_of_a_hidden_project() {
    let f = Fake::new();
    let (p, s) = built(&f);
    person(&f, "bob");
    person(&f, "zed");
    f.state.borrow_mut().caller_as = Some("bob".into());
    f.state.borrow_mut().hidden.insert(p.clone());
    f.state.borrow_mut().hidden.insert("zed".into());
    let open = set_lead(&f, &s, Some("zed")).unwrap_err();
    f.state.borrow_mut().objects.get_mut(&p).unwrap().frozen = true;
    let closed = set_lead(&f, &s, Some("zed")).unwrap_err();
    assert_eq!(error_id(&open), "projects.bad_params", "{open}");
    assert_eq!(open, closed);
}

/// `setStepLead` for a seat's operation names a room: a caller who does not read the step it
/// belongs to learns neither the step nor its lead, also where the unseat would change nothing.
#[test]
fn set_step_lead_by_room_answers_nothing_about_a_step_the_caller_does_not_read() {
    let f = Fake::new();
    let (_, s) = built(&f);
    let room = f.refs(&s, "room")[0].clone();
    person(&f, "bob");
    f.state.borrow_mut().caller_as = Some("bob".into());
    f.state.borrow_mut().hidden.insert(s.clone());
    f.state.borrow_mut().hidden.insert(room.clone());
    for change in ["unseat", "seat"] {
        let e = dispatch(
            &f.caller(),
            "setStepLead",
            &json!({ "room": room, "seat": "lead", "holder": "ann", "change": change }),
        )
        .unwrap_err();
        assert_eq!(error_id(&e), "projects.bad_params", "{change}: {e}");
        assert!(!e.contains(&s) && !e.contains("lee"), "{change}: {e}");
    }
}

/// A caller who does not read the project learns neither its ID nor its closed state from
/// `setStepLead`: every refusal names the step only.
#[test]
fn set_step_lead_refusals_name_the_step_only_for_a_caller_who_does_not_read_the_project() {
    let f = Fake::new();
    let (p, s) = built(&f);
    person(&f, "bob");
    f.state.borrow_mut().caller_as = Some("bob".into());
    f.state.borrow_mut().hidden.insert(p.clone());
    let params = |e: &str| serde_json::from_str::<Value>(e).unwrap()["params"].clone();
    let e = set_lead(&f, &s, Some("ann")).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    assert_eq!(params(&e)["id"], json!(s), "{e}");
    assert!(!e.contains(&p), "{e}");
    // closed: still not permitted, with the step's ID
    f.state.borrow_mut().objects.get_mut(&p).unwrap().frozen = true;
    let e = set_lead(&f, &s, Some("ann")).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    assert_eq!(params(&e)["id"], json!(s), "{e}");
    assert!(!e.contains(&p), "{e}");
    // a caller who reads the project is told it is closed
    f.state.borrow_mut().caller_as = None;
    f.state.borrow_mut().hidden.remove(&p);
    let e = set_lead(&f, &s, Some("ann")).unwrap_err();
    assert_eq!(error_id(&e), "projects.frozen", "{e}");
}

// ---------- the default manager party is replaced only by whoever may assign roles ----------

/// The four steps of a takeover in one order by a writer without the seat `manager` (as with the
/// profile `projects:manager` assigned directly at the project room): a new party, linked to the
/// project, given the manager role (which would delete the default party and empty the seat), then
/// filled with the writer. Refused when the default party would go, before anything is deleted.
#[test]
fn a_writer_without_the_seat_manager_does_not_replace_the_default_manager_party() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    person(&f, "bob");
    let manager = role_of(&f, KEY_MANAGER);
    let default = f
        .refs(&p, "parties")
        .into_iter()
        .find(|x| f.attr(x, PARTY, "byDefault") == json!(true))
        .unwrap();
    f.state.borrow_mut().caller_as = Some("bob".into());
    let e = f
        .caller()
        .order(&party(&f, &p, &manager, Some("bob")))
        .unwrap_err();
    f.state.borrow_mut().caller_as = None;
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    assert!(e.contains("\"art\":\"assignRoles\""), "{e}");
    assert!(f.exists(&default));
    assert_eq!(f.refs(&default, "who"), vec!["me"]);
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["me"]);
    // the manager replaces the default party with a party of its own, as before (on a project of
    // its own: a refused order is not taken back by the stand-in)
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let manager = role_of(&f, KEY_MANAGER);
    let default = f
        .refs(&p, "parties")
        .into_iter()
        .find(|x| f.attr(x, PARTY, "byDefault") == json!(true))
        .unwrap();
    f.caller()
        .order(&party(&f, &p, &manager, Some("me")))
        .unwrap();
    assert!(!f.exists(&default));
    check_parties_of(&f, &p).unwrap();
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["me"]);
}

/// After a hand-over the manager party is no default; marking it so again, to have it replaced,
/// is refused to whoever may not assign roles, and the takeover after it as well.
#[test]
fn a_writer_without_the_seat_manager_does_not_mark_the_manager_party_default() {
    let f = Fake::new();
    let (p, _) = built_named(&f);
    let room = f.refs(&p, "room")[0].clone();
    person(&f, "bob");
    let manager = role_of(&f, KEY_MANAGER);
    let mgr_party = f
        .refs(&p, "parties")
        .into_iter()
        .find(|x| f.refs(x, "role") == vec![manager.clone()])
        .unwrap();
    assert_eq!(f.attr(&mgr_party, PARTY, "byDefault"), Value::Null);
    let mut ops =
        vec![json!({ "op": "update", "id": mgr_party, "types": { PARTY: { "byDefault": true } } })];
    ops.extend(
        party(&f, &p, &manager, Some("bob"))
            .as_array()
            .unwrap()
            .clone(),
    );
    f.state.borrow_mut().caller_as = Some("bob".into());
    let e = f.caller().order(&Value::Array(ops)).unwrap_err();
    f.state.borrow_mut().caller_as = None;
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    assert_eq!(f.attr(&mgr_party, PARTY, "byDefault"), Value::Null);
    assert_eq!(f.refs(&mgr_party, "who"), vec!["me"]);
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["me"]);
    // the manager may mark it, clearing it is free, and the module's account marks it anyway
    f.caller()
        .order(&json!([{ "op": "update", "id": mgr_party, "types": { PARTY: { "byDefault": true } } }]))
        .unwrap();
    f.state.borrow_mut().caller_as = Some("bob".into());
    f.caller()
        .order(&json!([{ "op": "update", "id": mgr_party, "types": { PARTY: { "byDefault": null } } }]))
        .unwrap();
    f.state.borrow_mut().caller_as = None;
    let caller = f.caller();
    caller
        .system()
        .unwrap()
        .order(&json!([{ "op": "update", "id": mgr_party, "types": { PARTY: { "byDefault": true } } }]))
        .unwrap();
}

// ---------- a role without access in the project that reaches an area ----------

/// A role with access `none` and an entry that opens an area to it: its filled parties sit in the
/// area room, so naming someone there, taking them out and deleting or moving such a party are
/// checked as for a role with access in the project.
#[test]
fn a_role_reaching_an_area_through_an_entry_is_checked_like_a_role_with_access() {
    // each case on a project of its own: a refused order is not taken back by the stand-in
    let setup = |f: &Fake| -> (String, String, String) {
        let (p, _) = built(f);
        person(f, "bob");
        person(f, "kim");
        let costs = area(f, &p, "Costs");
        let costs_room = f.refs(&costs, "room")[0].clone();
        let auditor = tenant_role(f, "tenant:auditor", "none", json!({}));
        entry(f, &costs, &auditor, "read").unwrap();
        (p, costs_room, auditor)
    };
    let kim_reads = |f: &Fake, room: &str| {
        f.seat_holders_of(room, "informed")
            .contains(&"kim".to_string())
    };
    // (a) naming someone needs the right to assign roles
    let f = Fake::new();
    let (p, costs_room, auditor) = setup(&f);
    f.state.borrow_mut().caller_as = Some("bob".into());
    let e = f
        .caller()
        .order(&party(&f, &p, &auditor, Some("kim")))
        .unwrap_err();
    f.state.borrow_mut().caller_as = None;
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    assert!(!kim_reads(&f, &costs_room));
    // (b) taking kim out needs it as well, and a filled party is not deleted directly; (c) nor
    // does it leave its project
    type Case = (&'static str, fn(&str, &str) -> Value, &'static str);
    let cases: [Case; 3] = [
        (
            "unlink who",
            |x, _| json!([{ "op": "unlink", "id": x, "end": "who", "target": "kim" }]),
            "projects.not_permitted",
        ),
        (
            "delete",
            |x, _| json!([{ "op": "delete", "id": x }]),
            "projects.party_filled",
        ),
        (
            "unlink partyProject",
            |x, p| json!([{ "op": "unlink", "id": x, "end": "partyProject", "target": p }]),
            "projects.party_filled",
        ),
    ];
    for (name, ops, want) in cases {
        let f = Fake::new();
        let (p, costs_room, auditor) = setup(&f);
        // the manager names kim: kim reads the area
        f.caller()
            .order(&party(&f, &p, &auditor, Some("kim")))
            .unwrap();
        assert!(kim_reads(&f, &costs_room), "{name}");
        let x = party_id(&f, &p, "tenant:auditor", "kim");
        f.state.borrow_mut().caller_as = Some("bob".into());
        let e = f.caller().order(&ops(&x, &p)).expect_err(name);
        f.state.borrow_mut().caller_as = None;
        assert_eq!(error_id(&e), want, "{name}: {e}");
        assert!(f.exists(&x), "{name}");
        assert!(kim_reads(&f, &costs_room), "{name}");
        // the manager takes kim out, which ends the seat
        if name != "unlink who" {
            f.caller()
                .order(&json!([{ "op": "unlink", "id": x, "end": "who", "target": "kim" }]))
                .unwrap();
            assert!(!kim_reads(&f, &costs_room), "{name}");
        }
    }
    // a role reaching no area stays free to name
    let f = Fake::new();
    let (p, _, _) = setup(&f);
    let client = tenant_role(&f, "tenant:client", "none", json!({}));
    f.state.borrow_mut().caller_as = Some("bob".into());
    f.caller()
        .order(&party(&f, &p, &client, Some("kim")))
        .unwrap();
    f.state.borrow_mut().caller_as = None;
}

/// Linking `area` on the manager party (the manager in an area only) is refused at the end of
/// the order.
#[test]
fn linking_an_area_on_the_manager_party_is_refused() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let manager = role_of(&f, KEY_MANAGER);
    let mgr_party = f
        .refs(&p, "parties")
        .into_iter()
        .find(|x| f.refs(x, "role") == vec![manager.clone()])
        .unwrap();
    f.caller()
        .order(&json!([{ "op": "link", "reference": "projects:Party.area", "from": mgr_party, "to": costs }]))
        .unwrap();
    let e = check_parties_of(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.area_manager");
}

// ---------- the budget of a change of seats ----------

#[test]
fn area_cost_counts_the_seat_changes() {
    use super::seats::check_area_cost;
    // 750 + 132 x 85 = 11 970 fits, 133 seat changes do not
    check_area_cost("p", 132, 0).unwrap();
    let e = check_area_cost("p", 133, 0).unwrap_err();
    assert_eq!(error_id(&e), "projects.too_large");
    let params = &serde_json::from_str::<Value>(&e).unwrap()["params"];
    assert_eq!(params["seats"], json!(133));
    assert_eq!(params["unseats"], json!(0));
    assert_eq!(params["cost"], json!(12_055));
    assert_eq!(params["max"], json!(12_000));
    // an area and its entry for 60 parties in one order: two changes, each fits
    check_area_cost("p", 61, 0).unwrap();
    check_area_cost("p", 60, 0).unwrap();
    // unseating weighs 160 by its time: 70 people at once fit (11 950), 71 do not (12 110); 131
    // (an entry removed that gave 131 people write, measured past the kernel's limit) neither
    check_area_cost("p", 0, 70).unwrap();
    let e = check_area_cost("p", 0, 71).unwrap_err();
    let params = &serde_json::from_str::<Value>(&e).unwrap()["params"];
    assert_eq!(params["cost"], json!(12_110));
    assert_eq!(params["unseats"], json!(71));
    let e = check_area_cost("p", 0, 131).unwrap_err();
    assert_eq!(cost_param(&e), json!(21_710));
    // the measured removals of an entry: 20 and 60 people fit, 99 do not
    check_area_cost("p", 0, 20).unwrap();
    check_area_cost("p", 0, 60).unwrap();
    check_area_cost("p", 0, 99).unwrap_err();
    // both in one change: 40 seated and 50 unseated (750 + 3 400 + 8 000 = 12 150) do not fit
    check_area_cost("p", 40, 50).unwrap_err();
    check_area_cost("p", 40, 48).unwrap();
}

fn cost_param(e: &str) -> Value {
    serde_json::from_str::<Value>(e).unwrap()["params"]["cost"].clone()
}

/// Seating may wait, taking access away may not: a new area whose seats pass what one change
/// takes (`AREA_BUDGET`: 132 seats) is made, with the seats past the budget left to the repair
/// queue, which gives them in its next run.
#[test]
fn an_area_that_would_seat_too_many_people_at_once_leaves_the_rest_to_the_queue() {
    let f = Fake::new();
    let members = uuid_people(&f, 7, 132);
    let p = project_with(&f, "Crowd", &members);
    // the manager and 132 members on the seats of the new area room: 133 seat changes, 132 now
    let a = area(&f, &p, "All");
    let r = f.refs(&a, "room")[0].clone();
    let seats =
        |f: &Fake| f.seat_holders_of(&r, "manager").len() + f.seat_holders_of(&r, "informed").len();
    assert_eq!(seats(&f), 132);
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    assert_eq!(
        f.attr(&p, NEEDS_REPAIR, "repairReason"),
        json!(super::repair::REASON_SEATS)
    );
    drain_until(&f, |_| false);
    assert_eq!(seats(&f), 133);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    // one member fewer: everyone seated at once
    let f = Fake::new();
    let members = uuid_people(&f, 8, 131);
    let p = project_with(&f, "Crowd", &members);
    let a = area(&f, &p, "All");
    let r = f.refs(&a, "room")[0].clone();
    assert_eq!(f.seat_holders_of(&r, "informed").len(), 131);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

#[test]
fn remove_area_cost_counts_parties_seats_items_and_named_parties() {
    use super::seats::{REMOVE_AREA_BUDGET, RemoveAreaCost, check_remove_area_cost};
    let work = |parties: usize, seats: usize| RemoveAreaCost {
        parties,
        seats,
        ..RemoveAreaCost::default()
    };
    // the budget: the final delete within about 4.5 s at 0.95 ms a statement (a host of two cores)
    assert_eq!(REMOVE_AREA_BUDGET, 4_800);
    // an area without entries: 950 + 2 per party + 32 per seat; 113 parties with the manager fit
    // in one order (4 792), 114 do not (4 826): one seat must end first
    assert_eq!(work(113, 113).cost(), 4_792);
    assert_eq!(work(113, 113).seats_over(1), Some(0));
    assert_eq!(work(114, 114).cost(), 4_826);
    assert_eq!(work(114, 114).seats_over(1), Some(1));
    // a write entry for all of them seats each twice: 58 fit, 59 do not
    assert_eq!(work(58, 115).cost(), 4_746);
    assert_eq!(work(58, 115).seats_over(1), Some(0));
    assert_eq!(work(59, 117).cost(), 4_812);
    assert_eq!(work(59, 117).seats_over(1), Some(1));
    // 131 parties with a write entry (measured 9 698 statements in 7.24 s before the bound):
    // 9 630, so 151 seats must end first (to 112: 4 798)
    assert_eq!(work(132, 263).cost(), 9_630);
    assert_eq!(work(132, 263).seats_over(1), Some(151));
    assert!(work(132, 112).cost() <= REMOVE_AREA_BUDGET);
    assert!(work(132, 113).cost() > REMOVE_AREA_BUDGET);
    // the measurements: each estimate 6 to 12 % above
    for (w, measured) in [
        (work(11, 11), 1_180),
        (work(21, 21), 1_563),
        (work(61, 61), 2_762),
        (work(100, 100), 3_938),
        (work(132, 132), 4_936),
        (work(100, 199), 6_853),
        (
            RemoveAreaCost {
                items: 50,
                ..work(11, 11)
            },
            5_495,
        ),
        (
            RemoveAreaCost {
                named: 10,
                ..work(21, 21)
            },
            5_323,
        ),
    ] {
        let c = w.cost() as f64;
        let above = c / measured as f64 - 1.0;
        assert!((0.05..=0.15).contains(&above), "{c} against {measured}");
    }
    // seats alone are never a refusal: removeArea takes them off in parts
    check_remove_area_cost("a", "p", &work(132, 263), 1).unwrap();
    check_remove_area_cost("a", "p", &work(400, 800), 1).unwrap();
    // content and the parties named for the area count, and no part takes them away: in a
    // project of 11 parties 38 items fit in one order (4 744); 39 to 42 go once seats are off
    // (the parts take readers off until the rest fits), 43 are refused (950 + 22 + 32 + 3 870 =
    // 4 874 with the manager's seat alone)
    let items = |n| RemoveAreaCost {
        items: n,
        ..work(11, 11)
    };
    assert_eq!(items(38).cost(), 4_744);
    assert_eq!(items(38).seats_over(1), Some(0));
    assert_eq!(items(39).seats_over(1), Some(2));
    assert_eq!(items(42).seats_over(1), Some(10));
    check_remove_area_cost("a", "p", &items(42), 1).unwrap();
    let e = check_remove_area_cost("a", "p", &items(43), 1).unwrap_err();
    assert_eq!(error_id(&e), "projects.too_large");
    let params = &serde_json::from_str::<Value>(&e).unwrap()["params"];
    assert_eq!(params["cost"], json!(5_194));
    assert_eq!(params["max"], json!(REMOVE_AREA_BUDGET));
    assert_eq!(params["items"], json!(43));
    assert_eq!(params["id"], json!("a"));
    // named parties with 10 members: 8 fit in one order (4 796), 9 once their seats are off,
    // 10 are refused (5 664)
    let named = |n| RemoveAreaCost {
        named: n,
        ..work(11 + n, 11 + n)
    };
    assert_eq!(named(8).cost(), 4_796);
    assert_eq!(named(8).seats_over(1), Some(0));
    assert_eq!(named(9).cost(), 5_230);
    check_remove_area_cost("a", "p", &named(9), 1).unwrap();
    let e = check_remove_area_cost("a", "p", &named(10), 1).unwrap_err();
    assert_eq!(cost_param(&e), json!(5_664));
    // with seats to take off as well, only what no part takes away counts: 40 items and 300
    // seats go in parts (950 + 22 + 3 600 + 32 = 4 604 without the seats but the manager's)
    let both = RemoveAreaCost {
        items: 40,
        ..work(11, 300)
    };
    check_remove_area_cost("a", "p", &both, 1).unwrap();
    assert!(both.seats_over(1).unwrap() > 0);
}

/// A large area with a write entry is taken apart by removeArea in parts: each call unseats at
/// most 60 holders and marks the area, and the call that fits deletes it. Removing the entry
/// itself, which moves 131 people from `editors` to `informed` in one change (131 unseats, the
/// seats past the budget left to the queue), is refused before any seat.
#[test]
fn remove_area_takes_a_large_area_apart_in_parts() {
    use super::seats::REMOVE_AREA_PART;
    let f = Fake::new();
    let (p, a, r, x) = area_of_editors(&f, 9, 131);
    // the entry removed at once would unseat 131 editors: refused before any seat (in a stand-in
    // of its own, which keeps a refused order's earlier writes)
    {
        let g = Fake::new();
        let (_, a, r, x) = area_of_editors(&g, 9, 131);
        let n = g.orders().len();
        let e = g
            .caller()
            .order(&json!([
                { "op": "unlink", "id": x, "end": "accessArea", "target": a },
                { "op": "delete", "id": x },
            ]))
            .unwrap_err();
        assert_eq!(error_id(&e), "projects.too_large", "{e}");
        let params = &serde_json::from_str::<Value>(&e).unwrap()["params"];
        assert_eq!(params["unseats"], json!(131));
        assert_eq!(params["cost"], json!(21_710));
        assert!(
            g.orders()[n..]
                .iter()
                .all(|(_, o)| !o.to_string().contains("\"unseat\"")),
            "no seat written"
        );
        assert_eq!(g.seat_holders_of(&r, "editors").len(), 131);
        // so is the access narrowed from write to read: a seat is a role, so 131 people move
        let g = Fake::new();
        let (_, _, _, x) = area_of_editors(&g, 9, 131);
        let e = g
            .caller()
            .order(&json!([{ "op": "update", "id": x, "types": { AREA_ACCESS: { "access": "read" } } }]))
            .unwrap_err();
        assert_eq!(error_id(&e), "projects.too_large", "{e}");
    }
    // removeArea: 132 seats (the manager and 131 editors), 5 438 estimated, 20 must end; the
    // first call takes 20 editors off (to 112 seats: 4 798)
    let n = f.orders().len();
    let out = op(&f, "removeArea", json!({ "id": a })).unwrap();
    assert_eq!(out["done"], json!(false), "{out}");
    assert_eq!(out["unseated"], json!(20));
    assert_eq!(out["seats"], json!(112));
    assert!(out["unseated"].as_u64().unwrap() as usize <= REMOVE_AREA_PART);
    // one order of the module: the mark and the unseats, nothing deleted
    let written: Vec<Value> = f.orders()[n..].iter().map(|(_, o)| o.clone()).collect();
    assert_eq!(written.len(), 1, "{written:?}");
    assert!(f.exists(&a) && f.exists(&r));
    assert_eq!(f.attr(&a, AREA, "removing"), json!(true));
    assert_eq!(f.seat_holders_of(&r, "editors").len(), 111);
    assert!(f.seat_holders_of(&r, "informed").is_empty());
    // meanwhile the hooks seat nobody new in its room: a settle of the areas leaves it as it is
    let other = area(&f, &p, "Other");
    assert_eq!(f.refs(&other, "room").len(), 1);
    assert_eq!(f.seat_holders_of(&r, "editors").len(), 111);
    // the second call fits: the area and its room go, with every seat
    let out = op(&f, "removeArea", json!({ "id": a })).unwrap();
    assert_eq!(out["done"], json!(true), "{out}");
    assert!(!f.exists(&a) && !f.exists(&r) && !f.exists(&x));
}

/// An area larger still goes in several parts of at most 60 unseated each, and no seat is left
/// behind.
#[test]
fn remove_area_in_parts_unseats_at_most_a_part_per_call() {
    use super::seats::REMOVE_AREA_PART;
    let f = Fake::new();
    // 200 members, added in orders of ten parties after the entry: 200 editors
    let (p, a, r, _) = area_of_editors(&f, 10, 200);
    let mut calls = 0;
    loop {
        let before: usize = ["manager", "informed", "editors"]
            .iter()
            .map(|s| f.seat_holders_of(&r, s).len())
            .sum();
        let out = op(&f, "removeArea", json!({ "id": a })).unwrap();
        calls += 1;
        if out["done"] == json!(true) {
            break;
        }
        let n = out["unseated"].as_u64().unwrap() as usize;
        assert!(n > 0 && n <= REMOVE_AREA_PART, "{out}");
        let after: usize = ["manager", "informed", "editors"]
            .iter()
            .map(|s| f.seat_holders_of(&r, s).len())
            .sum();
        assert_eq!(before - after, n);
        assert!(calls < 10);
    }
    // 201 seats, 7 784 estimated: 94 must end first, in two parts (60, 34), then the call that
    // deletes
    assert_eq!(calls, 3);
    assert!(!f.exists(&a) && !f.exists(&r));
    assert_eq!(f.refs(&p, "parties").len(), 201);
}

/// Only the module marks an area `removing`, at an update or a create.
#[test]
fn only_the_module_marks_an_area_for_removal() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let a = area(&f, &p, "Costs");
    let e = f
        .caller()
        .order(&json!([{ "op": "update", "id": a, "types": { AREA: { "removing": true } } }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.use_operation", "{e}");
    let room = f.refs(&p, "room")[0].clone();
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "a", "room": room, "types": { AREA: { "name": "X", "removing": true } } },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.use_operation", "{e}");
    // a rename passes
    f.caller()
        .order(&json!([{ "op": "update", "id": a, "types": { AREA: { "name": "Kosten" } } }]))
        .unwrap();
}

/// Unlinking the role of an entry settles nothing: the order links another role (which settles
/// once) or the kernel refuses it at its end; an entry unlinked from its area without its role
/// settles.
#[test]
fn unlinking_the_role_of_an_entry_settles_at_the_next_link() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let a = area(&f, &p, "Costs");
    let r = f.refs(&a, "room")[0].clone();
    let member = role_of(&f, KEY_MEMBER);
    let x = entry(&f, &a, &member, "write").unwrap();
    assert_eq!(f.seat_holders_of(&r, "editors"), vec!["ann"]);
    // the role unlinked alone: nothing unseated (the kernel refuses such an order at its end)
    f.caller()
        .order(&json!([{ "op": "unlink", "id": x, "end": "accessRole", "target": member }]))
        .unwrap();
    assert_eq!(f.seat_holders_of(&r, "editors"), vec!["ann"]);
    // then unlinked from its area and deleted: the area rooms follow
    f.caller()
        .order(&json!([
            { "op": "unlink", "id": x, "end": "accessArea", "target": a },
            { "op": "delete", "id": x },
        ]))
        .unwrap();
    assert!(f.seat_holders_of(&r, "editors").is_empty());
    // a role replaced in one order (unlink, link): settled once, at the link
    let room = f.refs(&a, "room")[0].clone();
    let out = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "x2", "room": room, "types": { AREA_ACCESS: { "access": "write" } } },
            { "op": "link", "reference": "projects:AreaAccess.accessArea", "from": "x2", "to": a },
            { "op": "link", "reference": "projects:AreaAccess.accessRole", "from": "x2", "to": member },
        ]))
        .unwrap();
    let x = out["x2"].as_str().unwrap().to_string();
    assert_eq!(f.seat_holders_of(&r, "editors"), vec!["ann"]);
    let visitor = tenant_role(&f, "tenant:visitor", "none", json!({}));
    f.caller()
        .order(&json!([
            { "op": "unlink", "id": x, "end": "accessRole", "target": member },
            { "op": "link", "reference": "projects:AreaAccess.accessRole", "from": x, "to": visitor },
        ]))
        .unwrap();
    assert!(f.seat_holders_of(&r, "editors").is_empty());
}

#[test]
fn an_entry_seats_its_role_whichever_end_is_linked_first() {
    let member = |f: &Fake| role_of(f, KEY_MEMBER);
    // its area first, then its role (as `entry` does): the link of the role seats
    let f = Fake::new();
    let (p, _) = built(&f);
    let a = area(&f, &p, "Costs");
    let r = f.refs(&a, "room")[0].clone();
    assert!(f.seat_holders_of(&r, "editors").is_empty());
    entry(&f, &a, &member(&f), "write").unwrap();
    assert_eq!(f.seat_holders_of(&r, "editors"), vec!["ann"]);
    // its role first, then its area: the link of the area seats
    let f = Fake::new();
    let (p, _) = built(&f);
    let a = area(&f, &p, "Costs");
    let r = f.refs(&a, "room")[0].clone();
    let room = f.refs(&a, "room")[0].clone();
    f.caller()
        .order(&json!([
            { "op": "create", "ref": "x", "room": room, "types": { AREA_ACCESS: { "access": "write" } } },
            { "op": "link", "reference": "projects:AreaAccess.accessRole", "from": "x", "to": member(&f) },
            { "op": "link", "reference": "projects:AreaAccess.accessArea", "from": "x", "to": a },
        ]))
        .unwrap();
    assert_eq!(f.seat_holders_of(&r, "editors"), vec!["ann"]);
    // the entry unlinked from its area: it gives nothing any more
    let x = f.refs(&a, "accessEntries")[0].clone();
    f.caller()
        .order(&json!([{ "op": "unlink", "id": x, "end": "accessArea", "target": a }]))
        .unwrap();
    assert!(f.seat_holders_of(&r, "editors").is_empty());
}

// ---------- cost of the large calls, as the stand-in counts it ----------

/// Runs `call` and answers its reads, the reference targets its views listed (`State::touched`)
/// and the operations its orders wrote, by kind.
fn cost_of(f: &Fake, call: impl FnOnce()) -> (usize, usize, BTreeMap<String, usize>) {
    let (r0, t0) = f.cost();
    let n0 = f.orders().len();
    call();
    let (r1, t1) = f.cost();
    let mut ops: BTreeMap<String, usize> = BTreeMap::new();
    for (_, o) in &f.orders()[n0..] {
        let list = if o.is_object() { &o["ops"] } else { o };
        for x in list.as_array().into_iter().flatten() {
            *ops.entry(x["op"].as_str().unwrap_or("?").to_string())
                .or_default() += 1;
        }
    }
    (r1 - r0, t1 - t0, ops)
}

/// `n` person accounts with IDs as the kernel gives them, as many projects' parties name.
fn uuid_people(f: &Fake, tag: u32, n: usize) -> Vec<String> {
    (0..n)
        .map(|i| {
            let id = format!("00000000-0000-4000-9{tag:03x}-{i:012x}");
            person(f, &id);
            id
        })
        .collect()
}

/// A project managed by the caller with `members` as member parties: ten named at creation, the
/// others in orders of ten parties each.
fn project_with(f: &Fake, name: &str, members: &[String]) -> String {
    let first: Vec<&String> = members.iter().take(10).collect();
    let p = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": name, "projectManager": "me", "projectMembers": first }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    let member = role_of(f, KEY_MEMBER);
    for chunk in members[first.len()..].chunks(10) {
        let ops: Vec<Value> = chunk
            .iter()
            .flat_map(|w| party(f, &p, &member, Some(w)).as_array().unwrap().clone())
            .collect();
        f.caller().order(&Value::Array(ops)).unwrap();
    }
    p
}

/// The figures of the large calls of the runtime checks C153 and C155, and of createProject and
/// cloneProject, printed for the record (`cargo test -- --ignored --nocapture cost_report`).
#[test]
#[ignore]
fn cost_report() {
    let print = |name: &str, (r, t, ops): (usize, usize, BTreeMap<String, usize>)| {
        println!("COST {name}: reads {r}, touched {t}, ops {ops:?}");
    };
    // createProject with 10 members
    let f = Fake::new();
    let people = uuid_people(&f, 1, 10);
    print(
        "createProject 10 members",
        cost_of(&f, || {
            dispatch(
                &f.caller(),
                "createProject",
                &json!({ "name": "Ten", "projectManager": "me", "projectMembers": people }),
            )
            .unwrap();
        }),
    );
    // 30 members, 10 steps with a lead each: archive and reopen (larger is refused by the budget)
    let f = Fake::new();
    let members = uuid_people(&f, 2, 30);
    let leads = uuid_people(&f, 3, 10);
    let p = project_with(&f, "Big", &members);
    for (i, l) in leads.iter().enumerate() {
        dispatch(
            &f.caller(),
            "addStep",
            &json!({ "project": p, "name": format!("S{i}"), "start": "2026-12-01", "finish": "2026-12-05", "stepLead": l }),
        )
        .unwrap();
    }
    print(
        "closeProject 30x10",
        cost_of(&f, || {
            op(&f, "closeProject", json!({ "project": p })).unwrap();
        }),
    );
    print(
        "reopenProject 30x10",
        cost_of(&f, || {
            op(&f, "reopenProject", json!({ "project": p })).unwrap();
        }),
    );
    // 40 members: an area, then an entry giving the members write there
    let f = Fake::new();
    let members = uuid_people(&f, 4, 40);
    let p = project_with(&f, "Areas", &members);
    let mut costs = String::new();
    print(
        "area, 40 parties",
        cost_of(&f, || {
            costs = area(&f, &p, "Costs");
        }),
    );
    let member = role_of(&f, KEY_MEMBER);
    print(
        "entry member write, 40 parties",
        cost_of(&f, || {
            entry(&f, &costs, &member, "write").unwrap();
        }),
    );
    // cloneProject of a project with 7 steps and 3 parties
    let f = Fake::new();
    let members = uuid_people(&f, 5, 2);
    let p = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "Seven", "projectManager": "me", "projectMembers": members }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    for i in 0..7 {
        dispatch(
            &f.caller(),
            "addStep",
            &json!({ "project": p, "name": format!("S{i}"), "start": "2026-12-01", "finish": "2026-12-05", "stepLead": members[i % 2] }),
        )
        .unwrap();
    }
    print(
        "cloneProject 7 steps",
        cost_of(&f, || {
            copy_of(&f, &p, json!({ "name": "Seven 2" })).unwrap();
        }),
    );
}

// ---------- reference policies: one target per end, whatever else the object names ----------

/// The reference ends `i3cm/types/projects.ts` declares, as `type.end`, with those a folder type
/// inherits from `base:Folder` (`parent`, `of`, `items`).
fn declared_ends() -> BTreeSet<String> {
    let src = include_str!("../../../i3cm/types/projects.ts");
    let mut out = BTreeSet::new();
    let mut class = String::new();
    for line in src.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("export class ") {
            class = format!("projects:{}", rest.split_whitespace().next().unwrap());
            if rest.contains("extends BaseFolder") {
                for e in ["parent", "of", "items"] {
                    out.insert(format!("{class}.{e}"));
                }
            }
        } else if line.starts_with("  ") && l.contains(": Ref<") && !l.starts_with('*') {
            let before = &l[..l.find(": Ref<").unwrap()];
            let name = before
                .split_whitespace()
                .last()
                .unwrap()
                .split(['?', '!'])
                .next()
                .unwrap();
            out.insert(format!("{class}.{name}"));
        }
    }
    out
}

/// Every reference end of the module's types has a policy (`ends::POLICIES`), and every policy
/// names a declared end; the guards are wired in `module.ts` (a link guard for every end that
/// refuses a second target, an unlink guard for the ends the module keeps or sets once); and the
/// table of `docs/developer/hooks.md` names each end with its policy.
#[test]
fn every_reference_end_has_a_policy_its_guard_and_its_row_in_the_documentation() {
    let declared = declared_ends();
    let listed: BTreeSet<String> = ends::POLICIES
        .iter()
        .map(|(t, e, ..)| format!("{t}.{e}"))
        .collect();
    assert_eq!(listed.len(), ends::POLICIES.len(), "an end listed twice");
    let missing: Vec<&String> = declared.difference(&listed).collect();
    assert!(missing.is_empty(), "ends without a policy: {missing:?}");
    let unknown: Vec<&String> = listed.difference(&declared).collect();
    assert!(
        unknown.is_empty(),
        "policies of no declared end: {unknown:?}"
    );
    let manifest = include_str!("../../../i3cm/module.ts");
    let hook = |t: &str, on: &str, end: &str, op: &str| {
        let inherited = ["parent", "of", "items"].contains(&end);
        manifest.lines().any(|l| {
            let l = l.trim();
            let typed = l.contains(&format!("type: \"{t}\""))
                || (inherited && l.contains("type: \"base:Folder\""));
            typed
                && l.contains(&format!("on: \"{on}\""))
                && l.contains(&format!("end: \"{end}\""))
                && l.contains(&format!("op: \"{op}\""))
        })
    };
    let docs = include_str!("../../../docs/developer/hooks.md");
    for (t, end, p, op) in ends::POLICIES {
        use ends::Policy::*;
        let ons: &[&str] = match p {
            Module | Once | Within => &["link", "unlink"],
            OnceDetach | Replace => &["link"],
            Handover => &["link", "unlink"],
            Free | Derived => &[],
        };
        for on in ons {
            let phase_op = if p == Handover { "settleAccess" } else { op };
            assert!(
                hook(t, on, end, phase_op),
                "{t}.{end} ({}): no hook {phase_op} on {on}",
                p.name()
            );
        }
        let row = format!("| `{t}.{end}` | {} |", p.name());
        assert!(docs.contains(&row), "hooks.md lacks the row {row}");
    }
}

/// A second project B the caller `me` only reads: `kim` manages it.
fn foreign_project(f: &Fake) -> String {
    person(f, "kim");
    let b = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "Beta", "projectManager": "me" }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    op(f, "handOverProject", json!({ "project": b, "to": "kim" })).unwrap();
    f.state.borrow_mut().read_only.insert(b.clone());
    b
}

/// The manager of project A only reads project B. A party in A's manager role is linked to B as
/// a second project, to be named with its own manager and settled on B's manager seat: the second
/// project is refused at once, whatever the party names, before anyone sits anywhere.
#[test]
fn a_party_never_names_a_second_project_so_no_manager_is_carried_into_another() {
    let f = Fake::new();
    let (a, _) = built(&f);
    let b = foreign_project(&f);
    let room_a = f.refs(&a, "room")[0].clone();
    let room_b = f.refs(&b, "room")[0].clone();
    let manager = role_of(&f, KEY_MANAGER);
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "q", "room": room_a, "types": { PARTY: {} } },
            { "op": "link", "reference": "projects:Party.partyProject", "from": "q", "to": a },
            { "op": "link", "reference": "projects:Party.role", "from": "q", "to": manager },
            { "op": "link", "reference": "projects:Party.partyProject", "from": "q", "to": b },
            { "op": "link", "reference": "projects:Party.who", "from": "q", "to": "me" },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.end_set", "{e}");
    assert_eq!(f.seat_holders_of(&room_b, "manager"), vec!["kim"]);
    // the module's account is refused a second project as well
    let f = Fake::new();
    let (a, _) = built(&f);
    let b = foreign_project(&f);
    let u = party_id_unfilled(&f, &a);
    let caller = f.caller();
    let sys = caller.system().unwrap();
    let e = sys
        .order(&json!([{ "op": "link", "reference": "projects:Party.partyProject", "from": u, "to": b }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.end_set", "{e}");
}

/// An unfilled party of the member role in `p`, added by the caller.
fn party_id_unfilled(f: &Fake, p: &str) -> String {
    let member = role_of(f, KEY_MEMBER);
    let ops = party(f, p, &member, None);
    let x = ops[0]["ref"].as_str().unwrap().to_string();
    let out = f.caller().order(&ops).unwrap();
    out[x.as_str()].as_str().unwrap().to_string()
}

/// The way to a full settle of a project the caller only reads: a party linked to it and
/// unlinked again. Its first project needs write on it or the right to assign roles there, and only
/// the module's account unlinks a party's project.
#[test]
fn a_party_is_not_linked_to_a_project_the_caller_only_reads_nor_unlinked_from_its_own() {
    let f = Fake::new();
    let (a, _) = built(&f);
    let b = foreign_project(&f);
    let room_a = f.refs(&a, "room")[0].clone();
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "q2", "room": room_a, "types": { PARTY: {} } },
            { "op": "link", "reference": "projects:Party.partyProject", "from": "q2", "to": b },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    assert!(e.contains("partyProject"), "{e}");
    // in its own project: an unfilled party stays there
    let u = party_id_unfilled(&f, &a);
    let e = f
        .caller()
        .order(&json!([{ "op": "unlink", "id": u, "end": "partyProject", "target": a }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.end_set", "{e}");
    assert_eq!(f.refs(&u, "partyProject"), vec![a.clone()]);
}

/// A party created into the parties of a project with `sameWholeAs` gets its project inside the
/// create, without a link event: the create hook asks the same as the link.
#[test]
fn a_party_created_into_a_project_the_caller_only_reads_is_refused() {
    let f = Fake::new();
    let (a, _) = built(&f);
    let b = foreign_project(&f);
    let room_a = f.refs(&a, "room")[0].clone();
    let model = party_id(&f, &b, KEY_MANAGER, "kim");
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "w", "room": room_a, "sameWholeAs": model, "types": { PARTY: {} } },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    // in a project the caller manages it is a party as any other
    let f = Fake::new();
    let (a, _) = built(&f);
    let room_a = f.refs(&a, "room")[0].clone();
    let model = party_id(&f, &a, KEY_MEMBER, "ann");
    let out = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "w", "room": room_a, "sameWholeAs": model, "types": { PARTY: {} } },
        ]))
        .unwrap();
    let w = out["w"].as_str().unwrap().to_string();
    assert_eq!(f.refs(&w, "partyProject"), vec![a]);
}

/// A copy of a party alone lands in its source's project without a link event: who may not add a
/// party there is refused.
#[test]
fn a_copy_of_a_party_alone_needs_the_right_to_add_a_party_there() {
    let f = Fake::new();
    let (a, _) = built(&f);
    let u = party_id_unfilled(&f, &a);
    person(&f, "bob");
    f.state.borrow_mut().read_only.insert(a.clone());
    f.state.borrow_mut().caller_as = Some("bob".into());
    let room_a = f.refs(&a, "room")[0].clone();
    let e = f
        .caller()
        .order(&json!([{ "op": "clone", "id": u, "ref": "c", "room": room_a }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
}

/// A plain folder created into a folder of a project (`sameWholeAs`) hangs below the module's
/// folders without the link that the guard sees: the transaction check on the whole refuses it.
#[test]
fn a_plain_folder_created_into_a_folder_of_a_project_is_refused() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let offers = folder_in(&f, &p, "Offers", None);
    let room = f.refs(&p, "room")[0].clone();
    let top = f.refs(&p, "projectFolder")[0].clone();
    // the kernel runs the link hook of the new folder's link to its parent (`new`): refused there
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "plain", "room": room, "sameWholeAs": offers, "types": { "base:Folder": { "name": "Plain" } } },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_plain", "{e}");
    // a kernel that runs no link hook for it: the transaction hook of the whole the new folder is
    // a part of refuses it at the end of the order
    f.state.borrow_mut().old_kernel = true;
    f.caller()
        .order(&json!([
            { "op": "create", "ref": "plain2", "room": room, "sameWholeAs": offers, "types": { "base:Folder": { "name": "Plain" } } },
        ]))
        .unwrap();
    f.state.borrow_mut().old_kernel = false;
    let caller = f.caller();
    let sys = caller.system().unwrap();
    let e = dispatch(
        sys.as_ref(),
        "checkFolders",
        &tx(PROJECT_FOLDER, &top, &["part"]),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_plain", "{e}");
    dispatch(
        sys.as_ref(),
        "checkFolders",
        &tx(FOLDER, &offers, &["part"]),
    )
    .unwrap();
    // a folder of projects created so by someone who does not manage the project
    person(&f, "bob");
    f.state.borrow_mut().caller_as = Some("bob".into());
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "sneak", "room": room, "sameWholeAs": offers, "types": { FOLDER: { "name": "Sneak" } } },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
}

/// A writer of the project unlinks the project room (a check that reads the room would pass
/// without it), or links a second one: the rooms are the module's.
#[test]
fn nobody_but_the_module_links_or_unlinks_the_rooms_of_a_project_a_step_or_an_area() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let x = area(&f, &p, "Costs");
    person(&f, "bob");
    let cases: Vec<(String, &str)> = vec![
        (p.clone(), "room"),
        (p.clone(), "attachedRoom"),
        (p.clone(), "generalRoom"),
        (s.clone(), "room"),
        (s.clone(), "attachedRoom"),
        (x.clone(), "room"),
    ];
    f.state.borrow_mut().caller_as = Some("bob".into());
    for (id, end) in cases {
        let target = f.refs(&id, end)[0].clone();
        let e = f
            .caller()
            .order(&json!([{ "op": "unlink", "id": id, "end": end, "target": target }]))
            .unwrap_err();
        assert_eq!(error_id(&e), "projects.end_fixed", "unlink {end}: {e}");
        assert_eq!(f.refs(&id, end), vec![target.clone()], "{end}");
        let t = if id == p {
            "projects:Project"
        } else if id == s {
            "projects:Step"
        } else {
            "projects:Area"
        };
        let e = f
            .caller()
            .order(&json!([{ "op": "link", "reference": format!("{t}.{end}"), "from": id, "to": "room-root" }]))
            .unwrap_err();
        assert_eq!(error_id(&e), "projects.end_fixed", "link {end}: {e}");
    }
    // the manager party still decides who assigns roles: bob names nobody
    let mgr = party_id(&f, &p, KEY_MANAGER, "me");
    let e = f
        .caller()
        .order(
            &json!([{ "op": "link", "reference": "projects:Party.who", "from": mgr, "to": "bob", "replace": true }]),
        )
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
}

/// Every end of one target that a guard keeps to one refuses a second target while one is
/// linked, for the project's manager and the module's account alike, whatever else the object
/// names.
#[test]
fn every_end_of_one_target_refuses_a_second_target() {
    // (case, the order of a second link, the expected error)
    type Case = fn(&Fake, &Fixture) -> Value;
    struct Fixture {
        p: String,
        p2: String,
        s: String,
        u: String,
        x: String,
        y: String,
        entry: String,
        dep: String,
        s2: String,
        folder: String,
    }
    let cases: [(&str, Case, &str); 11] = [
        (
            "partyProject",
            |_, x| json!([{ "op": "link", "reference": "projects:Party.partyProject", "from": x.u, "to": x.p2 }]),
            "projects.end_set",
        ),
        (
            "role",
            |f, x| json!([{ "op": "link", "reference": "projects:Party.role", "from": x.u, "to": role_of(f, KEY_CONTRIBUTOR) }]),
            "projects.one_role",
        ),
        (
            "area",
            |_, x| json!([{ "op": "link", "reference": "projects:Party.area", "from": x.u, "to": x.y }]),
            "projects.end_taken",
        ),
        (
            "areaProject",
            |_, x| json!([{ "op": "link", "reference": "projects:Area.areaProject", "from": x.x, "to": x.p2 }]),
            "projects.area_moves",
        ),
        (
            "accessArea",
            |_, x| json!([{ "op": "link", "reference": "projects:AreaAccess.accessArea", "from": x.entry, "to": x.y }]),
            "projects.area_moves",
        ),
        (
            "accessRole",
            |f, x| json!([{ "op": "link", "reference": "projects:AreaAccess.accessRole", "from": x.entry, "to": role_of(f, KEY_CONTRIBUTOR) }]),
            "projects.end_taken",
        ),
        (
            "stepProject",
            |_, x| json!([{ "op": "link", "reference": "projects:Step.stepProject", "from": x.s, "to": x.p2 }]),
            "projects.end_taken",
        ),
        (
            "successor",
            |_, x| json!([{ "op": "link", "reference": "projects:Dependency.successor", "from": x.dep, "to": x.s }]),
            "projects.end_taken",
        ),
        (
            "predecessor",
            |_, x| json!([{ "op": "link", "reference": "projects:Dependency.predecessor", "from": x.dep, "to": x.s2 }]),
            "projects.end_taken",
        ),
        (
            "defaultArea",
            |_, x| json!([{ "op": "link", "reference": "projects:Folder.defaultArea", "from": x.folder, "to": x.y }]),
            "projects.end_taken",
        ),
        (
            "unlink partyProject",
            |_, x| json!([{ "op": "unlink", "id": x.u, "end": "partyProject", "target": x.p }]),
            "projects.end_set",
        ),
    ];
    for as_module in [false, true] {
        for (name, order, want) in cases {
            if as_module && name.starts_with("unlink") {
                continue;
            }
            let f = Fake::new();
            let (p, s) = built(&f);
            let p2 = dispatch(
                &f.caller(),
                "createProject",
                &json!({ "name": "Second", "projectManager": "me" }),
            )
            .unwrap()["project"]
                .as_str()
                .unwrap()
                .to_string();
            let x = area(&f, &p, "X");
            let y = area(&f, &p, "Y");
            let u = party_id_unfilled(&f, &p);
            f.caller()
                .order(&json!([{ "op": "link", "reference": "projects:Party.area", "from": u, "to": x }]))
                .unwrap();
            let visitor = tenant_role(&f, "tenant:visitor", "none", json!({}));
            let entry = entry(&f, &x, &visitor, "read").unwrap();
            let s2 = op(
                &f,
                "addStep",
                json!({ "project": p, "name": "Later", "start": "2026-12-08", "finish": "2026-12-09" }),
            )
            .unwrap()["step"]
                .as_str()
                .unwrap()
                .to_string();
            let s3 = op(
                &f,
                "addStep",
                json!({ "project": p, "name": "Last", "start": "2026-12-10", "finish": "2026-12-11" }),
            )
            .unwrap()["step"]
                .as_str()
                .unwrap()
                .to_string();
            let dep = op(
                &f,
                "addDependency",
                json!({ "predecessor": s, "successor": s3 }),
            )
            .unwrap()["dependency"]
                .as_str()
                .unwrap()
                .to_string();
            let folder = folder_in(&f, &p, "Offers", None);
            f.caller()
                .order(&json!([{ "op": "link", "reference": "projects:Folder.defaultArea", "from": folder, "to": x }]))
                .unwrap();
            let fx = Fixture {
                p,
                p2,
                s,
                u,
                x,
                y,
                entry,
                dep,
                s2,
                folder,
            };
            let ops = order(&f, &fx);
            let e = if as_module {
                let caller = f.caller();
                let sys = caller.system().unwrap();
                sys.order(&ops).unwrap_err()
            } else {
                f.caller().order(&ops).unwrap_err()
            };
            assert_eq!(error_id(&e), want, "{name} (module: {as_module}): {e}");
        }
    }
}

/// A party in an ambiguous state (two projects, linked past the hooks) counts for neither
/// project's seats, and gives nobody the right to assign roles; reading it as one target is refused.
#[test]
fn a_party_with_two_projects_counts_for_neither() {
    let f = Fake::new();
    let (a, _) = built(&f);
    let b = foreign_project(&f);
    let room_b = f.refs(&b, "room")[0].clone();
    let q = party_id(&f, &a, KEY_MANAGER, "me");
    f.link("projects:Party.partyProject", &q, &b);
    let caller = f.caller();
    let sys = caller.system().unwrap();
    seats::settle_project(sys.as_ref(), &b, None).unwrap();
    assert_eq!(f.seat_holders_of(&room_b, "manager"), vec!["kim"]);
    let (filled, whos) = parties::manager_authority(sys.as_ref(), &b, None).unwrap();
    assert!(filled);
    assert_eq!(whos, vec!["kim".to_string()]);
    let e = access::check_assign_roles(&f.caller(), sys.as_ref(), &b, None, "who").unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    let v = sys.get(&q).unwrap();
    assert_eq!(
        error_id(&sole_ref(&v, "partyProject").unwrap_err()),
        "projects.ambiguous"
    );
    let e = one_end(sys.as_ref(), &q, "partyProject").unwrap_err();
    assert_eq!(error_id(&e), "projects.ambiguous");
}

// ---------- parts of other modules' objects, and the free pass of a project without manager ----------

/// The manager party of `p`.
fn manager_party(f: &Fake, p: &str) -> String {
    f.refs(p, "parties")
        .into_iter()
        .find(|x| f.refs(x, "role") == vec![role_of(f, KEY_MANAGER)])
        .unwrap()
}

/// An outsider (no party, no seat) makes the manager party a part of a task of its own, to delete
/// it with that task past `guardDelete` (parts deleted with their whole run no delete hooks of
/// their own): attaching a task to the party is allowed, linking that task's `parent` is not, and
/// neither is a party created into a task's whole with a task type of its own.
#[test]
fn a_manager_party_never_becomes_a_part_of_a_task_and_so_never_goes_with_one() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let mgr = manager_party(&f, &p);
    person(&f, "bob");
    f.state.borrow_mut().caller_as = Some("bob".into());
    f.caller()
        .order(&json!([{ "op": "attach", "id": mgr, "type": TASK, "values": { "title": "x" } }]))
        .unwrap();
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "w", "room": room, "types": { TASK: { "title": "w" } } },
            { "op": "link", "reference": "tasks:Task.parent", "from": mgr, "to": "w" },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_part", "{e}");
    assert!(f.refs(&mgr, "parent").is_empty());
    // a party created into the whole of a task, carrying a task itself
    let w = f
        .caller()
        .order(&json!([{ "op": "create", "ref": "w2", "room": room, "types": { TASK: { "title": "w2" } } }]))
        .unwrap()["w2"]
        .as_str()
        .unwrap()
        .to_string();
    f.put("sub", obj(TASK, &room, json!({ "title": "sub" })));
    f.link("tasks:Task.parent", "sub", &w);
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "q", "room": room, "sameWholeAs": "sub", "types": { PARTY: {}, TASK: { "title": "q" } } },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_part", "{e}");
    // a subtask of the party's task is the task's part, not the other way round: allowed
    f.state.borrow_mut().caller_as = None;
    f.caller()
        .order(&json!([
            { "op": "create", "ref": "s", "room": room, "types": { TASK: { "title": "s" } } },
            { "op": "link", "reference": "tasks:Task.parent", "from": "s", "to": mgr },
        ]))
        .unwrap();
    assert!(f.exists(&mgr));
}

/// Kernels after 0.13.0-beta.4.1 run the delete hooks of parts deleted with a whole of another
/// module (`deletedWith`): a manager party made a part of a task past every hook (a database
/// fixture) is not deleted with the task, and a step is not either; a folder's sub-folders, parts
/// over the kernel's `parent`, run `guardFolder` each when their folder is deleted.
#[test]
fn parts_deleted_with_a_whole_of_another_module_pass_the_same_guards() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let mgr = manager_party(&f, &p);
    f.put("w", obj(TASK, &room, json!({ "title": "w" })));
    f.link("tasks:Task.parent", &mgr, "w");
    let mark = f.state.borrow().hook_log.len();
    let e = f
        .caller()
        .order(&json!([{ "op": "delete", "id": "w" }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.party_filled", "{e}");
    assert!(f.exists(&mgr) && f.exists("w"));
    let ran: Vec<(String, Value)> = f.state.borrow().hook_log[mark..].to_vec();
    assert!(
        ran.iter().any(|(h, x)| h == "guardDelete"
            && x["id"] == json!(mgr)
            && x["deletedWith"] == "w"
            && x["op"]["id"] == "w"),
        "{ran:?}"
    );
    // a step as the part of a task
    f.unlink(&mgr, "parent", "w");
    f.link("tasks:Task.parent", &s, "w");
    let e = f
        .caller()
        .order(&json!([{ "op": "delete", "id": "w" }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.use_operation", "{e}");
    assert!(f.exists(&s));
    // the module's own parts of the module's wholes run no hook of their own: a folder's
    // sub-folders hang over the kernel's `parent`, foreign to the module, and do
    let costs = folder_in(&f, &p, "Costs", None);
    let offers = folder_in(&f, &p, "Offers", Some(&costs));
    let mark = f.state.borrow().hook_log.len();
    op(&f, "removeFolder", json!({ "id": costs })).unwrap();
    assert!(!f.exists(&offers));
    let ran: Vec<(String, Value)> = f.state.borrow().hook_log[mark..].to_vec();
    assert!(
        ran.iter().any(|(h, x)| h == "guardFolder"
            && x["id"] == json!(offers)
            && x["deletedWith"] == json!(costs)),
        "{ran:?}"
    );
    // an outsider deleting a folder of the project: refused, the folder's own hook first
    let costs = folder_in(&f, &p, "Costs2", None);
    folder_in(&f, &p, "Offers2", Some(&costs));
    person(&f, "bob");
    f.state.borrow_mut().caller_as = Some("bob".into());
    let e = f
        .caller()
        .order(&json!([{ "op": "delete", "id": costs }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    assert!(f.exists(&costs));
}

/// Types of other modules beside the module's own: a document (whose `container` is a part end)
/// is refused on a party, at an attach and at a create; a second type of the module (an area
/// entry, whose `accessArea` is a part end) as well; and a type of the module is not attached to
/// an object of another module that is a part already.
#[test]
fn a_module_object_carries_no_document_and_no_second_type_of_the_module() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let mgr = manager_party(&f, &p);
    person(&f, "bob");
    f.state.borrow_mut().caller_as = Some("bob".into());
    for (id, t) in [
        (&mgr, DOCUMENT),
        (&mgr, AREA_ACCESS),
        (&s, "base:Folder"),
        (&p, "other:Record"),
    ] {
        let e = f
            .caller()
            .order(&json!([{ "op": "attach", "id": id, "type": t, "values": {} }]))
            .unwrap_err();
        assert_eq!(error_id(&e), "projects.foreign_type", "{t}: {e}");
        assert!(!f.obj(id).has(t), "{t}");
    }
    let e = f
        .caller()
        .order(&json!([{ "op": "create", "ref": "q", "room": room, "types": { PARTY: {}, DOCUMENT: { "title": "q" } } }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_type", "{e}");
    // a document gets no party type; a subtask gets none while it is a part of its task
    f.put("d", obj(DOCUMENT, &room, json!({ "title": "d" })));
    let e = f
        .caller()
        .order(&json!([{ "op": "attach", "id": "d", "type": PARTY, "values": {} }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_type", "{e}");
    f.put("w", obj(TASK, &room, json!({ "title": "w" })));
    f.put("sub", obj(TASK, &room, json!({ "title": "sub" })));
    f.link("tasks:Task.parent", "sub", "w");
    let e = f
        .caller()
        .order(&json!([{ "op": "attach", "id": "sub", "type": PARTY, "values": {} }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_part", "{e}");
    // a task with its deadline on a step, and the state types on a project, stay allowed
    f.state.borrow_mut().caller_as = None;
    f.caller()
        .order(&json!([
            { "op": "attach", "id": s, "type": TASK, "values": { "title": "t" } },
            { "op": "attach", "id": s, "type": DEADLINE, "values": {} },
        ]))
        .unwrap();
    assert!(f.obj(&s).has(TASK) && f.obj(&s).has(DEADLINE));
}

/// A plain folder is not made a part of an object of the module (`of`): it would lie in the
/// object's rooms as its part.
#[test]
fn a_plain_folder_is_not_linked_as_the_folder_of_a_module_object() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    person(&f, "bob");
    f.state.borrow_mut().caller_as = Some("bob".into());
    for (i, target) in [&p, &s].into_iter().enumerate() {
        let x = format!("pf{i}");
        let e = f
            .caller()
            .order(&json!([
                { "op": "create", "ref": x, "room": "room-root", "types": { "base:Folder": { "name": "Mine" } } },
                { "op": "link", "reference": "base:Folder.of", "from": x, "to": target },
            ]))
            .unwrap_err();
        assert_eq!(error_id(&e), "projects.end_fixed", "{e}");
    }
    // of an object of another module it stays free
    f.put("d", obj(DOCUMENT, &room, json!({ "title": "d" })));
    f.caller()
        .order(&json!([
            { "op": "create", "ref": "pf2", "room": "room-root", "types": { "base:Folder": { "name": "Doc" } } },
            { "op": "link", "reference": "base:Folder.of", "from": "pf2", "to": "d" },
        ]))
        .unwrap();
}

/// The free pass of a project whose manager party names nobody holds only while the seat
/// `manager` is empty as well. A manager party gone without its seat being emptied (as a part
/// deleted with a whole, which runs no hooks of its own) opens nothing: an outsider does not name
/// itself manager, the one still seated may assign roles.
#[test]
fn a_manager_party_gone_past_its_hooks_leaves_the_seat_and_opens_nothing() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let mgr = manager_party(&f, &p);
    // as the kernel deletes a part with its whole: no hook
    f.delete(&mgr);
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["me"]);
    person(&f, "bob");
    f.state.borrow_mut().caller_as = Some("bob".into());
    let manager = role_of(&f, KEY_MANAGER);
    let e = f
        .caller()
        .order(&party(&f, &p, &manager, Some("bob")))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    assert!(e.contains("assignRoles"), "{e}");
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["me"]);
    // the one still seated names the next manager
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    f.delete(&manager_party(&f, &p));
    person(&f, "bob");
    let manager = role_of(&f, KEY_MANAGER);
    f.caller()
        .order(&party(&f, &p, &manager, Some("bob")))
        .unwrap();
    assert!(
        f.seat_holders_of(&room, "manager")
            .contains(&"bob".to_string())
    );
}

/// A full settle of the seats follows changes that need no right to assign roles (a party naming
/// nobody moves into an area): it leaves the seat `manager` with its holders while no manager
/// party names anyone, so an outsider never empties it into the free pass. `repairAccess`, an
/// administrator's explicit repair, empties it.
#[test]
fn a_full_settle_keeps_the_manager_seat_while_no_manager_party_names_anyone() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let costs = area(&f, &p, "Costs");
    f.delete(&manager_party(&f, &p));
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["me"]);
    let n = tenant_role(&f, "tenant:visitor", "none", json!({}));
    person(&f, "bob");
    f.state.borrow_mut().caller_as = Some("bob".into());
    let out = f.caller().order(&party(&f, &p, &n, None)).unwrap();
    let x = out
        .as_object()
        .unwrap()
        .iter()
        .find(|(k, _)| k.starts_with("party-"))
        .and_then(|(_, v)| v.as_str())
        .unwrap()
        .to_string();
    f.caller()
        .order(
            &json!([{ "op": "link", "reference": "projects:Party.area", "from": x, "to": costs }]),
        )
        .unwrap();
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["me"]);
    // an administrator's repair empties the seat
    f.state.borrow_mut().caller_as = None;
    f.admin();
    let out = repair(&f, json!({ "project": p })).unwrap();
    assert!(f.seat_holders_of(&room, "manager").is_empty(), "{out}");
}

/// A dependency and a folder of a project are deleted directly only by the project's manager, an
/// administrator of projects or the module's account: a profile given directly at the project
/// room (the kernel's `delete`) is not enough.
#[test]
fn deleting_a_dependency_or_a_folder_needs_whoever_manages_the_project() {
    let f = Fake::new();
    let (p, s1) = built(&f);
    let s2 = op(
        &f,
        "addStep",
        json!({ "project": p, "name": "Next", "start": "2026-12-06", "finish": "2026-12-07" }),
    )
    .unwrap()["step"]
        .as_str()
        .unwrap()
        .to_string();
    let d = op(
        &f,
        "addDependency",
        json!({ "predecessor": s1, "successor": s2 }),
    )
    .unwrap()["dependency"]
        .as_str()
        .unwrap()
        .to_string();
    let folder = folder_in(&f, &p, "Kept", None);
    person(&f, "bob");
    f.state.borrow_mut().caller_as = Some("bob".into());
    let e = dispatch(
        &f.caller(),
        "guardDelete",
        &json!({ "phase": "before", "on": "delete", "type": DEPENDENCY, "id": d, "op": { "op": "delete", "id": d } }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    let e = dispatch(
        &f.caller(),
        "guardFolder",
        &json!({ "phase": "before", "on": "delete", "type": FOLDER, "id": folder, "op": { "op": "delete", "id": folder } }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    // the manager deletes both
    f.state.borrow_mut().caller_as = None;
    f.caller()
        .order(&json!([{ "op": "delete", "id": d }, { "op": "delete", "id": folder }]))
        .unwrap();
    assert!(!f.exists(&d) && !f.exists(&folder));
}

/// An area made outside any project, with an entry giving a role without access in the project
/// write access in the area, joins the project: a role assignment, refused to an outsider who named
/// itself in that role; the manager may.
#[test]
fn an_area_joining_its_project_is_a_role_assignment() {
    for manager_does in [false, true] {
        let f = Fake::new();
        let (p, _) = built(&f);
        let room = f.refs(&p, "room")[0].clone();
        let n = tenant_role(&f, "tenant:visitor", "none", json!({}));
        person(&f, "bob");
        // a party of a role without access, naming the outsider: free, it seats nobody
        f.caller().order(&party(&f, &p, &n, Some("bob"))).unwrap();
        if !manager_does {
            f.state.borrow_mut().caller_as = Some("bob".into());
        }
        let out = f
            .caller()
            .order(&json!([
                { "op": "create", "ref": "a3", "room": room, "types": { AREA: { "name": "Side" } } },
                { "op": "create", "ref": "e", "room": room, "types": { AREA_ACCESS: { "access": "write" } } },
                { "op": "link", "reference": "projects:AreaAccess.accessArea", "from": "e", "to": "a3" },
                { "op": "link", "reference": "projects:AreaAccess.accessRole", "from": "e", "to": n },
            ]))
            .unwrap();
        let a3 = out["a3"].as_str().unwrap().to_string();
        let join = json!([{ "op": "link", "reference": "projects:Area.areaProject", "from": a3, "to": p }]);
        if manager_does {
            f.caller().order(&join).unwrap();
            let area_room = f.refs(&a3, "room")[0].clone();
            assert_eq!(f.seat_holders_of(&area_room, "editors"), vec!["bob"]);
            continue;
        }
        let e = f.caller().order(&join).unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
        assert!(e.contains("assignRoles"), "{e}");
        // created into the project's areas (`sameWholeAs`, no link event): the same
        f.state.borrow_mut().caller_as = None;
        let model = area(&f, &p, "Costs");
        f.state.borrow_mut().caller_as = Some("bob".into());
        let e = f
            .caller()
            .order(&json!([
                { "op": "create", "ref": "a4", "room": room, "sameWholeAs": model, "types": { AREA: { "name": "Side" } } },
            ]))
            .unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    }
}

/// A party created marked `byDefault`: only who may assign roles at its project, never without one.
#[test]
fn a_party_created_marked_default_needs_the_right_to_assign_roles() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    let n = tenant_role(&f, "tenant:visitor", "none", json!({}));
    person(&f, "bob");
    f.state.borrow_mut().caller_as = Some("bob".into());
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "q", "room": room, "types": { PARTY: { "byDefault": true } } },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    let model = party_id(&f, &p, KEY_MEMBER, "ann");
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "q2", "room": room, "sameWholeAs": model, "types": { PARTY: { "byDefault": true } } },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    // the manager may
    f.state.borrow_mut().caller_as = None;
    let out = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "q3", "room": room, "sameWholeAs": model, "types": { PARTY: { "byDefault": true } } },
            { "op": "link", "reference": "projects:Party.role", "from": "q3", "to": n },
        ]))
        .unwrap();
    assert!(out["q3"].is_string());
}

/// A folder moves within its project by the project's manager: the new parent is linked, then the
/// old one unlinked, in one order (up to kernel 0.13.0-beta.4 the kernel counts a second parent at
/// the end of the order only); a member may not unlink. The kernel refuses unlinking the only
/// parent of a folder that lies nowhere else (`object.last_room`); a folder that lies in a room of
/// its own as well and is left without a parent at the end of the order is refused
/// (`checkFolders`). Moved into another project that way (by who manages both) it brings no area
/// of the first along.
#[test]
fn a_folder_moves_with_a_link_of_its_new_parent_that_replaces_the_old_one() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = folder_in(&f, &p, "Costs", None);
    let offers = folder_in(&f, &p, "Offers", Some(&costs));
    let top = f.refs(&p, "projectFolder")[0].clone();
    // a member may not, neither by unlinking nor by replacing
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = f
        .caller()
        .order(&json!([{ "op": "unlink", "id": offers, "end": "parent", "target": costs }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "base:Folder.parent", "from": offers, "to": top, "replace": true }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    f.state.borrow_mut().caller_as = None;
    // a plain link of the new parent beside the old one: the kernel refuses it at the link
    let e = f
        .caller()
        .order(&json!([
            { "op": "link", "reference": "base:Folder.parent", "from": offers, "to": top },
            { "op": "unlink", "id": offers, "end": "parent", "target": costs },
        ]))
        .unwrap_err();
    assert!(e.contains("cardinality.violated"), "{e}");
    assert_eq!(f.refs(&offers, "parent"), vec![costs.clone()]);
    // the manager moves it in one step; the unlink the link makes runs the folder's guard first
    let mark = f.state.borrow().hook_log.len();
    f.caller()
        .order(&json!([{ "op": "link", "reference": "base:Folder.parent", "from": offers, "to": top, "replace": true }]))
        .unwrap();
    assert_eq!(f.refs(&offers, "parent"), vec![top.clone()]);
    let ran: Vec<(String, Value)> = f.state.borrow().hook_log[mark..].to_vec();
    let unlink = ran
        .iter()
        .position(|(h, p)| h == "guardFolder" && p["on"] == "unlink" && p["op"]["replace"] == true);
    let link = ran
        .iter()
        .position(|(h, p)| h == "guardFolder" && p["on"] == "link" && p["op"]["replace"] == true);
    assert!(unlink.is_some() && unlink < link, "{ran:?}");
    let caller = f.caller();
    let sys = caller.system().unwrap();
    dispatch(
        sys.as_ref(),
        "checkFolders",
        &tx(FOLDER, &offers, &["unlink", "link"]),
    )
    .unwrap();
    // the only parent unlinked: the kernel refuses a part left in no room
    let e = f
        .caller()
        .order(&json!([{ "op": "unlink", "id": offers, "end": "parent", "target": top }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "object.last_room", "{e}");
    // a folder left without a parent at the end of an order: refused
    let room = f.refs(&p, "room")[0].clone();
    f.put("loose", obj(FOLDER, &room, json!({ "name": "Loose" })));
    let e = dispatch(
        sys.as_ref(),
        "checkFolders",
        &tx(FOLDER, "loose", &["unlink"]),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_moves", "{e}");
}

/// A folder that follows its new parent into rooms it does not lie in yet (another project's
/// room) needs `place` there, which no profile of people holds: a direct link of the new parent
/// with `replace` passes `guardFolder` for who manages both projects, and the kernel refuses it
/// (`rights.denied`, `art: "place"`). `moveFolder` checks the caller and links as the module's
/// account: by who manages both, judged as hanging a folder in, so no default area of the first
/// project comes along.
#[test]
fn a_folder_moves_into_another_project_only_through_move_folder_for_who_manages_both() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let (q, _) = built(&f);
    let costs = folder_in(&f, &p, "Costs", None);
    let offers = folder_in(&f, &p, "Offers", Some(&costs));
    let top_p = f.refs(&p, "projectFolder")[0].clone();
    let top_q = f.refs(&q, "projectFolder")[0].clone();
    let room_p = f.refs(&p, "room")[0].clone();
    let room_q = f.refs(&q, "room")[0].clone();
    // a plain link into the other project, beside the old parent: a folder stays in its project
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "base:Folder.parent", "from": costs, "to": top_q }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_moves", "{e}");
    // with `replace`, directly: the kernel asks `place` in the other project's room
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "base:Folder.parent", "from": costs, "to": top_q, "replace": true }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "rights.denied", "{e}");
    assert_eq!(
        serde_json::from_str::<Value>(&e).unwrap()["params"]["art"],
        json!("place")
    );
    assert_eq!(f.refs(&costs, "parent"), vec![top_p.clone()]);
    assert!(!f.placed(&costs).contains(&room_q));
    // the manager of both moves it with its sub-folder through the operation, as `system`
    let mark = f.state.borrow().writes.len();
    let out = op(
        &f,
        "moveFolder",
        json!({ "folder": costs, "parent": top_q }),
    )
    .unwrap();
    assert_eq!(out["moved"], json!(true));
    assert_eq!(out["project"], json!(q));
    assert_eq!(f.refs(&costs, "parent"), vec![top_q.clone()]);
    assert!(f.placed(&costs).contains(&room_q));
    assert!(!f.placed(&costs).contains(&room_p));
    assert!(f.placed(&offers).contains(&room_q));
    let writes: Vec<&'static str> = f.state.borrow().writes[mark..]
        .iter()
        .map(|(w, _, _)| *w)
        .collect();
    assert!(
        !writes.is_empty() && writes.iter().all(|w| *w == "system"),
        "{writes:?}"
    );
    // again: it hangs there already
    let out = op(
        &f,
        "moveFolder",
        json!({ "folder": costs, "parent": top_q }),
    )
    .unwrap();
    assert_eq!(out["moved"], json!(false));
    // into a project the caller only reads: refused before anything is written
    let b = foreign_project(&f);
    let top_b = f.refs(&b, "projectFolder")[0].clone();
    let e = op(
        &f,
        "moveFolder",
        json!({ "folder": costs, "parent": top_b }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    assert_eq!(f.refs(&costs, "parent"), vec![top_q.clone()]);
    // out of a project the caller only reads, into its own: refused as well
    let mine = folder_in(&f, &q, "Mine", None);
    let theirs = {
        let room_b = f.refs(&b, "room")[0].clone();
        let mut o = obj(FOLDER, &room_b, json!({ "name": "Theirs" }));
        folder_shape(&mut o);
        f.put("theirs", o);
        f.link("base:Folder.parent", "theirs", &top_b);
        "theirs".to_string()
    };
    let e = op(
        &f,
        "moveFolder",
        json!({ "folder": theirs, "parent": mine }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    assert_eq!(f.refs(&theirs, "parent"), vec![top_b]);
    // a folder with a default area of its project: refused in the other one
    let f = Fake::new();
    let (p, _) = built(&f);
    let (q, _) = built(&f);
    let costs = folder_in(&f, &p, "Costs", None);
    let side = area(&f, &p, "Side");
    f.caller()
        .order(&json!([{ "op": "link", "reference": "projects:Folder.defaultArea", "from": costs, "to": side }]))
        .unwrap();
    let top = f.refs(&p, "projectFolder")[0].clone();
    let foreign = f.refs(&q, "projectFolder")[0].clone();
    let e = op(
        &f,
        "moveFolder",
        json!({ "folder": costs, "parent": foreign }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.area_foreign", "{e}");
    assert_eq!(f.refs(&costs, "parent"), vec![top]);
}

/// `moveFolder` within a project: by its manager, also below a folder that lies in an area's
/// room, which a direct link of the new parent cannot reach (`place` there). A member may not;
/// the folder never comes below itself; at most 200 sub-folders come along; the project folder
/// does not move; an archived project keeps its folders.
#[test]
fn move_folder_moves_within_a_project_and_refuses_cycles_and_large_trees() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let top = f.refs(&p, "projectFolder")[0].clone();
    let costs = folder_in(&f, &p, "Costs", None);
    let offers = folder_in(&f, &p, "Offers", Some(&costs));
    let g = folder_in(&f, &p, "G", None);
    // within the same rooms the direct link still works (guardFolder, as before)
    f.caller()
        .order(&json!([{ "op": "link", "reference": "base:Folder.parent", "from": offers, "to": g, "replace": true }]))
        .unwrap();
    assert_eq!(f.refs(&offers, "parent"), vec![g.clone()]);
    // and through the operation
    let out = op(
        &f,
        "moveFolder",
        json!({ "folder": offers, "parent": costs }),
    )
    .unwrap();
    assert_eq!(
        (out["moved"].clone(), out["project"].clone()),
        (json!(true), json!(p))
    );
    assert_eq!(f.refs(&offers, "parent"), vec![costs.clone()]);
    // below a folder in an area: the area's room is one the folder does not lie in yet
    let side = area(&f, &p, "Side");
    let side_room = f.refs(&side, "room")[0].clone();
    f.caller()
        .order(&json!([{ "op": "link", "reference": "projects:Folder.defaultArea", "from": g, "to": side }]))
        .unwrap();
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "base:Folder.parent", "from": offers, "to": g, "replace": true }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "rights.denied", "{e}");
    op(&f, "moveFolder", json!({ "folder": offers, "parent": g })).unwrap();
    assert_eq!(f.refs(&offers, "parent"), vec![g.clone()]);
    assert!(f.placed(&offers).contains(&side_room));
    // a member may not
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = op(&f, "moveFolder", json!({ "folder": offers, "parent": top })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    f.state.borrow_mut().caller_as = None;
    assert_eq!(f.refs(&offers, "parent"), vec![g.clone()]);
    // no cycle: not below itself, not below one of its sub-folders
    for to in [&g, &offers] {
        let e = op(&f, "moveFolder", json!({ "folder": g, "parent": to })).unwrap_err();
        assert_eq!(error_id(&e), "projects.folder_cycle", "{e}");
        assert_eq!(status(&e), 409);
    }
    // the project folder is no projects:Folder; the new parent is a folder
    let e = op(&f, "moveFolder", json!({ "folder": top, "parent": g })).unwrap_err();
    assert_eq!(error_id(&e), "projects.wrong_type", "{e}");
    let e = op(&f, "moveFolder", json!({ "folder": g, "parent": p })).unwrap_err();
    assert_eq!(error_id(&e), "projects.wrong_type", "{e}");
    // 200 sub-folders come along, 201 do not
    let room = f.refs(&p, "room")[0].clone();
    let max = folders::MAX_SUB_FOLDERS;
    folder_tree(&f, &room, "big", max);
    f.caller()
        .order(
            &json!([{ "op": "link", "reference": "base:Folder.parent", "from": "big", "to": top }]),
        )
        .unwrap();
    op(
        &f,
        "moveFolder",
        json!({ "folder": "big", "parent": costs }),
    )
    .unwrap();
    assert_eq!(f.refs("big", "parent"), vec![costs.clone()]);
    let mut o = obj(FOLDER, &room, json!({ "name": "extra" }));
    folder_shape(&mut o);
    f.put("extra", o);
    f.link("base:Folder.parent", "extra", &format!("big-{max}"));
    // as guardFolder bounds a move: the same error
    let e = op(&f, "moveFolder", json!({ "folder": "big", "parent": top })).unwrap_err();
    assert_eq!(error_id(&e), "projects.too_many_folders", "{e}");
    assert_eq!(
        serde_json::from_str::<Value>(&e).unwrap()["params"]["max"],
        json!(max)
    );
    assert_eq!(f.refs("big", "parent"), vec![costs.clone()]);
    // expectVersions names the folder and the new parent, nothing else
    let e = op(
        &f,
        "moveFolder",
        json!({ "folder": offers, "parent": top, "expectVersions": { p.clone(): 1 } }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.bad_params", "{e}");
    let out = op(
        &f,
        "moveFolder",
        json!({ "folder": offers, "parent": g, "expectVersions": { g.clone(): 1, offers.clone(): 1 } }),
    )
    .unwrap();
    assert_eq!(out["moved"], json!(false));
    // an archived project keeps its folders where they are
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    let e = op(&f, "moveFolder", json!({ "folder": offers, "parent": top })).unwrap_err();
    assert_eq!(error_id(&e), "projects.completed", "{e}");
    assert_eq!(f.refs(&offers, "parent"), vec![g.clone()]);
    // a closed one answers so
    archive_for_good(&f, &p).unwrap();
    let e = op(&f, "moveFolder", json!({ "folder": offers, "parent": top })).unwrap_err();
    assert_eq!(error_id(&e), "projects.frozen", "{e}");
    assert_eq!(f.refs(&offers, "parent"), vec![g]);
}

/// A dependency is a part of its successor and lies in its step room: hung at another successor
/// it would follow that step into its step room, which needs `place` there, and no profile of
/// people holds it. So a change of the successor is a remove and an add; the predecessor is no
/// part end and is relinked as before.
#[test]
fn a_dependency_changes_its_successor_by_remove_and_add() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let add = |name: &str| {
        op(
            &f,
            "addStep",
            json!({ "project": p, "name": name, "start": "2026-12-06", "finish": "2026-12-08" }),
        )
        .unwrap()["step"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (s2, s3) = (add("Two"), add("Three"));
    // the rule stepInRoom, which the stand-in does not apply: each step lies in its step room
    for x in [&s, &s2, &s3] {
        let r = f.refs(x, "room")[0].clone();
        f.state
            .borrow_mut()
            .objects
            .get_mut(x)
            .unwrap()
            .rule
            .push(r);
    }
    let dep = op(
        &f,
        "addDependency",
        json!({ "predecessor": s, "successor": s2 }),
    )
    .unwrap()["dependency"]
        .as_str()
        .unwrap()
        .to_string();
    let room3 = f.refs(&s3, "room")[0].clone();
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "projects:Dependency.successor", "from": dep, "to": s3, "replace": true }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "rights.denied", "{e}");
    assert_eq!(
        serde_json::from_str::<Value>(&e).unwrap()["params"]["art"],
        json!("place")
    );
    assert_eq!(f.refs(&dep, "successor"), vec![s2.clone()]);
    assert!(!f.placed(&dep).contains(&room3));
    // remove and add
    f.caller()
        .order(&json!([{ "op": "delete", "id": dep }]))
        .unwrap();
    let dep = op(
        &f,
        "addDependency",
        json!({ "predecessor": s, "successor": s3 }),
    )
    .unwrap()["dependency"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(f.placed(&dep).contains(&room3));
}

/// The manager writes area entries at the rooms of its own projects only, and every change of an
/// entry asks the right to assign roles at the entry's project: an entry of another project's area is
/// refused, also where the kernel let the write through.
#[test]
fn a_manager_does_not_change_the_entries_of_another_projects_areas() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let b = foreign_project(&f);
    let mine = area(&f, &p, "Mine");
    let contributor = role_of(&f, KEY_CONTRIBUTOR);
    let own = entry(&f, &mine, &contributor, "read").unwrap();
    f.caller()
        .order(&json!([{ "op": "update", "id": own, "types": { AREA_ACCESS: { "access": "write" } } }]))
        .unwrap();
    // an area and entry of B, made by the module's account
    let room_b = f.refs(&b, "room")[0].clone();
    let caller = f.caller();
    let sys = caller.system().unwrap();
    let out = sys
        .order(&json!([
            { "op": "create", "ref": "theirs", "room": room_b, "types": { AREA: { "name": "Theirs" } } },
            { "op": "link", "reference": "projects:Area.areaProject", "from": "theirs", "to": b },
        ]))
        .unwrap();
    let theirs = out["theirs"].as_str().unwrap().to_string();
    let theirs_room = f.refs(&theirs, "room")[0].clone();
    let out = sys
        .order(&json!([
            { "op": "create", "ref": "e", "room": theirs_room, "types": { AREA_ACCESS: { "access": "read" } } },
            { "op": "link", "reference": "projects:AreaAccess.accessArea", "from": "e", "to": theirs },
            { "op": "link", "reference": "projects:AreaAccess.accessRole", "from": "e", "to": contributor },
        ]))
        .unwrap();
    let e_b = out["e"].as_str().unwrap().to_string();
    drop(sys);
    let e = f
        .caller()
        .order(&json!([{ "op": "update", "id": e_b, "types": { AREA_ACCESS: { "access": "write" } } }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    let member = role_of(&f, KEY_MEMBER);
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "projects:AreaAccess.accessRole", "from": e_b, "to": member, "replace": true }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
}

/// Kernels after 0.13.0-beta.4.1 run the link hooks of the links a create with `sameWholeAs` and
/// a clone make, in phase `before` before the object exists, naming it in `new`: the guards judge
/// such an object as new, from the other end. Without `new`, a link at an object the module's
/// account does not read is refused rather than judged as one without links.
#[test]
fn link_guards_judge_an_object_not_made_yet_from_the_other_end() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let b = foreign_project(&f);
    // a party linked to a project the caller only reads, before the party exists
    let e = dispatch(
        &f.caller(),
        "guardParty",
        &json!({ "phase": "before", "on": "link", "type": PARTY, "end": "partyProject",
            "id": "not-yet", "other": b, "new": "id" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    dispatch(
        &f.caller(),
        "guardParty",
        &json!({ "phase": "before", "on": "link", "type": PARTY, "end": "partyProject",
            "id": "not-yet", "other": p, "new": "id" }),
    )
    .unwrap();
    // an area or entry not made yet links its whole once
    for (t, end, other) in [
        (AREA, "areaProject", p.clone()),
        (AREA_ACCESS, "accessArea", area(&f, &p, "Costs")),
    ] {
        dispatch(
            &f.caller(),
            "guardArea",
            &json!({ "phase": "before", "on": "link", "type": t, "end": end, "id": "not-yet", "other": other, "new": "id" }),
        )
        .unwrap();
        // the same without `new`: an object the module's account does not read
        let e = dispatch(
            &f.caller(),
            "guardArea",
            &json!({ "phase": "before", "on": "link", "type": t, "end": end, "id": "not-yet", "other": other }),
        )
        .unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
        assert!(e.contains("\"art\":\"link\""), "{e}");
    }
    // a folder not made yet hangs below a folder of a project only by who manages it
    let top = f.refs(&b, "projectFolder")[0].clone();
    let e = dispatch(
        &f.caller(),
        "guardFolder",
        &json!({ "phase": "before", "on": "link", "type": "base:Folder", "end": "parent", "id": "not-yet", "other": top,
            "new": "id", "op": { "op": "create", "types": { FOLDER: {} } } }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    // ... and only as a folder of projects
    let own = f.refs(&p, "projectFolder")[0].clone();
    let e = dispatch(
        &f.caller(),
        "guardFolder",
        &json!({ "phase": "before", "on": "link", "type": "base:Folder", "end": "parent", "id": "not-yet", "other": own,
            "new": "id", "op": { "op": "create", "types": { "base:Folder": {} } } }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_plain", "{e}");
    // a part end of another module at an object not made yet: judged by the types of the create
    dispatch(
        &f.caller(),
        "guardTypes",
        &json!({ "phase": "before", "on": "link", "type": TASK, "end": "parent", "id": "not-yet", "other": "w",
            "new": "id", "op": { "op": "create", "types": { TASK: {} } } }),
    )
    .unwrap();
    let e = dispatch(
        &f.caller(),
        "guardTypes",
        &json!({ "phase": "before", "on": "link", "type": TASK, "end": "parent", "id": "not-yet", "other": "w",
            "new": "id", "op": { "op": "create", "types": { TASK: {}, PARTY: {} } } }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_part", "{e}");
    // without `new`: an object neither the writer nor the module's account reads is refused
    for (hook, t, end) in [
        ("guardTypes", TASK, "parent"),
        ("guardParty", PARTY, "role"),
        ("guardFolder", "base:Folder", "parent"),
    ] {
        let e = dispatch(
            &f.caller(),
            hook,
            &json!({ "phase": "before", "on": "link", "type": t, "end": end, "id": "not-yet", "other": p }),
        )
        .unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{hook}: {e}");
    }
    // a step linked to a project nobody reads; one a copy makes in the same step passes
    f.put("fresh", obj(STEP, "room-root", json!({ "name": "fresh" })));
    let e = guard(&f, STEP, "link", "fresh", "stepProject", "no-such-project").unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    dispatch(
        &f.caller(),
        "guardPlan",
        &json!({ "phase": "before", "on": "link", "type": STEP, "end": "stepProject", "id": "fresh",
            "other": "no-such-project", "new": "other" }),
    )
    .unwrap();
}

/// A create with `sameWholeAs` runs the link hooks of its links before the object exists (the
/// stand-in as the kernel): a party created into a project the caller may not join is refused at
/// that link, with `new` naming the party; one created into its own project is settled once.
#[test]
fn a_party_created_into_a_whole_runs_the_link_guard_with_new() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let b = foreign_project(&f);
    let room = f.refs(&p, "room")[0].clone();
    let model_b = f.refs(&b, "parties")[0].clone();
    let model_p = f.refs(&p, "parties")[0].clone();
    let mark = f.state.borrow().hook_log.len();
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "x", "room": room, "sameWholeAs": model_b, "types": { PARTY: {} } },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    let ran: Vec<(String, Value)> = f.state.borrow().hook_log[mark..].to_vec();
    assert!(
        ran.iter().any(|(h, p)| h == "guardParty"
            && p["new"] == "id"
            && p["end"] == "partyProject"
            && p["op"]["op"] == "create"),
        "{ran:?}"
    );
    assert!(
        !f.refs(&b, "parties")
            .iter()
            .any(|x| f.refs(x, "role").is_empty())
    );
    let before = f.refs(&p, "parties").len();
    f.caller()
        .order(&json!([
            { "op": "create", "ref": "y", "room": room, "sameWholeAs": model_p, "types": { PARTY: {} } },
        ]))
        .unwrap();
    assert_eq!(f.refs(&p, "parties").len(), before + 1);
}

/// `settleAccess` leaves the links the kernel makes for a new object to the object's create hook:
/// a link event whose `op` is a create settles nothing.
#[test]
fn settle_access_leaves_the_links_of_a_create_to_its_create_hook() {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.forget_writes();
    let caller = f.caller();
    let sys = caller.system().unwrap();
    let before = f.reads();
    dispatch(
        sys.as_ref(),
        "settleAccess",
        &json!({ "phase": "after", "on": "link", "type": STEP, "id": s, "end": "stepProject",
            "other": p, "op": { "op": "create", "types": { STEP: {} } } }),
    )
    .unwrap();
    assert_eq!(f.reads(), before);
    assert!(f.own_writes().is_empty());
}

/// `guardTypes` is wired as `ends.rs` says: on `attach` and `create` of every main type of the
/// module, on linking the part ends of other types it allows; each foreign part end has its row in
/// `docs/developer/hooks.md`.
#[test]
fn every_main_type_and_foreign_part_end_has_its_guard_and_its_row() {
    let manifest = include_str!("../../../i3cm/module.ts");
    let wired = |t: &str, on: &str, end: Option<&str>| {
        manifest.lines().any(|l| {
            let l = l.trim();
            l.contains(&format!("type: \"{t}\""))
                && l.contains(&format!("on: \"{on}\""))
                && end.is_none_or(|e| l.contains(&format!("end: \"{e}\"")))
                && l.contains("phase: \"before\"")
                && l.contains("op: \"guardTypes\"")
        })
    };
    for t in ends::OWN_MAIN {
        assert!(wired(t, "attach", None), "{t}: no guardTypes on attach");
        assert!(wired(t, "create", None), "{t}: no guardTypes on create");
    }
    for (t, end) in [("tasks:Task", "parent"), ("base:Folder", "of")] {
        assert!(
            wired(t, "link", Some(end)),
            "{t}.{end}: no guardTypes on link"
        );
    }
    let docs = include_str!("../../../docs/developer/hooks.md");
    for (t, end) in ends::FOREIGN_PART_ENDS {
        let row = format!("| `{t}.{end}` |");
        assert!(docs.contains(&row), "hooks.md lacks the row {row}");
    }
}

/// A sub-folder deleted along with its folder (`deletedWith` a folder of projects, the hook's `op`
/// the delete) is judged by that folder's own delete: one read, without the chain above it or the
/// question who manages the project. A sub-folder deleted with anything else, and the hook on a
/// project folder, are judged as usual.
#[test]
fn a_sub_folder_deleted_with_its_folder_passes_after_one_read() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = folder_in(&f, &p, "Costs", None);
    let offers = folder_in(&f, &p, "Offers", Some(&costs));
    person(&f, "bob");
    f.state.borrow_mut().caller_as = Some("bob".into());
    let hook = |with: &str| {
        json!({ "phase": "before", "on": "delete", "type": FOLDER, "id": offers,
            "deletedWith": with, "op": { "op": "delete", "id": with } })
    };
    let before = f.reads();
    dispatch(&f.caller(), "guardFolder", &hook(&costs)).unwrap();
    assert!(f.reads() - before <= 1, "{}", f.reads() - before);
    // deleted with the project (not a folder): judged as a delete of its own
    let e = dispatch(&f.caller(), "guardFolder", &hook(&p)).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    // the hook on a project folder never takes the shortcut: it is deleted by the module only,
    // also deleted with a folder it hangs below
    let top = f.refs(&p, "projectFolder")[0].clone();
    let e = dispatch(
        &f.caller(),
        "guardFolder",
        &json!({ "phase": "before", "on": "delete", "type": folders::PROJECT_FOLDER, "id": top,
            "deletedWith": costs, "op": { "op": "delete", "id": costs } }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_fixed", "{e}");
    // the folder deleted itself: its own hook refuses bob, so its parts never get that far
    let e = f
        .caller()
        .order(&json!([{ "op": "delete", "id": costs }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    assert!(f.exists(&costs) && f.exists(&offers));
    // the manager removes it with its sub-folders
    f.state.borrow_mut().caller_as = None;
    op(&f, "removeFolder", json!({ "id": costs })).unwrap();
    assert!(!f.exists(&costs) && !f.exists(&offers));
}

/// `link parent` at a folder the module's account does not read (in a parked room, say): judged
/// by the types the writer sees. A folder of another module moves freely, except below one of the
/// module's folders; a folder of projects, or one nobody reads, is refused.
#[test]
fn a_foreign_folder_the_module_does_not_read_moves_but_not_into_a_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let top = f.refs(&p, "projectFolder")[0].clone();
    let out = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "x", "room": "room-dms", "types": { "base:Folder": { "name": "X" } } },
            { "op": "create", "ref": "z", "room": "room-dms", "types": { "base:Folder": { "name": "Z" } } },
        ]))
        .unwrap();
    let (x, z) = (
        out["x"].as_str().unwrap().to_string(),
        out["z"].as_str().unwrap().to_string(),
    );
    f.state.borrow_mut().park.insert(x.clone());
    f.state.borrow_mut().park.insert(z.clone());
    let link = |id: &str, to: &str| {
        json!({ "phase": "before", "on": "link", "type": folders::BASE_FOLDER, "end": "parent",
            "id": id, "other": to,
            "op": { "op": "link", "reference": "base:Folder.parent", "from": id, "to": to, "replace": true } })
    };
    dispatch(&f.caller(), "guardFolder", &link(&x, &z)).unwrap();
    let e = dispatch(&f.caller(), "guardFolder", &link(&x, &top)).unwrap_err();
    assert_eq!(error_id(&e), "projects.folder_plain", "{e}");
    // a folder of projects the module's account does not read
    let costs = folder_in(&f, &p, "Costs", None);
    f.state.borrow_mut().park.insert(costs.clone());
    let e = dispatch(&f.caller(), "guardFolder", &link(&costs, &z)).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    // a folder nobody reads
    f.state.borrow_mut().hidden.insert(x.clone());
    let e = dispatch(&f.caller(), "guardFolder", &link(&x, &z)).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
}

/// `new` names the end a create or copy makes in the same step. A project at `partyProject` or
/// `stepProject` that exists already is no new one, whatever `new` says: it is judged as any
/// other. A step or dependency the module's account does not read is refused at its own end.
#[test]
fn new_other_never_lets_a_party_or_step_into_an_existing_project() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let b = foreign_project(&f);
    let room = f.refs(&p, "room")[0].clone();
    f.put("lone", obj(PARTY, &room, json!({})));
    let e = dispatch(
        &f.caller(),
        "guardParty",
        &json!({ "phase": "before", "on": "link", "type": PARTY, "end": "partyProject",
            "id": "lone", "other": b, "new": "other" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    f.put("fresh", obj(STEP, &room, json!({ "name": "fresh" })));
    let e = dispatch(
        &f.caller(),
        "guardPlan",
        &json!({ "phase": "before", "on": "link", "type": STEP, "end": "stepProject",
            "id": "fresh", "other": b, "new": "other" }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    // a step and a dependency the module's account does not read
    f.state.borrow_mut().park.insert("fresh".into());
    let e = guard(&f, STEP, "link", "fresh", "stepProject", &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
    f.put("dep", obj(DEPENDENCY, &room, json!({})));
    f.state.borrow_mut().park.insert("dep".into());
    let e = guard(&f, DEPENDENCY, "link", "dep", "successor", &s).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
}

// ---------- removeArea in parts: obstacles first, the way back ----------

/// An area of 131 members with a write entry: 132 seats (the manager and 131 editors), too many
/// to remove in one order.
fn crowded_area(f: &Fake, tag: u32) -> (String, String, String) {
    let (p, a, r, _) = area_of_editors(f, tag, 131);
    (p, a, r)
}

/// A project of `n` members whose area "All" gives the member role write (the entry, the fourth
/// value): its room seats the manager and the `n` members on `editors`, and nobody on `informed`.
/// The entry is made while ten members take part (it moves each of them from `informed` to
/// `editors`, an unseat and a seat each), the others join after it, in orders of ten parties.
fn area_of_editors(f: &Fake, tag: u32, n: usize) -> (String, String, String, String) {
    let members = uuid_people(f, tag, n);
    let first = n.min(10);
    let p = project_with(f, "Crowd", &members[..first]);
    let a = area(f, &p, "All");
    let r = f.refs(&a, "room")[0].clone();
    let member = role_of(f, KEY_MEMBER);
    let x = entry(f, &a, &member, "write").unwrap();
    for chunk in members[first..].chunks(10) {
        let ops: Vec<Value> = chunk
            .iter()
            .flat_map(|w| party(f, &p, &member, Some(w)).as_array().unwrap().clone())
            .collect();
        f.caller().order(&Value::Array(ops)).unwrap();
    }
    assert_eq!(f.seat_holders_of(&r, "editors").len(), n);
    assert!(f.seat_holders_of(&r, "informed").is_empty());
    (p, a, r, x)
}

/// Whatever would stop the last call stops the first, before the mark or any seat: a protecting
/// reference at the area, and a task on it that other tasks link to.
#[test]
fn remove_area_in_parts_refuses_its_obstacles_before_the_first_part() {
    for obstacle in ["reference", "task"] {
        let f = Fake::new();
        let (_, a, r) = crowded_area(&f, 20);
        match obstacle {
            "reference" => {
                f.put(
                    "bill",
                    obj("other:Record", "room-dms", json!({ "title": "Bill" })),
                );
                f.link("other:Record.about", "bill", &a);
            }
            _ => {
                person(&f, "ann");
                open_task_on(&f, &a);
                f.put("sub", obj(TASK, "room-dms", json!({ "title": "Next" })));
                f.link("tasks:Task.series", "sub", &a);
            }
        }
        let n = f.orders().len();
        let e = op(&f, "removeArea", json!({ "id": a })).unwrap_err();
        let want = if obstacle == "reference" {
            "projects.referenced"
        } else {
            "projects.task_linked"
        };
        assert_eq!((error_id(&e), status(&e)), (want.into(), 409), "{e}");
        assert!(f.orders()[n..].is_empty(), "{obstacle}: nothing written");
        assert_ne!(f.attr(&a, AREA, "removing"), json!(true), "{obstacle}");
        assert_eq!(f.seat_holders_of(&r, "editors").len(), 131, "{obstacle}");
    }
    // the parties named for the area point at it as well: they go in the last call, and do not
    // stop the first
    let f = Fake::new();
    let (p, a, _) = crowded_area(&f, 21);
    person(&f, "kim");
    let auditor = tenant_role(&f, "tenant:auditor", "read", json!({}));
    f.caller()
        .order(&area_party(&f, &p, &a, &auditor, "kim"))
        .unwrap();
    let out = op(&f, "removeArea", json!({ "id": a })).unwrap();
    assert_eq!(out["done"], json!(false), "{out}");
}

/// A part asks the same right of the caller as the whole removal in one call: where the area is
/// nobody's only access (the members keep "General"), `delete` on the area is enough, for the parts
/// and for `cancel`; where it is someone's (a filled party named for the area), both need the right
/// to assign roles.
#[test]
fn remove_area_in_parts_needs_the_right_to_assign_roles_where_the_whole_removal_does() {
    for named in [false, true] {
        let f = Fake::new();
        let (p, a, r) = crowded_area(&f, if named { 24 } else { 22 });
        if named {
            person(&f, "kim");
            let auditor = tenant_role(&f, "tenant:auditor", "read", json!({}));
            f.caller()
                .order(&area_party(&f, &p, &a, &auditor, "kim"))
                .unwrap();
        }
        // bob deletes the area through `projects:manager` assigned directly, without the seat
        // `manager`: no right to assign roles
        person(&f, "bob");
        let room = f.refs(&p, "room")[0].clone();
        f.put(
            "asg-bob",
            obj(
                "base:Assignment",
                &room,
                json!({ "profile": "projects:manager" }),
            ),
        );
        f.link("base:Assignment.holder", "asg-bob", "bob");
        let as_bob = |params: Value| {
            f.state.borrow_mut().caller_as = Some("bob".into());
            let out = op(&f, "removeArea", params);
            f.state.borrow_mut().caller_as = None;
            out
        };
        let out = as_bob(json!({ "id": a }));
        if !named {
            let out = out.unwrap();
            assert_eq!(out["done"], json!(false), "{out}");
            let unseated = out["unseated"].as_u64().unwrap() as usize;
            assert!(unseated > 0, "{out}");
            assert_eq!(f.attr(&a, AREA, "removing"), json!(true));
            assert_eq!(f.seat_holders_of(&r, "editors").len(), 131 - unseated);
            let out = as_bob(json!({ "id": a, "cancel": true })).unwrap();
            assert_eq!(out["cancelled"], json!(true), "{out}");
            assert_ne!(f.attr(&a, AREA, "removing"), json!(true));
            assert_eq!(f.seat_holders_of(&r, "editors").len(), 131);
            continue;
        }
        let e = out.unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
        assert!(e.contains("\"art\":\"assignRoles\""), "{e}");
        assert_ne!(f.attr(&a, AREA, "removing"), json!(true));
        assert_eq!(f.seat_holders_of(&r, "editors").len(), 131);
        // the manager begins it; bob cannot take it back either
        let out = op(&f, "removeArea", json!({ "id": a })).unwrap();
        assert_eq!(out["done"], json!(false), "{out}");
        let e = as_bob(json!({ "id": a, "cancel": true })).unwrap_err();
        assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
        assert!(e.contains("\"art\":\"assignRoles\""), "{e}");
        assert_eq!(f.attr(&a, AREA, "removing"), json!(true));
    }
}

/// `cancel: true` takes a removal begun back: the mark goes and every seat comes back (the right
/// it needs: `remove_area_in_parts_needs_the_right_to_assign_roles_where_the_whole_removal_does`).
#[test]
fn remove_area_cancel_gives_the_seats_back() {
    let f = Fake::new();
    let (p, a, r) = crowded_area(&f, 23);
    let out = op(&f, "removeArea", json!({ "id": a })).unwrap();
    assert_eq!(out["unseated"], json!(20), "{out}");
    assert_eq!(f.seat_holders_of(&r, "editors").len(), 111);
    let e = op(&f, "removeArea", json!({ "id": a, "cancel": "yes" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.bad_params");
    // the manager takes it back
    let out = op(&f, "removeArea", json!({ "id": a, "cancel": true })).unwrap();
    assert_eq!(out["cancelled"], json!(true), "{out}");
    assert_eq!(out["seated"], json!(20), "{out}");
    assert_eq!(out["pending"], json!(0), "{out}");
    assert_ne!(f.attr(&a, AREA, "removing"), json!(true));
    assert_eq!(f.seat_holders_of(&r, "editors").len(), 131);
    assert!(f.seat_holders_of(&r, "informed").is_empty());
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    // the area takes new entries again, and a second cancel changes nothing
    let out = op(&f, "removeArea", json!({ "id": a, "cancel": true })).unwrap();
    assert_eq!(
        (out["cancelled"].clone(), out["seated"].clone()),
        (json!(false), json!(0))
    );
    let visitor = tenant_role(&f, "tenant:visitor", "none", json!({}));
    entry(&f, &a, &visitor, "read").unwrap();
}

/// More seats to give back than one order takes: the cancel gives back what ends within
/// `ORDER_SEAT_TIME_MS` of its call, and the repair queue the rest in its next run. An area of 200
/// editors: 201 seats, 7 784 estimated, 94 must end (60, 34); the cancel, 1 s into its call, gives
/// back 83 at 30 ms each and leaves 11. (One order seats 132 at most by `AREA_BUDGET`, more than a
/// removal in parts can take off before its last call deletes the area while one change unseats a
/// seat per person: an area of 239 people or more.)
#[test]
fn remove_area_cancel_leaves_the_rest_to_the_repair_queue() {
    use super::seats::CALL_ELAPSED_MS;
    let f = Fake::new();
    let (p, a, r, _) = area_of_editors(&f, 24, 200);
    let seats = |f: &Fake| {
        ["manager", "informed", "editors"]
            .iter()
            .map(|s| f.seat_holders_of(&r, s).len())
            .sum::<usize>()
    };
    assert_eq!(seats(&f), 201);
    let mut unseated = 0;
    for _ in 0..2 {
        let out = op(&f, "removeArea", json!({ "id": a })).unwrap();
        assert_eq!(out["done"], json!(false), "{out}");
        unseated += out["unseated"].as_u64().unwrap() as usize;
    }
    assert_eq!(unseated, 94);
    CALL_ELAPSED_MS.with(|c| c.set(Some(1_000)));
    let out = op(&f, "removeArea", json!({ "id": a, "cancel": true }));
    CALL_ELAPSED_MS.with(|c| c.set(None));
    let out = out.unwrap();
    assert_eq!(out["seated"], json!(83), "{out}");
    assert_eq!(out["pending"], json!(11), "{out}");
    assert_ne!(f.attr(&a, AREA, "removing"), json!(true));
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    assert_eq!(
        f.attr(&p, NEEDS_REPAIR, "repairReason"),
        json!(super::repair::REASON_SEATS)
    );
    assert_eq!(seats(&f), 201 - 11);
    let runs = drain_until(&f, |_| false);
    assert!(runs.iter().all(Result::is_ok), "{runs:?}");
    assert_eq!(seats(&f), 201);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// Nothing links into an area being removed: a new entry, a party named for it, a folder's
/// default area, an item filed there (directly or through such a folder).
#[test]
fn nothing_links_into_an_area_being_removed() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let offers = folder_in(&f, &p, "Offers", None);
    let drafts = folder_in(&f, &p, "Drafts", None);
    f.caller()
        .order(&json!([{ "op": "link", "reference": "projects:Folder.defaultArea", "from": drafts, "to": costs }]))
        .unwrap();
    f.put(
        "bill",
        obj(DOCUMENT, "room-root", json!({ "title": "Bill" })),
    );
    f.caller()
        .system()
        .unwrap()
        .order(&json!([{ "op": "update", "id": costs, "types": { AREA: { "removing": true } } }]))
        .unwrap();
    let refused = |e: Result<(), String>, what: &str| {
        let e = e.unwrap_err();
        assert_eq!(
            (error_id(&e), status(&e)),
            ("projects.area_removing".into(), 409),
            "{what}: {e}"
        );
    };
    let visitor = tenant_role(&f, "tenant:visitor", "none", json!({}));
    refused(entry(&f, &costs, &visitor, "read").map(|_| ()), "entry");
    person(&f, "kim");
    let auditor = tenant_role(&f, "tenant:auditor", "read", json!({}));
    refused(
        f.caller()
            .order(&area_party(&f, &p, &costs, &auditor, "kim"))
            .map(|_| ()),
        "party",
    );
    refused(
        f.caller()
            .order(&json!([{ "op": "link", "reference": "projects:Folder.defaultArea", "from": offers, "to": costs }]))
            .map(|_| ()),
        "defaultArea",
    );
    refused(
        op(
            &f,
            "fileItem",
            json!({ "item": "bill", "target": p, "area": costs }),
        )
        .map(|_| ()),
        "fileItem area",
    );
    refused(
        op(
            &f,
            "fileItem",
            json!({ "item": "bill", "target": p, "folder": drafts }),
        )
        .map(|_| ()),
        "fileItem folder",
    );
    // taken back, it takes them again
    op(&f, "removeArea", json!({ "id": costs, "cancel": true })).unwrap();
    let guest = tenant_role(&f, "tenant:guest", "none", json!({}));
    entry(&f, &costs, &guest, "read").unwrap();
    op(
        &f,
        "fileItem",
        json!({ "item": "bill", "target": p, "area": costs }),
    )
    .unwrap();
}

/// Removing one person is never refused for the number of their seats: a contributor in 80 areas
/// holds 84 seats (one per area room: `editors`, not `informed` as well); the project's rooms and
/// 66 area seats go at once, the other 14 in the next run of the repair queue. A hand-over says so
/// with `pending`.
#[test]
fn removing_a_person_from_many_areas_leaves_the_rest_to_the_repair_queue() {
    let f = Fake::new();
    let (p, _) = built(&f);
    person(&f, "kim");
    let contributor = role_of(&f, KEY_CONTRIBUTOR);
    f.caller()
        .order(&party(&f, &p, &contributor, Some("kim")))
        .unwrap();
    let rooms: Vec<String> = (0..80)
        .map(|i| {
            let a = area(&f, &p, &format!("A{i}"));
            f.refs(&a, "room")[0].clone()
        })
        .collect();
    let kims = |f: &Fake| {
        rooms
            .iter()
            .map(|r| {
                ["informed", "editors"]
                    .iter()
                    .filter(|s| f.seat_holders_of(r, s).contains(&"kim".to_string()))
                    .count()
            })
            .sum::<usize>()
    };
    assert_eq!(kims(&f), 80);
    for r in &rooms {
        assert!(
            !f.seat_holders_of(r, "informed")
                .contains(&"kim".to_string())
        );
    }
    let x = party_id(&f, &p, KEY_CONTRIBUTOR, "kim");
    f.caller()
        .order(&json!([{ "op": "unlink", "id": x, "end": "who", "target": "kim" }]))
        .unwrap();
    // the project's rooms at once
    let project_room = f.refs(&p, "room")[0].clone();
    let general = f.refs(&p, "generalRoom")[0].clone();
    for (room, seat) in [
        (&project_room, "members"),
        (&project_room, "participants"),
        (&general, "editors"),
    ] {
        assert!(
            !f.seat_holders_of(room, seat).contains(&"kim".to_string()),
            "{seat}"
        );
    }
    assert_eq!(kims(&f), 14);
    assert_eq!(
        f.attr(&p, NEEDS_REPAIR, "repairReason"),
        json!(super::repair::REASON_SEATS)
    );
    drain_until(&f, |_| false);
    assert_eq!(kims(&f), 0);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    // a hand-over of a manager in 68 areas or more (here 80): 3 + 68 seats, one too many for one
    // order
    person(&f, "zoe");
    let out = op(&f, "handOverProject", json!({ "project": p, "to": "zoe" })).unwrap();
    assert_eq!(out["pending"], json!(true), "{out}");
    drain_until(&f, |_| false);
    for a in f.refs(&p, "areas") {
        let r = f.refs(&a, "room")[0].clone();
        assert_eq!(f.seat_holders_of(&r, "manager"), vec!["zoe".to_string()]);
    }
}

/// The guards read a value under any type key of the operation: the kernel may list a
/// supertype's attributes under the subtype's key.
#[test]
fn guards_read_values_under_a_subtype_key() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let a = area(&f, &p, "Costs");
    let sub = "other:Sub";
    let e = dispatch(
        &f.caller(),
        "guardArea",
        &json!({ "phase": "before", "on": "update", "type": AREA, "id": a,
            "op": { "op": "update", "id": a, "types": { sub: { "removing": true } } } }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.use_operation", "{e}");
    let member = role_of(&f, KEY_MEMBER);
    let e = dispatch(
        &f.caller(),
        "guardRole",
        &json!({ "phase": "before", "on": "update", "type": ROLE_KIND, "id": member,
            "op": { "op": "update", "id": member, "types": { sub: { "access": "none" } } } }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.module_role", "{e}");
    let e = dispatch(
        &f.caller(),
        "guardState",
        &json!({ "phase": "before", "on": "update", "type": PROJECT, "id": p,
            "op": { "op": "update", "id": p, "types": { sub: { "status": "active" } } } }),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.status_deprecated", "{e}");
    // `tasks:Task.status` of the finding is another attribute
    dispatch(
        &f.caller(),
        "guardState",
        &json!({ "phase": "before", "on": "update", "type": PROJECT, "id": p,
            "op": { "op": "update", "id": p, "types": { TASK: { "status": "done" } } } }),
    )
    .unwrap();
    // NeedsRepair attached by an administrator names every attribute, under whichever key
    f.admin();
    let attach = |values: Value| {
        dispatch(
            &f.caller(),
            "guardState",
            &json!({ "phase": "before", "on": "create", "type": NEEDS_REPAIR, "id": p,
                "op": { "op": "attach", "id": p, "types": values } }),
        )
    };
    attach(json!({
        NEEDS_REPAIR: { "repairReason": "x", "failures": null, "lastError": null },
        sub: { "attemptAt": null, "position": null, "findingState": null },
    }))
    .unwrap();
    let e = attach(json!({
        NEEDS_REPAIR: { "repairReason": "x", "failures": null, "lastError": null },
        sub: { "attemptAt": null, "position": null },
    }))
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.needs_repair_incomplete", "{e}");
    // the default mark of a party, set by someone without the right to assign roles
    let x = party_id(&f, &p, KEY_MEMBER, "ann");
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = dispatch(
        &f.caller(),
        "guardParty",
        &json!({ "phase": "before", "on": "update", "type": PARTY, "id": x,
            "op": { "op": "update", "id": x, "types": { sub: { "byDefault": true } } } }),
    )
    .unwrap_err();
    f.state.borrow_mut().caller_as = None;
    assert_eq!(error_id(&e), "projects.not_permitted", "{e}");
}

/// A part the kernel refuses because a holder read before it had left answers
/// `projects.seats_changed` (call again); any other error stays as it is.
#[test]
fn a_part_whose_holder_left_meanwhile_asks_to_call_again() {
    let e = areas::seats_changed(
        "a",
        kernel_error("seat.not_holder", json!({ "holder": "kim" })),
        false,
    );
    assert_eq!(
        (error_id(&e), status(&e)),
        ("projects.seats_changed".into(), 409)
    );
    assert!(hint(&e).contains("again"), "{e}");
    let other = kernel_error("lock.held", json!({}));
    assert_eq!(areas::seats_changed("a", other.clone(), false), other);
    // the version the part expects of its own: call again; one the caller gave: as it is
    let moved = kernel_error("version.changed", json!({ "id": "a" }));
    assert_eq!(
        error_id(&areas::seats_changed("a", moved.clone(), false)),
        "projects.seats_changed"
    );
    assert_eq!(areas::seats_changed("a", moved.clone(), true), moved);
    // a version.changed that names another object as well stays as it is
    let more = kernel_error(
        "version.changed",
        json!({ "id": "a", "objects": [{ "id": "a" }, { "id": "b" }] }),
    );
    assert_eq!(areas::seats_changed("a", more.clone(), false), more);
    let other = kernel_error("version.changed", json!({ "id": "b" }));
    assert_eq!(areas::seats_changed("a", other.clone(), false), other);
}

// ---------- seats left for the repair queue always finish ----------

/// A project with kim as a contributor in `n` areas (one seat in each area room, `editors`, and
/// four in the project's rooms: `n + 4`; at 80 areas 84, of which one change unseats 70 and leaves
/// 14 to the queue); answers the project, its area rooms and kim's party.
fn kim_in_areas(f: &Fake, name: &str, n: usize) -> (String, Vec<String>, String) {
    person(f, "kim");
    let p = project_with(f, name, &[]);
    let contributor = role_of(f, KEY_CONTRIBUTOR);
    f.caller()
        .order(&party(f, &p, &contributor, Some("kim")))
        .unwrap();
    let rooms: Vec<String> = (0..n)
        .map(|i| {
            let a = area(f, &p, &format!("A{i}"));
            f.refs(&a, "room")[0].clone()
        })
        .collect();
    let x = party_id(f, &p, KEY_CONTRIBUTOR, "kim");
    (p, rooms, x)
}

/// kim's seats in the area rooms `rooms`.
fn kim_seats(f: &Fake, rooms: &[String]) -> usize {
    rooms
        .iter()
        .map(|r| {
            ["informed", "editors"]
                .iter()
                .filter(|s| f.seat_holders_of(r, s).contains(&"kim".to_string()))
                .count()
        })
        .sum()
}

/// `NeedsRepair` of `p` set to `values` as the module's account (attached where missing).
fn set_needs_repair(f: &Fake, p: &str, values: Value) {
    let caller = f.caller();
    let sys = caller.system().unwrap();
    if !f.obj(p).has(NEEDS_REPAIR) {
        sys.order(&json!([{ "op": "attach", "id": p, "type": NEEDS_REPAIR,
            "values": super::repair::fresh_needs_repair(super::repair::REASON_UPGRADE) }]))
            .unwrap();
    }
    sys.order(&json!([{ "op": "update", "id": p, "types": { NEEDS_REPAIR: values } }]))
        .unwrap();
}

/// kim's party emptied: the project's rooms and as many area unseats as fit go at once.
fn remove_kim(f: &Fake, x: &str) {
    f.caller()
        .order(&json!([{ "op": "unlink", "id": x, "end": "who", "target": "kim" }]))
        .unwrap();
}

/// Seats left over while the project's repair stands past its core (an upgrade half done): the
/// project goes back to its core for the seats and keeps its position for afterwards (`core>…`);
/// failures below the limit keep counting.
#[test]
fn seats_left_over_reset_a_repair_past_its_core() {
    use super::seats::REPAIR_ELAPSED_MS;
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
    set_needs_repair(
        &f,
        &p,
        json!({ "position": "s:", "attemptAt": null, "failures": 2, "lastError": "lock.held" }),
    );
    remove_kim(&f, &x);
    assert_eq!(kim_seats(&f, &rooms), 14);
    assert_eq!(
        f.attr(&p, NEEDS_REPAIR, "repairReason"),
        json!(super::repair::REASON_SEATS)
    );
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "position"), json!("core>s:"));
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "failures"), json!(2));
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "lastError"), json!("lock.held"));
    // one unseat a run: while seats are left, the position after the core stays
    REPAIR_ELAPSED_MS.with(|c| c.set(Some(6_000)));
    let sections = std::cell::Cell::new(0);
    drain_until(&f, |out| {
        if out.as_ref().is_ok_and(|o| o["phase"] == "section") {
            sections.set(sections.get() + 1);
        }
        sections.get() == 1
    });
    REPAIR_ELAPSED_MS.with(|c| c.set(None));
    assert_eq!(kim_seats(&f, &rooms), 13);
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "position"), json!("core>s:"));
    // a success halves the failures
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "failures"), json!(1));
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "lastError"), json!("lock.held"));
    drain_until(&f, |_| false);
    assert_eq!(kim_seats(&f, &rooms), 0);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// A change that leaves seats for the queue always writes `NeedsRepair`, also where the seats are
/// open in the queue already: the project gets a new version. It holds the project before it
/// reads it, and its order expects no version.
#[test]
fn seats_left_over_always_write_needs_repair() {
    let f = Fake::new();
    let (p, _, x) = kim_in_areas(&f, "Crowd", 80);
    set_needs_repair(
        &f,
        &p,
        json!({ "repairReason": super::repair::REASON_SEATS, "position": "core" }),
    );
    f.state.borrow_mut().objects.get_mut(&p).unwrap().version = Some(3);
    let before = f.orders().len();
    remove_kim(&f, &x);
    let v = f.obj(&p).version.unwrap();
    assert!(v > 3, "{v}");
    let orders: Vec<Value> = f
        .orders()
        .into_iter()
        .skip(before)
        .map(|(_, o)| o)
        .collect();
    let queues = orders
        .iter()
        .position(|o| {
            ops_of(o)
                .iter()
                .any(|x| x["types"].get(NEEDS_REPAIR).is_some())
        })
        .expect("the order that queues");
    let order = &orders[queues];
    assert_eq!(order.get("expectVersions"), None, "{order}");
    assert!(ops_of(order).iter().any(|x| x["op"] == "unseat"), "{order}");
    // held before: the first order of the settle holds the project
    let held = orders[..queues].iter().any(|o| {
        ops_of(o)
            .iter()
            .any(|x| x["op"] == "hold" && x["id"] == json!(p))
    });
    assert!(held, "{orders:?}");
}

/// The module's account as a handle of its own, as another request's hook acts.
fn carrier(f: &Fake) -> Handle<'_> {
    Handle {
        fake: f,
        carrier: true,
        clerk: false,
        made: Default::default(),
        protected: Default::default(),
    }
}

/// The operations of an order, given as a list or with `ops`.
fn ops_of(o: &Value) -> Vec<Value> {
    let list = if o.is_object() { &o["ops"] } else { o };
    list.as_array().cloned().unwrap_or_default()
}

/// The race of a change that leaves seats for the queue with a run of the queue: the run holds the
/// project before it reads it; a change that comes meanwhile waits for the run and, past the
/// kernel's lock wait, is refused (`order.retry`), writing nothing. The run is not refused and
/// counts no failure; the change repeated goes through, and the queue settles what it left.
#[test]
fn a_change_that_leaves_seats_waits_for_a_run_of_the_queue() {
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 110);
    remove_kim(&f, &x);
    assert_eq!(kim_seats(&f, &rooms), 44);
    // the run that marks
    let out = drain_until(&f, |_| true);
    assert_eq!(
        out[0].as_ref().unwrap()["phase"],
        json!("marked"),
        "{out:?}"
    );
    // a change that may leave seats comes while the run holds the project
    let tried = std::rc::Rc::new(std::cell::RefCell::new(None));
    let (q, t) = (p.clone(), tried.clone());
    {
        let mut st = f.state.borrow_mut();
        st.meanwhile_held = true;
        st.meanwhile = Some((
            p.clone(),
            Box::new(move |f: &Fake| {
                let out = super::seats::settle_project(&carrier(f), &q, None);
                *t.borrow_mut() = Some(out);
            }),
        ));
    }
    let refused = f.state.borrow().refused_orders;
    next_minute(&f, 5);
    let sys = Handle {
        fake: &f,
        carrier: true,
        clerk: false,
        made: Default::default(),
        protected: Default::default(),
    };
    f.commit();
    let out = dispatch(&sys, "repairQueue", &json!({})).unwrap();
    f.commit();
    f.state.borrow_mut().meanwhile_held = false;
    let e = tried
        .borrow_mut()
        .take()
        .expect("the change ran")
        .unwrap_err();
    assert_eq!(error_id(&e), "order.retry", "{e}");
    assert_eq!(status(&e), 409);
    // only the change's hold was refused, not an order of the run
    assert_eq!(f.state.borrow().refused_orders, refused + 1);
    assert_eq!(out["phase"], json!("section"), "{out}");
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "failures"), Value::Null);
    assert!(kim_seats(&f, &rooms) < 44);
    // the change again: nothing of kim's is its own any more; the queue settles the rest
    let caller = f.caller();
    super::seats::settle_project(caller.system().unwrap().as_ref(), &p, None).unwrap();
    f.commit();
    let runs = drain_until(&f, |_| false);
    assert!(runs.iter().all(Result::is_ok), "{runs:?}");
    assert_eq!(kim_seats(&f, &rooms), 0);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// The other side of the race: a change that leaves seats for the queue holds the project when a
/// run of the queue starts. The run waits for it at its hold, then reads what the change
/// committed: it takes the seats the change left, and counts no failure (before, it was refused
/// with `version.changed` and the next run counted the attempt as failed).
#[test]
fn a_run_of_the_queue_waits_for_a_change_and_counts_no_failure() {
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
    set_needs_repair(&f, &p, json!({}));
    f.state.borrow_mut().objects.get_mut(&p).unwrap().version = Some(1);
    // the run that marks
    let out = drain_until(&f, |_| true);
    assert_eq!(out[0].as_ref().unwrap()["phase"], json!("marked"));
    // kim's party emptied without its hooks; the change that settles it holds the project and
    // commits while the run waits
    f.state.borrow_mut().hooks = false;
    remove_kim(&f, &x);
    f.state.borrow_mut().hooks = true;
    assert_eq!(kim_seats(&f, &rooms), 80);
    let q = p.clone();
    f.state.borrow_mut().held_by_other = Some((
        p.clone(),
        Some(Box::new(move |f: &Fake| {
            super::seats::settle_project(&carrier(f), &q, Some("kim")).unwrap();
        })),
    ));
    let runs = drain_until(&f, |_| false);
    assert!(f.state.borrow().held_by_other.is_none(), "the change ran");
    assert!(runs.iter().all(Result::is_ok), "{runs:?}");
    assert!(
        runs.iter().all(|r| !matches!(
            r.as_ref().unwrap()["phase"].as_str(),
            Some("failed" | "given_up")
        )),
        "{runs:?}"
    );
    assert_eq!(kim_seats(&f, &rooms), 0);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// A run of the queue whose hold runs past the kernel's lock wait (a change holds the project
/// longer than 5 s) is refused with `order.retry` and taken back: it writes nothing.
#[test]
fn a_run_of_the_queue_whose_hold_runs_out_writes_nothing() {
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
    remove_kim(&f, &x);
    assert_eq!(kim_seats(&f, &rooms), 14);
    let out = drain_until(&f, |_| true);
    assert_eq!(out[0].as_ref().unwrap()["phase"], json!("marked"));
    let before = f.obj(&p).attrs[NEEDS_REPAIR].clone();
    f.state.borrow_mut().held_by_other = Some((p.clone(), None));
    let out = drain_until(&f, |_| true);
    let e = out[0].as_ref().unwrap_err();
    assert_eq!(error_id(e), "order.retry", "{e}");
    assert_eq!(kim_seats(&f, &rooms), 14);
    assert_eq!(f.obj(&p).attrs[NEEDS_REPAIR], before);
    f.state.borrow_mut().held_by_other = None;
    drain_until(&f, |_| false);
    assert_eq!(kim_seats(&f, &rooms), 0);
}

/// A run of the queue that waits at its hold for a `repairAccess` that takes `NeedsRepair` off:
/// it reads the project again under the hold, finds nothing waiting and ends without writing and
/// without a failure.
#[test]
fn a_run_of_the_queue_whose_project_was_repaired_while_it_waited_writes_nothing() {
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
    remove_kim(&f, &x);
    assert_eq!(kim_seats(&f, &rooms), 14);
    let out = drain_until(&f, |_| true);
    assert_eq!(out[0].as_ref().unwrap()["phase"], json!("marked"));
    // the other request: what a `repairAccess` that ends its run commits last; where the writes
    // stood when it committed
    let after = std::rc::Rc::new(std::cell::Cell::new(None));
    let (q, a) = (p.clone(), after.clone());
    f.state.borrow_mut().held_by_other = Some((
        p.clone(),
        Some(Box::new(move |f: &Fake| {
            carrier(f)
                .order(&json!([{ "op": "detach", "id": q, "type": NEEDS_REPAIR }]))
                .unwrap();
            a.set(Some(mark(f)));
        })),
    ));
    let refused = f.state.borrow().refused_orders;
    // the run ends with `{"project": null}`, which `drain_until` does not list; a failed or
    // aborted run it would list
    let out = drain_until(&f, |_| true);
    assert!(out.is_empty(), "{out:?}");
    assert_eq!(f.state.borrow().refused_orders, refused, "nothing refused");
    let n = after.get().expect("the other request ran");
    assert_eq!(writes(&f, n), 0, "the run wrote nothing");
    assert_eq!(kim_seats(&f, &rooms), 14);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// A change that may leave seats at a project the module's account no longer writes (its room
/// hangs outside `projects`) does not hold it: the kernel would refuse the hold, and the refusal
/// would take back the whole change. The change goes on without the hold.
#[test]
fn a_change_at_a_project_out_of_reach_does_not_hold_it() {
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Small", 2);
    assert!(kim_seats(&f, &rooms) > 0);
    f.put("room-out", room_obj("room-root"));
    let room = f.refs(&p, "room")[0].clone();
    f.rehang(&room, "room-out");
    // the fake refuses the hold there, as the kernel does
    let e = carrier(&f)
        .order(&json!([{ "op": "hold", "id": p }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "rights.denied", "{e}");
    let before = f.orders().len();
    remove_kim(&f, &x);
    assert_eq!(kim_seats(&f, &rooms), 0);
    let held = f.orders()[before..]
        .iter()
        .any(|(_, o)| ops_of(o).iter().any(|x| x["op"] == "hold"));
    assert!(!held, "no hold");
}

/// A change in an explicit transaction that wrote the project before (its version moved within
/// the transaction) and then leaves seats for the queue: no expected version of the project, so
/// the kernel's check at the end of the transaction (against the version before its first write)
/// does not refuse the module's own order.
#[test]
fn seats_left_over_inside_an_explicit_transaction_are_not_refused() {
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
    f.state.borrow_mut().objects.get_mut(&p).unwrap().version = Some(1);
    f.state.borrow_mut().tx = Some(BTreeMap::new());
    f.caller()
        .order(&json!([{ "op": "update", "id": p, "types": { PROJECT: { "name": "Crowd 2" } } }]))
        .unwrap();
    assert_eq!(f.obj(&p).version, Some(2));
    let before = f.orders().len();
    remove_kim(&f, &x);
    f.state.borrow_mut().tx = None;
    assert_eq!(kim_seats(&f, &rooms), 14);
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    for (_, o) in f.orders().into_iter().skip(before) {
        assert!(o["expectVersions"].get(&p).is_none(), "{o}");
    }
}

/// `repairAccess` holds the project in every call that writes, also where it carries no
/// `NeedsRepair`: a change that would leave seats for the queue while the call runs waits and is
/// refused (`order.retry`), so it cannot leave seats between the call's core and the end of its
/// run, and `NeedsRepair` is never taken off with seats open.
#[test]
fn repair_access_holds_the_project_so_no_seats_are_left_while_it_runs() {
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
    f.admin();
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    // kim's party emptied without its hooks: the seats are not settled yet
    f.state.borrow_mut().hooks = false;
    remove_kim(&f, &x);
    f.state.borrow_mut().hooks = true;
    let tried = std::rc::Rc::new(std::cell::RefCell::new(None));
    let (q, t) = (p.clone(), tried.clone());
    {
        let mut st = f.state.borrow_mut();
        st.meanwhile_held = true;
        st.meanwhile = Some((
            p.clone(),
            Box::new(move |f: &Fake| {
                let caller = f.caller();
                let sys = caller.system().unwrap();
                *t.borrow_mut() = Some(super::seats::settle_project(sys.as_ref(), &q, Some("kim")));
            }),
        ));
    }
    let mut cursor = Value::Null;
    for _ in 0..20 {
        let out = op(
            &f,
            "repairAccess",
            json!({ "project": p, "cursor": cursor }),
        )
        .unwrap();
        if out["done"] == true {
            break;
        }
        cursor = out["cursor"].clone();
    }
    f.state.borrow_mut().meanwhile_held = false;
    let e = tried
        .borrow_mut()
        .take()
        .expect("the change ran")
        .unwrap_err();
    assert_eq!(error_id(&e), "order.retry", "{e}");
    assert_eq!(kim_seats(&f, &rooms), 0);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    // and every call held the project first
    let holds = f
        .orders()
        .iter()
        .filter(|(_, o)| {
            ops_of(o)
                .iter()
                .any(|x| x["op"] == "hold" && x["id"] == json!(p))
        })
        .count();
    assert!(holds > 0);
}

/// `repairAccess` that settles the core of a project whose seats the queue has open moves the
/// queue's position to where the queue goes on after its core, not to the call's cursor, and only
/// where it left nothing out.
#[test]
fn repair_access_past_the_core_gives_the_queue_its_own_resume() {
    use super::repair::{HARD_UP_AT, TIME_UP_AT};
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
    f.admin();
    set_needs_repair(&f, &p, json!({ "position": "s:" }));
    remove_kim(&f, &x);
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "position"), json!("core>s:"));
    // the call settles the seats and stops right after the core
    TIME_UP_AT.with(|c| c.set(Some(0)));
    HARD_UP_AT.with(|c| c.set(Some(0)));
    let out = op(&f, "repairAccess", json!({ "project": p }));
    TIME_UP_AT.with(|c| c.set(None));
    HARD_UP_AT.with(|c| c.set(None));
    let out = out.unwrap();
    assert_eq!(out["done"], json!(false), "{out}");
    assert_ne!(out["cursor"], json!("core"), "{out}");
    assert_eq!(kim_seats(&f, &rooms), 0);
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "position"), json!("s:"));
    // a bare core goes on at the attachments
    let f = Fake::new();
    let (p, _, x) = kim_in_areas(&f, "Crowd", 80);
    f.admin();
    set_needs_repair(&f, &p, json!({}));
    remove_kim(&f, &x);
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "position"), Value::Null);
    TIME_UP_AT.with(|c| c.set(Some(0)));
    HARD_UP_AT.with(|c| c.set(Some(0)));
    let out = op(&f, "repairAccess", json!({ "project": p }));
    TIME_UP_AT.with(|c| c.set(None));
    HARD_UP_AT.with(|c| c.set(None));
    assert_eq!(out.unwrap()["done"], json!(false));
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "position"), json!("a:"));
    // a project queued for its seats alone needs nothing more once the core settled them
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
    f.admin();
    remove_kim(&f, &x);
    assert_eq!(
        f.attr(&p, NEEDS_REPAIR, "position"),
        json!(super::repair::SEATS_ONLY)
    );
    TIME_UP_AT.with(|c| c.set(Some(0)));
    HARD_UP_AT.with(|c| c.set(Some(0)));
    let out = op(&f, "repairAccess", json!({ "project": p }));
    TIME_UP_AT.with(|c| c.set(None));
    HARD_UP_AT.with(|c| c.set(None));
    assert_eq!(out.unwrap()["done"], json!(false));
    assert_eq!(kim_seats(&f, &rooms), 0);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// A project with seats open gets at most `SEAT_TURNS` sections in a row while the rest of the
/// queue waits; then a project of the rest gets a run.
#[test]
fn a_project_with_seats_open_shares_the_queue() {
    use super::repair::SEAT_TURNS;
    use super::seats::REPAIR_ELAPSED_MS;
    let f = Fake::new();
    let upgraded: Vec<String> = (0..2)
        .map(|i| project_with(&f, &format!("U{i}"), &[]))
        .collect();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
    for u in &upgraded {
        set_needs_repair(&f, u, json!({}));
    }
    remove_kim(&f, &x);
    assert_eq!(kim_seats(&f, &rooms), 14);
    // one unseat a run: 14 sections of the seats project
    REPAIR_ELAPSED_MS.with(|c| c.set(Some(6_000)));
    let order = std::cell::RefCell::new(vec![]);
    drain_until(&f, |out| {
        if let Ok(o) = out
            && (o["phase"] == "section" || o["phase"] == "done")
        {
            order
                .borrow_mut()
                .push(o["project"].as_str().unwrap_or("").to_string());
        }
        !f.obj(&p).has(NEEDS_REPAIR)
    });
    REPAIR_ELAPSED_MS.with(|c| c.set(None));
    let order = order.into_inner();
    // while the rest of the queue waits (up to its last run), never more than SEAT_TURNS
    // sections of the seats project in a row; each project of the rest got its run
    let last = order.iter().rposition(|id| *id != p).expect("the rest ran");
    let mut row = 0;
    for id in &order[..last] {
        if *id == p {
            row += 1;
            assert!(row <= SEAT_TURNS as usize, "{order:?}");
        } else {
            row = 0;
        }
    }
    let others: BTreeSet<&String> = order.iter().filter(|id| **id != p).collect();
    assert_eq!(others.len(), upgraded.len(), "{order:?}");
    assert_eq!(kim_seats(&f, &rooms), 0);
    drain_until(&f, |_| false);
    for u in &upgraded {
        assert!(!f.obj(u).has(NEEDS_REPAIR), "{u}");
    }
}

/// Two projects with seats open share the queue in rounds: neither gets more than `SEAT_TURNS`
/// sections in a row while the other waits, also where the older one is already in progress
/// when the other comes, and both are through in the end.
#[test]
fn projects_with_seats_open_take_turns() {
    use super::repair::SEAT_TURNS;
    use super::seats::REPAIR_ELAPSED_MS;
    let f = Fake::new();
    let (a, ra, xa) = kim_in_areas(&f, "Alpha", 80);
    // a second project of kim's (kim exists already)
    let b = project_with(&f, "Beta", &[]);
    let contributor = role_of(&f, KEY_CONTRIBUTOR);
    f.caller()
        .order(&party(&f, &b, &contributor, Some("kim")))
        .unwrap();
    let rb: Vec<String> = (0..80)
        .map(|i| {
            let x = area(&f, &b, &format!("B{i}"));
            f.refs(&x, "room")[0].clone()
        })
        .collect();
    let xb = party_id(&f, &b, KEY_CONTRIBUTOR, "kim");
    // one unseat a run: 14 sections each
    REPAIR_ELAPSED_MS.with(|c| c.set(Some(6_000)));
    remove_kim(&f, &xa);
    assert_eq!(kim_seats(&f, &ra), 14);
    // the first project is in progress, past its turns, when the second comes
    let n = std::cell::Cell::new(0);
    drain_until(&f, |out| {
        if out.as_ref().is_ok_and(|o| o["phase"] == "section") {
            n.set(n.get() + 1);
        }
        n.get() == SEAT_TURNS as usize + 1
    });
    remove_kim(&f, &xb);
    assert_eq!(kim_seats(&f, &rb), 14);
    let order = std::cell::RefCell::new(vec![]);
    drain_until(&f, |out| {
        if let Ok(o) = out
            && (o["phase"] == "section" || o["phase"] == "done")
        {
            order
                .borrow_mut()
                .push(o["project"].as_str().unwrap_or("").to_string());
        }
        !f.obj(&a).has(NEEDS_REPAIR) && !f.obj(&b).has(NEEDS_REPAIR)
    });
    REPAIR_ELAPSED_MS.with(|c| c.set(None));
    let order = order.into_inner();
    let last_a = order.iter().rposition(|id| *id == a).expect("a ran");
    let last_b = order.iter().rposition(|id| *id == b).expect("b ran");
    // while both wait, never more than SEAT_TURNS sections of one in a row
    let mut row = (String::new(), 0);
    for id in &order[..last_a.min(last_b)] {
        row = if *id == row.0 {
            (id.clone(), row.1 + 1)
        } else {
            (id.clone(), 1)
        };
        assert!(row.1 <= SEAT_TURNS as usize, "{order:?}");
    }
    // the second project got its first section before the first project was through
    let first_b = order.iter().position(|id| *id == b).unwrap();
    assert!(first_b < last_a, "{order:?}");
    assert!(first_b <= 1, "{order:?}");
    assert_eq!(kim_seats(&f, &ra), 0);
    assert_eq!(kim_seats(&f, &rb), 0);
}

/// More projects with seats open than one run used to give their turns back (20): every one of
/// them gets its next row of turns, oldest first, before any of them is through.
#[test]
fn many_projects_with_seats_open_all_get_their_turns_again() {
    use super::seats::{CALL_ELAPSED_MS, REPAIR_ELAPSED_MS};
    let f = Fake::new();
    let (first, _, x) = kim_in_areas(&f, "P00", 6);
    let mut parties = vec![(first.clone(), x)];
    let contributor = role_of(&f, KEY_CONTRIBUTOR);
    for k in 1..22 {
        let p = project_with(&f, &format!("P{k:02}"), &[]);
        f.caller()
            .order(&party(&f, &p, &contributor, Some("kim")))
            .unwrap();
        for i in 0..6 {
            area(&f, &p, &format!("P{k:02}-{i}"));
        }
        let x = party_id(&f, &p, KEY_CONTRIBUTOR, "kim");
        parties.push((p, x));
    }
    // removed late in the call: one area unseat at once, 11 left for the queue in each project
    CALL_ELAPSED_MS.with(|c| c.set(Some(3_400)));
    for (_, x) in &parties {
        remove_kim(&f, x);
    }
    CALL_ELAPSED_MS.with(|c| c.set(None));
    // one unseat a run: 11 sections each
    REPAIR_ELAPSED_MS.with(|c| c.set(Some(6_000)));
    let order = std::cell::RefCell::new(vec![]);
    drain_until(&f, |out| {
        let Ok(o) = out else { return false };
        if o["phase"] == "section" || o["phase"] == "done" {
            order.borrow_mut().push((
                o["project"].as_str().unwrap_or("").to_string(),
                o["phase"] == "done",
            ));
        }
        o["phase"] == "done"
    });
    REPAIR_ELAPSED_MS.with(|c| c.set(None));
    let order = order.into_inner();
    for (p, _) in &parties {
        let n = order.iter().filter(|(id, _)| id == p).count();
        assert!(
            n > 3,
            "{p}: {n} sections before the first project was through"
        );
    }
}

/// A run of the queue reads the areas only as far as its seats go: with time for one change, it
/// stops reading at the first area with seats open (here behind the 33 settled at once), and the
/// next runs go on from there; the last one, which finds nothing more, takes `NeedsRepair` off.
#[test]
fn a_run_reads_the_areas_only_as_far_as_its_seats_go() {
    use super::seats::REPAIR_ELAPSED_MS;
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 110);
    remove_kim(&f, &x);
    assert_eq!(kim_seats(&f, &rooms), 44);
    REPAIR_ELAPSED_MS.with(|c| c.set(Some(6_000)));
    let reads = std::cell::RefCell::new(vec![]);
    let last = std::cell::Cell::new(f.reads());
    drain_until(&f, |out| {
        let now = f.reads();
        if out.as_ref().is_ok_and(|o| o["phase"] == "section") {
            reads.borrow_mut().push(now - last.get());
        }
        last.set(now);
        reads.borrow().len() == 1
    });
    REPAIR_ELAPSED_MS.with(|c| c.set(None));
    assert_eq!(kim_seats(&f, &rooms), 43);
    // the run reads up to the first area with a seat left (the 67th, past the 66 unseated at
    // once): each area, its entries and its room's seats, a few reads an area
    let first = reads.into_inner()[0];
    assert!(first < 4 * 67, "{first} reads");
    drain_until(&f, |_| false);
    assert_eq!(kim_seats(&f, &rooms), 0);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// A run of the queue takes access away before it seats: with seats open in the first areas (as
/// people added to a large project leave them to the queue) and a holder nobody names any more in
/// the last area, whose unseat a change left to the queue (a sweep, `seats::Cursor`), the unseat
/// goes in the first run, although the seats before it fill the run.
#[test]
fn a_run_takes_an_unseat_behind_open_seats_first() {
    use super::seats::REPAIR_ELAPSED_MS;
    let f = Fake::new();
    let (p, rooms, _) = kim_in_areas(&f, "Crowd", 110);
    person(&f, "lee");
    // kim's seats in the first 109 area rooms open (109 seats, more than one run writes), and
    // lee, whom no party names, seated in the last one
    let mut ops: Vec<Value> = rooms[..109]
        .iter()
        .map(|r| json!({ "op": "unseat", "room": r, "seat": "editors", "holder": "kim" }))
        .collect();
    ops.push(json!({ "op": "seat", "room": rooms[109], "seat": "informed", "holder": "lee" }));
    f.caller()
        .system()
        .unwrap()
        .order(&Value::Array(ops))
        .unwrap();
    assert_eq!(kim_seats(&f, &rooms), 1);
    set_needs_repair(
        &f,
        &p,
        json!({ "repairReason": super::repair::REASON_SEATS,
            "position": super::repair::SEATS_ONLY, "unseatsLeft": super::seats::SWEEP_ALL }),
    );
    REPAIR_ELAPSED_MS.with(|c| c.set(Some(0)));
    drain_until(&f, |out| {
        out.as_ref()
            .is_ok_and(|o| o["phase"] == "section" || o["phase"] == "done")
    });
    REPAIR_ELAPSED_MS.with(|c| c.set(None));
    // the first work run: lee is out, and kim's seats are back as far as the run's time went
    assert!(
        !f.seat_holders_of(&rooms[109], "informed")
            .contains(&"lee".to_string())
    );
    let seated = kim_seats(&f, &rooms);
    assert!(seated > 1 && seated < 110, "{seated}");
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    drain_until(&f, |_| false);
    assert_eq!(kim_seats(&f, &rooms), 110);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// In a large project people added left hundreds of seats to the queue from the first area on,
/// and a person removed meanwhile still sits in the last areas. The queue's sweep for unseats
/// reads around the areas from where it stands, as far as half of a run's time goes (here 25 ms an
/// area: 46 areas a run), and writes the unseats it finds before any seat: the removed person is
/// out of every area within ceil(110 / 46) = 3 work runs, while seats are still open, and the
/// seats follow.
#[test]
fn a_sweep_takes_unseats_in_the_last_areas_within_a_few_runs() {
    use super::seats::{REPAIR_ELAPSED_MS, REPAIR_READ_MS};
    let f = Fake::new();
    let (p, rooms, _) = kim_in_areas(&f, "Crowd", 110);
    person(&f, "lee");
    // kim's seats open in the first 100 area rooms (100 seats, several runs), lee seated in the
    // last ten, as a removal leaves them
    let mut ops: Vec<Value> = rooms[..100]
        .iter()
        .map(|r| json!({ "op": "unseat", "room": r, "seat": "editors", "holder": "kim" }))
        .collect();
    for r in &rooms[100..] {
        ops.push(json!({ "op": "seat", "room": r, "seat": "editors", "holder": "lee" }));
    }
    f.caller()
        .system()
        .unwrap()
        .order(&Value::Array(ops))
        .unwrap();
    assert_eq!(kim_seats(&f, &rooms), 10);
    assert_eq!(area_seats_of(&f, &rooms, "lee"), 10);
    set_needs_repair(
        &f,
        &p,
        json!({ "repairReason": super::repair::REASON_SEATS,
            "position": super::repair::SEATS_ONLY, "unseatsLeft": super::seats::SWEEP_ALL }),
    );
    // 1 150 ms of reads at 25 ms an area: 46 areas a sweep run
    REPAIR_READ_MS.with(|c| c.set(Some(25)));
    let work = std::cell::Cell::new(0);
    drain_until(&f, |out| {
        if out
            .as_ref()
            .is_ok_and(|o| o["phase"] == "section" || o["phase"] == "done")
        {
            work.set(work.get() + 1);
        }
        area_seats_of(&f, &rooms, "lee") == 0 || work.get() == 10
    });
    assert_eq!(area_seats_of(&f, &rooms, "lee"), 0);
    assert!(
        work.get() <= 110_usize.div_ceil(46),
        "{} work runs",
        work.get()
    );
    // the seats are still open: the unseats did not wait for them
    assert!(kim_seats(&f, &rooms) < 110, "{}", kim_seats(&f, &rooms));
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "unseatsLeft"), Value::Null);
    drain_until(&f, |_| false);
    REPAIR_READ_MS.with(|c| c.set(None));
    REPAIR_ELAPSED_MS.with(|c| c.set(None));
    assert_eq!(kim_seats(&f, &rooms), 110);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// kim's seats open in the first 100 of 110 area rooms (100 seats, several runs) and lee, whom no
/// party names, seated in the last ten, with a sweep for unseats on: as a removal leaves them.
fn sweep_with_open_seats(f: &Fake) -> (String, Vec<String>) {
    let (p, rooms, _) = kim_in_areas(f, "Crowd", 110);
    person(f, "lee");
    let mut ops: Vec<Value> = rooms[..100]
        .iter()
        .map(|r| json!({ "op": "unseat", "room": r, "seat": "editors", "holder": "kim" }))
        .collect();
    for r in &rooms[100..] {
        ops.push(json!({ "op": "seat", "room": r, "seat": "editors", "holder": "lee" }));
    }
    f.caller()
        .system()
        .unwrap()
        .order(&Value::Array(ops))
        .unwrap();
    set_needs_repair(
        f,
        &p,
        json!({ "repairReason": super::repair::REASON_SEATS,
            "position": super::repair::SEATS_ONLY, "unseatsLeft": super::seats::SWEEP_ALL }),
    );
    (p, rooms)
}

/// Runs the queue until its next work run (`section` or `done`).
fn one_work_run(f: &Fake) {
    drain_until(f, |out| {
        out.as_ref()
            .is_ok_and(|o| o["phase"] == "section" || o["phase"] == "done")
    });
}

/// The area where a sweep stands is removed halfway through its round (`removeArea` deletes
/// without a settle): the sweep cannot tell which areas it still owes, so it goes round every
/// area anew from the first, and lee loses every area seat before the round ends. Read from the
/// first area with the count it had left, it would end before the last areas.
#[test]
fn a_sweep_whose_area_was_removed_goes_round_every_area() {
    use super::seats::{REPAIR_ELAPSED_MS, REPAIR_READ_MS};
    let f = Fake::new();
    let (p, rooms) = sweep_with_open_seats(&f);
    assert_eq!(area_seats_of(&f, &rooms, "lee"), 10);
    // 46 areas a sweep run (25 ms an area, half of 2.3 s)
    REPAIR_READ_MS.with(|c| c.set(Some(25)));
    one_work_run(&f);
    let at = f.attr(&p, NEEDS_REPAIR, "unseatsFrom");
    let left = f.attr(&p, NEEDS_REPAIR, "unseatsLeft");
    assert_eq!(left, json!(110 - 46), "{at} {left}");
    let area = at.as_str().unwrap().to_string();
    REPAIR_READ_MS.with(|c| c.set(None));
    REPAIR_ELAPSED_MS.with(|c| c.set(None));
    op(&f, "removeArea", json!({ "id": area })).unwrap();
    assert!(!f.exists(&area));
    let rooms: Vec<String> = rooms.into_iter().filter(|r| f.exists(r)).collect();
    assert_eq!(rooms.len(), 109);
    REPAIR_READ_MS.with(|c| c.set(Some(25)));
    // until the round ends: lee is out of every area by then
    drain_until(&f, |_| f.attr(&p, NEEDS_REPAIR, "unseatsLeft").is_null());
    REPAIR_READ_MS.with(|c| c.set(None));
    REPAIR_ELAPSED_MS.with(|c| c.set(None));
    assert_eq!(area_seats_of(&f, &rooms, "lee"), 0);
    drain_until(&f, |_| false);
    assert_eq!(kim_seats(&f, &rooms), 109);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// A run whose start took long (2 s of its 2.3 s seat time before it reads the areas: rooms
/// brought in step, the parties read) still moves the sweep on by 20 areas at least, instead of
/// stopping after the first area because its reads, counted from the hold, took half of the time.
#[test]
fn a_sweep_reads_twenty_areas_after_a_slow_start() {
    use super::seats::{REPAIR_ELAPSED_MS, REPAIR_READ_MS, REPAIR_START_MS};
    let f = Fake::new();
    let (p, rooms) = sweep_with_open_seats(&f);
    REPAIR_START_MS.with(|c| c.set(Some(2_000)));
    REPAIR_READ_MS.with(|c| c.set(Some(10)));
    one_work_run(&f);
    REPAIR_START_MS.with(|c| c.set(None));
    REPAIR_READ_MS.with(|c| c.set(None));
    REPAIR_ELAPSED_MS.with(|c| c.set(None));
    let left = f.attr(&p, NEEDS_REPAIR, "unseatsLeft");
    assert!(
        left.as_u64()
            .is_some_and(|n| n <= (110 - super::seats::SWEEP_MIN_AREAS) as u64),
        "{left}"
    );
    drain_until(&f, |_| false);
    assert_eq!(area_seats_of(&f, &rooms, "lee"), 0);
    assert_eq!(kim_seats(&f, &rooms), 110);
}

/// A removal while the queue has seats of the project open reads the rooms `seats-of` names, and
/// that names kim's area seats in another project as well (60 areas): only a lookup of each room
/// tells them apart, and the removal looks up 24 rooms at most, whatever the order they come in.
/// The other project keeps every seat; the queue ends kim's seats in this one.
#[test]
fn a_removal_while_seats_are_queued_bounds_its_lookups_of_other_projects() {
    // alone: kim in this project only
    let f = Fake::new();
    let (p, _, x) = kim_in_areas(&f, "Crowd", 110);
    set_needs_repair(
        &f,
        &p,
        json!({ "repairReason": super::repair::REASON_SEATS,
            "position": super::repair::SEATS_ONLY }),
    );
    let before = f.reads();
    remove_kim(&f, &x);
    let alone = f.reads() - before;
    // kim also a contributor in a project of 60 areas
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 110);
    let other = project_with(&f, "Other", &[]);
    let contributor = role_of(&f, KEY_CONTRIBUTOR);
    f.caller()
        .order(&party(&f, &other, &contributor, Some("kim")))
        .unwrap();
    let other_rooms: Vec<String> = (0..60)
        .map(|i| {
            let a = area(&f, &other, &format!("B{i}"));
            f.refs(&a, "room")[0].clone()
        })
        .collect();
    assert_eq!(kim_seats(&f, &other_rooms), 60);
    set_needs_repair(
        &f,
        &p,
        json!({ "repairReason": super::repair::REASON_SEATS,
            "position": super::repair::SEATS_ONLY }),
    );
    let before = f.reads();
    remove_kim(&f, &x);
    let both = f.reads() - before;
    assert!(both <= alone + 24 + 10, "{both} reads against {alone}");
    assert_eq!(kim_seats(&f, &other_rooms), 60);
    drain_until(&f, |_| false);
    assert_eq!(kim_seats(&f, &rooms), 0);
    assert_eq!(kim_seats(&f, &other_rooms), 60);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// The reading of seats goes on where the last run left (`seatsFrom`): a run reads the areas from
/// the first one with seats open, not from the first area, so its time goes into seats (here
/// 25 ms an area: the 100 seats at about 60 weights each go in three runs instead of reading the
/// settled areas first every time), and the last run takes `NeedsRepair` off.
#[test]
fn the_reading_of_seats_goes_on_where_the_last_run_left() {
    use super::seats::{REPAIR_ELAPSED_MS, REPAIR_READ_MS};
    let f = Fake::new();
    let (p, rooms, _) = kim_in_areas(&f, "Crowd", 110);
    let ops: Vec<Value> = rooms[..100]
        .iter()
        .map(|r| json!({ "op": "unseat", "room": r, "seat": "editors", "holder": "kim" }))
        .collect();
    f.caller()
        .system()
        .unwrap()
        .order(&Value::Array(ops))
        .unwrap();
    set_needs_repair(
        &f,
        &p,
        json!({ "repairReason": super::repair::REASON_SEATS,
            "position": super::repair::SEATS_ONLY }),
    );
    REPAIR_READ_MS.with(|c| c.set(Some(25)));
    let seats = std::cell::RefCell::new(vec![kim_seats(&f, &rooms)]);
    let runs = drain_until(&f, |_| {
        seats.borrow_mut().push(kim_seats(&f, &rooms));
        false
    });
    REPAIR_READ_MS.with(|c| c.set(None));
    REPAIR_ELAPSED_MS.with(|c| c.set(None));
    assert!(runs.iter().all(Result::is_ok), "{runs:?}");
    assert_eq!(kim_seats(&f, &rooms), 110);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    let seats = seats.into_inner();
    let work: Vec<usize> = seats
        .windows(2)
        .filter(|w| w[1] != w[0])
        .map(|w| w[1] - w[0])
        .collect();
    // every run that seats writes more than the 26 of a run that reads from the first area
    assert!(work.len() <= 5, "{work:?}");
    assert!(work[..work.len() - 1].iter().all(|n| *n > 30), "{work:?}");
}

/// While the queue has seats of a project open already, a person removed takes the unseats at the
/// project's rooms and a share of 0.5 s of area unseats at once (4 at 80 areas, 106 ms each), and
/// leaves the rest to the queue: several people removed in one order then fit into the kernel's
/// 10 s for the whole order, which each hook's own clock does not see.
#[test]
fn a_removal_while_seats_are_queued_takes_a_share_of_area_unseats() {
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
    let room = f.refs(&p, "room")[0].clone();
    set_needs_repair(
        &f,
        &p,
        json!({ "repairReason": super::repair::REASON_SEATS,
            "position": super::repair::SEATS_ONLY }),
    );
    assert_eq!(kim_seats(&f, &rooms), 80);
    remove_kim(&f, &x);
    assert!(
        !f.seat_holders_of(&room, "members")
            .contains(&"kim".to_string())
    );
    assert_eq!(kim_seats(&f, &rooms), 76);
    drain_until(&f, |_| false);
    assert_eq!(kim_seats(&f, &rooms), 0);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// A removal while the queue has seats of the project open reads only the area rooms the person
/// sits in (`seats-of`), as many as its share of area unseats takes, not every area room: in a
/// project of 110 areas it reads a tenth of what a removal without the queue reads, takes the
/// project's rooms and 4 area unseats at once, starts a sweep for the rest, and the queue ends
/// them.
#[test]
fn a_removal_while_seats_are_queued_reads_only_the_persons_seats() {
    // without the queue: every area room is read
    let f = Fake::new();
    let (_, _, x) = kim_in_areas(&f, "Crowd", 110);
    let before = f.reads();
    remove_kim(&f, &x);
    let full = f.reads() - before;
    // with the queue open
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 110);
    let room = f.refs(&p, "room")[0].clone();
    set_needs_repair(
        &f,
        &p,
        json!({ "repairReason": super::repair::REASON_SEATS,
            "position": super::repair::SEATS_ONLY }),
    );
    let before = f.reads();
    let calls = f.state.borrow().seats_of_calls;
    remove_kim(&f, &x);
    let held = f.reads() - before;
    assert_eq!(f.state.borrow().seats_of_calls, calls + 1);
    assert!(held * 4 < full, "{held} reads against {full}");
    assert!(
        !f.seat_holders_of(&room, "members")
            .contains(&"kim".to_string())
    );
    assert_eq!(kim_seats(&f, &rooms), 110 - 4);
    assert_eq!(
        f.attr(&p, NEEDS_REPAIR, "unseatsLeft"),
        json!(super::seats::SWEEP_ALL)
    );
    drain_until(&f, |_| false);
    assert_eq!(kim_seats(&f, &rooms), 0);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// An entry right after its area, while the queue still seats the area's informed: the seats past
/// the budget of one change go to the queue, instead of counting the seats the queue holds open
/// and refusing the entry (`projects.too_large`). The entry moves the members who sit already from
/// `informed` to `editors` (a move up each, an unseat and a seat that go together and take nobody's
/// access), and the queue seats and moves the rest.
#[test]
fn an_entry_while_the_queue_seats_its_area_leaves_seats_over_the_budget_to_it() {
    let f = Fake::new();
    let members = uuid_people(&f, 11, 100);
    let p = project_with(&f, "Crowd", &members);
    let a = area(&f, &p, "All");
    let r = f.refs(&a, "room")[0].clone();
    assert_eq!(f.seat_holders_of(&r, "informed").len(), 100);
    // 45 of the informed still open in the queue
    let ops: Vec<Value> = members[..45]
        .iter()
        .map(|m| json!({ "op": "unseat", "room": r, "seat": "informed", "holder": m }))
        .collect();
    f.caller()
        .system()
        .unwrap()
        .order(&Value::Array(ops))
        .unwrap();
    set_needs_repair(
        &f,
        &p,
        json!({ "repairReason": super::repair::REASON_SEATS,
            "position": super::repair::SEATS_ONLY }),
    );
    let member = role_of(&f, KEY_MEMBER);
    // 45 seats on `editors` (750 + 45 x 85 = 4 575, the first in the order) and 55 moves up from
    // `informed` (85 + 160 each), of which 30 fit (11 925)
    entry(&f, &a, &member, "write").unwrap();
    assert_eq!(f.seat_holders_of(&r, "informed").len(), 25);
    assert_eq!(f.seat_holders_of(&r, "editors").len(), 75);
    // whoever sat keeps a seat
    assert_eq!(one_seat_each(&f, &r, &members[45..]), 30);
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    drain_until(&f, |_| false);
    assert!(f.seat_holders_of(&r, "informed").is_empty());
    assert_eq!(f.seat_holders_of(&r, "editors").len(), 100);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// A hand-over in 50 areas that runs short of time (the call has used 3 s): the earlier manager's
/// area seats go with the queue (`pending`), the next manager gets the project's rooms at once and
/// the area seats from the queue; after it, the next manager sits in every area room and the
/// earlier one in none.
#[test]
fn the_queue_seats_the_next_manager_after_a_hand_over_short_of_time() {
    use super::seats::CALL_ELAPSED_MS;
    let f = Fake::new();
    person(&f, "zoe");
    let me = f.caller().me();
    let p = project_with(&f, "Fifty", &[]);
    let rooms: Vec<String> = (0..50)
        .map(|i| {
            let a = area(&f, &p, &format!("F{i}"));
            f.refs(&a, "room")[0].clone()
        })
        .collect();
    CALL_ELAPSED_MS.with(|c| c.set(Some(3_000)));
    let out = op(&f, "handOverProject", json!({ "project": p, "to": "zoe" }));
    CALL_ELAPSED_MS.with(|c| c.set(None));
    let out = out.unwrap();
    assert_eq!(out["pending"], json!(true), "{out}");
    let zoe = |f: &Fake| {
        rooms
            .iter()
            .filter(|r| f.seat_holders_of(r, "manager").contains(&"zoe".to_string()))
            .count()
    };
    assert!(zoe(&f) < 50, "{}", zoe(&f));
    drain_until(&f, |_| false);
    for r in &rooms {
        assert_eq!(f.seat_holders_of(r, "manager"), vec!["zoe".to_string()]);
    }
    assert!(
        rooms
            .iter()
            .all(|r| !f.seat_holders_of(r, "manager").contains(&me))
    );
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// The budgets of a change and of a run of the queue together stay below the kernel's 10 s: a
/// change waits at most for the hold of a run (`REPAIR_SEAT_TIME` and about 0.7 s for the writes
/// that end it and the commit), then takes `ORDER_SEAT_TIME_MS` for its seats and about 1.5 s for
/// the rest of its order and the kernel.
#[test]
fn a_change_and_a_run_of_the_queue_share_the_ten_seconds() {
    let hold = super::seats::REPAIR_SEAT_TIME.as_millis() as u64 + 700;
    assert!(hold <= 3_000, "{hold}");
    assert!(super::repair::HELD_HARD_LIMIT.as_millis() as u64 + 1_000 <= 3_000);
    let change = super::seats::ORDER_SEAT_TIME_MS + 1_500;
    assert!(hold + change < 10_000 - 1_000, "{hold} + {change}");
}

/// Seats left over at a project the queue gave up on: it goes back into the queue (failures, last
/// error, mark and finding state cleared), and its seats are taken off.
#[test]
fn seats_left_over_put_a_given_up_project_back_into_the_queue() {
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
    set_needs_repair(
        &f,
        &p,
        json!({ "failures": 5, "lastError": "store.refused", "findingState": "raised",
            "position": "a:" }),
    );
    remove_kim(&f, &x);
    assert_eq!(kim_seats(&f, &rooms), 14);
    for k in ["failures", "lastError", "attemptAt", "findingState"] {
        assert_eq!(f.attr(&p, NEEDS_REPAIR, k), Value::Null, "{k}");
    }
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "position"), json!("core>a:"));
    drain_until(&f, |_| false);
    assert_eq!(kim_seats(&f, &rooms), 0);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// More seats left over than one run takes: 180 area seats, 66 at once, the other 114 in runs of
/// at most 28 unseats each (`REPAIR_SEAT_TIME` from the run's hold), the repair staying at its core until none is open. A partial run is
/// progress, not a failure. Meanwhile a change of an area counts its own seats only: kim's are
/// the queue's.
#[test]
fn many_seats_left_over_go_in_bounded_runs_until_none_is_left() {
    use super::seats::REPAIR_ELAPSED_MS;
    REPAIR_ELAPSED_MS.with(|c| c.set(Some(0)));
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 180);
    assert_eq!(kim_seats(&f, &rooms), 180);
    remove_kim(&f, &x);
    assert_eq!(kim_seats(&f, &rooms), 114);
    // a new area seats its people and leaves kim's unseats to the queue (they would pass the
    // bound of one change)
    let extra = area(&f, &p, "Extra");
    let extra_room = f.refs(&extra, "room")[0].clone();
    assert!(!f.seat_holders_of(&extra_room, "manager").is_empty());
    assert_eq!(kim_seats(&f, &rooms), 114);
    let left = std::cell::RefCell::new(vec![kim_seats(&f, &rooms)]);
    let runs = drain_until(&f, |out| {
        let n = kim_seats(&f, &rooms);
        let mut l = left.borrow_mut();
        let before = *l.last().unwrap();
        assert!(
            before - n <= super::seats::UNSEAT_MAX,
            "{before} -> {n}: {out:?}"
        );
        if before != n {
            // a run that took seats off kept the repair at its core, or went past it once none
            // was left
            let pos = f.attr(&p, NEEDS_REPAIR, "position");
            assert!(n == 0 || pos == json!(super::repair::SEATS_ONLY), "{pos}");
        }
        l.push(n);
        false
    });
    assert!(runs.iter().all(Result::is_ok), "{runs:?}");
    assert!(
        runs.iter()
            .all(|r| r.as_ref().unwrap()["phase"] != "failed")
    );
    let left = left.into_inner();
    // 28 unseats a run (`REPAIR_SEAT_TIME`, 2.3 s from the hold): 114 seats in 5 runs
    assert_eq!(
        left.windows(2).filter(|w| w[0] != w[1]).count(),
        5,
        "{left:?}"
    );
    assert!(left.windows(2).all(|w| w[0] - w[1] <= 28), "{left:?}");
    assert_eq!(kim_seats(&f, &rooms), 0);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    REPAIR_ELAPSED_MS.with(|c| c.set(None));
}

/// The queue after an upgrade: every project carries `NeedsRepair`, one of them in progress. A
/// project whose seats are open goes first: the one in progress gives way after its section, and
/// the others wait until the seats are off.
#[test]
fn a_project_with_seats_open_goes_before_the_rest_of_the_queue() {
    use super::repair::{HARD_UP_AT, TIME_UP_AT};
    let f = Fake::new();
    let upgraded: Vec<String> = (0..3)
        .map(|i| project_with(&f, &format!("U{i}"), &[]))
        .collect();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
    assert!(
        upgraded.iter().all(|u| *u < p),
        "the seats project sorts last"
    );
    for u in &upgraded {
        set_needs_repair(&f, u, json!({}));
    }
    // one unit per run: the first project's repair takes sections
    TIME_UP_AT.with(|c| c.set(Some(0)));
    HARD_UP_AT.with(|c| c.set(Some(0)));
    let runs = std::cell::Cell::new(0);
    drain_until(&f, |_| {
        runs.set(runs.get() + 1);
        runs.get() == 2
    });
    assert_ne!(f.attr(&upgraded[0], NEEDS_REPAIR, "attemptAt"), Value::Null);
    assert_ne!(f.attr(&upgraded[0], NEEDS_REPAIR, "position"), Value::Null);
    remove_kim(&f, &x);
    let order = std::cell::RefCell::new(vec![]);
    drain_until(&f, |out| {
        let out = out.as_ref().unwrap();
        order.borrow_mut().push((
            out["project"].as_str().unwrap_or("").to_string(),
            out["yielded"] == true,
        ));
        !f.obj(&p).has(NEEDS_REPAIR)
    });
    TIME_UP_AT.with(|c| c.set(None));
    HARD_UP_AT.with(|c| c.set(None));
    let order = order.into_inner();
    // at most the section of the project in progress, which then gives way
    let others: Vec<_> = order.iter().filter(|(id, _)| *id != p).collect();
    assert_eq!(others.len(), 1, "{order:?}");
    assert!(
        others.iter().all(|(id, y)| *id == upgraded[0] && *y),
        "{order:?}"
    );
    assert_eq!(kim_seats(&f, &rooms), 0);
    for u in &upgraded {
        assert!(f.obj(u).has(NEEDS_REPAIR), "{u} waits");
    }
    // then the rest of the queue
    drain_until(&f, |_| false);
    for u in &upgraded {
        assert!(!f.obj(u).has(NEEDS_REPAIR), "{u}");
    }
}

/// Removing one person bounds the area unseats by the time of the hook's call as well: those
/// that end within `ORDER_SEAT_TIME_MS` of its start (the wait for the hold and the reads
/// included), at the estimate per unseat for the project's area rooms; the project's rooms always
/// go. kim holds 4 seats at the project's rooms and 80 in 80 area rooms (106 ms each).
#[test]
fn removing_a_person_bounds_its_area_unseats_by_the_time_of_the_call() {
    use super::seats::{CALL_ELAPSED_MS, unseat_ms};
    assert_eq!(unseat_ms(40), 93);
    assert_eq!(unseat_ms(80), 106);
    assert_eq!(unseat_ms(110), 116);
    // (3 500 - 4 x 106) / 106 = 29 area unseats at once; from 2 s, 10
    for (ms, left) in [(0, 51), (2_000, 70), (5_000, 80)] {
        let f = Fake::new();
        let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
        CALL_ELAPSED_MS.with(|c| c.set(Some(ms)));
        remove_kim(&f, &x);
        CALL_ELAPSED_MS.with(|c| c.set(None));
        assert_eq!(kim_seats(&f, &rooms), left, "{ms} ms");
        let general = f.refs(&p, "generalRoom")[0].clone();
        assert!(
            !f.seat_holders_of(&general, "editors")
                .contains(&"kim".to_string()),
            "{ms} ms: the project's rooms go at once"
        );
        assert_eq!(
            f.attr(&p, NEEDS_REPAIR, "position"),
            json!(super::repair::SEATS_ONLY)
        );
        drain_until(&f, |_| false);
        assert_eq!(kim_seats(&f, &rooms), 0);
        assert!(!f.obj(&p).has(NEEDS_REPAIR));
    }
}

/// `who`'s seats in the area rooms `rooms`.
fn area_seats_of(f: &Fake, rooms: &[String], who: &str) -> usize {
    rooms
        .iter()
        .map(|r| {
            ["informed", "editors"]
                .iter()
                .filter(|s| f.seat_holders_of(r, s).contains(&who.to_string()))
                .count()
        })
        .sum()
}

/// Adding a person bounds the area seats by the time of the hook's call as well: the project's
/// rooms at once, then as many area seats as end within `ORDER_SEAT_ADD_MS` of the call's start
/// at 30 ms each; the repair queue seats the rest. lee, a contributor, gets 4 seats at the
/// project's rooms and 80 in 80 area rooms.
#[test]
fn adding_a_person_bounds_its_area_seats_by_the_time_of_the_call() {
    use super::seats::CALL_ELAPSED_MS;
    // 3 000 - 2 000 - 4 x 30 = 880 ms: 29 area seats
    for (ms, seated) in [(0, 80), (2_000, 29), (5_000, 0)] {
        let f = Fake::new();
        let (p, rooms, _) = kim_in_areas(&f, "Crowd", 80);
        person(&f, "lee");
        let contributor = role_of(&f, KEY_CONTRIBUTOR);
        CALL_ELAPSED_MS.with(|c| c.set(Some(ms)));
        let out = f.caller().order(&party(&f, &p, &contributor, Some("lee")));
        CALL_ELAPSED_MS.with(|c| c.set(None));
        out.unwrap();
        assert_eq!(area_seats_of(&f, &rooms, "lee"), seated, "{ms} ms");
        let general = f.refs(&p, "generalRoom")[0].clone();
        assert!(
            f.seat_holders_of(&general, "editors")
                .contains(&"lee".to_string()),
            "{ms} ms: the project's rooms at once"
        );
        if seated == 80 {
            assert!(!f.obj(&p).has(NEEDS_REPAIR), "{ms} ms");
            continue;
        }
        assert_eq!(
            f.attr(&p, NEEDS_REPAIR, "position"),
            json!(super::repair::SEATS_ONLY),
            "{ms} ms"
        );
        drain_until(&f, |_| false);
        assert_eq!(area_seats_of(&f, &rooms, "lee"), 80, "{ms} ms");
        assert_eq!(kim_seats(&f, &rooms), 80, "{ms} ms: kim keeps hers");
        assert!(!f.obj(&p).has(NEEDS_REPAIR));
    }
}

/// Several people added in one order to a project of many areas: the first one's settle spends
/// the time on area seats and leaves the rest to the queue; the settles after it see the project
/// queued and leave every area seat of theirs to the queue as well, seating the project's rooms
/// only. The queue seats everyone.
#[test]
fn people_added_together_leave_their_area_seats_to_the_queue() {
    use super::seats::CALL_ELAPSED_MS;
    let f = Fake::new();
    let (p, rooms, _) = kim_in_areas(&f, "Crowd", 80);
    let contributor = role_of(&f, KEY_CONTRIBUTOR);
    let mut ops = vec![];
    for w in ["lee", "max", "ned"] {
        person(&f, w);
        ops.extend(
            party(&f, &p, &contributor, Some(w))
                .as_array()
                .unwrap()
                .clone(),
        );
    }
    let n = f.orders().len();
    CALL_ELAPSED_MS.with(|c| c.set(Some(2_000)));
    let out = f.caller().order(&Value::Array(ops));
    CALL_ELAPSED_MS.with(|c| c.set(None));
    out.unwrap();
    assert_eq!(area_seats_of(&f, &rooms, "lee"), 29);
    assert_eq!(area_seats_of(&f, &rooms, "max"), 0);
    assert_eq!(area_seats_of(&f, &rooms, "ned"), 0);
    // no seat at an area room besides lee's in the order
    let at_areas = f.orders()[n..]
        .iter()
        .flat_map(|(_, o)| o.as_array().cloned().unwrap_or_default())
        .filter(|o| o["op"] == "seat" && rooms.iter().any(|r| o["room"] == json!(r)))
        .count();
    assert_eq!(at_areas, 29);
    let general = f.refs(&p, "generalRoom")[0].clone();
    for w in ["lee", "max", "ned"] {
        assert!(
            f.seat_holders_of(&general, "editors")
                .contains(&w.to_string()),
            "{w}"
        );
    }
    assert_eq!(
        f.attr(&p, NEEDS_REPAIR, "position"),
        json!(super::repair::SEATS_ONLY)
    );
    drain_until(&f, |_| false);
    for w in ["lee", "max", "ned"] {
        assert_eq!(area_seats_of(&f, &rooms, w), 80, "{w}");
    }
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// The writes of a settle follow the clock: where the kernel takes longer than the estimate (200
/// ms an unseat here against 93), the chunk that would end past `ORDER_SEAT_TIME_MS` and the rest
/// go to the queue. kim's 4 seats at the project's rooms and 10 area unseats go in the first
/// chunk (2.8 s); the next 10 would end at about 4.8 s.
#[test]
fn the_writes_of_a_settle_stop_when_the_time_is_up() {
    use super::seats::{CALL_ELAPSED_MS, WRITE_MS_PER_OP};
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
    CALL_ELAPSED_MS.with(|c| c.set(Some(0)));
    WRITE_MS_PER_OP.with(|c| c.set(Some(200)));
    remove_kim(&f, &x);
    WRITE_MS_PER_OP.with(|c| c.set(None));
    CALL_ELAPSED_MS.with(|c| c.set(None));
    assert_eq!(kim_seats(&f, &rooms), 70);
    let general = f.refs(&p, "generalRoom")[0].clone();
    assert!(
        !f.seat_holders_of(&general, "editors")
            .contains(&"kim".to_string())
    );
    assert_eq!(
        f.attr(&p, NEEDS_REPAIR, "position"),
        json!(super::repair::SEATS_ONLY)
    );
    drain_until(&f, |_| false);
    assert_eq!(kim_seats(&f, &rooms), 0);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// A project queued for its seats alone leaves the queue with the run that takes the last seat
/// off: no further sections after its core.
#[test]
fn seats_alone_leave_the_queue_with_the_last_seat() {
    let f = Fake::new();
    let (p, rooms, x) = kim_in_areas(&f, "Crowd", 80);
    remove_kim(&f, &x);
    assert_eq!(kim_seats(&f, &rooms), 14);
    let runs = drain_until(&f, |_| kim_seats(&f, &rooms) == 0);
    let last = runs.last().unwrap().as_ref().unwrap();
    assert_eq!(last["phase"], json!("done"), "{runs:?}");
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    // the run that marks, then the run that works
    assert_eq!(runs.len(), 2, "{runs:?}");
}

/// An upgrade that finds a project queued for its seats alone makes it a full repair: the
/// queue goes on at the attachments after the core.
#[test]
fn an_upgrade_turns_seats_alone_into_a_full_repair() {
    let f = Fake::new();
    let (p, _, x) = kim_in_areas(&f, "Crowd", 80);
    remove_kim(&f, &x);
    assert_eq!(
        f.attr(&p, NEEDS_REPAIR, "position"),
        json!(super::repair::SEATS_ONLY)
    );
    let params = json!({ "on": "upgrade", "module": "projects", "from": "0.8.0",
        "to": "0.8.1" });
    dispatch(&f.caller(), "upgradeAccess", &params).unwrap();
    assert_eq!(f.attr(&p, NEEDS_REPAIR, "position"), json!("core>a:"));
    assert_eq!(
        f.attr(&p, NEEDS_REPAIR, "repairReason"),
        json!(super::repair::REASON_SEATS)
    );
    // one unit per run: the sections after the core follow
    use super::repair::{HARD_UP_AT, TIME_UP_AT};
    TIME_UP_AT.with(|c| c.set(Some(0)));
    HARD_UP_AT.with(|c| c.set(Some(0)));
    let runs = drain_until(&f, |_| false);
    TIME_UP_AT.with(|c| c.set(None));
    HARD_UP_AT.with(|c| c.set(None));
    let sections = runs
        .iter()
        .filter_map(|r| r.as_ref().ok())
        .filter(|o| o["project"] == json!(p) && o["phase"] == "section")
        .count();
    assert!(sections > 0, "{runs:?}");
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// A part of `removeArea` and its `cancel` end within `ORDER_SEAT_TIME_MS` of the call as well:
/// fewer unseats (at least one) or seats where the call's reads took long; the rest of a cancel
/// goes with the queue.
#[test]
fn a_part_and_a_cancel_follow_the_time_of_the_call() {
    use super::seats::CALL_ELAPSED_MS;
    let f = Fake::new();
    let (p, a, r) = crowded_area(&f, 27);
    // 1 area room: 80 ms per unseat, 500 ms left
    CALL_ELAPSED_MS.with(|c| c.set(Some(3_000)));
    let out = op(&f, "removeArea", json!({ "id": a }));
    CALL_ELAPSED_MS.with(|c| c.set(None));
    let out = out.unwrap();
    assert_eq!(out["done"], json!(false), "{out}");
    assert_eq!(out["unseated"], json!(6), "{out}");
    CALL_ELAPSED_MS.with(|c| c.set(Some(9_000)));
    let out = op(&f, "removeArea", json!({ "id": a }));
    CALL_ELAPSED_MS.with(|c| c.set(None));
    assert_eq!(out.unwrap()["unseated"], json!(1));
    assert_eq!(f.seat_holders_of(&r, "editors").len(), 131 - 7);
    // the cancel gives back what fits by 30 ms a seat: 16 within 500 ms
    CALL_ELAPSED_MS.with(|c| c.set(Some(3_000)));
    let out = op(&f, "removeArea", json!({ "id": a, "cancel": true }));
    CALL_ELAPSED_MS.with(|c| c.set(None));
    let out = out.unwrap();
    assert_eq!(out["cancelled"], json!(true), "{out}");
    assert_eq!(out["seated"], json!(7), "{out}");
    assert_eq!(out["pending"], json!(0), "{out}");
    // more to give back than fits: one part of 20
    let out = op(&f, "removeArea", json!({ "id": a })).unwrap();
    assert_eq!(out["done"], json!(false), "{out}");
    let gone = 131 - f.seat_holders_of(&r, "editors").len();
    assert!(gone > 16, "{gone}");
    CALL_ELAPSED_MS.with(|c| c.set(Some(3_000)));
    let out = op(&f, "removeArea", json!({ "id": a, "cancel": true }));
    CALL_ELAPSED_MS.with(|c| c.set(None));
    let out = out.unwrap();
    assert_eq!(out["seated"], json!(16), "{out}");
    assert_eq!(out["pending"], json!(gone - 16), "{out}");
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    drain_until(&f, |_| false);
    assert_eq!(f.seat_holders_of(&r, "editors").len(), 131);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// The share of a repair call's seats: by the time left until `REPAIR_SEAT_TIME`, less after
/// failed attempts, at least one change.
#[test]
fn the_seats_of_a_repair_call_follow_the_time_left() {
    use super::seats::{REPAIR_ELAPSED_MS, RepairLimit};
    let limit = |failures| RepairLimit {
        started: std::time::Instant::now(),
        failures,
    };
    let at = |ms: u64, failures: usize| {
        REPAIR_ELAPSED_MS.with(|c| c.set(Some(ms)));
        let b = limit(failures).budget();
        REPAIR_ELAPSED_MS.with(|c| c.set(None));
        b
    };
    // 2.3 s from the hold at about two weights a millisecond: 28 unseats of 160
    assert_eq!(at(0, 0), 4_600);
    assert_eq!(at(1_150, 0), 2_300);
    assert_eq!(at(0, 1), 2_300);
    // past the time: one change
    assert_eq!(at(2_300, 0), 160);
    assert_eq!(at(9_000, 0), 160);
}

/// A hand-over keeps no time back for the next manager's seats (their settle bounds them by its
/// own clock): in 50 areas the earlier manager's 53 unseats go at once beside the next manager's
/// 53 seats; in 80 areas the earlier manager's 83 pass what one change unseats (70), the rest goes
/// with the queue, and the answer says so; the queue ends them.
#[test]
fn a_hand_over_bounds_the_earlier_managers_unseats_on_their_own() {
    let f = Fake::new();
    person(&f, "zoe");
    let me = f.caller().me();
    let mine = |f: &Fake, rooms: &[String]| {
        rooms
            .iter()
            .filter(|r| f.seat_holders_of(r, "manager").contains(&me))
            .count()
    };
    let crowd = |name: &str, n: usize| {
        let p = project_with(&f, name, &[]);
        let rooms: Vec<String> = (0..n)
            .map(|i| {
                let a = area(&f, &p, &format!("{name}{i}"));
                f.refs(&a, "room")[0].clone()
            })
            .collect();
        (p, rooms)
    };
    let (p, rooms) = crowd("Fifty", 50);
    let out = op(&f, "handOverProject", json!({ "project": p, "to": "zoe" })).unwrap();
    assert_eq!(out.get("pending"), None, "{out}");
    assert_eq!(mine(&f, &rooms), 0);
    for r in &rooms {
        assert_eq!(f.seat_holders_of(r, "manager"), vec!["zoe".to_string()]);
    }
    let (p, rooms) = crowd("Eighty", 80);
    let out = op(&f, "handOverProject", json!({ "project": p, "to": "zoe" })).unwrap();
    assert_eq!(out["pending"], json!(true), "{out}");
    assert!(mine(&f, &rooms) > 0);
    drain_until(&f, |_| false);
    assert_eq!(mine(&f, &rooms), 0);
    for r in &rooms {
        assert_eq!(f.seat_holders_of(r, "manager"), vec!["zoe".to_string()]);
    }
    // in a small project nothing is left over, and the answer says nothing
    let q = project_with(&f, "Small", &[]);
    area(&f, &q, "Only");
    let out = op(&f, "handOverProject", json!({ "project": q, "to": "zoe" })).unwrap();
    assert_eq!(out.get("pending"), None, "{out}");
}

/// A value under the owner's key applies; an attribute of the same name under a type of another
/// module is that type's own. Refused only where another type of this module gives it differently,
/// or where several keys give it differently without the owner's: the kernel writes the one of the
/// key it takes last.
#[test]
fn a_value_given_differently_under_two_keys_is_refused() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let sub = "other:Sub";
    let own = "projects:Sub";
    let x = party_id(&f, &p, KEY_MEMBER, "ann");
    let guard = |values: Value| {
        dispatch(
            &f.caller(),
            "guardParty",
            &json!({ "phase": "before", "on": "update", "type": PARTY, "id": x,
                "op": { "op": "update", "id": x, "types": values } }),
        )
    };
    // the owner's value applies beside another module's attribute of the same name
    guard(json!({ PARTY: { "byDefault": false }, sub: { "byDefault": true } })).unwrap();
    guard(json!({ PARTY: { "byDefault": false }, sub: { "byDefault": false } })).unwrap();
    // another type of this module that gives it differently
    let e =
        guard(json!({ PARTY: { "byDefault": false }, own: { "byDefault": true } })).unwrap_err();
    assert_eq!(error_id(&e), "projects.ambiguous_value", "{e}");
    // without the owner's key, two keys that differ
    let e = guard(json!({ sub: { "byDefault": false }, "third:Sub": { "byDefault": true } }))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.ambiguous_value", "{e}");
    // the owner's `status: null` applies; another module's `status` is its own
    dispatch(
        &f.caller(),
        "guardState",
        &json!({ "phase": "before", "on": "update", "type": PROJECT, "id": p,
            "op": { "op": "update", "id": p, "types": { PROJECT: { "status": null }, sub: { "status": "active" } } } }),
    )
    .unwrap();
}

/// Each part of a removal writes the mark and expects the area's version it read before the
/// seats, so that a `cancel` meanwhile refuses it instead of having the seats it gave back taken
/// again.
#[test]
fn each_part_of_a_removal_expects_the_area_as_it_read_it() {
    let f = Fake::new();
    let (p, a, _) = crowded_area(&f, 26);
    // more members, editors as well: the removal takes two parts
    let member = role_of(&f, KEY_MEMBER);
    for chunk in uuid_people(&f, 28, 69).chunks(10) {
        let ops: Vec<Value> = chunk
            .iter()
            .flat_map(|w| party(&f, &p, &member, Some(w)).as_array().unwrap().clone())
            .collect();
        f.caller().order(&Value::Array(ops)).unwrap();
    }
    f.state.borrow_mut().objects.get_mut(&a).unwrap().version = Some(5);
    let part_of = |f: &Fake| {
        f.orders()
            .into_iter()
            .map(|(_, o)| o)
            .rfind(|o| {
                o["ops"]
                    .as_array()
                    .is_some_and(|ops| ops.iter().any(|x| x["op"] == "unseat"))
            })
            .expect("a part")
    };
    let out = op(&f, "removeArea", json!({ "id": a })).unwrap();
    assert_eq!(out["done"], json!(false), "{out}");
    let part = part_of(&f);
    assert_eq!(part["expectVersions"][&a], json!(5), "{part}");
    let v = f.obj(&a).version.unwrap();
    assert_ne!(v, 5);
    let out = op(&f, "removeArea", json!({ "id": a })).unwrap();
    assert_eq!(out["done"], json!(false), "{out}");
    let part = part_of(&f);
    assert_eq!(part["expectVersions"][&a], json!(v), "{part}");
    assert!(
        part["ops"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["op"] == "update" && x["id"] == json!(a)),
        "{part}"
    );
}

/// A part passes over the parties named for the area (the last call deletes them), but not a
/// party of another project that points at the area.
#[test]
fn a_part_is_refused_for_a_foreign_party_at_the_area() {
    let f = Fake::new();
    let (_, a, _) = crowded_area(&f, 27);
    f.put("stray", obj(PARTY, "room-root", json!({})));
    f.link("projects:Party.area", "stray", &a);
    let e = op(&f, "removeArea", json!({ "id": a })).unwrap_err();
    assert_eq!(error_id(&e), "projects.referenced", "{e}");
}

/// A refusal for size while the queue has seats of the project open says whether waiting helps:
/// not where the unseats counted are the change's own, but where the queue is still sweeping the
/// project for unseats, some of which the change counted (`params.sweeping`).
#[test]
fn a_refusal_for_size_says_whether_waiting_for_the_queue_helps() {
    use super::seats::check_area_cost_queued;
    let parse = |e: String| serde_json::from_str::<Value>(&e).unwrap();
    let own = parse(check_area_cost_queued("p", 0, 80, true, false).unwrap_err());
    assert_eq!(own["params"]["queued"], json!(true));
    assert!(own["params"].get("sweeping").is_none());
    assert!(own["hint"].as_str().unwrap().contains("does not help"));
    let swept = parse(check_area_cost_queued("p", 0, 80, true, true).unwrap_err());
    assert_eq!(swept["params"]["sweeping"], json!(true));
    let hint = swept["hint"].as_str().unwrap();
    assert!(hint.contains("wait a few minutes"), "{hint}");
    assert!(!hint.contains("does not help"), "{hint}");
    let plain = parse(check_area_cost_queued("p", 0, 80, false, false).unwrap_err());
    assert!(plain["params"].get("queued").is_none());
    let hint = plain["hint"].as_str().unwrap();
    assert!(
        !hint.contains("NeedsRepair") && !hint.contains("wait a few minutes"),
        "{hint}"
    );
    assert!(check_area_cost_queued("p", 0, 60, true, true).is_ok());
}

// ---------- deactivated accounts and protected rooms ----------

/// A project of `built` with dee as a further member, dee then deactivated; `beta6` as the kernel
/// from 0.13.0-beta.6 on, which refuses a new seat for dee.
fn with_deactivated_member(f: &Fake, beta6: bool) -> String {
    let (p, _) = built(f);
    person(f, "dee");
    let member = role_of(f, KEY_MEMBER);
    f.caller()
        .order(&party(f, &p, &member, Some("dee")))
        .unwrap();
    let room = f.refs(&p, "room")[0].clone();
    assert!(
        f.seat_holders_of(&room, "members")
            .contains(&"dee".to_string())
    );
    f.set_deactivated("dee", true);
    f.state.borrow_mut().refuse_deactivated = beta6;
    p
}

/// A further project `name` with dee (a person already) as a member, made while dee is switched
/// on; dee is deactivated again afterwards.
fn with_deactivated_member_in(f: &Fake, name: &str) -> String {
    f.set_deactivated("dee", false);
    let p = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": name, "projectManager": "me", "projectMembers": ["dee"] }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    f.set_deactivated("dee", true);
    p
}

/// The settle of an update of an account as the kernel runs the hook: `values` as the update
/// wrote them.
fn account_updated(f: &Fake, id: &str, values: Value) -> Result<Value, String> {
    dispatch(
        &f.caller(),
        "settleAccount",
        &json!({ "phase": "after", "on": "update", "type": "base:Account", "id": id,
            "op": { "op": "update", "id": id, "types": { "base:PersonAccount": values } } }),
    )
}

#[test]
fn a_deactivated_member_takes_no_new_seat_and_holds_up_no_one_else() {
    // on either kernel: the new area seats everyone but dee, and dee keeps the seats held before
    for beta6 in [true, false] {
        let f = Fake::new();
        let p = with_deactivated_member(&f, beta6);
        let a = area(&f, &p, "New");
        let r = f.refs(&a, "room")[0].clone();
        let informed = f.seat_holders_of(&r, "informed");
        assert!(
            informed.contains(&"ann".to_string()),
            "{beta6}: {informed:?}"
        );
        assert!(
            !informed.contains(&"dee".to_string()),
            "{beta6}: {informed:?}"
        );
        let room = f.refs(&p, "room")[0].clone();
        assert!(
            f.seat_holders_of(&room, "members")
                .contains(&"dee".to_string())
        );
        // a second party for dee (a role that writes): no seat, no refusal
        let contributor = role_of(&f, KEY_CONTRIBUTOR);
        f.caller()
            .order(&party(&f, &p, &contributor, Some("dee")))
            .unwrap();
        let general = f.refs(&p, "generalRoom")[0].clone();
        assert!(
            !f.seat_holders_of(&general, "editors")
                .contains(&"dee".to_string())
        );
        assert!(
            !f.seat_holders_of(&r, "editors")
                .contains(&"dee".to_string())
        );
        assert!(!f.obj(&p).has(NEEDS_REPAIR), "{beta6}");
    }
}

#[test]
fn a_move_up_passes_a_deactivated_member_over_and_a_removal_still_takes_its_seat() {
    let f = Fake::new();
    let p = with_deactivated_member(&f, false);
    // dee sits among the informed of an area made before it was deactivated
    f.set_deactivated("dee", false);
    let a = area(&f, &p, "Old");
    let r = f.refs(&a, "room")[0].clone();
    assert!(
        f.seat_holders_of(&r, "informed")
            .contains(&"dee".to_string())
    );
    f.set_deactivated("dee", true);
    f.state.borrow_mut().refuse_deactivated = true;
    // members may write there: everyone moves up but dee, which keeps its seat
    let member = role_of(&f, KEY_MEMBER);
    entry(&f, &a, &member, "write").unwrap();
    let editors = f.seat_holders_of(&r, "editors");
    assert!(editors.contains(&"ann".to_string()), "{editors:?}");
    assert!(!editors.contains(&"dee".to_string()), "{editors:?}");
    assert!(
        f.seat_holders_of(&r, "informed")
            .contains(&"dee".to_string())
    );
    // dee's party removed: its seats go as anyone's
    let x = party_id(&f, &p, KEY_MEMBER, "dee");
    f.caller()
        .order(&json!([{ "op": "unlink", "id": x, "end": "who", "target": "dee" }]))
        .unwrap();
    drain(&f);
    assert!(
        !f.seat_holders_of(&r, "informed")
            .contains(&"dee".to_string())
    );
    let room = f.refs(&p, "room")[0].clone();
    assert!(
        !f.seat_holders_of(&room, "members")
            .contains(&"dee".to_string())
    );
}

#[test]
fn the_queue_seats_everyone_but_a_deactivated_account_and_seats_it_once_it_is_switched_on() {
    let f = Fake::new();
    let p = with_deactivated_member(&f, true);
    let a = area(&f, &p, "Late");
    let r = f.refs(&a, "room")[0].clone();
    // everyone's area seat lost by hand, then the project queued for a repair
    let caller = f.caller();
    let sys = caller.system().unwrap();
    for h in f.seat_holders_of(&r, "informed") {
        sys.order(&json!([{ "op": "unseat", "room": r, "seat": "informed", "holder": h }]))
            .unwrap();
    }
    set_needs_repair(&f, &p, json!({}));
    let runs = drain(&f);
    assert!(
        runs.iter()
            .all(|x| !matches!(x["phase"].as_str(), Some("failed" | "given_up"))),
        "{runs:?}"
    );
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    let informed = f.seat_holders_of(&r, "informed");
    assert!(informed.contains(&"ann".to_string()), "{informed:?}");
    assert!(!informed.contains(&"dee".to_string()), "{informed:?}");
    // an update that does not switch the account on passes at once
    assert_eq!(
        account_updated(&f, "dee", json!({ "name": "Dee" })).unwrap(),
        json!({})
    );
    // switched on: its project goes into the queue, which seats it
    f.set_deactivated("dee", false);
    let out = account_updated(&f, "dee", json!({ "deactivated": false })).unwrap();
    assert_eq!(out["queued"], json!([p]));
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    drain(&f);
    assert!(
        f.seat_holders_of(&r, "informed")
            .contains(&"dee".to_string())
    );
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

#[test]
fn switching_off_queues_nothing_and_a_closed_or_protected_project_is_passed_over() {
    let f = Fake::new();
    let p = with_deactivated_member(&f, true);
    // the update that deactivates: nothing to do
    assert_eq!(
        account_updated(&f, "dee", json!({ "deactivated": true })).unwrap(),
        json!({})
    );
    // switched on while its project room is protected: the project is passed over
    f.set_deactivated("dee", false);
    let room = f.refs(&p, "room")[0].clone();
    f.state.borrow_mut().protected.insert(room.clone());
    let out = account_updated(&f, "dee", json!({ "deactivated": false })).unwrap();
    assert_eq!(out["queued"], json!([]));
    assert_eq!(
        out["protected"],
        json!([{ "project": p, "room": room, "errorId": "room.protected" }])
    );
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

/// The settle of an update written through `base:Account` itself, as a tenant administrator may
/// write it as well.
fn account_updated_as_account(f: &Fake, id: &str, values: Value) -> Result<Value, String> {
    dispatch(
        &f.caller(),
        "settleAccount",
        &json!({ "phase": "after", "on": "update", "type": "base:Account", "id": id,
            "op": { "op": "update", "id": id, "types": { "base:Account": values } } }),
    )
}

#[test]
fn switching_on_queues_a_project_not_yet_queued_and_one_queued_already() {
    // the kernel's `may` with a type answers `write` only for a type the project carries: a
    // project not queued yet is asked for the attach, one queued already for the update
    let f = Fake::new();
    let p = with_deactivated_member(&f, true);
    let q = with_deactivated_member_in(&f, "Second");
    set_needs_repair(&f, &q, json!({}));
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    f.set_deactivated("dee", false);
    let out = account_updated_as_account(&f, "dee", json!({ "deactivated": false })).unwrap();
    let mut queued: Vec<String> = serde_json::from_value(out["queued"].clone()).unwrap();
    queued.sort();
    let mut want = vec![p.clone(), q.clone()];
    want.sort();
    assert_eq!(queued, want, "{out}");
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    assert!(f.obj(&q).has(NEEDS_REPAIR));
    assert_eq!(out["protected"], json!([]));
    assert_eq!(out["outOfReach"], json!([]));
}

#[test]
fn switching_on_refuses_where_the_module_writes_the_project_but_may_not_queue_it() {
    // nothing may pass unnoticed: the person would stay without seats
    let f = Fake::new();
    let p = with_deactivated_member(&f, true);
    f.set_deactivated("dee", false);
    f.state.borrow_mut().lacks_needs_repair = true;
    let e = account_updated(&f, "dee", json!({ "deactivated": false })).unwrap_err();
    assert_eq!(error_id(&e), "projects.queue_refused");
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["status"], 409);
    assert_eq!(v["params"]["project"], json!(p));
    assert_eq!(v["params"]["art"], json!(format!("create@{NEEDS_REPAIR}")));
}

#[test]
fn switching_on_counts_only_the_projects_it_queues_against_its_limit() {
    // 55 closed projects first, then 5 running: the closed ones count toward no limit
    let f = Fake::new();
    person(&f, "dee");
    let mut all = vec![];
    for i in 0..60 {
        let p = dispatch(
            &f.caller(),
            "createProject",
            &json!({ "name": format!("P{i}"), "projectManager": "me", "projectMembers": ["dee"] }),
        )
        .unwrap()["project"]
            .as_str()
            .unwrap()
            .to_string();
        all.push(p);
    }
    for p in &all[..55] {
        f.state.borrow_mut().objects.get_mut(p).unwrap().frozen = true;
    }
    let out = account_updated(&f, "dee", json!({ "deactivated": false })).unwrap();
    let mut queued: Vec<String> = serde_json::from_value(out["queued"].clone()).unwrap();
    queued.sort();
    let mut want = all[55..].to_vec();
    want.sort();
    assert_eq!(queued, want, "{out}");
    assert_eq!(out["more"], json!(false));
    for p in &all[55..] {
        assert!(f.obj(p).has(NEEDS_REPAIR));
    }
}

#[test]
fn switching_on_stops_at_its_limit_in_the_order_of_the_ids_and_says_more() {
    let f = Fake::new();
    person(&f, "dee");
    let mut all = vec![];
    for i in 0..52 {
        let p = dispatch(
            &f.caller(),
            "createProject",
            &json!({ "name": format!("P{i}"), "projectManager": "me", "projectMembers": ["dee"] }),
        )
        .unwrap()["project"]
            .as_str()
            .unwrap()
            .to_string();
        all.push(p);
    }
    let out = account_updated(&f, "dee", json!({ "deactivated": false })).unwrap();
    let queued: Vec<String> = serde_json::from_value(out["queued"].clone()).unwrap();
    all.sort();
    assert_eq!(
        queued,
        all[..50].to_vec(),
        "held and queued in the order of the IDs"
    );
    assert_eq!(out["more"], json!(true));
}

#[test]
fn switching_on_holds_and_reads_again_before_it_refuses() {
    // the queue takes NeedsRepair off between the hook's read and its question: the right asked
    // for on the first read no longer fits, held and read again the project is queued anew
    let f = Fake::new();
    let p = with_deactivated_member(&f, true);
    set_needs_repair(&f, &p, json!({}));
    f.state
        .borrow_mut()
        .needs_repair_taken_off
        .insert(p.clone());
    f.set_deactivated("dee", false);
    let out = account_updated(&f, "dee", json!({ "deactivated": false })).unwrap();
    assert_eq!(out["queued"], json!([p]), "{out}");
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    assert_eq!(
        f.obj(&p).attrs[NEEDS_REPAIR]["repairReason"],
        json!(super::repair::REASON_SEATS)
    );
}

#[test]
fn switching_on_a_step_lead_queues_the_whole_repair_which_seats_it() {
    // lee leads the step of `built` without a party in the project: its seat on the step's read
    // room went while it was deactivated, and only the step's unit gives it back
    let f = Fake::new();
    let (p, s) = built(&f);
    let read = f.refs(&s, "attachedRoom")[0].clone();
    assert!(
        f.seat_holders_of(&read, "informed")
            .contains(&"lee".to_string())
    );
    f.set_deactivated("lee", true);
    let caller = f.caller();
    let sys = caller.system().unwrap();
    sys.order(&json!([{ "op": "unseat", "room": read, "seat": "informed", "holder": "lee" }]))
        .unwrap();
    f.set_deactivated("lee", false);
    let out = account_updated(&f, "lee", json!({ "deactivated": false })).unwrap();
    assert_eq!(out["queued"], json!([p]), "{out}");
    assert_ne!(
        f.obj(&p).attrs[NEEDS_REPAIR]["position"],
        json!(super::repair::SEATS_ONLY)
    );
    drain(&f);
    assert!(
        f.seat_holders_of(&read, "informed")
            .contains(&"lee".to_string())
    );
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

#[test]
fn a_deactivated_account_does_not_become_the_manager() {
    let f = Fake::new();
    let (p, _) = built(&f);
    person(&f, "dee");
    f.set_deactivated("dee", true);
    f.state.borrow_mut().refuse_deactivated = true;
    let room = f.refs(&p, "room")[0].clone();
    let e = op(&f, "handOverProject", json!({ "project": p, "to": "dee" })).unwrap_err();
    assert_eq!(error_id(&e), "seat.holder_invalid");
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["status"], 400);
    assert_eq!(v["params"]["reason"], json!("deactivated"));
    assert_eq!(v["params"]["holder"], json!("dee"));
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["me"]);
    // on a kernel that would seat it (before 0.13.0-beta.6) the module refuses the same
    f.state.borrow_mut().refuse_deactivated = false;
    let e = op(&f, "handOverProject", json!({ "project": p, "to": "dee" })).unwrap_err();
    assert_eq!(error_id(&e), "seat.holder_invalid");
    // the direct relink of who of the manager party, as handOverProject writes it: checkParties
    // refuses the end state, in which dee holds no seat `manager`
    let mgr = manager_party(&f, &p);
    f.caller()
        .order(&json!([{ "op": "link", "reference": "projects:Party.who", "from": mgr, "to": "dee", "replace": true }]))
        .unwrap();
    let caller = f.caller();
    let sys = caller.system().unwrap();
    let e = dispatch(sys.as_ref(), "checkParties", &tx(PARTY, &mgr, &["link"])).unwrap_err();
    assert_eq!(error_id(&e), "seat.holder_invalid", "{e}");
    // switched on, it takes a project over
    let f = Fake::new();
    let (p, _) = built(&f);
    person(&f, "dee");
    f.set_deactivated("dee", true);
    f.set_deactivated("dee", false);
    op(&f, "handOverProject", json!({ "project": p, "to": "dee" })).unwrap();
    let room = f.refs(&p, "room")[0].clone();
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["dee"]);
}

#[test]
fn a_manager_deactivated_later_keeps_the_project_changeable() {
    // the manager party may still change while its deactivated who holds the seat already
    let f = Fake::new();
    let (p, _) = built(&f);
    op(&f, "handOverProject", json!({ "project": p, "to": "ann" })).unwrap();
    // an administrator of projects goes on: the caller is no longer the manager
    f.admin();
    f.set_deactivated("ann", true);
    f.state.borrow_mut().refuse_deactivated = true;
    op(&f, "handOverProject", json!({ "project": p, "to": "ann" })).unwrap();
    let mgr = manager_party(&f, &p);
    let caller = f.caller();
    let sys = caller.system().unwrap();
    dispatch(sys.as_ref(), "checkParties", &tx(PARTY, &mgr, &["update"])).unwrap();
    op(&f, "handOverProject", json!({ "project": p, "to": "lee" })).unwrap();
    let room = f.refs(&p, "room")[0].clone();
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["lee"]);
}

#[test]
fn room_protected_of_the_module_answers_403_as_the_kernel_does() {
    let f = Fake::new();
    f.admin();
    let (p, _) = built(&f);
    set_needs_repair(&f, &p, json!({}));
    let room = f.refs(&p, "room")[0].clone();
    f.state.borrow_mut().protected.insert(room);
    let e = dispatch(&f.caller(), "retryRepair", &json!({ "project": p })).unwrap_err();
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["error_id"], "room.protected");
    assert_eq!(v["status"], 403);
    // settleFinding with no finding has nothing to take off: it answers, writes nothing
    let out = dispatch(&f.caller(), "settleFinding", &json!({ "project": p })).unwrap();
    assert_eq!(out["removed"], json!(false));
}

#[test]
fn a_protected_project_room_is_named_in_the_queue_and_the_run_after_the_lift_goes_on() {
    let f = Fake::new();
    f.admin();
    let (p, _) = built(&f);
    set_needs_repair(&f, &p, json!({}));
    let room = f.refs(&p, "room")[0].clone();
    f.state.borrow_mut().protected.insert(room.clone());
    // every run passes it over without a refused order, so the schedule never rests
    for _ in 0..4 {
        let refused = f.state.borrow().refused_orders;
        assert!(drain_until(&f, |_| true).is_empty(), "no project worked on");
        assert_eq!(f.state.borrow().refused_orders, refused, "nothing refused");
    }
    let sys = Handle {
        fake: &f,
        carrier: true,
        clerk: false,
        made: Default::default(),
        protected: Default::default(),
    };
    let out = dispatch(&sys, "repairQueue", &json!({})).unwrap();
    assert_eq!(out["project"], Value::Null);
    assert_eq!(out["outOfReachCount"], json!(0));
    assert_eq!(out["protectedCount"], json!(1));
    assert_eq!(
        out["protected"],
        json!([{ "project": p, "room": room, "errorId": "room.protected" }])
    );
    // retryRepair names the protection, not a room hung elsewhere
    let e = dispatch(&f.caller(), "retryRepair", &json!({ "project": p })).unwrap_err();
    assert_eq!(error_id(&e), "room.protected");
    // lifted: the queue goes on with the project and ends it
    f.state.borrow_mut().protected.clear();
    drain(&f);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
}

#[test]
fn a_project_hung_outside_is_still_listed_out_of_reach_not_protected() {
    let f = Fake::new();
    let (p, _) = built(&f);
    set_needs_repair(&f, &p, json!({}));
    f.put("room-out", room_obj("room-root"));
    let room = f.refs(&p, "room")[0].clone();
    f.rehang(&room, "room-out");
    f.state.borrow_mut().protected.insert("room-out".into());
    let sys = Handle {
        fake: &f,
        carrier: true,
        clerk: false,
        made: Default::default(),
        protected: Default::default(),
    };
    let out = dispatch(&sys, "repairQueue", &json!({})).unwrap();
    assert_eq!(out["outOfReach"][0]["errorId"], "projects.out_of_reach");
    assert!(out.get("protected").is_none(), "{out}");
}

#[test]
fn deactivated_reads_the_flag_the_kernel_keeps_in_base_account() {
    let v = json!({ "parts": [
        { "type": "base:PersonAccount", "attributes": {} },
        { "type": "base:Account", "attributes": { "deactivated": true } } ] });
    assert!(super::deactivated(&v));
    let v =
        json!({ "parts": [{ "type": "base:Account", "attributes": { "deactivated": false } }] });
    assert!(!super::deactivated(&v));
    let v =
        json!({ "parts": [{ "type": "projects:Project", "attributes": { "deactivated": true } }] });
    assert!(!super::deactivated(&v));
}

// ---------- completing, reopening and archiving under the kernel's room protection ----------

/// The party of `project` that names `who`.
fn party_of(f: &Fake, project: &str, who: &str) -> String {
    f.refs(project, "parties")
        .into_iter()
        .find(|x| f.refs(x, "who").contains(&who.to_string()))
        .unwrap_or_else(|| panic!("no party names {who}"))
}

#[test]
fn completing_protects_the_rooms_and_every_operation_refuses_before_the_kernel() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let s2 = op(
        &f,
        "addStep",
        json!({ "project": p, "name": "Two", "start": "2026-12-06", "finish": "2026-12-07" }),
    )
    .unwrap()["step"]
        .as_str()
        .unwrap()
        .to_string();
    let (q, _) = built(&f);
    f.put("doc1", obj(DOCUMENT, "room-root", json!({})));
    let costs = area(&f, &p, "Costs");
    let room = f.refs(&p, "room")[0].clone();
    let area_room = f.refs(&costs, "room")[0].clone();
    let read = f.refs(&p, "attachedRoom")[0].clone();
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    {
        let st = f.state.borrow();
        assert!(st.protected.contains(&room) && st.protected.contains(&area_room));
        assert!(!st.protected.contains(&read), "the read room stays open");
    }
    // the step, the area and the project name their protection
    assert_eq!(f.caller().get(&s).unwrap()["protectedBy"], json!(room));
    // the area, a part of the project, lies in the project room
    assert_eq!(f.caller().get(&costs).unwrap()["protectedBy"], json!(room));
    let calls = [
        (
            "addStep",
            json!({ "project": p, "name": "Late", "start": "2026-12-06", "finish": "2026-12-07" }),
        ),
        ("removeStep", json!({ "id": s })),
        ("removeArea", json!({ "id": costs })),
        ("setStepLead", json!({ "step": s, "lead": "ann" })),
        ("fileItem", json!({ "item": "doc1", "target": p })),
        (
            "addDependency",
            json!({ "predecessor": s, "successor": s2 }),
        ),
        ("moveStep", json!({ "step": s, "project": q })),
    ];
    let before = f.orders().len();
    for (name, params) in calls {
        let e = op(&f, name, params).unwrap_err();
        assert_eq!(error_id(&e), "projects.completed", "{name}: {e}");
        assert_eq!(status(&e), 409, "{name}");
    }
    assert_eq!(f.orders().len(), before, "nothing reached the kernel");
    // the state says completed
    let st = op(&f, "projectState", json!({ "project": p })).unwrap();
    assert_eq!(st["state"], json!("archived"));
    assert!(st.get("protectionLifted").is_none(), "{st}");
}

#[test]
fn reopening_lifts_the_protection_and_queues_the_project_for_repair() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let area_room = f.refs(&costs, "room")[0].clone();
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    assert!(blocked(&f, &p));
    let out = op(&f, "reopenProject", json!({ "project": p })).unwrap();
    assert_eq!(out["reopened"], json!(true));
    assert!(!blocked(&f, &p));
    assert!(!f.state.borrow().protected.contains(&area_room));
    assert!(!f.obj(&p).has(ARCHIVED));
    // the hook queued it for the whole repair, for what was passed over meanwhile
    assert!(f.obj(&p).has(NEEDS_REPAIR));
    assert_eq!(
        f.attr(&p, NEEDS_REPAIR, "repairReason"),
        json!(super::repair::REASON_REOPEN)
    );
    drain(&f);
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    // an open project is written again
    op(
        &f,
        "addStep",
        json!({ "project": p, "name": "Again", "start": "2026-12-06", "finish": "2026-12-07" }),
    )
    .unwrap();
}

#[test]
fn archiving_freezes_between_lifting_and_setting_the_protection_documents_stay_unfrozen() {
    let f = Fake::new();
    let (p, parts) = closable(&f);
    let general = f.refs(&p, "generalRoom")[0].clone();
    f.put(
        "doc-g",
        obj(DOCUMENT, &general, json!({ "title": "Offer" })),
    );
    let out = archive_for_good(&f, &p).unwrap();
    assert_eq!(out["closed"], json!(true));
    assert!(f.obj(&p).frozen && parts.iter().all(|x| f.obj(x).frozen));
    assert!(!f.obj("doc-g").frozen, "documents are not frozen");
    assert!(blocked(&f, &p), "protected again");
    // the document stays read only under the protection
    let e = f
        .caller()
        .order(
            &json!([{ "op": "update", "id": "doc-g", "types": { DOCUMENT: { "title": "New" } } }]),
        )
        .unwrap_err();
    assert_eq!(error_id(&e), "room.protected");
    assert_eq!(status(&e), 403);
}

#[test]
fn a_seat_change_on_a_completed_project_lifts_and_sets_the_protection_in_one_call() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let room = f.refs(&p, "room")[0].clone();
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    // a member may not
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = op(&f, "handOverProject", json!({ "project": p, "to": "lee" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    let ann_party = party_of(&f, &p, "ann");
    let e = op(&f, "removeParty", json!({ "party": ann_party })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert!(blocked(&f, &p));
    // the manager hands it over: the seat moves, the protection stays
    f.state.borrow_mut().caller_as = None;
    op(&f, "handOverProject", json!({ "project": p, "to": "lee" })).unwrap();
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["lee"]);
    assert!(blocked(&f, &p));
    // lee, now the manager, takes ann's party out
    f.state.borrow_mut().caller_as = Some("lee".into());
    assert!(
        f.seat_holders_of(&room, "members")
            .contains(&"ann".to_string())
    );
    let out = op(&f, "removeParty", json!({ "party": ann_party })).unwrap();
    assert_eq!(out["project"], json!(p));
    assert!(!f.exists(&ann_party));
    assert!(
        !f.seat_holders_of(&room, "members")
            .contains(&"ann".to_string())
    );
    assert!(blocked(&f, &p));
}

#[test]
fn a_protection_an_administrator_lifted_counts_as_reopened() {
    let f = Fake::new();
    let (p, _) = built(&f);
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    // a tenant administrator lifts the protection by hand
    f.state.borrow_mut().tenant_admin = true;
    let room = f.refs(&p, "room")[0].clone();
    f.caller()
        .order(&json!([{ "op": "unprotect", "room": room }]))
        .unwrap();
    f.state.borrow_mut().tenant_admin = false;
    let st = op(&f, "projectState", json!({ "project": p })).unwrap();
    assert_eq!(st["protectionLifted"], json!(true), "{st}");
    assert_ne!(st["state"], json!("archived"), "{st}");
    // archiving for good is refused: it counts as reopened
    let e = archive_for_good(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.state_conflict");
    // completing again sets the protection
    let out = op(&f, "closeProject", json!({ "project": p })).unwrap();
    assert_eq!(out["changed"], json!(true));
    assert!(blocked(&f, &p));
    // lifted again and left: the queue finds it when idle and takes Archived off
    f.state.borrow_mut().protected.clear();
    drain(&f);
    assert!(!f.obj(&p).has(ARCHIVED), "the queue took Archived off");
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    assert!(!blocked(&f, &p));
}

#[test]
fn a_protection_someone_else_set_is_passed_over_and_not_lifted() {
    // a completed project below a room a tenant administrator protected: the module lifts only
    // what it set itself
    let f = Fake::new();
    f.admin();
    let (p, _) = built(&f);
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    f.state
        .borrow_mut()
        .protected
        .insert("room-projects".into());
    let room = f.refs(&p, "room")[0].clone();
    // the clerk's unprotect of its own rooms does not lift the one above: the kernel refuses
    let e = op(&f, "reopenProject", json!({ "project": p })).unwrap_err();
    assert_eq!(error_id(&e), "room.protected", "{e}");
    assert!(f.state.borrow().protected.contains("room-projects"));
    assert!(f.state.borrow().protected.contains(&room));
    // the repair lifts nothing either
    let _ = repair(&f, json!({ "project": p }));
    assert!(f.state.borrow().protected.contains("room-projects"));
    assert!(f.state.borrow().protected.contains(&room));
}

#[test]
fn the_upgrade_passes_over_completed_projects_and_reports_them() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let (q, _) = built(&f);
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    let (out, _) = upgrade(&f, None);
    assert_eq!(out["completed"], json!(1), "{out}");
    assert_eq!(out["completedItems"], json!([p]));
    assert_eq!(out["report"]["completed"], json!(1), "{out}");
    assert_eq!(out["report"]["queued"], out["queued"]);
    assert!(
        !f.obj(&p).has(NEEDS_REPAIR),
        "nothing written under the protection"
    );
    assert!(f.obj(&q).has(NEEDS_REPAIR));
    assert!(blocked(&f, &p));
}

#[test]
fn the_queue_converts_a_project_archived_by_0_8_into_a_protected_one() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let room = f.refs(&p, "room")[0].clone();
    let area_room = f.refs(&costs, "room")[0].clone();
    // as 0.8 left it: Archived, the room below projects/archive, the group with its block
    f.caller()
        .system()
        .unwrap()
        .order(&attach(ARCHIVED, &p))
        .unwrap();
    f.rehang(&room, "room-archive");
    let g = legacy_archive_group(&f, &p);
    assert!(!blocked(&f, &p));
    let st = op(&f, "projectState", json!({ "project": p })).unwrap();
    assert_eq!(
        st["state"],
        json!("archived"),
        "not lifted: not converted yet"
    );
    set_needs_repair(&f, &p, json!({}));
    drain(&f);
    assert!(!f.exists(&g), "the group ends with its assignments");
    assert!(f.obj(&p).has(ARCHIVED));
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    assert!(blocked(&f, &p) && f.state.borrow().protected.contains(&area_room));
    assert_eq!(
        f.refs(&room, "parent"),
        vec!["room-archive"],
        "the room stays"
    );
    // reopened, the room hangs below projects again
    op(&f, "reopenProject", json!({ "project": p })).unwrap();
    assert_eq!(f.refs(&room, "parent"), vec!["room-projects"]);
    assert!(!blocked(&f, &p));
    // a converted project an earlier version archived and nobody queued is found when idle
    let f = Fake::new();
    let (p, _) = built(&f);
    f.caller()
        .system()
        .unwrap()
        .order(&attach(ARCHIVED, &p))
        .unwrap();
    let g = legacy_archive_group(&f, &p);
    drain(&f);
    assert!(!f.exists(&g));
    assert!(blocked(&f, &p));
}

#[test]
fn the_repair_gives_a_room_it_made_without_a_kind_that_kind() {
    let f = Fake::new();
    f.admin();
    let (p, _) = built(&f);
    let general = f.refs(&p, "generalRoom")[0].clone();
    // a room the module's account made before the room kinds
    f.state
        .borrow_mut()
        .objects
        .get_mut(&general)
        .unwrap()
        .attrs
        .get_mut("base:Room")
        .unwrap()
        .remove("kind");
    assert_eq!(
        f.state
            .borrow()
            .created_by
            .get(&general)
            .map(String::as_str),
        Some(CARRIER)
    );
    let out = repair_as_admin(&f, &p);
    assert_eq!(out["kindsGiven"], json!(1), "{out}");
    assert_eq!(f.room_kind(&general).as_deref(), Some("projects:general"));
    let again = repair_as_admin(&f, &p);
    assert_eq!(again["kindsGiven"], json!(0));
}

/// As the kernel from 0.13.0-beta.7: a protection lifted by one handle binds every other handle
/// that read it before (each order starts from its handle's protection); a handle made afterwards
/// reads it as it is now.
#[test]
fn a_protection_lifted_is_lifted_only_for_the_handle_that_lifted_it() {
    let f = Fake::new();
    let (p, _) = built(&f);
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    let room = f.refs(&p, "room")[0].clone();
    let caller = f.caller();
    let sys = caller.system().unwrap();
    sys.order(&json!([{ "op": "unprotect", "room": room }]))
        .unwrap();
    assert!(sys.room_protection(&room).unwrap()["protectedBy"].is_null());
    let write = json!([{ "op": "update", "id": p, "types": { PROJECT: { "status": null } } }]);
    let e = caller.order(&write).unwrap_err();
    assert_eq!(error_id(&e), "room.protected", "{e}");
    assert_eq!(
        caller.room_protection(&room).unwrap()["protectedBy"],
        json!(room)
    );
    assert!(!caller.may(&p, &format!("write@{PROJECT}")).unwrap());
    // a handle made after the lift reads it as it is now
    let later = f.caller();
    assert!(later.room_protection(&room).unwrap()["protectedBy"].is_null());
    later.order(&write).unwrap();
}

/// A change of parties on a completed project goes in one order of the clerk that lifts the
/// protection of the project room and of its area rooms first and sets it again last: an order of
/// the caller after the clerk lifted it would still meet the protection.
#[test]
fn a_completed_projects_change_of_parties_goes_in_one_order_of_the_clerk() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let area_room = f.refs(&costs, "room")[0].clone();
    let room = f.refs(&p, "room")[0].clone();
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    assert!(f.state.borrow().protected.contains(&area_room));
    let n = f.state.borrow().writes.len();
    op(&f, "handOverProject", json!({ "project": p, "to": "lee" })).unwrap();
    assert_eq!(f.seat_holders_of(&room, "manager"), vec!["lee"]);
    assert_eq!(f.seat_holders_of(&area_room, "manager"), vec!["lee"]);
    let writes = f.state.borrow().writes[n..].to_vec();
    let (who, _, first) = &writes[0];
    assert_eq!(*who, "clerk", "{writes:?}");
    let ops = first.as_array().unwrap();
    assert_eq!(ops[0]["op"], "unprotect");
    assert_eq!(ops.last().unwrap()["op"], "protect");
    assert!(
        ops.iter()
            .any(|o| o["op"] == "link" && o["reference"] == "projects:Party.who")
    );
    assert!(
        !writes.iter().any(|(w, _, _)| *w == "caller"),
        "the caller writes nothing"
    );
    let st = f.state.borrow();
    assert!(st.protected.contains(&room) && st.protected.contains(&area_room));
    drop(st);
    // lee, now the manager, takes ann's party out: as the clerk as well
    f.state.borrow_mut().caller_as = Some("lee".into());
    let ann_party = party_of(&f, &p, "ann");
    let n = f.state.borrow().writes.len();
    op(&f, "removeParty", json!({ "party": ann_party })).unwrap();
    assert!(!f.exists(&ann_party));
    let writes = f.state.borrow().writes[n..].to_vec();
    assert_eq!(writes[0].0, "clerk", "{writes:?}");
    assert!(!writes.iter().any(|(w, _, _)| *w == "caller"));
    assert!(blocked(&f, &p));
}

/// Lifts the protection of `room` as a tenant administrator would, by hand.
fn admin_unprotects(f: &Fake, room: &str) {
    f.state.borrow_mut().tenant_admin = true;
    f.caller()
        .order(&json!([{ "op": "unprotect", "room": room }]))
        .unwrap();
    f.state.borrow_mut().tenant_admin = false;
}

/// Whenever `Archived` goes, the protection of every room of the completion goes with it: also
/// where an administrator lifted only the project room's protection (by reopenProject, by the
/// queue, by a direct detach).
#[test]
fn taking_archived_off_lifts_the_protection_of_the_area_rooms_as_well() {
    for way in ["reopen", "queue", "direct"] {
        let f = Fake::new();
        let (p, _) = built(&f);
        let costs = area(&f, &p, "Costs");
        let room = f.refs(&p, "room")[0].clone();
        let area_room = f.refs(&costs, "room")[0].clone();
        op(&f, "closeProject", json!({ "project": p })).unwrap();
        assert!(f.obj(&p).has(ARCHIVED));
        assert!(
            f.attr(&p, ARCHIVED, super::state::PROTECTED_AT).is_string(),
            "marked"
        );
        admin_unprotects(&f, &room);
        assert!(f.state.borrow().protected.contains(&area_room));
        match way {
            "reopen" => {
                op(&f, "reopenProject", json!({ "project": p })).unwrap();
            }
            "queue" => {
                drain(&f);
            }
            _ => {
                f.caller()
                    .order(&Value::Array(super::state::detach_ops(ARCHIVED, &p)))
                    .unwrap();
            }
        }
        assert!(!f.obj(&p).has(ARCHIVED), "{way}");
        assert!(
            !f.state.borrow().protected.contains(&area_room),
            "{way}: the area room is open again"
        );
    }
}

/// Only lifting the project room's protection counts as reopening: an area room lifted alone is
/// protected again, by an idle run of the queue, and the project stays completed.
#[test]
fn an_area_room_lifted_alone_is_protected_again() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let area_room = f.refs(&costs, "room")[0].clone();
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    admin_unprotects(&f, &area_room);
    let st = op(&f, "projectState", json!({ "project": p })).unwrap();
    assert_eq!(st["state"], json!("archived"), "{st}");
    assert!(st.get("protectionLifted").is_none());
    let out = drain(&f);
    assert!(
        out.iter()
            .any(|o| o["phase"] == "protected" && o["project"] == json!(p)),
        "{out:?}"
    );
    assert!(f.state.borrow().protected.contains(&area_room));
    assert!(blocked(&f, &p));
    assert!(f.obj(&p).has(ARCHIVED));
    // a repair run of the project sets it again as well (queued while the protection was lifted
    // for a run, as the queue does)
    admin_unprotects(&f, &area_room);
    let room = f.refs(&p, "room")[0].clone();
    f.state.borrow_mut().protected.remove(&room);
    set_needs_repair(&f, &p, json!({}));
    f.state.borrow_mut().protected.insert(room);
    drain(&f);
    assert!(f.state.borrow().protected.contains(&area_room));
    assert!(f.obj(&p).has(ARCHIVED));
}

/// An archived project the module never protected (no `protectedAt`, no group of 0.8: archived
/// while the protection was not set yet, or a 0.8 block ended by hand) is protected by the queue,
/// never reopened; `projectState` counts it as archived.
#[test]
fn an_archived_project_never_protected_is_protected_not_reopened() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let costs = area(&f, &p, "Costs");
    let area_room = f.refs(&costs, "room")[0].clone();
    // as the module's account, which does not protect in the hook
    f.caller()
        .system()
        .unwrap()
        .order(&attach(ARCHIVED, &p))
        .unwrap();
    assert!(!blocked(&f, &p));
    let st = op(&f, "projectState", json!({ "project": p })).unwrap();
    assert_eq!(st["state"], json!("archived"), "{st}");
    assert!(st.get("protectionLifted").is_none());
    let e = archive_for_good(&f, &p).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_converted");
    drain(&f);
    assert!(f.obj(&p).has(ARCHIVED), "not reopened");
    assert!(blocked(&f, &p) && f.state.borrow().protected.contains(&area_room));
    assert!(
        f.attr(&p, ARCHIVED, super::state::PROTECTED_AT).is_string(),
        "marked"
    );
    // from now on a lift counts as reopening
    let room = f.refs(&p, "room")[0].clone();
    admin_unprotects(&f, &room);
    let st = op(&f, "projectState", json!({ "project": p })).unwrap();
    assert_eq!(st["protectionLifted"], json!(true), "{st}");
}

/// The idle look starts after one of 4096 IDs, drawn from the minute of the day.
#[test]
fn the_idle_look_starts_from_the_minute_of_the_day() {
    use super::repair::look_start;
    assert_eq!(
        look_start("2027-01-02T00:00:00Z"),
        "00000000-0000-0000-0000-000000000000"
    );
    assert_eq!(
        look_start("2027-01-02T12:00:00Z"),
        "80000000-0000-0000-0000-000000000000"
    );
    assert_eq!(
        look_start("2027-01-02T23:59:00Z"),
        "ffd00000-0000-0000-0000-000000000000"
    );
    let starts: BTreeSet<String> = (0..1440)
        .map(|m| look_start(&format!("2027-01-02T{:02}:{:02}:00Z", m / 60, m % 60)))
        .collect();
    assert_eq!(starts.len(), 1440, "every minute of the day its own start");
}

/// As the kernel from 0.13.0-beta.7: `freeze` only marks; the kernel freezes at the end of the
/// whole order (an operation's run with every `order` in it) and checks each part against the
/// protection as the order's own context read it when it began. Lifting the protection in the
/// same order, and setting it again or not, does not help the parts; a plain object without
/// parts freezes.
#[test]
fn an_order_that_began_under_the_protection_does_not_freeze_the_parts() {
    let f = Fake::new();
    let (p, _) = closable(&f);
    let rooms = super::state::completion_rooms(&f.caller(), &p).unwrap();
    assert!(blocked(&f, &p));
    let caller = f.caller();
    let clerk = caller.clerk().unwrap();
    for protect_again in [true, false] {
        let mut ops = super::state::unprotect_ops(&rooms);
        ops.push(json!({ "op": "freeze", "id": p }));
        if protect_again {
            ops.extend(super::state::protect_ops(&rooms));
        }
        let before = f.state.borrow().protected.clone();
        let e = clerk.order(&Value::Array(ops)).unwrap_err();
        assert_eq!(error_id(&e), "room.protected", "{e}");
        assert!(e.contains("\"freeze\""), "{e}");
        assert!(!f.obj(&p).frozen);
        f.state.borrow_mut().protected = before;
    }
    // an order that begins with the protection lifted freezes the parts, and may set it again
    let c1 = f.caller();
    c1.clerk()
        .unwrap()
        .order(&Value::Array(super::state::unprotect_ops(&rooms)))
        .unwrap();
    let c2 = f.caller();
    let clerk = c2.clerk().unwrap();
    let mut ops = vec![json!({ "op": "freeze", "id": p })];
    ops.extend(super::state::protect_ops(&rooms));
    clerk.order(&Value::Array(ops)).unwrap();
    assert!(f.obj(&p).frozen);
    assert!(blocked(&f, &p));
}

/// Archiving for good takes two calls: the first lifts the protection and queues the freeze
/// (`pending: true`), the second freezes the project with its parts and protects it again. The
/// protection is never left lifted: without a second call the repair queue finishes it.
#[test]
fn archiving_for_good_lifts_the_protection_first_and_freezes_in_the_next_call() {
    let f = Fake::new();
    let (p, parts) = closable(&f);
    let first = op(&f, "archiveProject", json!({ "project": p })).unwrap();
    assert_eq!(first["pending"], json!(true), "{first}");
    assert_eq!(first["closed"], json!(false));
    assert!(!blocked(&f, &p));
    assert!(
        f.attr(&p, ARCHIVED, super::state::FREEZING_SINCE)
            .is_string()
    );
    assert_eq!(
        f.attr(&p, NEEDS_REPAIR, "repairReason"),
        json!(super::state::REASON_ARCHIVE)
    );
    // meanwhile it counts as completed, not as reopened
    let st = op(&f, "projectState", json!({ "project": p })).unwrap();
    assert_eq!(st["state"], json!("archived"), "{st}");
    assert!(st.get("protectionLifted").is_none());
    let second = op(&f, "archiveProject", json!({ "project": p })).unwrap();
    assert_eq!(second["closed"], json!(true), "{second}");
    assert!(f.obj(&p).frozen);
    assert!(parts.iter().all(|x| f.obj(x).frozen));
    assert!(blocked(&f, &p));
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    // the repair queue finishes it where nobody calls again
    let f = Fake::new();
    let (p, _) = closable(&f);
    op(&f, "archiveProject", json!({ "project": p })).unwrap();
    let out = drain(&f);
    assert!(out.iter().any(|o| o["phase"] == "archived"), "{out:?}");
    assert!(f.obj(&p).frozen);
    assert!(blocked(&f, &p));
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    // and so it does for one nobody queued (NeedsRepair taken off by hand), when idle
    let f = Fake::new();
    let (p, _) = closable(&f);
    op(&f, "archiveProject", json!({ "project": p })).unwrap();
    f.caller()
        .system()
        .unwrap()
        .order(&json!([{ "op": "detach", "id": p, "type": NEEDS_REPAIR }]))
        .unwrap();
    drain(&f);
    assert!(f.obj(&p).frozen);
    assert!(blocked(&f, &p));
}

/// Archiving for good is taken back where the freeze fails in the queue (the project stays
/// completed and protected), or by `closeProject` (completing it again).
#[test]
fn archiving_for_good_is_taken_back_and_the_protection_set_again() {
    let f = Fake::new();
    let (p, _) = closable(&f);
    op(&f, "archiveProject", json!({ "project": p })).unwrap();
    // a type of another module the module's account cannot freeze comes meanwhile
    f.state
        .borrow_mut()
        .objects
        .get_mut(&p)
        .unwrap()
        .types
        .push(("other:Label".into(), false));
    let out = drain(&f);
    assert!(
        out.iter().any(|o| o["phase"] == "archiveTakenBack"),
        "{out:?}"
    );
    assert!(!f.obj(&p).frozen);
    assert!(blocked(&f, &p));
    assert!(f.attr(&p, ARCHIVED, super::state::FREEZING_SINCE).is_null());
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    // completing again takes it back as well
    let f = Fake::new();
    let (p, _) = closable(&f);
    op(&f, "archiveProject", json!({ "project": p })).unwrap();
    let out = op(&f, "closeProject", json!({ "project": p })).unwrap();
    assert_eq!(out["changed"], json!(true));
    assert!(blocked(&f, &p));
    assert!(f.attr(&p, ARCHIVED, super::state::FREEZING_SINCE).is_null());
    assert!(!f.obj(&p).has(NEEDS_REPAIR));
    assert!(!f.obj(&p).frozen);
}

/// An archiving for good whose queue entry another repair took over (its reason changed) is taken
/// back by the queue's run, rather than leaving the project unprotected; a reopening in the window
/// leaves no mark of it for a later completion.
#[test]
fn archiving_for_good_that_lost_its_queue_entry_is_taken_back() {
    let f = Fake::new();
    let (p, _) = closable(&f);
    op(&f, "archiveProject", json!({ "project": p })).unwrap();
    f.caller()
        .system()
        .unwrap()
        .order(&json!([{ "op": "update", "id": p,
            "types": { NEEDS_REPAIR: { "repairReason": "seats" } } }]))
        .unwrap();
    drain(&f);
    assert!(!f.obj(&p).frozen);
    assert!(blocked(&f, &p), "the project stays completed and protected");
    assert!(f.attr(&p, ARCHIVED, super::state::FREEZING_SINCE).is_null());
    // reopened in the window: no mark stays for a later completion
    let f = Fake::new();
    let (p, _) = closable(&f);
    op(&f, "archiveProject", json!({ "project": p })).unwrap();
    op(&f, "reopenProject", json!({ "project": p })).unwrap();
    assert!(!f.obj(&p).has(ARCHIVED));
    op(&f, "closeProject", json!({ "project": p })).unwrap();
    assert!(f.attr(&p, ARCHIVED, super::state::FREEZING_SINCE).is_null());
    assert!(!f.obj(&p).frozen);
}
