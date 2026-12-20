//! Removing a step (`removeStep`) or a project (`removeProject`), in sections.
//!
//! Both work in phases, and each call does what fits into one budget of writes (`BUDGET`) and reads
//! (`READ_BUDGET`), then answers where to go on (`cursor`). First the checks run, reading only:
//! frozen items attached through `concerns`, and for a project also own content lying only in its
//! rooms. Nothing is written before they pass. Then a step moves what lies only in its rooms out of
//! them, and both delete, a project after archiving itself. Every unit of work reads a bounded
//! amount (a page of a reference end or of a room, one step), so that no call grows with the size of
//! the project; the first unit of a call always runs, so that every call makes progress.

use super::*;
use access::{LEAD, PARTICIPANTS, find_group};
use std::cell::Cell;
use std::collections::BTreeMap;

/// Most reads (`get`, `ends`, `query`, `may`, `room-children`, each call one) of one call of
/// `removeStep` or `removeProject`: no further unit starts once they are spent. A unit reads at
/// most about `PAGE_SMALL` objects more.
pub const READ_BUDGET: usize = 150;
/// Objects one unit of checking or moving looks at.
const PAGE_SMALL: u32 = 40;

/// What deleting one step costs in the write budget beyond its dependencies and `PER_MEMBER` for
/// each lead: the step, its group `lead` with its membership in `participants` and its
/// assignments, its two rooms and the placements that end with them. The kernel ends these with
/// what is deleted, and they count as writes all the same.
const STEP_COST: usize = 10;
/// What the last order of `removeProject` costs beyond `PER_MEMBER` for each member and manager:
/// the group `participants`, the groups `members` and `manager` with their memberships in it and
/// their assignments, the project and its two rooms.
const PROJECT_COST: usize = 16;
/// What one carrier named at `projectMembers`, `projectManager` or `stepLead` adds to the deletion
/// that ends its group: its membership there, and room for what else ends with it.
const PER_MEMBER: usize = 3;

/// The `cursor` of the deletion phase: a call with it deletes where the earlier ones stopped.
const GO_ON: &str = "continue";

/// Types that make up the plan or access: what a room of the project holds by design. A readable
/// supertype part is named as well (a group is a carrier).
const STRUCTURE: [&str; 7] = [
    PROJECT,
    STEP,
    DEPENDENCY,
    "base:Group",
    "base:GroupMembership",
    "base:Assignment",
    "base:Carrier",
];

/// The carrier's handle, counting its reads.
struct Counted<'a> {
    inner: &'a dyn Host,
    reads: Cell<usize>,
}

impl<'a> Counted<'a> {
    fn new(inner: &'a dyn Host) -> Self {
        Counted {
            inner,
            reads: Cell::new(0),
        }
    }

    fn tick(&self) {
        self.reads.set(self.reads.get() + 1);
    }
}

impl Host for Counted<'_> {
    fn me(&self) -> String {
        self.inner.me()
    }
    fn get(&self, id: &str) -> Result<Value, String> {
        self.tick();
        self.inner.get(id)
    }
    fn ends(&self, id: &str, end: &str, offset: u32, limit: u32) -> Result<Vec<String>, String> {
        self.tick();
        self.inner.ends(id, end, offset, limit)
    }
    fn query(&self, t: &str, filter: &Value) -> Result<Value, String> {
        self.tick();
        self.inner.query(t, filter)
    }
    fn order(&self, ops: &Value) -> Result<Value, String> {
        self.inner.order(ops)
    }
    fn rooms(&self) -> Result<Value, String> {
        self.inner.rooms()
    }
    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        self.tick();
        self.inner.may(id, art)
    }
    fn room_children(&self, room: &str, limit: u32, cursor: &str) -> Result<Value, String> {
        self.tick();
        self.inner.room_children(room, limit, cursor)
    }
    fn system(&self) -> Result<Box<dyn Host + '_>, String> {
        self.inner.system()
    }
}

