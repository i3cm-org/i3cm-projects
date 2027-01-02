//! The seats of a project's rooms (kernel features `room-kinds` and `seats`).
//!
//! Every room the module makes has a kind (`roomKinds` in `module.ts`) with seats. The kernel
//! keeps a group per seat and room that holds the seat's profiles there; the module only seats and
//! unseats (`fill: "operation"`), as its carrier, from the data:
//! - the project room: `manager` the filled manager party, `members` the filled parties of every
//!   other role with access read or write, `participants` the holders of the two and every step's
//!   lead;
//! - the room "General": `editors` the filled parties of the roles with access write other than
//!   the manager's;
//! - the project's read room: `informed` the holders of `manager` and `members`;
//! - a step room: `lead`, set by `setStepLead`; the step's read room: `informed` the step's lead;
//! - an area room: `manager` the project's manager, `informed` whoever fills a role with access
//!   read in the area (`areas::access_in`), `editors` those with access write, for the project's
//!   parties and the parties named for the area.
//!
//! A seat is a role at a room, not a right: each seat carries every profile its role needs, and a
//! person sits on the one seat of their role there. In an area room an editor sits on `editors`
//! only (`contributor` reads everything there as `member` does), a reader on `informed` only; a
//! change of a role between read and write there unseats from the one and seats on the other,
//! unseats first.
//!
//! Only filled parties that name an account or a group the module's carrier reads sit: a party of
//! a role with access names one (`checkParties`), and an invited agent, which the carrier does not
//! read, never holds a seat (the kernel refuses it). Seats are summed: whoever is in two roles
//! holds both seats; two roles on one seat make one seating, which ends when no party justifies it.
//!
//! Up to 0.8 a group of the module in the project room of an archived project (`archived`, named
//! `projects:<project>:archived`) held the profile `projects:archived`, a block on writing, at the
//! project room and every area room. Since 0.9 a completed project is protected against writing by
//! the kernel instead (`state`); the repair queue ends such a group (`end_archive_group`), and so
//! does reopening the project.

use super::areas::{self, AreaRow};
use super::parties::{self, KEY_MANAGER, PartyRow, Role, read_role};
use super::*;
use std::collections::BTreeMap;

pub(crate) const KIND_PROJECT: &str = "projects:project";
pub(crate) const KIND_GENERAL: &str = "projects:general";
pub(crate) const KIND_STEP: &str = "projects:step";
pub(crate) const KIND_ATTACHED: &str = "projects:attached";
pub(crate) const KIND_STEP_ATTACHED: &str = "projects:stepAttached";
pub(crate) const KIND_AREA: &str = "projects:area";

pub(crate) const SEAT_MANAGER: &str = "manager";
pub(crate) const SEAT_MEMBERS: &str = "members";
pub(crate) const SEAT_PARTICIPANTS: &str = "participants";
pub(crate) const SEAT_EDITORS: &str = "editors";
pub(crate) const SEAT_LEAD: &str = "lead";
pub(crate) const SEAT_INFORMED: &str = "informed";

/// The name part of the group that carried the block of an archived project up to 0.8.
pub(crate) const ARCHIVED_GROUP: &str = "archived";

/// The direct holders of each seat of `room`, by seat. A room without a kind has no seats.
pub(crate) fn seats_at(
    sys: &dyn Host,
    room: &str,
) -> Result<BTreeMap<String, Vec<String>>, String> {
    let v = sys.seat_holders(room)?;
    let mut out = BTreeMap::new();
    for s in v["seats"].as_array().into_iter().flatten() {
        let Some(name) = s["name"].as_str() else {
            continue;
        };
        let holders: Vec<String> = s["holders"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|h| h["id"].as_str().map(String::from))
            .collect();
        out.insert(name.to_string(), holders);
    }
    Ok(out)
}

/// The direct holders of `seat` at `room`.
pub(crate) fn holders(sys: &dyn Host, room: &str, seat: &str) -> Result<Vec<String>, String> {
    Ok(seats_at(sys, room)?.remove(seat).unwrap_or_default())
}

fn seat_op(room: &str, seat: &str, holder: &str) -> Value {
    json!({ "op": "seat", "room": room, "seat": seat, "holder": holder })
}

fn unseat_op(room: &str, seat: &str, holder: &str) -> Value {
    json!({ "op": "unseat", "room": room, "seat": seat, "holder": holder })
}

/// Drops from the seat changes `ops` every seat of a deactivated account (`inactive`): from kernel
/// 0.13.0-beta.6 on `seat` refuses one that does not hold the seat yet, and that refusal would
/// take back the whole order or run of the queue, everyone else's seats included. A seat it holds
/// stays where nothing takes it away; an unseat that takes access away (a role ended, a move down)
/// goes as for anyone. A move up at an area room (`areas`, `moves_up`) is dropped whole: it keeps
/// its seat there rather than lose it for one it cannot take. Answers how many changes it dropped.
pub(crate) fn skip_inactive(
    ops: &mut Vec<Value>,
    inactive: &BTreeSet<String>,
    areas: &BTreeSet<&str>,
) -> usize {
    if inactive.is_empty() {
        return 0;
    }
    let moves = moves_up(ops, areas);
    let before = ops.len();
    ops.retain(|o| {
        let Some(h) = o["holder"].as_str() else {
            return true;
        };
        if !inactive.contains(h) {
            return true;
        }
        o["op"] != "seat" && !moves.contains_key(&move_key(o))
    });
    before - ops.len()
}

/// The operations that bring `seat` at `room` from `current` to `want`; with `only`, for that
/// holder alone.
fn diff(
    ops: &mut Vec<Value>,
    room: &str,
    seat: &str,
    current: &[String],
    want: &BTreeSet<String>,
    only: Option<&str>,
) {
    let mine = |h: &str| only.is_none_or(|o| o == h);
    for h in want.iter().filter(|h| mine(h)) {
        if !current.iter().any(|c| c == h) {
            ops.push(seat_op(room, seat, h));
        }
    }
    let mut seen = BTreeSet::new();
    for h in current.iter().filter(|h| mine(h)) {
        if !want.contains(h) && seen.insert(h.clone()) {
            ops.push(unseat_op(room, seat, h));
        }
    }
}

/// The seats of one area room: `(room, manager, informed, editors, removing)`; `removing` while
/// `removeArea` takes the room's seats off in parts (`Area.removing`).
type AreaSeats = (
    String,
    BTreeSet<String>,
    BTreeSet<String>,
    BTreeSet<String>,
    bool,
);

/// Who should sit where in a project, from its parties.
#[derive(Default)]
struct Wanted {
    manager: BTreeSet<String>,
    members: BTreeSet<String>,
    editors: BTreeSet<String>,
    /// Per area with a room: `(room, manager, informed, editors, removing)`.
    areas: Vec<AreaSeats>,
    /// The deactivated accounts among them (`skip_inactive`).
    inactive: BTreeSet<String>,
}

/// The parties of the project, split as `parties::split_parties`; with `only`, those naming that
/// account or group (both sides' IDs, so a large project is not read party by party).
fn parties_for(
    sys: &dyn Host,
    project: &str,
    only: Option<&str>,
) -> Result<(Vec<PartyRow>, Vec<areas::AreaParty>), String> {
    let Some(who) = only else {
        return parties::split_parties(sys, project);
    };
    let (mut own, mut named) = (vec![], vec![]);
    let ids = match access::linking(sys, project, "parties", who, "partyIn") {
        Ok(ids) => ids,
        // not an object with parties (gone, or not readable by the carrier): it names nothing
        Err(e) if is_not_found(&e) || e.contains("\"reference.unknown_end\"") => vec![],
        Err(e) => return Err(e),
    };
    for id in ids {
        if let Some(v) = get_live(sys, &id)?
            && parties::of_project(&v, project)
        {
            parties::push_party(&id, &v, &mut own, &mut named)?;
        }
    }
    Ok((own, named))
}

/// The seat of an area room that holds the access `access` there: `informed` for read, `editors`
/// for write, none for none. A seat is a role, not a right: `editors` carries `contributor`, which
/// reads everything in the room as `member` does, so whoever writes there sits on `editors` only.
/// A change of an entry from write to read moves each person down: an unseat that takes write
/// away, written first, and a seat that may wait for the repair queue. From read to write it
/// moves each person up: an unseat and a seat that go together or wait together (`moves_up`), so
/// that nobody is without a seat of the room meanwhile.
fn area_seat(access: &str) -> Option<&'static str> {
    match access {
        "read" => Some(SEAT_INFORMED),
        "write" => Some(SEAT_EDITORS),
        _ => None,
    }
}

fn wanted(sys: &dyn Host, project: &str, only: Option<&str>) -> Result<Wanted, String> {
    let mut people = People::read(sys, project, only)?;
    let mut out = people.base();
    for f in areas::areas(sys, project)? {
        if let Some(a) = people.area(sys, &f)? {
            out.areas.push(a);
        }
    }
    out.inactive = people.inactive.clone();
    Ok(out)
}

/// The parties of a project with their roles, read once; the seats of each area follow from them
/// area by area (`area`), so that the repair reads only the areas it gets to (`settle_rooms`).
struct People {
    /// the project's parties with their role, filled by a carrier
    filled: Vec<(String, Role)>,
    /// the parties named for an area
    named: Vec<areas::AreaParty>,
    roles: BTreeMap<String, Option<Role>>,
    carriers: BTreeMap<String, bool>,
    /// the deactivated accounts among the holders read (`carrier`): they keep the seats they
    /// hold, but get no new one (`skip_inactive`)
    inactive: BTreeSet<String>,
    manager: BTreeSet<String>,
    members: BTreeSet<String>,
    editors: BTreeSet<String>,
}

impl People {
    fn read(sys: &dyn Host, project: &str, only: Option<&str>) -> Result<Self, String> {
        let (rows, named) = parties_for(sys, project, only)?;
        let mut me = People {
            filled: vec![],
            named,
            roles: BTreeMap::new(),
            carriers: BTreeMap::new(),
            inactive: BTreeSet::new(),
            manager: BTreeSet::new(),
            members: BTreeSet::new(),
            editors: BTreeSet::new(),
        };
        for (_, r, w) in &rows {
            let (Some(r), Some(w)) = (r, w) else {
                continue;
            };
            let Some(role) = me.role(sys, r)? else {
                continue;
            };
            if !me.carrier(sys, w)? {
                continue;
            }
            if role.key == KEY_MANAGER {
                me.manager.insert(w.clone());
            } else if role.access == "read" || role.access == "write" {
                me.members.insert(w.clone());
                if role.access == "write" {
                    me.editors.insert(w.clone());
                }
            }
            me.filled.push((w.clone(), role));
        }
        Ok(me)
    }

    fn role(&mut self, sys: &dyn Host, r: &str) -> Result<Option<Role>, String> {
        if let Some(x) = self.roles.get(r) {
            return Ok(x.clone());
        }
        let x = read_role(sys, r)?;
        self.roles.insert(r.to_string(), x.clone());
        Ok(x)
    }

    fn carrier(&mut self, sys: &dyn Host, w: &str) -> Result<bool, String> {
        if let Some(x) = self.carriers.get(w) {
            return Ok(*x);
        }
        // one read tells both: whether it is an account or group, and whether it is deactivated
        let view = bare(sys, w)?;
        let x = view.as_ref().is_some_and(parties::is_carrier);
        if x && view.as_ref().is_some_and(deactivated) {
            self.inactive.insert(w.to_string());
        }
        self.carriers.insert(w.to_string(), x);
        Ok(x)
    }

    /// Who should sit at the project's rooms, without the areas.
    fn base(&self) -> Wanted {
        Wanted {
            manager: self.manager.clone(),
            members: self.members.clone(),
            editors: self.editors.clone(),
            areas: vec![],
            inactive: self.inactive.clone(),
        }
    }

    /// Who should sit at the room of area `f`; `None` for an area without a room. An area's
    /// access depends on its own entries only (`areas::access_in`).
    fn area(&mut self, sys: &dyn Host, f: &AreaRow) -> Result<Option<AreaSeats>, String> {
        let Some(room) = &f.room else {
            return Ok(None);
        };
        let all = std::slice::from_ref(f);
        let (mut informed, mut editors) = (BTreeSet::new(), BTreeSet::new());
        let mut put = |w: &str, role: &Role| {
            if role.key == KEY_MANAGER {
                return;
            }
            match area_seat(&areas::access_in(all, &f.id, role)) {
                Some(SEAT_INFORMED) => {
                    informed.insert(w.to_string());
                }
                Some(_) => {
                    editors.insert(w.to_string());
                }
                None => {}
            }
        };
        for (w, role) in &self.filled {
            put(w, role);
        }
        let named: Vec<(String, String)> = self
            .named
            .iter()
            .filter(|(_, _, _, area)| *area == f.id)
            .filter_map(|(_, r, w, _)| Some((r.clone()?, w.clone()?)))
            .collect();
        for (r, w) in named {
            let Some(role) = self.role(sys, &r)? else {
                continue;
            };
            if self.carrier(sys, &w)? {
                put(&w, &role);
            }
        }
        // one seat per holder: whoever is in a role with write and one with read there edits, and
        // the manager sits on `manager` only (its profile reads and writes all an editor does)
        let editors: BTreeSet<String> = editors.difference(&self.manager).cloned().collect();
        let informed = informed
            .difference(&editors)
            .filter(|h| !self.manager.contains(*h))
            .cloned()
            .collect();
        Ok(Some((
            room.clone(),
            self.manager.clone(),
            informed,
            editors,
            f.removing,
        )))
    }
}

/// Whether `holder` leads a step of `project` (the seat `lead` of the step's room, read from the
/// holder's side through the reference the kernel derives from it).
pub(crate) fn leads_step_in(sys: &dyn Host, holder: &str, project: &str) -> Result<bool, String> {
    let steps = match all_ends(sys, holder, "ledSteps") {
        Ok(s) => s,
        Err(e) if is_not_found(&e) || e.contains("\"reference.unknown_end\"") => return Ok(false),
        Err(e) => return Err(e),
    };
    for s in steps {
        if one_end(sys, &s, "stepProject")?.as_deref() == Some(project) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Brings the seats of the project's rooms in step with its parties (see the module comment): the
/// project room, "General", the read room and every area room. With `only`, for that account or
/// group alone (a change at one party's `who`), so that a change of one party reads its own
/// parties only. Nothing at a closed project, nor at one whose rooms are not built yet.
///
/// A full settle (`only` is `None`) never empties the project room's seat `manager` while no
/// manager party of the project names anyone: an empty seat then lets anyone assign roles
/// (`access::check_assign_roles`), and a full settle follows changes that need no right to assign roles.
/// Whoever still holds the seat keeps it; `repairAccess` clears it (`settle_project_repair`).
///
/// A full settle is refused with `projects.too_large` before any seat is written where it unseats
/// too many people for one call (`check_area_cost`, counting the people it unseats). While the
/// repair queue still has seats of the project to settle (`repair::seats_queued`), the unseats of
/// holders whom no party of the project seats anywhere any more are left to it, and only the rest
/// counts. A change at one party (`only`: `who` unlinked or relinked, the party deleted, its role
/// changed, a hand-over) unseats one account or group, from at most the project room's three
/// seats, "General", the read room and one seat of each area room (a seat is a role: `manager`,
/// `informed` or `editors`, one per holder): an editor holds 4 seats and one per area, the
/// manager 3 and one per area. A role changed between read and write moves the person in every
/// area where its access follows the role: an unseat and a seat per area. Down (write to read) the
/// unseats go first, and an area seat whose unseat is left to the queue is left with it
/// (`spill_unseats`), so the person keeps the old seat there until the queue moves it; up (read to
/// write) each area's unseat and seat go together or with the queue together (`moves_up`), and
/// they take the time of an unseat and a seat but count as no unseat against `UNSEAT_MAX`.
/// Taking someone's access away is never refused:
/// where the seats and unseats of the settle pass what one call takes (`check_area_cost`; at most
/// `UNSEAT_MAX`, 70, unseats), or would run past `ORDER_SEAT_TIME_MS` (3.5 s) from the start of
/// the call, its reads included (`unseats_in_time`; a wait for a hold before the hook started is
/// not seen, see there), or, where the queue has seats of the project open already, pass a share
/// of 0.5 s (`QUEUED_UNSEAT_MS`; such a change reads only the area rooms the one removed sits in,
/// `held_areas`), the unseats at the project's rooms and as many area unseats as fit
/// go in this order, and the same order puts the project into the repair queue
/// (`repair::queue_op`), which takes the remaining area seats off in bounded parts, one per run,
/// unseats before seats and before anything else of the project (`settle_project_repair`). A
/// settle after it in the same order (the next manager's seats in a hand-over) bounds its own
/// seats by its own clock.
///
/// Seating is bounded by the same time, after the unseats: every settle but the repair's seats at
/// the project's rooms at once and in the area rooms only as many as end before
/// `ORDER_SEAT_TIME_MS` beside the unseats it keeps (`spill_seats`); the rest goes to the repair
/// queue in the same way, whose next runs seat them (a person added to a project of 110 areas
/// reads the project's rooms and the areas at once and the rest of the areas within a few
/// minutes). The writes follow the clock as well: they go in chunks, and a chunk that would end
/// past the bound by the time the chunks before it took goes to the queue (`write_in_time`).
pub(crate) fn settle_project(
    sys: &dyn Host,
    project: &str,
    only: Option<&str>,
) -> Result<(), String> {
    settle_rooms(sys, project, only, Mode::Project, false).map(|_| ())
}

/// As `settle_project` for `who` alone, after a change that only adds to that account's or
/// group's access (`who` linked to a party, a party with `who` linked to its project): nobody loses
/// a seat by it. While the repair queue still has seats of the project to settle
/// (`repair::seats_queued`, as the order found the project: an earlier settle of the same order
/// may have left seats to it), the area seats of `who` are left to the queue as well and the area
/// rooms are not read: only the project's rooms are settled now. So an order that adds several
/// people to a project of many areas spends the time of its area seats once, in the first settle,
/// and the queue seats the rest within its next runs.
pub(crate) fn settle_project_grow(sys: &dyn Host, project: &str, who: &str) -> Result<(), String> {
    settle_rooms(sys, project, Some(who), Mode::Project, true).map(|_| ())
}

/// As `settle_project`, answering what it seated and left. A settle after it in the same order
/// (the next manager's seats in a hand-over) bounds its own seats by its own clock, so nothing is
/// kept back here for it.
pub(crate) fn settle_project_after(
    sys: &dyn Host,
    project: &str,
    only: Option<&str>,
) -> Result<Settled, String> {
    settle_rooms(sys, project, only, Mode::Project, false)
}

/// As `settle_project` for every account, for the repair (`repairAccess` and the repair queue): it
/// also empties the seat `manager` of a project whose manager party names nobody, and it heals what
/// drifted. Bounded by the time left in its call (`RepairLimit`): it writes the seats and unseats
/// in their order (the project's rooms before the area rooms) as long as they fit, and answers
/// how many are left for the next call.
pub(crate) fn settle_project_repair(
    sys: &dyn Host,
    project: &str,
    limit: RepairLimit,
) -> Result<usize, String> {
    settle_rooms(sys, project, None, Mode::Repair(limit), false).map(|s| s.pending)
}

/// As `settle_project`, for a change of an area or of an area's entry: it changes the seats of the
/// area rooms only, so the project room, "General" and the read room are not read again. Bounded
/// by `check_area_cost` on every seat it changes (while the repair queue still has seats of the
/// project to settle, without the unseats left to it, as for a full settle).
pub(crate) fn settle_areas(sys: &dyn Host, project: &str) -> Result<(), String> {
    settle_rooms(sys, project, None, Mode::Areas, false).map(|_| ())
}

/// What one settle did: the seats it wrote, and the changes it left for the repair queue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Settled {
    pub seated: usize,
    pub pending: usize,
}

/// How much one call of the repair settles. The call holds the project from its start (a run of
/// the queue: from the hold after it found its project; `repairAccess`: from its hold) until it
/// commits, and a change of the project waits for that hold, its wait counting against the
/// kernel's 10 s of the change (`module.timeout`). So the hold is kept short: the seat changes run
/// until `REPAIR_SEAT_TIME` from the hold (`started`), the reads of the call after the hold
/// included, weighed by their time (`repair_costs`: an unseat as in `area_cost`, a seat
/// `REPAIR_COST_SEAT`; about two weights a millisecond, `AREA_BUDGET_MS`); after failed attempts (`failures`) a share of that,
/// `1 / (1 + failures)`. At least one change goes in every call, so that each one makes progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RepairLimit {
    pub started: std::time::Instant,
    pub failures: usize,
}

/// The time from the hold of a repair call until which its seat changes may run (see
/// `RepairLimit`): 2.3 s. With the writes that end the call and its commit the hold lasts about
/// 2.5 to 3 s, so that a change that waits for it keeps about 7 s of the kernel's 10 s for its own
/// work (`ORDER_SEAT_TIME_MS`) and the kernel's.
pub(crate) const REPAIR_SEAT_TIME: std::time::Duration = std::time::Duration::from_millis(2_300);

/// The time the weights of `AREA_BUDGET` stand for: 6 s (an unseat, 160, about 78 ms).
const AREA_BUDGET_MS: u64 = 6_000;

/// The weight of one seating in a call of the repair (`repair_costs`): 60, the 30 ms of `SEAT_MS`
/// at the two weights a millisecond of `AREA_BUDGET_MS`. A run of the queue writes its seats in
/// one order, about 26 ms each on a host of two cores (0.13.0-beta.5), not the 85 of a change of
/// an area, which counts its reads and hooks in the weight of each seat.
///
/// A move up weighs an unseat and a seat, 220 (about 110 ms). Measured on a host of two cores
/// (0.13.0-beta.5, 0.8.0-alpha.4): the runs held the project 2.15 to 2.43 s, so the time bound is
/// what limits them, not the weights; the reads of a call take a share of `REPAIR_SEAT_TIME` that
/// grows with the project (some 1.1 s in a project of 100 people, by the budget the runs kept),
/// and each move about 100 to 110 ms of the rest, as weighed. A run so moved 15 people at 40, 9
/// to 10 at 100 people in one area, and 12 to 17 for one person across 110 areas (each in a room
/// of its own, read first): about 10 a run, not the 20 the seat time alone would give.
const REPAIR_COST_SEAT: usize = 60;

#[cfg(test)]
thread_local! {
    /// In tests: the time a repair call has used before its seats, in milliseconds.
    pub(crate) static REPAIR_ELAPSED_MS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// In tests: the time reading one area takes in a call of the repair; set, each call starts
    /// `REPAIR_ELAPSED_MS` at 0 and adds this for every area it reads.
    pub(crate) static REPAIR_READ_MS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// In tests, with `REPAIR_READ_MS`: the time the call has used before it reads the areas (a
    /// slow start of the call), where each call starts `REPAIR_ELAPSED_MS`; none: 0.
    pub(crate) static REPAIR_START_MS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Where the repair queue's reading of a project's areas stands, kept in `NeedsRepair` by area
/// ID (an area removed meanwhile starts the reading of seats anew at the first area, and a sweep
/// anew with a full round from the first area):
/// - `seatsFrom`: the first area whose seats the queue has not yet settled; every area before it
///   was settled when the queue read it, and every change that leaves seats to the queue takes
///   the reading back to the first area (`repair::queue_op`). Missing: the first area;
/// - `unseatsFrom` and `unseatsLeft`: a sweep for unseats, set by a change that leaves unseats to
///   the queue (a person removed from a large project), as a round over every area from where the
///   last sweep stood. While a sweep is on, a call reads around the areas from `unseatsFrom` and
///   writes the unseats it finds first, whatever seats are open before them; `unseatsLeft` counts
///   the areas still to read. A further change that leaves unseats meanwhile starts the round anew
///   from where the sweep stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Cursor {
    pub seats_from: usize,
    /// `(the area it reads first, how many it still reads)`
    pub sweep: Option<(usize, usize)>,
}

impl Cursor {
    /// The cursor of the project viewed as `p`, whose areas are `ids` in their order.
    pub(crate) fn of(p: &Value, ids: &[String]) -> Self {
        if !carries(p, NEEDS_REPAIR) || ids.is_empty() {
            return Cursor::default();
        }
        let n = ids.len();
        let at = |k: &str| attr_str(p, NEEDS_REPAIR, k).map(|id| ids.iter().position(|x| x == id));
        let left = attr(p, NEEDS_REPAIR, "unseatsLeft")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        // a sweep whose area was removed meanwhile (`removeArea` deletes without a settle) cannot
        // tell which areas it still owes: `unseatsLeft` counted from that area, and from the first
        // area it would miss the areas past the count. It goes round every area anew
        let sweep = match at("unseatsFrom") {
            _ if left == 0 => None,
            None => Some((0, left.min(n))),
            Some(Some(i)) => Some((i, left.min(n))),
            Some(None) => Some((0, n)),
        };
        Cursor {
            seats_from: at("seatsFrom").flatten().unwrap_or(0),
            sweep,
        }
    }
}

/// How many areas a run of the repair reads in a sweep for unseats at least, as long as its seat
/// time (`REPAIR_SEAT_TIME`) lasts: 20, about 0.5 s at 25 ms an area. So a run whose start took
/// long (the rooms brought in step, the parties read) still moves the sweep on by that much,
/// instead of one area a run.
pub(crate) const SWEEP_MIN_AREAS: usize = 20;

/// How many areas a sweep for unseats reads in its round when a change starts it
/// (`repair::queue_op`): every area (a project has at most 200; `Cursor::of` counts down to the
/// project's own number).
pub(crate) const SWEEP_ALL: usize = 1_000;

/// What one call of the repair read: the project's areas `ids`, from `start` (a sweep: `sweep`),
/// the areas it read in their order (`read`, as indices into `ids`) and the area room of each.
#[derive(Default)]
struct Scan {
    ids: Vec<String>,
    start: usize,
    sweep: Option<(usize, usize)>,
    read: Vec<usize>,
    rooms: BTreeMap<String, usize>,
}