/// What one call spends: writes against `BUDGET`, reads against `READ_BUDGET`. Until the call has
/// done something (a unit of checks or moving, or a write) nothing stops it.
struct Spend<'a> {
    sys: &'a Counted<'a>,
    spent: usize,
    units: usize,
}

impl<'a> Spend<'a> {
    fn new(sys: &'a Counted<'a>) -> Self {
        Spend {
            sys,
            spent: 0,
            units: 0,
        }
    }

    fn progressed(&self) -> bool {
        self.spent > 0 || self.units > 0
    }

    /// Take `n` writes, or `false` if they would go past the budget.
    fn take(&mut self, n: usize) -> bool {
        if self.progressed() && self.spent + n > BUDGET {
            return false;
        }
        self.spent += n;
        true
    }

    /// Whether a further unit may start: reads are left.
    fn room(&self) -> bool {
        !self.progressed() || self.sys.reads.get() < READ_BUDGET
    }
}

/// Where a removal stands, as its `cursor` carries it.
#[derive(Clone, Debug, PartialEq)]
enum Phase {
    /// The first call (no cursor).
    Start,
    /// The checks, at a holder (the project or a step), a stage and a place in it.
    Check(String, usize, String),
    /// Moving what lies only in a step's rooms: the room (0 the step room, 1 the read room) and the
    /// page in it.
    Move(usize, String),
    /// Deleting.
    Delete,
}

impl Phase {
    fn decode(params: &Value) -> Result<Phase, String> {
        let bad = || {
            bad_params(
                "cursor",
                "pass the cursor the previous call answered, or leave it out to start",
            )
        };
        let c = match &params["cursor"] {
            Value::Null => return Ok(Phase::Start),
            Value::String(c) => c.as_str(),
            _ => return Err(bad()),
        };
        if c == GO_ON {
            return Ok(Phase::Delete);
        }
        if let Some(rest) = c.strip_prefix("check:") {
            let mut it = rest.splitn(3, ':');
            let holder = it.next().filter(|h| !h.is_empty()).ok_or_else(bad)?;
            let stage: usize = it.next().and_then(|s| s.parse().ok()).ok_or_else(bad)?;
            let at = it.next().ok_or_else(bad)?;
            if stage >= STAGES {
                return Err(bad());
            }
            return Ok(Phase::Check(holder.to_string(), stage, at.to_string()));
        }
        if let Some(rest) = c.strip_prefix("move:") {
            let (room, at) = rest.split_once(':').ok_or_else(bad)?;
            let room: usize = room.parse().ok().filter(|r| *r < 2).ok_or_else(bad)?;
            return Ok(Phase::Move(room, at.to_string()));
        }
        Err(bad())
    }

    fn encode(&self) -> Option<String> {
        match self {
            Phase::Start => None,
            Phase::Check(h, s, at) => Some(format!("check:{h}:{s}:{at}")),
            Phase::Move(r, at) => Some(format!("move:{r}:{at}")),
            Phase::Delete => Some(GO_ON.to_string()),
        }
    }
}

/// The stages of checking one holder: frozen items at `documents` and at `relatedTasks` (from an
/// offset), then, for a project only, the objects and the child rooms of the holder's room and of
/// its read room.
const STAGES: usize = 6;
const FROZEN_STAGES: usize = 2;
const FROZEN_ENDS: [&str; 2] = ["documents", "relatedTasks"];

/// The checks before a removal. The holders are the step, or the project and then its steps by ID.
struct Checker<'a> {
    sys: &'a Counted<'a>,
    /// The project whose rooms count as its own (`removeProject`), with its two rooms and the IDs
    /// of its steps.
    project: Option<(String, Vec<String>, BTreeSet<String>)>,
    views: BTreeMap<String, Option<Value>>,
    own_room: BTreeMap<String, bool>,
    frozen: Vec<Value>,
    frozen_total: usize,
    content: Vec<String>,
    content_total: usize,
}

impl<'a> Checker<'a> {
    fn view(&mut self, id: &str) -> Result<Option<Value>, String> {
        if let Some(v) = self.views.get(id) {
            return Ok(v.clone());
        }
        let v = get_live(self.sys, id)?;
        self.views.insert(id.to_string(), v.clone());
        Ok(v)
    }