impl Scan {
    /// After the call kept what fits: from the changes it leaves out (`dropped`) and whether it
    /// stopped reading before the end (`more`), how many changes are left for the next call (0:
    /// the project's seats are settled) and the cursor to keep (`Cursor`, `NeedsRepair` values).
    fn finish(&self, dropped: &[Value], more: bool) -> (usize, Map<String, Value>) {
        let n = self.ids.len();
        let index = |o: &Value| o["room"].as_str().and_then(|r| self.rooms.get(r)).copied();
        let id_at = |i: usize| {
            if i == 0 || i >= n {
                Value::Null
            } else {
                json!(self.ids[i])
            }
        };
        let mut values = Map::new();
        let clear = |values: &mut Map<String, Value>| {
            for k in ["seatsFrom", "unseatsFrom", "unseatsLeft"] {
                values.insert(k.into(), Value::Null);
            }
        };
        // every area read in this call and every change written: the seats are settled
        if dropped.is_empty() && !more && (self.sweep.is_none() || self.read.len() == n) {
            clear(&mut values);
            return (0, values);
        }
        let pending = dropped.len() + usize::from(more);
        match self.sweep {
            None => {
                // the reading of seats goes on at the first area with a change left out, or where
                // it stopped; a change left out at the project's rooms keeps it where it was
                let next = if dropped.iter().any(|o| index(o).is_none()) {
                    self.start
                } else {
                    dropped
                        .iter()
                        .filter_map(index)
                        .min()
                        .unwrap_or(self.start + self.read.len())
                };
                values.insert("seatsFrom".into(), id_at(next));
                (pending, values)
            }
            Some((_, left)) => {
                // the sweep goes on at the first area (from where it began) with an unseat left
                // out, or where it stopped; the seat reading follows once its round is through
                let from = |i: usize| (i + n - self.start) % n;
                let unseats = dropped.iter().filter(|o| o["op"] == "unseat");
                let passed = if unseats.clone().any(|o| index(o).is_none()) {
                    0
                } else {
                    unseats
                        .filter_map(index)
                        .map(from)
                        .min()
                        .unwrap_or(self.read.len())
                };
                if passed >= left {
                    values.insert("unseatsFrom".into(), Value::Null);
                    values.insert("unseatsLeft".into(), Value::Null);
                } else {
                    values.insert("unseatsFrom".into(), id_at((self.start + passed) % n));
                    values.insert("unseatsLeft".into(), json!(left - passed));
                }
                (pending.max(1), values)
            }
        }
    }
}

impl RepairLimit {
    /// The budget of the seat changes, in the weights of `area_cost` (`repair_costs`).
    pub(crate) fn budget(&self) -> usize {
        let left = (REPAIR_SEAT_TIME.as_millis() as u64).saturating_sub(self.used_ms());
        let b = (AREA_BUDGET as u64 * left / AREA_BUDGET_MS) as usize / (1 + self.failures);
        b.max(AREA_COST_UNSEAT)
    }

    /// Whether the reading of areas that began `from_ms` after the hold has taken half of the
    /// seat time that was left then (`REPAIR_SEAT_TIME`): a sweep for unseats (`Cursor`) reads no
    /// further areas from then on, so that it keeps half of that time for writing what it found.
    /// Measured from the start of the reading, not from the hold: a slow start of the call (the
    /// rooms brought in step, the parties read) leaves the sweep its share of what remains, and
    /// `SWEEP_MIN_AREAS` and `time_up` bound it further.
    pub(crate) fn reads_done(&self, from_ms: u64) -> bool {
        let left = (REPAIR_SEAT_TIME.as_millis() as u64).saturating_sub(from_ms);
        self.used_ms().saturating_sub(from_ms) * 2 >= left
    }

    /// Whether the call has used its seat time (`REPAIR_SEAT_TIME`): the reading of seats stops.
    pub(crate) fn time_up(&self) -> bool {
        self.used_ms() >= REPAIR_SEAT_TIME.as_millis() as u64
    }

    /// The time the call has used since its hold, in milliseconds.
    pub(crate) fn used_ms(&self) -> u64 {
        #[cfg(test)]
        if let Some(ms) = REPAIR_ELAPSED_MS.with(std::cell::Cell::get) {
            return ms;
        }
        self.started.elapsed().as_millis() as u64
    }
}

/// The clock of the call the module code runs in: an operation, a hook or a run of a schedule
/// (`dispatch` starts it, `CallClock`). The kernel ends module code 10 s after its order began
/// (`module.timeout`), and the time a request waits for a lock (a hold another request keeps, at
/// most 5 s, then `order.retry`) counts against the same 10 s. A hook runs as a call of its own:
/// its clock starts when the kernel calls it, which is the start of the client's order or a little
/// after it. Not seen: the hooks that ran before it in the same order, and the wait for the locks
/// the kernel takes before the hooks run (the changed object and its wholes, such as the project
/// of a party a run of the repair holds: up to the length of that hold, `REPAIR_SEAT_TIME`). A
/// wait for a hold the module code itself takes (`repair::lock_project`) is seen.
pub(crate) struct CallClock {
    before: Option<std::time::Instant>,
}

thread_local! {
    static CALL_STARTED: std::cell::Cell<Option<std::time::Instant>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// In tests: the time the call has used, in milliseconds. `None` leaves the bound by time out
    /// (`unseats_in_time`): the fake answers at once, and a test that counts seats sees the bound
    /// of the weights alone.
    pub(crate) static CALL_ELAPSED_MS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// In tests: the time each seat change `write_in_time` writes adds to `CALL_ELAPSED_MS`.
    pub(crate) static WRITE_MS_PER_OP: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

impl CallClock {
    /// Starts the clock of a call; dropped, it gives back the clock of a call around it (a hook
    /// the tests run inside an operation; the kernel runs each call on its own).
    pub(crate) fn begin() -> Self {
        let before = CALL_STARTED.with(|c| c.replace(Some(std::time::Instant::now())));
        CallClock { before }
    }
}

impl Drop for CallClock {
    fn drop(&mut self) {
        CALL_STARTED.with(|c| c.set(self.before));
    }
}

/// The time the current call has used, in milliseconds; `None` outside a call (and in tests
/// without `CALL_ELAPSED_MS`).
fn call_elapsed_ms() -> Option<u64> {
    #[cfg(test)]
    {
        CALL_ELAPSED_MS.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        CALL_STARTED
            .with(std::cell::Cell::get)
            .map(|s| s.elapsed().as_millis() as u64)
    }
}

/// The time from the start of a call until which the seat changes of one change (a person
/// removed or added, a hand-over, a part of `removeArea`, `cancel`) may run: 3.5 s. The call
/// cannot see the time its order waited before it (for the hold of a repair call, at most about
/// 3 s, `REPAIR_SEAT_TIME`; the kernel takes the hold before the hooks run), so the rest of the
/// kernel's 10 s is left for that wait, for what follows the seats in the same order (the hooks
/// after it, the seats of the next manager in a hand-over, the commit) and for load. On a host of
/// two cores the kernel of 0.13.0-beta.5 took 2.2 to 2.5 s of waiting for the hold of a run and
/// 4.5 to 6.0 s for the rest of a removal bounded at 4 s (6.7 to 8.5 s in all, at little load),
/// and 6.65 s for a removal in an explicit transaction under load: 3.5 s and the writes in chunks
/// that follow the clock (`write_in_time`) keep about 2 s more of the 10 s.
pub(crate) const ORDER_SEAT_TIME_MS: u64 = 3_500;
/// The time from the start of a call until which the area seats a change gives may run: 3 s,
/// half a second below `ORDER_SEAT_TIME_MS`. Seats left to the repair queue only delay someone's
/// access, so they keep more of the 10 s for the rest of the order: a person added to a project of
/// 110 areas took 4.93 s in all with seats until 3.5 s on a host of two cores (77 area seats at
/// once), about 4.4 s with 3 s (some 60).
pub(crate) const ORDER_SEAT_ADD_MS: u64 = 3_000;
/// The time one seating takes, rounded up from about 26 ms (`AREA_BUDGET`).
const SEAT_MS: u64 = 30;
/// The time one unseating takes in a project without areas, rounded up from about 78 ms, and the
/// millisecond it grows by for every `UNSEAT_MS_AREAS` area rooms of the project: the kernel of
/// 0.13.0-beta.5 took 70 unseats of one person in 6.7 s at 40 areas and in 8.2 s at 110 areas at
/// little load (the reads of the call included), so the estimate is 93 ms at 40 areas and 116 ms
/// at 110, above both.
const UNSEAT_MS: u64 = 80;
const UNSEAT_MS_AREAS: u64 = 3;

/// The estimate of one unseating in a project of `areas` area rooms, in milliseconds.
pub(crate) fn unseat_ms(areas: usize) -> u64 {
    UNSEAT_MS + areas as u64 / UNSEAT_MS_AREAS
}

/// The time the area unseats of one person or group may take where the repair queue has seats of
/// the project open already (`repair::seats_queued`): 0.5 s. The kernel's 10 s hold for the whole
/// order, but each hook's clock (`CallClock`) sees its own call only, so an order that removes
/// several people from a large project would give each of them the full `ORDER_SEAT_TIME_MS`.
/// Once the queue has the project's seats, each removal takes the unseats at the project's rooms
/// (which end the person's access to the project's own rooms at once) and a few area unseats, and
/// leaves the rest to the queue, which takes unseats before seats (a sweep, `Cursor`). With the
/// reads bounded as well (`held_areas`: `seats-of`, the list of areas and the few area rooms it
/// unseats in, some 35 reads against some 350 for reading every area at 110 areas), a removal
/// took 2.2 s on a host of two cores for a person in 110 areas and about 0.8 s per person with
/// few area seats (0.13.0-beta.5), where it took 2.7 to 3.1 s reading every area: some seven
/// people with few area seats fit into one order, three or four who sit in many areas. One person
/// removed per order is still the fastest way in a large project.
const QUEUED_UNSEAT_MS: u64 = 500;

/// How many area unseats one settle writes where the queue has seats of the project open
/// already (`QUEUED_UNSEAT_MS`), in a project of `areas` area rooms: 4 at 110 areas, 5 at 40.
fn queued_unseats(areas: usize) -> usize {
    (QUEUED_UNSEAT_MS / unseat_ms(areas)) as usize
}

/// How many further unseats fit into the current call before `ORDER_SEAT_TIME_MS`, in a project of
/// `areas` area rooms, beside `seated` seatings and `unseated` unseatings the same order makes
/// already: the time the call used so far (its reads and a wait for a hold it took included) and
/// the estimates of what the order writes. `None` where no clock runs (outside a call).
pub(crate) fn unseats_in_time(areas: usize, seated: usize, unseated: usize) -> Option<usize> {
    let used = call_elapsed_ms()?;
    let u = unseat_ms(areas);
    let planned = used + seated as u64 * SEAT_MS + unseated as u64 * u;
    Some((ORDER_SEAT_TIME_MS.saturating_sub(planned) / u) as usize)
}

/// Whether a change with `seated` seatings and `unseated` unseatings in a project of `areas` area
/// rooms still ends before `ORDER_SEAT_TIME_MS` of the current call (always where no clock runs).
fn in_time(areas: usize, seated: usize, unseated: usize) -> bool {
    let Some(used) = call_elapsed_ms() else {
        return true;
    };
    used + seated as u64 * SEAT_MS + unseated as u64 * unseat_ms(areas) <= ORDER_SEAT_TIME_MS
}

/// What `settle_rooms` brings in step, and how it is bounded.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// every room of the project; bounded on the people it unseats
    Project,
    /// the area rooms only; bounded on every seat it changes
    Areas,
    /// every room, the seat `manager` emptied where no manager party names anyone; bounded by the
    /// time of the call
    Repair(RepairLimit),
}

fn settle_rooms(
    sys: &dyn Host,
    project: &str,
    only: Option<&str>,
    mode: Mode,
    grow: bool,
) -> Result<Settled, String> {
    let areas_only = mode == Mode::Areas;
    let keep_manager = !matches!(mode, Mode::Repair(_));
    // a change that may leave seats for the queue holds the project before it reads it, so that
    // a run of the queue or `repairAccess` either committed before (and this reads what it wrote)
    // or waits for this change (`repair::lock_project`); the repair holds it itself
    if !matches!(mode, Mode::Repair(_)) && !hold_live(sys, project)? {
        return Ok(Settled::default());
    }
    let Some(p) = project_view(sys, project)? else {
        return Ok(Settled::default());
    };
    if state::closed(&p) {
        return Ok(Settled::default());
    }
    let Some(room) = one_ref(&p, "room") else {
        return Ok(Settled::default());
    };
    // the repair reads the areas one by one, only as far as its seat changes go (below); a change
    // that only adds to one person's access leaves the area seats to the queue where it has seats
    // of the project to settle already (`settle_project_grow`); every other settle reads them all
    let lazy = matches!(mode, Mode::Repair(_));
    let queued_before = super::repair::seats_queued(&p);
    let to_queue = grow && only.is_some() && queued_before;
    // a change that may take one person's or group's access away while the queue has seats of the
    // project open: only the area rooms that one sits in are read (`held_areas`), as many as its
    // share of area unseats takes, and the queue gives any area seat it gains
    let held = mode == Mode::Project && !grow && queued_before;
    let mut held_people = None;
    let mut w = if lazy || to_queue {
        People::read(sys, project, only)?.base()
    } else if held && only.is_some() {
        let people = People::read(sys, project, only)?;
        let w = people.base();
        held_people = Some(people);
        w
    } else {
        wanted(sys, project, only)?
    };
    let mut ops = vec![];
    let none: Vec<String> = vec![];
    if !areas_only {
        let cur = seats_at(sys, &room)?;
        let at = |m: &BTreeMap<String, Vec<String>>, s: &str| m.get(s).cloned().unwrap_or_default();
        let seated = at(&cur, SEAT_MANAGER);
        // the seat `manager` stays with its holders while no manager party names anyone
        let keep = keep_manager
            && only.is_none()
            && w.manager.is_empty()
            && !seated.is_empty()
            && !parties::manager_authority(sys, project, None)?.0;
        if !keep {
            diff(&mut ops, &room, SEAT_MANAGER, &seated, &w.manager, only);
        }
        diff(
            &mut ops,
            &room,
            SEAT_MEMBERS,
            &at(&cur, SEAT_MEMBERS),
            &w.members,
            only,
        );
        let informed: BTreeSet<String> = w.manager.union(&w.members).cloned().collect();
        let mut part = informed.clone();
        let current_part = at(&cur, SEAT_PARTICIPANTS);
        for h in &current_part {
            if only.is_none_or(|o| o == h) && !part.contains(h) && leads_step_in(sys, h, project)? {
                part.insert(h.clone());
            }
        }
        diff(
            &mut ops,
            &room,
            SEAT_PARTICIPANTS,
            &current_part,
            &part,
            only,
        );
        if let Some(g) = one_ref(&p, "generalRoom") {
            let cur = seats_at(sys, &g)?;
            diff(
                &mut ops,
                &g,
                SEAT_EDITORS,
                cur.get(SEAT_EDITORS).unwrap_or(&none),
                &w.editors,
                only,
            );
        }
        if let Some(a) = one_ref(&p, "attachedRoom") {
            let cur = seats_at(sys, &a)?;
            diff(
                &mut ops,
                &a,
                SEAT_INFORMED,
                cur.get(SEAT_INFORMED).unwrap_or(&none),
                &informed,
                only,
            );
        }
    }
    // whether the repair left areas unread: their seats are for its next call
    let mut more = false;
    // what a change that read through `held_areas` left unread
    let mut held_read = HeldRead::default();
    // where the repair's reading started and how far it went (`Scan`)
    let mut scan = Scan::default();
    if let Mode::Repair(limit) = mode {
        // area by area, from where the queue's reading stands (`Cursor`): a sweep for unseats
        // where a change left someone's unseats to the queue, else the seats from the first area
        // whose seats were not yet settled. A sweep reads around the areas from its own place and
        // stops once the unseats found fill the call or the reads took half of the time left
        // when they began (`RepairLimit::reads_done`), after `SWEEP_MIN_AREAS` areas at least
        // while the seat time lasts; seats found go only where time is left after the unseats.
        // So an unseat waits for no seat before it: every area is read within a few calls,
        // however many seats are open (110 areas at about 25 ms an area: three calls). The
        // reading of seats stops once the changes found fill the call
        #[cfg(test)]
        if REPAIR_READ_MS.with(std::cell::Cell::get).is_some() {
            let start = REPAIR_START_MS.with(std::cell::Cell::get).unwrap_or(0);
            REPAIR_ELAPSED_MS.with(|c| c.set(Some(start)));
        }
        let mut people = People::read(sys, project, only)?;
        let ids = areas::area_ids(sys, project)?;
        let cursor = Cursor::of(&p, &ids);
        let n = ids.len();
        let (start, count) = match cursor.sweep {
            Some((at, left)) => (at, left),
            None => (cursor.seats_from, n - cursor.seats_from),
        };
        scan = Scan {
            ids: ids.clone(),
            start,
            sweep: cursor.sweep,
            ..Scan::default()
        };
        // the sweep's share of the reads counts from here, after the start of the call
        let reading_from = limit.used_ms();
        for k in 0..count {
            let i = (start + k) % n;
            // a call that found nothing yet reads on, so that every call makes progress
            let budget = limit.budget();
            let (unseat_cost, seat_cost) = repair_costs(&ops);
            let full = if scan.sweep.is_some() {
                // once it found something: at least `SWEEP_MIN_AREAS` areas while the seat time
                // lasts, then until the reads took half of what was left when they began
                let enough = k >= SWEEP_MIN_AREAS;
                unseat_cost > budget
                    || (!ops.is_empty()
                        && (limit.time_up() || (enough && limit.reads_done(reading_from))))
            } else {
                unseat_cost + seat_cost > budget || (limit.time_up() && !ops.is_empty())
            };
            if full {
                more = true;
                break;
            }
            #[cfg(test)]
            if let Some(ms) = REPAIR_READ_MS.with(std::cell::Cell::get) {
                REPAIR_ELAPSED_MS.with(|c| c.set(Some(c.get().unwrap_or(0) + ms)));
            }
            scan.read.push(i);
            let Some(f) = areas::area_row(sys, &ids[i])? else {
                continue;
            };
            let Some(a) = people.area(sys, &f)? else {
                continue;
            };
            let cur = seats_at(sys, &a.0)?;
            area_diff(&mut ops, &a, &cur, only);
            scan.rooms.insert(a.0.clone(), i);
            w.areas.push(a);
        }
        w.inactive.extend(people.inactive);
    } else if let (Some(mut people), Some(who)) = (held_people, only) {
        held_read = held_areas(sys, project, who, &mut people, &mut ops, &mut w)?;
        w.inactive.extend(people.inactive);
    } else {
        for a in &w.areas {
            let cur = seats_at(sys, &a.0)?;
            area_diff(&mut ops, a, &cur, only);
        }
    }
    let rooms: BTreeSet<&str> = w.areas.iter().map(|a| a.0.as_str()).collect();
    // a deactivated account gets no new seat: the others' seats go on without it, and it gets
    // its seats when it is switched on again (`settle_account`)
    skip_inactive(&mut ops, &w.inactive, &rooms);
    let unseats = |ops: &[Value]| ops.iter().filter(|o| o["op"] == "unseat").count();
    let unseated = unseats(&ops);
    let seated = ops.len() - unseated;
    // the project's area rooms, for the time of each unseat (`unseat_ms`): a change that read
    // through `held_areas` read only a few of them
    let area_count = held_read.areas.unwrap_or(rooms.len());
    let at_area = |o: &Value| o["room"].as_str().is_some_and(|r| rooms.contains(r));
    // the seats at the project's rooms: they go now whatever the time (a few at most)
    let fixed_seats = ops
        .iter()
        .filter(|o| o["op"] == "seat" && !at_area(o))
        .count();
    let mut pending = held_read.left;
    // what the order leaves to the repair queue (`repair::queue_op`, last): a person added where
    // the queue has seats open leaves it every area seat, one read through `held_areas` the area
    // seats it did not read and every area seat it may gain
    let mut left = super::repair::Left {
        seats: to_queue || held_read.may_gain,
        unseats: held_read.left > 0,
    };
    match mode {
        Mode::Areas if !ops.is_empty() => {
            if area_cost(seated, unseated) > AREA_BUDGET {
                left.unseats |= leave_to_queue(&mut ops, &p, &w);
                // seats past the budget are left to the queue: seating may wait, taking access
                // away may not. A move up (a role from read to write in an area) is a seat as
                // well and goes whole or not at all (`moves_up`); only the unseats that take
                // access away count against the budget (a role from write to read). Where the
                // queue has seats of the project open already, some of the seats are ones it
                // holds open (an entry right after its area, while the queue still seats the
                // area's informed), which this change must not count either
                let (seats, moved) = seats_over_budget(&mut ops, &rooms);
                pending += seats + moved;
                left.seats |= seats + moved > 0;
            }
            let unseated = unseats(&ops);
            check_area_cost_queued(
                project,
                ops.len() - unseated,
                unseated,
                queued_before,
                sweeping(&p),
            )?;
        }
        Mode::Project if unseated > 0 && only.is_none() => {
            // a move up takes nobody's access: only the other unseats count
            let removals = |ops: &[Value]| {
                let moves = moves_up(ops, &rooms);
                ops.iter()
                    .filter(|o| o["op"] == "unseat" && !moves.contains_key(&move_key(o)))
                    .count()
            };
            if area_cost(0, removals(&ops)) > AREA_BUDGET {
                left.unseats |= leave_to_queue(&mut ops, &p, &w);
            }
            check_area_cost_queued(project, 0, removals(&ops), queued_before, sweeping(&p))?;
        }
        Mode::Project if unseated > 0 => {
            // taking one person's access away is never refused: the unseats at the project's
            // rooms and as many area unseats as fit beside the seats of the order go now, and the
            // repair queue takes the rest off. Where the queue has seats of the project open
            // already (as the order found it: an earlier settle of the same order may have left
            // some), the area unseats get a share of the time only (`QUEUED_UNSEAT_MS`): the
            // 10 s hold for the whole order, while each hook's clock sees its own call only, so
            // several people removed in one order each take their project rooms' seats at once and
            // leave most area seats to the queue
            let share = queued_before.then(|| queued_unseats(area_count));
            let (unseats_left, seats_left) =
                spill_unseats(&mut ops, seated, fixed_seats, &rooms, area_count, share);
            pending += unseats_left + seats_left;
            // a move up left to the queue counts with the seats: nobody keeps access by it
            left.unseats |= unseats_left > 0;
            left.seats |= seats_left > 0;
        }
        Mode::Repair(limit) => {
            // in parts: the changes at the project's rooms first (a few at most), then every
            // unseat at the area rooms that takes access away, then the moves up, then the seats
            // there (`repair_order`); the next call of the repair goes on with the rest, from
            // where this one left (`Scan::finish`). A move up is kept or left whole: the holder
            // keeps the old seat until the call that writes the new one
            repair_order(&mut ops, &rooms);
            let moves = moves_up(&ops, &rooms);
            let budget = limit.budget();
            let mut cost = 0;
            let mut keep = 0;
            for o in &ops {
                let c = if o["op"] == "unseat" {
                    AREA_COST_UNSEAT
                } else {
                    REPAIR_COST_SEAT
                };
                if keep > 0 && cost + c > budget {
                    break;
                }
                cost += c;
                keep += 1;
            }
            let keep = move_boundary(&ops, keep, &moves, true);
            let (left, values) = scan.finish(&ops[keep..], more);
            pending = left;
            ops.truncate(keep);
            if carries(&p, NEEDS_REPAIR) {
                let changed = values
                    .iter()
                    .any(|(k, v)| attr(&p, NEEDS_REPAIR, k).unwrap_or(&Value::Null) != v);
                if changed {
                    ops.push(json!({ "op": "update", "id": project,
                        "types": { NEEDS_REPAIR: Value::Object(values) } }));
                }
            }
        }
        _ => {}
    }
    if let Mode::Repair(_) = mode {
        let seated = ops.iter().filter(|o| o["op"] == "seat").count();
        if !ops.is_empty() {
            sys.order(&Value::Array(ops))?;
        }
        return Ok(Settled { seated, pending });
    }
    // taking access away goes first: the area seats and moves up get the time the unseats kept
    // leave, and the queue seats the rest (`spill_seats`)
    let (seats, moved) = spill_seats(&mut ops, &rooms, area_count);
    pending += seats + moved;
    left.seats |= seats + moved > 0;
    // the seats and unseats left out go to the queue in the same request, under the hold taken
    // above (`repair::queue_op`, with the last of the writes); a write the time cut off may have
    // left either
    let (written, cut) = write_in_time(sys, ops, &rooms, area_count, |cut| {
        let left = if cut { super::repair::Left::BOTH } else { left };
        (left.seats || left.unseats).then(|| super::repair::queue_op(&p, project, left))
    })?;
    pending += cut;
    Ok(Settled {
        seated: written,
        pending,
    })
}

/// What `held_areas` read: the area seats it left unread (`left`), the number of the project's
/// areas (`areas`), and whether the one it read for may gain an area seat (`may_gain`: a party
/// still names it), which it leaves to the repair queue.
#[derive(Default)]
struct HeldRead {
    left: usize,
    areas: Option<usize>,
    may_gain: bool,
}