    /// Whether `room` is one of the project's rooms: its room, its read room, or the room or read
    /// room of one of its steps.
    fn is_own_room(&mut self, room: &str) -> Result<bool, String> {
        let Some((project, rooms, steps)) = &self.project else {
            return Ok(false);
        };
        if rooms.iter().any(|r| r == room) {
            return Ok(true);
        }
        if let Some(b) = self.own_room.get(room) {
            return Ok(*b);
        }
        let (project, steps) = (project.clone(), steps.clone());
        let own = match self.view(room)? {
            Some(v) => {
                one_ref(&v, "roomProject").as_deref() == Some(project.as_str())
                    || one_ref(&v, "attachedOfProject").as_deref() == Some(project.as_str())
                    || ["roomStep", "attachedOfStep"]
                        .iter()
                        .filter_map(|e| one_ref(&v, e))
                        .any(|s| steps.contains(&s))
            }
            None => false,
        };
        self.own_room.insert(room.to_string(), own);
        Ok(own)
    }

    fn found_content(&mut self, id: String) {
        if self.content.contains(&id) {
            return;
        }
        self.content_total += 1;
        if self.content.len() < MAX_LISTED {
            self.content.push(id);
        }
    }

    /// One unit at `holder`, `stage`, `at`; returns the next stage and place in this holder, `None`
    /// when the holder is done.
    fn unit(
        &mut self,
        holder: &str,
        stage: usize,
        at: &str,
    ) -> Result<Option<(usize, String)>, String> {
        if stage < FROZEN_STAGES {
            let offset: u32 = at.parse().unwrap_or(0);
            let page = self
                .sys
                .ends(holder, FROZEN_ENDS[stage], offset, PAGE_SMALL)?;
            for item in &page {
                if get_live(self.sys, item)?.is_some_and(|v| v["frozen"] == true) {
                    self.frozen_total += 1;
                    if self.frozen.len() < MAX_LISTED {
                        self.frozen.push(json!({ "id": item, "holder": holder }));
                    }
                }
            }
            return Ok(Some(if page.len() == PAGE_SMALL as usize {
                (stage, (offset + PAGE_SMALL).to_string())
            } else {
                (stage + 1, String::new())
            }));
        }
        if self.project.is_none() {
            return Ok(None);
        }
        let end = if stage < 4 { "room" } else { "attachedRoom" };
        let Some(room) = self.view(holder)?.and_then(|v| one_ref(&v, end)) else {
            return Ok((stage < 4).then(|| (4, String::new())));
        };
        let next_room = || (stage < 4).then(|| (4, String::new()));
        if stage.is_multiple_of(2) {
            // the objects lying in the room, page by page; plan and access are known by their types
            let page = self.sys.room_children(&room, PAGE_SMALL, at)?;
            for obj in page["objects"].as_array().into_iter().flatten() {
                let Some(id) = obj["id"].as_str() else {
                    continue;
                };
                if structural(obj) {
                    continue;
                }
                let Some(v) = get_live(self.sys, id)? else {
                    continue;
                };
                if is_plan_or_access(&v) {
                    continue;
                }
                let mut only_here = true;
                for r in rooms_of(&v) {
                    if !self.is_own_room(&r)? {
                        only_here = false;
                        break;
                    }
                }
                if only_here {
                    self.found_content(id.to_string());
                }
            }
            return Ok(Some(
                match page["next"].as_str().filter(|n| !n.is_empty()) {
                    Some(n) => (stage, n.to_string()),
                    None => (stage + 1, String::new()),
                },
            ));
        }
        // the child rooms, which the kernel lists with the first page, a part at a time
        let start: usize = at.parse().unwrap_or(0);
        let children: Vec<String> = room_ids(&self.sys.room_children(&room, 1, "")?, "rooms");
        let end = (start + PAGE_SMALL as usize).min(children.len());
        for child in &children[start.min(end)..end] {
            if !self.is_own_room(child)? {
                self.found_content(child.clone());
            }
        }
        Ok(if end < children.len() {
            Some((stage, end.to_string()))
        } else {
            next_room()
        })
    }