/// The area unseats of `who` alone, for a change while the repair queue has seats of the project
/// open (`settle_rooms`): read from the seats `who` holds directly (`seats-of`), not from every
/// area room of the project, and only as many area rooms as give the share of unseats such a
/// change takes (`queued_unseats`). The unseats go into `ops` and the rooms read into `w.areas`;
/// any area seat `who` may gain is left to the queue, which seats it. In a project of 110 areas
/// the change so reads `seats-of`, the list of the areas and two to four area rooms instead of
/// every one of them. `seats-of` also names the person's area seats in other projects, which
/// only a lookup of each room tells apart: at most `HELD_LOOKUPS` rooms are looked up, for at
/// most `HELD_READ_MS`, and the rooms not looked up are left to the queue's sweep. A person who
/// sits in many areas of other projects, listed before this project's, so costs up to 24 more
/// reads (about 0.3 s), never hundreds.
fn held_areas(
    sys: &dyn Host,
    project: &str,
    who: &str,
    people: &mut People,
    ops: &mut Vec<Value>,
    w: &mut Wanted,
) -> Result<HeldRead, String> {
    let mut out = HeldRead {
        may_gain: !people.filled.is_empty() || !people.named.is_empty(),
        ..HeldRead::default()
    };
    let held = sys.seats_of(who)?;
    let mut rooms: Vec<String> = vec![];
    let mut seats: BTreeMap<String, usize> = BTreeMap::new();
    for s in held["seats"].as_array().into_iter().flatten() {
        if !s["via"].is_null() || s["kind"].as_str() != Some(KIND_AREA) {
            continue;
        }
        let Some(r) = s["room"].as_str() else {
            continue;
        };
        let n = seats.entry(r.to_string()).or_insert(0);
        if *n == 0 {
            rooms.push(r.to_string());
        }
        *n += 1;
    }
    if rooms.is_empty() {
        return Ok(out);
    }
    let ids: BTreeSet<String> = areas::area_ids(sys, project)?.into_iter().collect();
    out.areas = Some(ids.len());
    let max = queued_unseats(ids.len());
    // `seats-of` names the seats in every project the person is in, and only the area room's
    // `roomArea` tells whose it is (no cheaper mark tells them apart): the lookups are bounded by
    // count and by time, and a room not looked up (also once the share is found) counts as left,
    // for the queue's sweep, which reads this project's areas only; a room found to be another
    // project's does not count
    let started = call_elapsed_ms();
    let mut looked = 0;
    let mut found = 0;
    for r in rooms {
        let out_of_time = started
            .zip(call_elapsed_ms())
            .is_some_and(|(s, now)| now.saturating_sub(s) >= HELD_READ_MS);
        if found >= max || looked >= HELD_LOOKUPS || out_of_time {
            out.left += seats[&r];
            continue;
        }
        looked += 1;
        let Some(area) = one_end(sys, &r, "roomArea")? else {
            continue;
        };
        if !ids.contains(&area) {
            continue;
        }
        let Some(f) = areas::area_row(sys, &area)? else {
            continue;
        };
        let Some(a) = people.area(sys, &f)? else {
            continue;
        };
        let cur = seats_at(sys, &a.0)?;
        let mut mine = vec![];
        area_diff(&mut mine, &a, &cur, Some(who));
        // the unseats, and the seat of a move up with its unseat (`moves_up`): the queue gives
        // every other seat
        let moves = moves_up(&mine, &BTreeSet::from([a.0.as_str()]));
        mine.retain(|o| o["op"] == "unseat" || moves.contains_key(&move_key(o)));
        found += mine.iter().filter(|o| o["op"] == "unseat").count();
        ops.extend(mine);
        w.areas.push(a);
    }
    Ok(out)
}

/// How many of the area rooms `seats-of` names `held_areas` looks up at most (`roomArea`, one read
/// each, to tell this project's rooms from those of the person's other projects): 24.
const HELD_LOOKUPS: usize = 24;
/// How long `held_areas` looks up and reads area rooms at most, from its first lookup: 0.5 s.
const HELD_READ_MS: u64 = 500;

/// Drops the area seats of `ops` (at the rooms `areas`) past what one change of an area takes
/// beside its unseats (`area_cost`, `AREA_BUDGET`), keeping the first. A move up (`moves_up`) weighs a seat and an unseat
/// and goes whole: where its seat is dropped, its unseat is dropped with it. The other unseats
/// count before every seat. Answers how many seats it dropped and how many unseats of moves up.
fn seats_over_budget(ops: &mut Vec<Value>, areas: &BTreeSet<&str>) -> (usize, usize) {
    let at_area = |o: &Value| o["room"].as_str().is_some_and(|r| areas.contains(r));
    let moves = moves_up(ops, areas);
    let in_move = |o: &Value| moves.contains_key(&move_key(o));
    let unseated = ops
        .iter()
        .filter(|o| o["op"] == "unseat" && !in_move(o))
        .count();
    let fixed = ops
        .iter()
        .filter(|o| o["op"] == "seat" && !at_area(o))
        .count();
    let (mut kept, mut kept_moves) = (fixed, 0);
    let before = ops.len();
    ops.retain(|o| {
        if o["op"] != "seat" || !at_area(o) {
            return true;
        }
        let m = usize::from(in_move(o));
        if area_cost(kept + 1, unseated + kept_moves + m) > AREA_BUDGET {
            return false;
        }
        kept += 1;
        kept_moves += m;
        true
    });
    let seats = before - ops.len();
    let (moved, more) = keep_moves_whole(ops, &moves);
    (seats + more, moved)
}

/// How many seat changes `write_in_time` writes in one order within a call: it reads the clock
/// between the chunks (about 1 s of unseats, 0.3 s of seats).
const WRITE_CHUNK: usize = 10;

/// Writes the seat changes `ops` of a settle that is no repair, and answers how many seats it
/// wrote and how many changes it left out. They go in the order of `write_order`: every change at
/// the project's rooms (a few at most, whatever the time), then the unseats at the area rooms
/// `areas` that take access away, then the moves up (each holder's unseat and seat in the same chunk, so that a
/// cut leaves a move whole to the queue), then the seats there; `mark(cut)` gives the operation that goes with the last write, if any (the
/// queue's mark: with `cut`, the time cut changes off). Without a clock (outside a call) all in
/// one order. In a call, in chunks of `WRITE_CHUNK`: before each further chunk it reads the clock
/// and writes the chunk only where it still ends before `ORDER_SEAT_TIME_MS`, by the time the
/// chunks so far took per change, at least the estimate (`SEAT_MS`, `unseat_ms` at the project's
/// `area_count` area rooms). So the bound
/// holds where the kernel takes longer than the estimates (load, the pending state of an explicit
/// transaction), and what is left goes to the queue.
fn write_in_time(
    sys: &dyn Host,
    ops: Vec<Value>,
    areas: &BTreeSet<&str>,
    area_count: usize,
    mark: impl Fn(bool) -> Option<Value>,
) -> Result<(usize, usize), String> {
    let at_area = |o: &Value| o["room"].as_str().is_some_and(|r| areas.contains(r));
    let is_unseat = |o: &Value| o["op"] == "unseat";
    let mut sorted = ops;
    write_order(&mut sorted, areas);
    let fixed = sorted.iter().filter(|o| !at_area(o)).count();
    let moves = moves_up(&sorted, areas);
    let seats_in = |ops: &[Value]| ops.iter().filter(|o| o["op"] == "seat").count();
    let Some(start) = call_elapsed_ms() else {
        let seated = seats_in(&sorted);
        if let Some(m) = mark(false) {
            sorted.push(m);
        }
        if !sorted.is_empty() {
            sys.order(&Value::Array(sorted))?;
        }
        return Ok((seated, 0));
    };
    let estimate = |o: &Value| {
        if is_unseat(o) {
            unseat_ms(area_count)
        } else {
            SEAT_MS
        }
    };
    let mut i = 0;
    let mut cut = false;
    while i < sorted.len() {
        let end = if i == 0 {
            (fixed + WRITE_CHUNK).min(sorted.len())
        } else {
            (i + WRITE_CHUNK).min(sorted.len())
        };
        // a move up goes whole into one chunk
        let end = move_boundary(&sorted, end, &moves, false);
        if i > 0 {
            let now = call_elapsed_ms().unwrap_or(start);
            let chunk = &sorted[i..end];
            let guessed: u64 = chunk.iter().map(estimate).sum();
            let taken = now.saturating_sub(start) * chunk.len() as u64 / i as u64;
            // area seats only until `ORDER_SEAT_ADD_MS`, unseats until `ORDER_SEAT_TIME_MS`
            let bound = if chunk.iter().any(is_unseat) {
                ORDER_SEAT_TIME_MS
            } else {
                ORDER_SEAT_ADD_MS
            };
            if now + guessed.max(taken) > bound {
                cut = true;
                break;
            }
        }
        let mut part = sorted[i..end].to_vec();
        if end == sorted.len()
            && let Some(m) = mark(false)
        {
            part.push(m);
        }
        sys.order(&Value::Array(part))?;
        #[cfg(test)]
        if let Some(ms) = WRITE_MS_PER_OP.with(std::cell::Cell::get) {
            CALL_ELAPSED_MS.with(|c| c.set(c.get().map(|t| t + ms * (end - i) as u64)));
        }
        i = end;
    }
    let left = sorted.len() - i;
    // the mark goes alone where the time cut changes off, or where there was nothing to write
    if (cut || sorted.is_empty())
        && let Some(m) = mark(cut)
    {
        sys.order(&json!([m]))?;
    }
    Ok((seats_in(&sorted[..i]), left))
}

/// The operations that bring the seats of one area room in step (`a`, as `People::area` answers
/// it) from `cur`; with `only`, for that holder alone. An area `removeArea` takes apart seats
/// nobody new: whoever still sits keeps the seat while the data justifies it, and the parts take
/// off the rest.
fn area_diff(
    ops: &mut Vec<Value>,
    a: &AreaSeats,
    cur: &BTreeMap<String, Vec<String>>,
    only: Option<&str>,
) {
    let (r, manager, informed, editors, removing) = a;
    let none: Vec<String> = vec![];
    let still = |seat: &str, want: &BTreeSet<String>| -> BTreeSet<String> {
        if !*removing {
            return want.clone();
        }
        let had = cur.get(seat).unwrap_or(&none);
        want.iter().filter(|h| had.contains(h)).cloned().collect()
    };
    let (informed, editors) = (
        &still(SEAT_INFORMED, informed),
        &still(SEAT_EDITORS, editors),
    );
    for (seat, want) in [
        (SEAT_MANAGER, manager),
        (SEAT_INFORMED, informed),
        (SEAT_EDITORS, editors),
    ] {
        diff(ops, r, seat, cur.get(seat).unwrap_or(&none), want, only);
    }
}

/// What the seat changes `ops` weigh in a call of the repair (`RepairLimit`), as
/// `(unseats, seats)`: an unseat as in `area_cost`, a seat `REPAIR_COST_SEAT`, without the rest of
/// the order, whose reads the call's time counts.
fn repair_costs(ops: &[Value]) -> (usize, usize) {
    let unseats = ops.iter().filter(|o| o["op"] == "unseat").count();
    (
        unseats * AREA_COST_UNSEAT,
        (ops.len() - unseats) * REPAIR_COST_SEAT,
    )
}

/// One holder at one area room: `(room, holder)`.
type Move = (String, String);

/// The rank of a seat of an area room by the access it gives there: `informed` reads, `editors`
/// reads and writes, `manager` does all an editor does and manages the area.
fn area_rank(seat: &str) -> u8 {
    match seat {
        SEAT_INFORMED => 1,
        SEAT_EDITORS => 2,
        SEAT_MANAGER => 3,
        _ => 0,
    }
}

fn move_key(o: &Value) -> Move {
    (
        o["room"].as_str().unwrap_or("").to_string(),
        o["holder"].as_str().unwrap_or("").to_string(),
    )
}

/// The moves up among the seat changes `ops` at the area rooms `areas`, each with the number of
/// changes it takes: a holder who leaves a seat of an area room for one of wider access in the
/// same room (`informed` to `editors`, either to `manager`). Such an unseat takes no access away,
/// so its unseat and its seat are one change: written together in one order, or left to the
/// repair queue together (`keep_moves_whole`), never the unseat alone, so that the holder never
/// sits on no seat of the room meanwhile. They do not count as unseats against `UNSEAT_MAX` and
/// `AREA_BUDGET` (a promotion of 40 people in an area takes nobody's access), only as the time
/// and weight they take. A move down (`editors` to `informed`, `manager` to either) takes access
/// away: its unseat goes first, as any unseat, and its seat may wait for the queue.
fn moves_up(ops: &[Value], areas: &BTreeSet<&str>) -> BTreeMap<Move, usize> {
    // per holder and room: the lowest seat left, the highest seat taken, the changes
    let mut found: BTreeMap<Move, (u8, u8, usize)> = BTreeMap::new();
    for o in ops {
        if !o["room"].as_str().is_some_and(|r| areas.contains(r)) {
            continue;
        }
        let rank = area_rank(o["seat"].as_str().unwrap_or(""));
        let e = found.entry(move_key(o)).or_insert((u8::MAX, 0, 0));
        if o["op"] == "unseat" {
            e.0 = e.0.min(rank);
        } else {
            e.1 = e.1.max(rank);
        }
        e.2 += 1;
    }
    found
        .into_iter()
        .filter(|(_, (left, taken, _))| *left != u8::MAX && taken > left)
        .map(|(k, (_, _, n))| (k, n))
        .collect()
}

/// Drops from `ops` what is left of a move up (`moves`, as `moves_up` found them before `ops` was
/// cut) that lost one of its changes, so that the move goes to the repair queue as a whole.
/// Answers how many unseats and how many seats it dropped.
fn keep_moves_whole(ops: &mut Vec<Value>, moves: &BTreeMap<Move, usize>) -> (usize, usize) {
    if moves.is_empty() {
        return (0, 0);
    }
    let mut left: BTreeMap<Move, usize> = BTreeMap::new();
    for o in ops.iter() {
        let k = move_key(o);
        if moves.contains_key(&k) {
            *left.entry(k).or_insert(0) += 1;
        }
    }
    let broken: BTreeSet<Move> = left
        .into_iter()
        .filter(|(k, n)| *n < moves[k])
        .map(|(k, _)| k)
        .collect();
    let (mut unseats, mut seats) = (0, 0);
    ops.retain(|o| {
        if !broken.contains(&move_key(o)) {
            return true;
        }
        if o["op"] == "unseat" {
            unseats += 1;
        } else {
            seats += 1;
        }
        false
    });
    (unseats, seats)
}

/// Puts seat changes into the order they are written in: every change at a room other than the
/// area rooms `areas` (the project's rooms, a few at most) as found, then the unseats at the area
/// rooms that take access away, then the moves up (`moves_up`), each holder's unseat right before
/// its seat, then the other seats there. Taking access away goes first: seats left to later calls
/// only delay someone's access, unseats left would let someone keep access the project took away;
/// a move up is written whole or left whole (`move_boundary`).
fn write_order(ops: &mut [Value], areas: &BTreeSet<&str>) {
    let moves = moves_up(ops, areas);
    let rank = |o: &Value| {
        if !o["room"].as_str().is_some_and(|r| areas.contains(r)) {
            0
        } else if moves.contains_key(&move_key(o)) {
            2
        } else if o["op"] == "unseat" {
            1
        } else {
            3
        }
    };
    ops.sort_by(|a, b| {
        let (ra, rb) = (rank(a), rank(b));
        ra.cmp(&rb).then_with(|| {
            if ra == 2 {
                (move_key(a), a["op"] != "unseat").cmp(&(move_key(b), b["op"] != "unseat"))
            } else {
                std::cmp::Ordering::Equal
            }
        })
    });
}

/// `end`, a place to cut the changes `ops` (in the order of `write_order`), moved so that it does
/// not split a move up (`moves`): past the move it falls into, or with `back` before it (past it
/// where that would leave nothing before the cut).
fn move_boundary(ops: &[Value], end: usize, moves: &BTreeMap<Move, usize>, back: bool) -> usize {
    if end == 0 || end >= ops.len() {
        return end;
    }
    let k = move_key(&ops[end]);
    if !moves.contains_key(&k) || move_key(&ops[end - 1]) != k {
        return end;
    }
    let mut start = end - 1;
    while start > 0 && move_key(&ops[start - 1]) == k {
        start -= 1;
    }
    if back && start > 0 {
        return start;
    }
    let mut stop = end;
    while stop < ops.len() && move_key(&ops[stop]) == k {
        stop += 1;
    }
    stop
}

/// Puts the seat changes `ops` of a call of the repair into the order it writes them in
/// (`write_order`): the changes at the project's rooms, the unseats at the area rooms, the moves
/// up, the seats there.
fn repair_order(ops: &mut [Value], areas: &BTreeSet<&str>) {
    write_order(ops, areas);
}

/// While the repair queue still has seats of the project to settle (`repair::seats_queued`): drops
/// from `ops` the unseats of holders whom no party of the project seats anywhere any more (`w`),
/// such as someone removed from more area rooms than one change unseats. The queue takes those
/// off, so that a change made meanwhile counts its own seats only. Answers whether it dropped
/// any: then the same order writes the project's `NeedsRepair` (`repair::queue_op`), under the
/// hold `settle_rooms` took before it read the project.
fn leave_to_queue(ops: &mut Vec<Value>, p: &Value, w: &Wanted) -> bool {
    if !super::repair::seats_queued(p) {
        return false;
    }
    let before = ops.len();
    let seated_somewhere = |h: &str| {
        w.manager.contains(h)
            || w.members.contains(h)
            || w.areas
                .iter()
                .any(|a| a.1.contains(h) || a.2.contains(h) || a.3.contains(h))
    };
    ops.retain(|o| o["op"] != "unseat" || o["holder"].as_str().is_some_and(seated_somewhere));
    ops.len() < before
}

/// What the kernel takes for one change of an area or of an area's entry, in statements weighed by
/// their time, fitted to the measurements on the kernel of the seats (`pg_stat_statements`):
///
/// | change | seated | unseated | measured | estimate |
/// |---|---|---|---|---|
/// | area, no party | 1 | 0 | 755 | 835 |
/// | area, 40 parties | 41 | 0 | 4 132 | 4 235 |
/// | entry member write, 40 parties | 40 | 0 | 4 321 | 4 150 |
/// | area and entry in one order, 60 parties (two changes) | 61 + 60 | 0 | 10 888 | 11 785 |
/// | area, 131 parties | 132 | 0 | 11 610 | 11 970 |
/// | area of an archived project, 55 parties, 1st and 7th area | 56 | 0 | 7 263, 9 174 | 7 530, 9 450 |
/// | area of an archived project, 66 parties, 1st and 12th area | 66 | 0 | 8 495, 12 443 | 8 380, 11 900 |
/// | entry member write removed, 20 / 60 / 99 parties | 0 | 20 / 60 / 99 | 1.81 / 4.92 / 7.94 s | 3 950 / 10 350 / 16 590 |
///
/// - the rest of the order (the hooks, reading the parties, the areas and the seats): 750;
/// - one person seated at a room (the kernel's membership in the seat group, with its checks): 85.
///   The module puts all of them into one order already; their cost is the kernel's;
/// - one person unseated: 160. Unseating took about 95 statements, but about 78 ms each against
///   26 ms for seating (79 statements): most of its time lies outside PostgreSQL, so the weight
///   follows the time, not the statements. An entry for 131 people removed at once took 11 499
///   statements and ran into the kernel's limit of 10 seconds (99 people: 7.94 s, 60: 4.92 s, 20:
///   1.81 s, at little load).
///
/// The rows of an archived project were measured with the block of 0.8, which a completed project
/// no longer carries: its rooms are protected and take no seat changes at all.
const AREA_COST_BASE: usize = 750;
const AREA_COST_SEAT: usize = 85;
const AREA_COST_UNSEAT: usize = 160;
/// Most the estimate of one change may reach: 12 000. The
/// module no longer reads persons by type for the area's seats (`peek` reads the object alone),
/// and the kernel image of 0.13.0-beta.5 took about 0.30 ms per statement for seating: 107
/// parties (108 seat changes, 9 614 statements) in 2.9 s, areas of an archived project of 66
/// people in 2.4 to 2.9 s, the estimate 3 % (an area alone) to 19 % (an area of an archived
/// project) above the measurement. The budget allows 132 people seated at once (131 parties and
/// the manager; about 3.6 s by that rate), 70 unseated at once (11 950; about 5.7 s at 78 ms
/// each).
pub(crate) const AREA_BUDGET: usize = 12_000;

/// The estimate of one change that seats `seated` and unseats `unseated` people.
fn area_cost(seated: usize, unseated: usize) -> usize {
    AREA_COST_BASE + seated * AREA_COST_SEAT + unseated * AREA_COST_UNSEAT
}

/// Refuses a change of the seats with `projects.too_large`, before any seat is written, where its
/// estimate passes the budget of one change (`AREA_BUDGET`): it would run near or past the
/// kernel's limit for one call. The order is refused as a whole; one that creates an area and its
/// entries together makes two such changes, each checked on its own. A change of an area or an
/// entry counts every seat it changes; any other change (a party, a lead, a hand-over) counts the
/// people it unseats only, as seating in the project's rooms is cheap and a new project seats all
/// its people at once.
#[cfg(test)]
pub(crate) fn check_area_cost(project: &str, seated: usize, unseated: usize) -> Result<(), String> {
    check_area_cost_queued(project, seated, unseated, false, false)
}

/// As `check_area_cost`, naming in the refusal whether the repair queue has seats of the project
/// open (`queued`, `params.queued: true`). A change of an area or of an entry leaves seats past the
/// budget to the queue, so only its unseats can pass it (people who lose a seat in the area: who
/// loses access there, and, since a seat is a role, everyone whose role moves from write to read
/// there; a move from read to write takes nobody's access and counts as a seat and its weight,
/// `moves_up`). Whether waiting helps depends on those unseats: where the queue is sweeping the
/// project for unseats (`sweeping`, `params.sweeping: true`: a change left unseats to it,
/// `Cursor`), some of the unseats counted may be ones the queue is about to write (someone whose
/// role went from write to read in a large project still sits among the editors of the areas the
/// sweep has not reached), so the refusal says to wait for it; without a sweep the unseats are the
/// change's own, and waiting does not help.
pub(crate) fn check_area_cost_queued(
    project: &str,
    seated: usize,
    unseated: usize,
    queued: bool,
    sweeping: bool,
) -> Result<(), String> {
    let cost = area_cost(seated, unseated);
    if cost <= AREA_BUDGET {
        return Ok(());
    }
    let mut params = json!({
        "project": project,
        "seats": seated + unseated,
        "unseats": unseated,
        "cost": cost,
        "max": AREA_BUDGET,
    });
    if queued {
        params["queued"] = json!(true);
    }
    let queue = if queued && sweeping {
        params["sweeping"] = json!(true);
        "while the repair queue still takes unseats off this project (NeedsRepair with unseatsLeft; params.sweeping), some of the unseats counted may be ones it is about to write: wait a few minutes until it is through (unseatsLeft gone) and try again"
    } else if queued {
        "the repair queue has seats of this project open (NeedsRepair, seats left for the queue; params.queued), but the unseats counted are this change's own: waiting for the queue does not help"
    } else {
        ""
    };
    let mut hint = "give or take the access through fewer roles or fewer people at once (at most about 70 people lose a seat in one order; a role whose access in an area goes from write to read unseats each of its people there once, while one that goes from read to write unseats nobody for this bound, and seats and moves past the budget go to the repair queue): change the parties of the role in smaller orders, or split the project; to remove an area, call removeArea, which takes its seats off in parts".to_string();
    if !queue.is_empty() {
        hint.push_str("; ");
        hint.push_str(queue);
    }
    Err(error(
        "projects.too_large",
        "the change seats or unseats too many people to do it in one order",
        params,
        &hint,
    ))
}

/// Whether the repair queue is sweeping the project viewed as `p` for unseats (`Cursor`:
/// `unseatsLeft` set).
fn sweeping(p: &Value) -> bool {
    attr(p, NEEDS_REPAIR, "unseatsLeft")
        .and_then(Value::as_u64)
        .is_some_and(|n| n > 0)
}

/// Most people one change unseats within `AREA_BUDGET`: 70 (750 + 70 x 160 = 11 950).
pub(crate) const UNSEAT_MAX: usize = (AREA_BUDGET - AREA_COST_BASE) / AREA_COST_UNSEAT;

/// Drops area unseats of `ops` that do not fit into one change beside its `seated` seats and the
/// unseats kept before them (`area_cost`, `AREA_BUDGET`; at most `UNSEAT_MAX`), that would run
/// past `ORDER_SEAT_TIME_MS` of the call beside the `seated_first` seats that go before them (the
/// seats at the project's rooms; `unseats_in_time`, with the time one unseat takes in a project
/// of `area_count` area rooms: the project's, also where only some of them were read), or that
/// pass `share` area unseats where given (`queued_unseats`), keeping the order of the rest: every
/// seat, every unseat at a room other than the area rooms `areas` (the project's rooms, a few at
/// most: they go even where the time is up), and the first area unseats. The unseat of a move up
/// (`moves_up`) counts for the time and the share, not for `UNSEAT_MAX` and the weights: it takes
/// nobody's access. The seat of a holder at an area room whose unseat there it dropped goes to the
/// queue with it (a move up goes whole; a move down leaves the holder on the old seat until the
/// queue moves it, instead of sitting on both). Answers how many unseats that take access away it
/// dropped, and how many other changes (seats, and unseats of moves up).
fn spill_unseats(
    ops: &mut Vec<Value>,
    seated: usize,
    seated_first: usize,
    areas: &BTreeSet<&str>,
    area_count: usize,
    share: Option<usize>,
) -> (usize, usize) {
    let at_area = |o: &Value| o["room"].as_str().is_some_and(|r| areas.contains(r));
    let moves = moves_up(ops, areas);
    let in_move = |o: &Value| moves.contains_key(&move_key(o));
    // the unseats at the project's rooms always go now; the area unseats as long as they end
    // before `ORDER_SEAT_TIME_MS` of the call (its reads included), after the seats at the
    // project's rooms only: the area seats get the time the unseats leave (`spill_seats`)
    let fixed = ops
        .iter()
        .filter(|o| o["op"] == "unseat" && !at_area(o))
        .count();
    let timed = unseats_in_time(area_count, seated_first, fixed)
        .unwrap_or(usize::MAX)
        .min(share.unwrap_or(usize::MAX));
    let mut kept = 0;
    let mut kept_areas = 0;
    let mut removals = 0;
    let mut moved_up = 0;
    let before = ops.len();
    let mut moved: BTreeSet<Move> = BTreeSet::new();
    ops.retain(|o| {
        if o["op"] != "unseat" {
            return true;
        }
        if !at_area(o) {
            kept += 1;
            return true;
        }
        let up = in_move(o);
        let over = !up && (kept + 1 > UNSEAT_MAX || area_cost(seated, kept + 1) > AREA_BUDGET);
        if over || kept_areas >= timed {
            if up {
                moved_up += 1;
            } else {
                removals += 1;
            }
            moved.insert(move_key(o));
            return false;
        }
        if !up {
            kept += 1;
        }
        kept_areas += 1;
        true
    });
    debug_assert_eq!(before - ops.len(), removals + moved_up);
    let before = ops.len();
    if !moved.is_empty() {
        ops.retain(|o| o["op"] != "seat" || !at_area(o) || !moved.contains(&move_key(o)));
    }
    (removals, moved_up + before - ops.len())
}