    /// Refuses with what the checks found: frozen items first, then own content. `complete` tells
    /// whether every holder was checked.
    fn refuse(&self, hint_frozen: &str, complete: bool) -> Result<(), String> {
        if self.frozen_total > 0 {
            return Err(error(
                "projects.has_frozen_items",
                "frozen items are attached, and they cannot be unlinked",
                json!({ "items": self.frozen, "total": self.frozen_total, "complete": complete }),
                hint_frozen,
            ));
        }
        if self.content_total > 0 {
            return Err(error(
                "projects.rooms_not_empty",
                "something that is not part of the plan lies only in the project's rooms",
                json!({ "items": self.content, "total": self.content_total, "complete": complete }),
                "move these items to rooms of their own first, or archive the project instead of removing it",
            ));
        }
        Ok(())
    }
}

/// Whether a listed object (`{id, types}` of `room-children`) is part of the plan or of access by
/// the types it shows.
fn structural(obj: &Value) -> bool {
    let types: Vec<&str> = obj["types"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| t.as_str().or_else(|| t["type"].as_str()))
                .collect()
        })
        .unwrap_or_default();
    !types.is_empty() && types.iter().all(|t| STRUCTURE.contains(t))
}

/// Whether the object is part of the plan (project, step, dependency) or of access.
pub(crate) fn is_plan_or_access(view: &Value) -> bool {
    let types = explicit_types(view);
    is_access(view)
        || !types.is_empty()
            && types
                .iter()
                .all(|t| [PROJECT, STEP, DEPENDENCY].contains(&t.as_str()))
}