/// Drops the area seats of `ops` that would end past `ORDER_SEAT_ADD_MS` of the call (at
/// `SEAT_MS` a seating, `unseat_ms` an unseating, the time the call used so far included) after
/// everything that goes before them: every unseat `ops` keeps that takes
/// access away and every seat at a room other than the area rooms `areas` (the project's rooms, a
/// few at most). A move up (`moves_up`) takes the time of its unseat and its seat, and where it
/// does not fit, its unseat is dropped with its seat: the holder keeps the old seat until the
/// queue moves it. A settle bounds its own seats only: one after it in the same order reads its
/// own clock. Taking access away goes first; seating someone in an area room may wait for the
/// repair queue, which the caller marks for the seats dropped. Answers how many seats it dropped
/// and how many unseats of moves up; none where no clock runs.
fn spill_seats(ops: &mut Vec<Value>, areas: &BTreeSet<&str>, area_count: usize) -> (usize, usize) {
    let at_area = |o: &Value| o["room"].as_str().is_some_and(|r| areas.contains(r));
    let moves = moves_up(ops, areas);
    let in_move = |o: &Value| moves.contains_key(&move_key(o));
    let unseated = ops
        .iter()
        .filter(|o| o["op"] == "unseat" && !in_move(o))
        .count();
    let fixed = ops
        .iter()
        .filter(|o| o["op"] == "seat" && !at_area(o))
        .count();
    let Some(used) = call_elapsed_ms() else {
        return (0, 0);
    };
    let mut planned = used + fixed as u64 * SEAT_MS + unseated as u64 * unseat_ms(area_count);
    let before = ops.len();
    ops.retain(|o| {
        if o["op"] != "seat" || !at_area(o) {
            return true;
        }
        let ms = if in_move(o) {
            SEAT_MS + unseat_ms(area_count)
        } else {
            SEAT_MS
        };
        if planned + ms > ORDER_SEAT_ADD_MS {
            return false;
        }
        planned += ms;
        true
    });
    let seats = before - ops.len();
    let (moved, more) = keep_moves_whole(ops, &moves);
    (seats + more, moved)
}

/// Holds the live project `project` (`repair::lock_project`); `false`, holding nothing, where it
/// is gone or no project. The hold needs write on one of the project's types: one the module's
/// account may not write (out of reach, its room hangs outside `projects`) is not held, as
/// `repairAccess` does not hold it, and the change goes on without the hold. A refused hold would
/// abort the whole change (a failed order aborts the order whatever the code answers), so the
/// project is read first as well: a hold of a deleted one answers `object.not_found`.
fn hold_live(sys: &dyn Host, project: &str) -> Result<bool, String> {
    if !bare(sys, project)?.is_some_and(|v| carries(&v, PROJECT)) {
        return Ok(false);
    }
    if sys.may(project, &format!("write@{PROJECT}"))? {
        super::repair::lock_project(sys, project)?;
    }
    Ok(true)
}

/// Gives the seats of area `area`'s room back after `removeArea` took some off in parts and its
/// mark was taken back (`removeArea` with `cancel`): seats and unseats there as a settle of the
/// areas would, as many as one change takes (`AREA_BUDGET`: 132 seats at most) and as end before
/// `ORDER_SEAT_TIME_MS` of the call (`in_time`), and answers
/// `(changed, pending)`. With seats pending it puts the project into the repair queue in the same
/// order (`repair::queue_op`), whose next run gives back the rest; a further `cancel` call gives
/// back the next ones at once. Nothing at a closed project or an area without a room.
pub(crate) fn reseat_area(
    sys: &dyn Host,
    project: &str,
    area: &str,
) -> Result<(usize, usize), String> {
    if !hold_live(sys, project)? {
        return Ok((0, 0));
    }
    let Some(p) = project_view(sys, project)? else {
        return Ok((0, 0));
    };
    if state::closed(&p) {
        return Ok((0, 0));
    }
    let Some(room) = get_live(sys, area)?.and_then(|v| one_ref(&v, "room")) else {
        return Ok((0, 0));
    };
    let w = wanted(sys, project, None)?;
    let Some((_, manager, informed, editors, _)) = w.areas.iter().find(|a| a.0 == room) else {
        return Ok((0, 0));
    };
    let cur = seats_at(sys, &room)?;
    let none: Vec<String> = vec![];
    let mut all = vec![];
    for (seat, want) in [
        (SEAT_MANAGER, manager),
        (SEAT_INFORMED, informed),
        (SEAT_EDITORS, editors),
    ] {
        diff(
            &mut all,
            &room,
            seat,
            cur.get(seat).unwrap_or(&none),
            want,
            None,
        );
    }
    // taking access away first: the unseats of holders whose seat the area no longer justifies go
    // before the seats given back, so that a part left to the queue only delays access; a move
    // up goes whole or with the queue (`moves_up`). A deactivated account gets no seat back
    let here = BTreeSet::from([room.as_str()]);
    skip_inactive(&mut all, &w.inactive, &here);
    write_order(&mut all, &here);
    let moves = moves_up(&all, &here);
    let (mut seated, mut unseated) = (0, 0);
    let mut keep = 0;
    for o in &all {
        let (s, u) = if o["op"] == "unseat" {
            (seated, unseated + 1)
        } else {
            (seated + 1, unseated)
        };
        if area_cost(s, u) > AREA_BUDGET || !in_time(w.areas.len(), s, u) {
            break;
        }
        (seated, unseated) = (s, u);
        keep += 1;
    }
    // a cut inside a move up goes before it: the move goes whole with the queue
    if keep > 0 && keep < all.len() {
        let back = move_boundary(&all, keep, &moves, true);
        if back < keep {
            keep = back;
        } else if back > keep {
            keep = 0;
        }
    }
    let mut ops: Vec<Value> = all[..keep].to_vec();
    seated = ops.iter().filter(|o| o["op"] == "seat").count();
    unseated = ops.len() - seated;
    let pending = all.len() - ops.len();
    if pending > 0 {
        ops.push(super::repair::queue_op(
            &p,
            project,
            super::repair::Left::BOTH,
        ));
    }
    if !ops.is_empty() {
        sys.order(&Value::Array(ops))?;
    }
    Ok((seated + unseated, pending))
}

/// What the kernel takes, in statements, for `removeArea`: one order that deletes the area with
/// its room, which ends every seat of the room, fitted to the measurements on the kernel image of
/// 0.13.0-beta.5 (`pg_stat_statements`; parties counting the manager's):
///
/// | area | parties | seats | items | named | measured | estimate |
/// |---|---|---|---|---|---|---|
/// | no entry, 10 members | 11 | 11 | 0 | 0 | 1 180 | 1 324 (+12 %) |
/// | no entry, 20 members | 21 | 21 | 0 | 0 | 1 563 | 1 664 (+6 %) |
/// | no entry, 60 members | 61 | 61 | 0 | 0 | 2 762 | 3 024 (+9 %) |
/// | no entry, 99 members | 100 | 100 | 0 | 0 | 3 938 | 4 350 (+10 %) |
/// | no entry, 131 members | 132 | 132 | 0 | 0 | 4 889, 4 936 | 5 438 (+10 to 11 %) |
/// | entry member write, 99 members | 100 | 199 | 0 | 0 | 6 853 | 7 518 (+10 %) |
/// | 50 documents moved, 10 members | 11 | 11 | 50 | 0 | 5 495 | 5 824 (+6 %) |
/// | 10 parties named for the area, 10 members | 21 | 21 | 0 | 10 | 5 323 | 5 664 (+6 %) |
///
/// - the rest of the order (the hooks, the checks, reading the room's content): 950;
/// - each party of the project, read once for the right to assign roles and for the parties named for
///   the area: 2 (barely measurable apart from the seats);
/// - each seat of the room the kernel ends (a membership of a seat's group): 32 (fitted 29.5);
/// - each item that moves to "General" or leaves the area, and each folder that loses the area as
///   its default: 90 (measured 86 per document moved);
/// - each party named for the area, emptied and deleted besides its seat: 400 (measured about 380
///   besides its party and its seat).
///
/// The estimate lies 6 to 12 % above every measurement. Ending a seat with its room took about
/// 23 to 30 ms, a third of what unseating one takes (`AREA_COST_UNSEAT`), so removing an area
/// is the cheap way to end its seats, and its parts unseat no more than the delete needs.
const REMOVE_AREA_COST_BASE: usize = 950;
const REMOVE_AREA_COST_PARTY: usize = 2;
const REMOVE_AREA_COST_SEAT: usize = 32;
const REMOVE_AREA_COST_ITEM: usize = 90;
const REMOVE_AREA_COST_NAMED: usize = 400;
/// Most statements the estimate of `removeArea` may reach: 4 800. The removals took 0.46 to
/// 0.87 ms per statement at little load on a host of several cores (the most where seats end: 132
/// seats, 4 889 statements in 4.24 s), and the delete of a removal in parts 5.64 s for 5 465
/// statements on a host of two cores (about 1.03 ms each; 1.24 s on a faster host). At about
/// 0.95 ms an accepted removal, at most about 4 700 statements measured (the estimate lies 6 to
/// 12 % above), runs at most about 4.5 s (the last call of a removal in parts, 4 404 statements:
/// 3.92 s and 4.52 s on a host of two cores; its parts 2.7 to 4.15 s), near the 3.5 s every
/// other seat change of a caller
/// keeps to (`ORDER_SEAT_TIME_MS`), so that a wait of up to about 3 s for a run of the repair
/// queue before the hooks still leaves it within the kernel's limit of 10 seconds for one call.
/// In one order it removes an area for up to 113 parties (the manager's included; 4 792), with or
/// without a write entry, since each holds one seat of the room (in earlier 0.8.0 pre-release
/// builds an editor held two, and an area whose entry gave all of them write went for up to 58), and in a project
/// of 11 parties an area with 38 items to move (4 744) or with 8
/// parties named for it (4 796). A larger area goes in parts that take seats off first
/// (`seats_over`, against the same budget) until the delete fits.
pub(crate) const REMOVE_AREA_BUDGET: usize = 4_800;
/// Most holders one call of `removeArea` unseats while it takes a large area's seats off in parts:
/// 60, about 4.7 s at 78 ms each besides the reads of the call (a refusal of `removeArea` at 132
/// parties read 1 162 statements in 0.46 to 0.65 s), so a part stays at about 5.3 s at little
/// load; by the weights of an area change, 750 + 60 x 160 = 10 350 within `AREA_BUDGET`.
pub(crate) const REMOVE_AREA_PART: usize = 60;

/// The work of `removeArea` besides its base (`check_remove_area_cost`).
#[derive(Clone, Copy, Default)]
pub(crate) struct RemoveAreaCost {
    /// the parties of the project, those named for an area included
    pub parties: usize,
    /// the seats of the area room (each holder of each seat)
    pub seats: usize,
    /// the items that move to "General" or leave the area, and the folders that lose it
    pub items: usize,
    /// the parties named for the area, deleted with it
    pub named: usize,
}

impl RemoveAreaCost {
    /// The estimate of removing the area in one order.
    pub(crate) fn cost(&self) -> usize {
        REMOVE_AREA_COST_BASE
            + self.parties * REMOVE_AREA_COST_PARTY
            + self.seats * REMOVE_AREA_COST_SEAT
            + self.items * REMOVE_AREA_COST_ITEM
            + self.named * REMOVE_AREA_COST_NAMED
    }

    /// How many seats must end before the removal fits into one order: 0 where it fits, `None`
    /// where it would not fit even with no seat but `kept` (the seats no part takes off: the
    /// manager's), as content and named parties are too many.
    pub(crate) fn seats_over(&self, kept: usize) -> Option<usize> {
        let cost = self.cost();
        if cost <= REMOVE_AREA_BUDGET {
            return Some(0);
        }
        let floor = cost - (self.seats - kept.min(self.seats)) * REMOVE_AREA_COST_SEAT;
        if floor > REMOVE_AREA_BUDGET {
            return None;
        }
        Some((cost - REMOVE_AREA_BUDGET).div_ceil(REMOVE_AREA_COST_SEAT))
    }
}

/// Refuses `removeArea` with `projects.too_large`, before anything is written, where its estimate
/// passes `REMOVE_AREA_BUDGET` for a reason no part takes away: content to move and parties
/// named for the area that are too many even with the room's seats gone. Seats alone are no
/// reason: `removeArea` takes them off in parts (`REMOVE_AREA_PART` per call) until the rest fits.
pub(crate) fn check_remove_area_cost(
    area: &str,
    project: &str,
    work: &RemoveAreaCost,
    kept: usize,
) -> Result<(), String> {
    if work.seats_over(kept).is_some() {
        return Ok(());
    }
    Err(error(
        "projects.too_large",
        "the area holds too much content, or too many parties are named for it, to remove it in one order",
        json!({
            "id": area,
            "project": project,
            "parties": work.parties,
            "seats": work.seats,
            "items": work.items,
            "named": work.named,
            "cost": work.cost(),
            "max": REMOVE_AREA_BUDGET,
        }),
        "move its content out in smaller orders (fileItem, or move it yourself) and unname its parties a few at a time first; then call removeArea again: it takes the area's seats off in parts where they are many",
    ))
}

/// Brings the step's read room and the project's `participants` in step with the step's lead:
/// the read room's `informed` are the holders of `lead`, and each of them sits on `participants`
/// of the step's project. A holder who leaves is settled by `settle_project` (it may still sit for
/// another reason). Nothing at a closed project or one without rooms.
pub(crate) fn settle_step(sys: &dyn Host, step: &str) -> Result<(), String> {
    let Some(s) = get_live(sys, step)? else {
        return Ok(());
    };
    let (Some(project), Some(room)) = (one_ref(&s, "stepProject"), one_ref(&s, "room")) else {
        return Ok(());
    };
    let Some(p) = project_view(sys, &project)? else {
        return Ok(());
    };
    if state::closed(&p) {
        return Ok(());
    }
    let leads: BTreeSet<String> = holders(sys, &room, SEAT_LEAD)?.into_iter().collect();
    let mut ops = vec![];
    if let Some(read) = one_ref(&s, "attachedRoom") {
        let cur = holders(sys, &read, SEAT_INFORMED)?;
        diff(&mut ops, &read, SEAT_INFORMED, &cur, &leads, None);
    }
    if let Some(project_room) = one_ref(&p, "room") {
        let cur = holders(sys, &project_room, SEAT_PARTICIPANTS)?;
        for l in &leads {
            if !cur.contains(l) {
                ops.push(seat_op(&project_room, SEAT_PARTICIPANTS, l));
            }
        }
    }
    // a lead whose account is deactivated keeps the seats it holds and gets no new one
    let mut inactive = BTreeSet::new();
    for l in &leads {
        if ops
            .iter()
            .any(|o| o["op"] == "seat" && o["holder"] == l.as_str())
            && bare(sys, l)?.is_some_and(|v| deactivated(&v))
        {
            inactive.insert(l.clone());
        }
    }
    skip_inactive(&mut ops, &inactive, &BTreeSet::new());
    if !ops.is_empty() {
        sys.order(&Value::Array(ops))?;
    }
    Ok(())
}

/// The operations that make `lead` (or nobody) the one holder of the step's seat `lead`.
pub(crate) fn lead_ops(
    sys: &dyn Host,
    room: &str,
    lead: Option<&str>,
) -> Result<(Vec<Value>, Vec<String>), String> {
    let cur = holders(sys, room, SEAT_LEAD)?;
    let mut ops = vec![];
    let mut gone = vec![];
    for h in &cur {
        if Some(h.as_str()) != lead && !gone.contains(h) {
            ops.push(unseat_op(room, SEAT_LEAD, h));
            gone.push(h.clone());
        }
    }
    if let Some(l) = lead
        && !cur.iter().any(|h| h == l)
    {
        ops.push(seat_op(room, SEAT_LEAD, l));
    }
    Ok((ops, gone))
}

/// Seats `lead` (or nobody) as the step's lead, as the module's carrier, then brings the step's read
/// room, its project's `participants` and, for a lead that left, that one's other seats in step.
/// The caller's right to name the lead is checked before (`access::check_assign_roles`).
pub(crate) fn set_lead(sys: &dyn Host, step: &str, lead: Option<&str>) -> Result<(), String> {
    let s = sys.get(step)?;
    let Some(room) = one_ref(&s, "room") else {
        return Ok(());
    };
    let (ops, gone) = lead_ops(sys, &room, lead)?;
    if !ops.is_empty() {
        sys.order(&Value::Array(ops))?;
    }
    settle_step(sys, step)?;
    if let Some(project) = one_ref(&s, "stepProject") {
        for g in &gone {
            settle_project(sys, &project, Some(g))?;
        }
    }
    Ok(())
}

/// Ends the group `archived` that carried the block of an archived project up to 0.8, where the
/// project still has one: deleting the group ends its memberships and its assignments with it (one
/// delete, not one per member). Nothing at a closed project, which keeps what it has, nor where the
/// project room is protected (the kernel refuses ending assignments there; the repair queue ends
/// the group between lifting the protection and setting it again).
pub(crate) fn end_archive_group(sys: &dyn Host, project: &str) -> Result<bool, String> {
    let Some(p) = peek(sys, project, PROJECT)? else {
        return Ok(false);
    };
    if state::closed(&p) || state::protected_by(&p).is_some() {
        return Ok(false);
    }
    let Some(g) = access::find_group(sys, project, ARCHIVED_GROUP)? else {
        return Ok(false);
    };
    sys.order(&json!([{ "op": "delete", "id": g }]))?;
    Ok(true)
}

/// Parties of a reactivated account `settle_account` reads in one page: 100.
pub(crate) const REACTIVATED_PAGE: u32 = 100;
/// Parties of a reactivated account `settle_account` reads at most, page by page (one read
/// each): 500.
pub(crate) const REACTIVATED_PARTIES: u32 = 500;
/// Steps a reactivated account leads that `settle_account` reads at most (one read each): 100.
pub(crate) const REACTIVATED_STEPS: u32 = 100;
/// Projects `settle_account` puts into the repair queue at most (a hold, a read and a write
/// each): 50. Closed projects and those passed over do not count. A person in more projects gets
/// the seats of the rest through the next change of each, or `repairAccess`; the answer then
/// says `more: true`.
pub(crate) const REACTIVATED_PROJECTS: usize = 50;

/// Hook `settleAccount` (after an update of `base:Account` that writes `deactivated: false` or
/// `null`): a deactivated account got no new seat (`skip_inactive`), so switched on again it may
/// lack some. As the module's account, the hook puts every project in which a party names the
/// account into the repair queue for its seats (`repair::queue_op`), whose next runs seat it
/// wherever its parties say, as they do after any change left seats over. A project with a step
/// the account leads is queued for the whole repair (`repair::queue_whole_op`): its step units
/// give the lead the seats that follow it (`settle_step`). The kernel passes the hook the update,
/// not the account as it was before, so an update that writes `deactivated: false` to an account
/// that was never deactivated queues its projects as well; the queue then finds nothing to seat.
///
/// Passes over any other update, a closed project, and a project the module's account may not
/// write: its room is protected against writing (listed in `protected`) or hangs outside
/// `projects` (listed in `outOfReach`). Reads up to `REACTIVATED_PARTIES` parties page by page and
/// `REACTIVATED_STEPS` led steps, and queues up to `REACTIVATED_PROJECTS` projects; where it
/// stopped at one of these limits it answers `more: true`. The projects are held in the order of
/// their IDs, so two such hooks never wait for each other in a circle. Kernels before
/// 0.13.0-beta.6 seat deactivated accounts, but the module does not seat them on those either, so
/// the hook does the same there.
///
/// The right asked for is the one the write needs (`queue_rights`): the kernel's `may` with a
/// type answers `write` and `delete` only for a type the object carries, so a project not yet
/// queued is asked whether `NeedsRepair` may be attached (`create`). The project is held before
/// the right is asked for the write: a run of the queue may take `NeedsRepair` off (or a change
/// put it on) between the first read and the hold. Where the module's account writes the project
/// but, held and read again, may not queue it, the hook refuses (`projects.queue_refused`) rather
/// than leave the person without seats unnoticed.
pub fn settle_account(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = hook_id(params)?;
    let switched_on = params["op"]["types"].as_object().is_some_and(|types| {
        types.values().any(|v| {
            v.as_object()
                .and_then(|a| a.get("deactivated"))
                .is_some_and(|d| *d == false || d.is_null())
        })
    });
    if !switched_on {
        return Ok(json!({}));
    }
    let sys = host.system()?;
    let sys = sys.as_ref();
    if !bare(sys, id)?.is_some_and(|v| parties::is_carrier(&v) && !deactivated(&v)) {
        return Ok(json!({}));
    }
    // each project with whether it needs the whole repair (a step the account leads); sorted by
    // ID, the order in which the projects are held
    let mut projects: BTreeMap<String, bool> = BTreeMap::new();
    let mut more = false;
    let mut read = 0;
    loop {
        let page = sys.ends(id, "partyIn", read, REACTIVATED_PAGE)?;
        let n = page.len() as u32;
        for party in page {
            if let Some(v) = live_with(sys, &party, &["partyProject"])? {
                for p in refs_of(&v, "partyProject") {
                    projects.entry(p).or_insert(false);
                }
            }
        }
        read += n;
        if n < REACTIVATED_PAGE {
            break;
        }
        if read >= REACTIVATED_PARTIES {
            more = true;
            break;
        }
    }
    let steps = match sys.ends(id, "ledSteps", 0, REACTIVATED_STEPS) {
        Ok(s) => s,
        Err(e) if is_not_found(&e) || e.contains("\"reference.unknown_end\"") => vec![],
        Err(e) => return Err(e),
    };
    if steps.len() >= REACTIVATED_STEPS as usize {
        more = true;
    }
    for step in steps {
        if let Some(p) = one_end(sys, &step, "stepProject")? {
            projects.insert(p, true);
        }
    }
    let mut queued = vec![];
    let mut protected = vec![];
    let mut out_of_reach = vec![];
    let mut pass_over = |project: &str| -> Result<(), String> {
        match super::repair::protected_room(sys, project)? {
            Some(room) => protected.push(super::repair::protected_entry(project, &room)),
            None => {
                out_of_reach.push(json!({ "project": project, "errorId": "projects.out_of_reach" }))
            }
        }
        Ok(())
    };
    for (project, whole) in projects {
        if queued.len() >= REACTIVATED_PROJECTS {
            more = true;
            break;
        }
        let Some(p) = project_view(sys, &project)? else {
            continue;
        };
        if state::closed(&p) {
            continue;
        }
        let writes = sys.may(&project, &format!("write@{PROJECT}"))?;
        if !writes && !queue_rights(sys, &project, &p)? {
            pass_over(&project)?;
            continue;
        }
        // hold first, then read and ask again: the queue may have taken NeedsRepair off meanwhile,
        // which changes the right the write needs
        super::repair::lock_project(sys, &project)?;
        let Some(p) = project_view(sys, &project)? else {
            continue;
        };
        if state::closed(&p) {
            continue;
        }
        if !queue_rights(sys, &project, &p)? {
            if writes {
                return Err(queue_refused(&project, &p));
            }
            pass_over(&project)?;
            continue;
        }
        let left = super::repair::Left {
            seats: true,
            unseats: false,
        };
        let op = if whole {
            super::repair::queue_whole_op(&p, &project, left)
        } else {
            super::repair::queue_op(&p, &project, left)
        };
        sys.order(&json!([op]))?;
        queued.push(project);
    }
    Ok(
        json!({ "queued": queued, "protected": protected, "outOfReach": out_of_reach, "more": more }),
    )
}

/// Whether the module's account may put the viewed project into the repair queue, as
/// `repair::queue_op` writes it: update and later detach `NeedsRepair` where the project carries
/// it, attach it where it does not. The kernel's `may(id, "write@T")` and `may(id, "delete@T")`
/// answer `false` for a type the object does not carry, and `may(id, "create@T")` answers `false`
/// for a type attached already.
pub(crate) fn queue_rights(sys: &dyn Host, project: &str, view: &Value) -> Result<bool, String> {
    if carries(view, NEEDS_REPAIR) {
        Ok(sys.may(project, &format!("write@{NEEDS_REPAIR}"))?
            && sys.may(project, &format!("delete@{NEEDS_REPAIR}"))?)
    } else {
        sys.may(project, &format!("create@{NEEDS_REPAIR}"))
    }
}

/// The refusal of `settleAccount` for a project the module's account writes but may not put into
/// the repair queue: switching the account on would otherwise leave it without the seats its
/// parties give it there, with nothing that shows.
fn queue_refused(project: &str, view: &Value) -> String {
    let art = if carries(view, NEEDS_REPAIR) {
        format!("write@{NEEDS_REPAIR}")
    } else {
        format!("create@{NEEDS_REPAIR}")
    };
    error(
        "projects.queue_refused",
        "the module's account writes the project but may not put it into the repair queue, so the account switched on would not get its seats there",
        json!({ "project": project, "art": art }),
        "check that the module's profile for its account gives the rights on projects:NeedsRepair in the project rooms (reinstall the module if it was changed), then switch the account on again",
    )
}