pub(crate) fn room_ids(v: &Value, k: &str) -> Vec<String> {
    v[k].as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// Runs the checks from `holder`, `stage`, `at` on over `holders` (in this order; a holder that is
/// gone is passed over), unit by unit while the budget lasts. Returns where they stand, `None` when
/// they are done; refuses with what they found once the call checks no more.
fn run_checks(
    checker: &mut Checker,
    spend: &mut Spend,
    holders: &[String],
    start: (String, usize, String),
    hint_frozen: &str,
) -> Result<Option<(String, usize, String)>, String> {
    let (holder, mut stage, mut at) = start;
    // the holder to go on with: the one named, or the first after it by ID (the project first)
    let mut i = match holders.iter().position(|h| *h == holder) {
        Some(i) => i,
        None => {
            stage = 0;
            at = String::new();
            match holders.iter().skip(1).position(|h| *h > holder) {
                Some(i) => i + 1,
                None => holders.len(),
            }
        }
    };
    let mut pos = None;
    while i < holders.len() {
        if !spend.room() {
            pos = Some((holders[i].clone(), stage, at));
            break;
        }
        let next = checker.unit(&holders[i], stage, &at)?;
        spend.units += 1;
        match next {
            Some((s, a)) => (stage, at) = (s, a),
            None => {
                i += 1;
                (stage, at) = (0, String::new());
            }
        }
    }
    checker.refuse(hint_frozen, pos.is_none())?;
    Ok(pos)
}

/// The first call of a removal checks every entry of `expectVersions` against the live objects
/// before it writes anything, also those it does not write itself (it may only check or move items,
/// or find the project archived): later calls leave the entries out. A mismatch is refused as the
/// kernel refuses it, with `version.changed`.
fn check_versions(sys: &dyn Host, expect: &Option<Map<String, Value>>) -> Result<(), String> {
    let Some(m) = expect else {
        return Ok(());
    };
    for (id, want) in m {
        let Some(v) = get_live(sys, id)? else {
            continue;
        };
        let Some(current) = v.get("_version").filter(|c| !c.is_null()) else {
            continue;
        };
        let as_text = |x: &Value| match x {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        if as_text(current) != as_text(want) {
            return Err(error(
                "version.changed",
                "the object changed since it was read",
                json!({ "id": id, "expected": as_text(want), "current": as_text(current) }),
                "read the object again and decide anew",
            ));
        }
    }
    Ok(())
}

/// The expected versions of the objects one call writes; the other entries wait for the call that
/// writes their object.
fn only_written(
    expect: &Option<Map<String, Value>>,
    written: &[String],
) -> Option<Map<String, Value>> {
    let m: Map<String, Value> = expect
        .as_ref()?
        .iter()
        .filter(|(k, _)| written.contains(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    (!m.is_empty()).then_some(m)
}

/// `params` without the expected versions of objects that no longer exist.
fn without_gone(sys: &dyn Host, params: &Value) -> Result<Value, String> {
    let mut p = params.clone();
    if let Some(m) = p.get_mut("expectVersions").and_then(Value::as_object_mut) {
        let mut gone = vec![];
        for k in m.keys() {
            if get_live(sys, k)?.is_none() {
                gone.push(k.clone());
            }
        }
        for k in gone {
            m.remove(&k);
        }
    }
    Ok(p)
}

/// `removeStep`: `id`, optional `expectVersions` (the step and its dependencies) and `cursor`. The
/// caller needs write on the project. Works as the carrier, in sections within the budget; while
/// `done` is `false`, call again with `cursor`. The phases: (1) the check (`cursor` `check:…`):
/// refuses with `projects.has_frozen_items` while a frozen item is attached to the step through
/// `concerns`, before anything is written; (2) moving (`move:…`): what lies only in the step room
/// goes into the project room, what lies only in the step's read room into the module room
/// `projects/attached` (read by the carrier only), and rooms below them are hung there as well;
/// (3) deleting (`continue`): the step's dependencies, on both sides, and in the last call the
/// step's group `lead`, the step, its read room and its step room, with the memberships and
/// assignments in the rooms. Every state between two calls is a valid step with less in its rooms
/// and fewer dependencies. `expectVersions` is checked by the first call only (without `cursor`),
/// and each entry goes with the order of the first call that writes its object there; later calls
/// leave it out. Returns `{done, cursor, deletedRoom, moved, removedDependencies}`, the counts of
/// this call.
pub fn remove_step(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param_str(params, "id").ok_or_else(|| bad_params("id", "give the ID of the step"))?;
    let phase = Phase::decode(params)?;
    let step = get_kind(host, id, STEP, "id")?;
    let project_id = one_ref(&step, "stepProject").ok_or("step has no project")?;
    require(
        host,
        &project_id,
        "write",
        "ask the project's manager to remove the step",
    )?;
    let boxed = host.system()?;
    let sys = Counted::new(boxed.as_ref());
    let mut spend = Spend::new(&sys);
    let outgoing = all_ends(&sys, id, "successorLinks")?;
    let incoming = all_ends(&sys, id, "predecessorLinks")?;
    let expect = if phase == Phase::Start {
        let mut checked: Vec<&str> = vec![id];
        checked.extend(outgoing.iter().map(String::as_str));
        checked.extend(incoming.iter().map(String::as_str));
        let expect = expected(&without_gone(&sys, params)?, &checked)?;
        check_versions(&sys, &expect)?;
        expect
    } else {
        None
    };
    let answer = |cursor: Option<Phase>, moved: usize, removed: usize, room: Option<String>| {
        json!({
            "done": cursor.is_none(),
            "cursor": cursor.and_then(|c| c.encode()),
            "deletedRoom": room,
            "moved": moved,
            "removedDependencies": removed,
        })
    };
    // (1) the check
    let mut phase = phase;
    if let Phase::Start | Phase::Check(..) = phase {
        let start = match &phase {
            Phase::Check(h, s, at) if h == id && *s < FROZEN_STAGES => (h.clone(), *s, at.clone()),
            Phase::Check(..) => {
                return Err(bad_params(
                    "cursor",
                    "pass the cursor the previous call answered, or leave it out to start",
                ));
            }
            _ => (id.to_string(), 0, String::new()),
        };
        let mut checker = Checker {
            sys: &sys,
            project: None,
            views: BTreeMap::new(),
            own_room: BTreeMap::new(),
            frozen: vec![],
            frozen_total: 0,
            content: vec![],
            content_total: 0,
        };
        let holders = [id.to_string()];
        if let Some(at) = run_checks(
            &mut checker,
            &mut spend,
            &holders,
            start,
            "set the step to cancelled instead of removing it",
        )? {
            return Ok(answer(Some(Phase::Check(at.0, at.1, at.2)), 0, 0, None));
        }
        phase = Phase::Move(0, String::new());
    }
    let step_sys = sys.get(id)?;
    let project = sys.get(&project_id)?;
    let project_room = one_ref(&project, "room").ok_or("project has no project room")?;
    // what lies only in the step's read room goes where only the carrier reads it: in the
    // project's read room it would become a project attachment that nothing links any more
    let attached_root = module_room(&sys, ROOM_ATTACHED)?;
    let rooms: [(Option<String>, Option<String>); 2] = [
        (one_ref(&step_sys, "room"), Some(project_room)),
        (one_ref(&step_sys, "attachedRoom"), attached_root),
    ];
    let own: BTreeSet<String> = rooms.iter().filter_map(|(r, _)| r.clone()).collect();
    let gone: BTreeSet<&str> = std::iter::once(id)
        .chain(outgoing.iter().map(String::as_str))
        .chain(incoming.iter().map(String::as_str))
        .collect();
    let (mut ops, mut written) = (vec![], vec![]);
    let mut moved = 0;
    // (2) moving, page by page; a call that stops in a page goes on at its start, where what it
    // placed lies elsewhere already and is passed over
    if let Phase::Move(mut k, mut at) = phase.clone() {
        let mut stop = None;
        while k < 2 {
            let (Some(room), Some(to)) = rooms[k].clone() else {
                (k, at) = (k + 1, String::new());
                continue;
            };
            if !spend.room() {
                stop = Some(Phase::Move(k, at));
                break;
            }
            let page = sys.room_children(&room, PAGE_SMALL, &at)?;
            let mut full = false;
            if at.is_empty() {
                // child rooms come with the first page; one moved is no child any more
                for child in room_ids(&page, "rooms")
                    .into_iter()
                    .filter(|c| !own.contains(c))
                {
                    if !spend.take(1) {
                        full = true;
                        break;
                    }
                    ops.push(json!({ "op": "move", "id": child, "room": to }));
                    moved += 1;
                }
            }
            for obj in page["objects"].as_array().into_iter().flatten() {
                if full {
                    break;
                }
                let Some(oid) = obj["id"].as_str() else {
                    continue;
                };
                if gone.contains(oid) || structural(obj) {
                    continue;
                }
                let Some(view) = get_live(&sys, oid)? else {
                    continue;
                };
                // the group `lead`, its memberships and the assignments end with the step's rooms
                if is_access(&view) || rooms_of(&view).iter().any(|r| !own.contains(r)) {
                    continue;
                }
                if !spend.take(1) {
                    full = true;
                    break;
                }
                ops.push(json!({ "op": "place", "id": oid, "room": to }));
                moved += 1;
            }
            spend.units += 1;
            if full {
                stop = Some(Phase::Move(k, at));
                break;
            }
            match page["next"].as_str().filter(|n| !n.is_empty()) {
                Some(n) => at = n.to_string(),
                None => (k, at) = (k + 1, String::new()),
            }
        }
        if let Some(stop) = stop {
            if !ops.is_empty() {
                sys.order(&Value::Array(ops))?;
            }
            return Ok(answer(Some(stop), moved, 0, None));
        }
        phase = Phase::Delete;
    }
    // (3) deleting
    debug_assert_eq!(phase, Phase::Delete);
    let mut removed = 0;
    let mut complete = spend.room();
    if complete {
        for d in outgoing.iter().chain(&incoming) {
            if written.contains(d) {
                continue;
            }
            if !spend.take(1) {
                complete = false;
                break;
            }
            ops.push(json!({ "op": "delete", "id": d }));
            written.push(d.clone());
            removed += 1;
        }
    }
    let last = complete && {
        let leads = all_ends(&sys, id, "stepLead")?.len();
        spend.take(STEP_COST + PER_MEMBER * leads)
    };
    if last {
        // the group first: while it exists, the hook guardDelete refuses deleting the step
        if let Some(lead) = find_group(&sys, id, LEAD)? {
            ops.push(json!({ "op": "delete", "id": lead }));
        }
        ops.push(json!({ "op": "delete", "id": id }));
        written.push(id.to_string());
        ops.extend(own.iter().map(|r| json!({ "op": "delete", "id": r })));
    }
    if !ops.is_empty() {
        sys.order(&with_versions(
            Value::Array(ops),
            only_written(&expect, &written),
        ))?;
    }
    // the project's status follows from the filter hooks of the deleted step
    Ok(answer(
        (!last).then_some(Phase::Delete),
        moved,
        removed,
        if last {
            one_ref(&step_sys, "room")
        } else {
            None
        },
    ))
}

/// `removeProject`: `id`, optional `expectVersions` (the project) and `cursor`. The caller belongs
/// to the project's group `manager` or holds `projects:admin`, also while the project is archived.
/// Works as the carrier, in sections within the budget; while `done` is `false`, call again with
/// `cursor`. The phases: (1) the checks (`cursor` `check:…`), reading only, over the project and
/// then its steps by ID: no frozen item attached through `concerns` to the project or one of its
/// steps (`projects.has_frozen_items`), and nothing that is not part of the plan lying only in the
/// project's rooms (project room, read room, step rooms and their read rooms, and rooms below them
/// that are none of these; `projects.rooms_not_empty`); (2) once they pass, the project is archived
/// as the carrier, unless it is archived already, so that nobody taking part writes while it is
/// taken down; that call answers `archived: true` and `cursor: "continue"`; (3) deleting
/// (`continue`): each call deletes as many steps as the budget allows, each with its dependencies,
/// its group `lead` and its two rooms; the last deletes the group `participants`, the project, its
/// read room and its project room. Returns `{done, cursor, removedSteps, deletedRooms}` for this
/// call, with `archived: true` and `previousStatus` from the call that archived. `expectVersions`
/// is checked by the first call (without `cursor`), and goes with the archiving order when that
/// call archives; calls with `cursor` leave it out.
pub fn remove_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id =
        param_str(params, "id").ok_or_else(|| bad_params("id", "give the ID of the project"))?;
    let phase = Phase::decode(params)?;
    get_kind(host, id, PROJECT, "id")?;
    let boxed = host.system()?;
    // asked as the carrier: in an archived project the block stops the manager's `write`
    if !access::manager_or_admin(boxed.as_ref(), &host.me(), id)? {
        return Err(error(
            "projects.not_permitted",
            "only the project's manager or an administrator of projects removes it",
            json!({ "id": id, "art": "remove" }),
            "ask the project's manager or an administrator to remove the project",
        ));
    }
    if let Phase::Move(..) = phase {
        return Err(bad_params(
            "cursor",
            "pass the cursor the previous call answered, or leave it out to start",
        ));
    }
    let expect = expected(params, &[id])?;
    let sys = Counted::new(boxed.as_ref());
    let mut spend = Spend::new(&sys);
    let project = sys.get(id)?;
    if phase == Phase::Delete && !archived(&project) {
        // someone reopened the project between two calls: that stops the removal
        return Err(error(
            "projects.removal_interrupted",
            "the project was taken out of the archive while it was being removed",
            json!({ "id": id, "status": attr_str(&project, PROJECT, "status") }),
            "call removeProject again without cursor to start the removal anew",
        ));
    }
    let expect = if phase == Phase::Start { expect } else { None };
    check_versions(&sys, &expect)?;
    let mut steps = all_ends(&sys, id, "steps")?;
    steps.sort_unstable();
    let answer = |cursor: Option<Phase>, removed: usize, rooms: Vec<String>| {
        json!({
            "done": cursor.is_none(),
            "cursor": cursor.and_then(|c| c.encode()),
            "removedSteps": removed,
            "deletedRooms": rooms,
        })
    };
    if let Phase::Start | Phase::Check(..) = phase {
        let start = match &phase {
            Phase::Check(h, s, at) => (h.clone(), *s, at.clone()),
            _ => (id.to_string(), 0, String::new()),
        };
        let project_rooms: Vec<String> = one_ref(&project, "room")
            .into_iter()
            .chain(one_ref(&project, "attachedRoom"))
            .collect();
        let mut checker = Checker {
            sys: &sys,
            project: Some((
                id.to_string(),
                project_rooms,
                steps.iter().cloned().collect(),
            )),
            views: BTreeMap::new(),
            own_room: BTreeMap::new(),
            frozen: vec![],
            frozen_total: 0,
            content: vec![],
            content_total: 0,
        };
        let holders: Vec<String> = std::iter::once(id.to_string())
            .chain(steps.iter().cloned())
            .collect();
        if let Some(at) = run_checks(
            &mut checker,
            &mut spend,
            &holders,
            start,
            "archive the project instead of removing it",
        )? {
            return Ok(answer(Some(Phase::Check(at.0, at.1, at.2)), 0, vec![]));
        }
        if !archived(&project) {
            sys.order(&with_versions(
                json!([{ "op": "update", "id": id, "types": { PROJECT: { "status": "archived" } } }]),
                expect,
            ))?;
            let mut out = answer(Some(Phase::Delete), 0, vec![]);
            out["archived"] = json!(true);
            out["previousStatus"] = json!(attr_str(&project, PROJECT, "status"));
            return Ok(out);
        }
    }
    // (3) deleting, step by step while the budget lasts
    let (mut ops, mut deleted_rooms, mut deps_gone) = (vec![], vec![], BTreeSet::new());
    let mut removed = 0;
    let mut complete = true;
    for step in &steps {
        if !spend.room() {
            complete = false;
            break;
        }
        let Some(v) = get_live(&sys, step)? else {
            continue;
        };
        let mut deps = all_ends(&sys, step, "successorLinks")?;
        deps.extend(all_ends(&sys, step, "predecessorLinks")?);
        for d in deps {
            if deps_gone.contains(&d) {
                continue;
            }
            if !spend.take(1) {
                complete = false;
                break;
            }
            ops.push(json!({ "op": "delete", "id": d }));
            deps_gone.insert(d);
        }
        let leads = all_ends(&sys, step, "stepLead")?.len();
        if !complete || !spend.take(STEP_COST + PER_MEMBER * leads) {
            complete = false;
            break;
        }
        // the group first: while it exists, the hook guardDelete refuses deleting the step
        if let Some(lead) = find_group(&sys, step, LEAD)? {
            ops.push(json!({ "op": "delete", "id": lead }));
        }
        ops.push(json!({ "op": "delete", "id": step }));
        for r in one_ref(&v, "attachedRoom")
            .into_iter()
            .chain(one_ref(&v, "room"))
        {
            ops.push(json!({ "op": "delete", "id": r }));
            deleted_rooms.push(r);
        }
        removed += 1;
        spend.units += 1;
    }
    let last = complete && spend.room() && {
        let members = all_ends(&sys, id, "projectMembers")?.len()
            + all_ends(&sys, id, "projectManager")?.len();
        spend.take(PROJECT_COST + PER_MEMBER * members)
    };
    if last {
        // the group first: while it exists, the hook guardDelete refuses deleting the project; the
        // other groups, memberships and assignments end with the rooms they lie in
        if let Some(g) = find_group(&sys, id, PARTICIPANTS)? {
            ops.push(json!({ "op": "delete", "id": g }));
        }
        ops.push(json!({ "op": "delete", "id": id }));
        for r in one_ref(&project, "attachedRoom")
            .into_iter()
            .chain(one_ref(&project, "room"))
        {
            ops.push(json!({ "op": "delete", "id": r }));
            deleted_rooms.push(r);
        }
    }
    if !ops.is_empty() {
        sys.order(&Value::Array(ops))?;
    }
    Ok(answer(
        (!last).then_some(Phase::Delete),
        removed,
        deleted_rooms,
    ))
}
