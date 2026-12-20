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
use access::{LEAD, MEMBERS, PARTICIPANTS, find_group};
use std::cell::Cell;
use std::collections::BTreeMap;

/// Most reads (`get`, `ends`, `query`, `may`, `room-children`, each call one) of one call of
/// `removeStep` or `removeProject`: no further unit starts once they are spent. A unit reads at
/// most about `PAGE_SMALL` objects more.
pub const READ_BUDGET: usize = 150;
/// Objects one unit of checking or moving looks at.
const PAGE_SMALL: u32 = 40;
/// Reads after which a unit that checks the objects of a room stops within its page; the next unit
/// goes on at the object after the last one it checked.
const UNIT_READS: usize = 2 * PAGE_SMALL as usize;
/// Objects read at once from a room just before it is deleted.
const CLEAR_PAGE: u32 = 500;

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
    /// The phase and the mark (`mark`) the cursor carries: `<mark>:<phase>`, with `<phase>`
    /// `check:<holder>:<stage>:<at>`, `move:<room>:<at>` or `continue`. No cursor is `Start`.
    fn decode(params: &Value) -> Result<(Phase, Option<String>), String> {
        let bad = || {
            bad_params(
                "cursor",
                "pass the cursor the previous call answered, or leave it out to start",
            )
        };
        let c = match &params["cursor"] {
            Value::Null => return Ok((Phase::Start, None)),
            Value::String(c) => c.as_str(),
            _ => return Err(bad()),
        };
        let (mark, c) = c
            .split_once(':')
            .filter(|(m, _)| m.len() == 16 && m.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(bad)?;
        let mark = Some(mark.to_ascii_lowercase());
        if c == GO_ON {
            return Ok((Phase::Delete, mark));
        }
        if let Some(rest) = c.strip_prefix("check:") {
            let mut it = rest.splitn(3, ':');
            let holder = it.next().filter(|h| !h.is_empty()).ok_or_else(bad)?;
            let stage: usize = it.next().and_then(|s| s.parse().ok()).ok_or_else(bad)?;
            let at = it.next().ok_or_else(bad)?;
            if stage >= STAGES {
                return Err(bad());
            }
            return Ok((
                Phase::Check(holder.to_string(), stage, at.to_string()),
                mark,
            ));
        }
        if let Some(rest) = c.strip_prefix("move:") {
            let (room, at) = rest.split_once(':').ok_or_else(bad)?;
            let room: usize = room.parse().ok().filter(|r| *r < 2).ok_or_else(bad)?;
            return Ok((Phase::Move(room, at.to_string()), mark));
        }
        Err(bad())
    }

    /// The cursor of this phase with the mark of the object being removed.
    fn encode(&self, mark: &str) -> Option<String> {
        let phase = match self {
            Phase::Start => return None,
            Phase::Check(h, s, at) => format!("check:{h}:{s}:{at}"),
            Phase::Move(r, at) => format!("move:{r}:{at}"),
            Phase::Delete => GO_ON.to_string(),
        };
        Some(format!("{mark}:{phase}"))
    }
}

/// The reference ends of a step that belong to what a caller decides on when removing it: all but
/// the dependencies (`predecessorLinks`, `successorLinks`), which the removal itself deletes, and
/// the ends of other modules.
const STEP_OWN_ENDS: [&str; 5] = [
    "stepProject",
    "stepLead",
    "room",
    "attachedRoom",
    "attachments",
];
/// The same for a project: all but `steps`, which the removal itself deletes.
const PROJECT_OWN_ENDS: [&str; 5] = [
    "projectManager",
    "projectMembers",
    "room",
    "attachedRoom",
    "attachments",
];

/// What a removal guards between its calls: the attributes of the object's part of type `t` (this
/// module's part only; parts of other modules' types are not covered) and the targets of its
/// reference ends `ends`, as the carrier reads them. The targets of each end are sorted, so the
/// order the kernel lists them in does not count; an end the view lists only in part
/// (`referencesTruncated`, more than 100 targets) is read in full.
fn own_data(
    sys: &dyn Host,
    id: &str,
    view: &Value,
    t: &str,
    ends: &[&str],
) -> Result<Value, String> {
    let truncated = |e: &str| {
        view["referencesTruncated"]
            .as_array()
            .is_some_and(|a| a.iter().any(|x| x == e))
    };
    let mut refs = Map::new();
    for e in ends {
        let mut targets: Vec<String> = if truncated(e) {
            all_ends(sys, id, e)?
        } else {
            view["references"][*e]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default()
        };
        targets.sort_unstable();
        refs.insert(e.to_string(), json!(targets));
    }
    // an attribute set to null counts as missing
    let attributes: Option<Map<String, Value>> = attrs(view, t).map(|a| {
        a.iter()
            .filter(|(_, v)| !v.is_null())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    });
    Ok(json!({ "attributes": attributes, "references": refs }))
}

/// `data` of `own_data` with the attributes `values` set: the project as the order that begins
/// the removal leaves it.
fn with_attrs(data: &Value, values: &[(&str, &str)]) -> Value {
    let mut out = data.clone();
    if let Some(a) = out["attributes"].as_object_mut() {
        for (k, v) in values {
            a.insert(k.to_string(), json!(v));
        }
    }
    out
}

/// `expect` with the version of `id` as `view` shows it (when it shows one), for the orders of a
/// call: the kernel refuses the order when the object changed after this call read it.
fn guard_version(
    expect: Option<Map<String, Value>>,
    id: &str,
    view: &Value,
) -> Option<Map<String, Value>> {
    let Some(v) = view.get("_version").filter(|v| !v.is_null()) else {
        return expect;
    };
    let mut m = expect.unwrap_or_default();
    m.insert(id.to_string(), v.clone());
    Some(m)
}

/// The refusal `version.changed` as the kernel gives it: `params.id`, `expected` and `current` as
/// strings, and `params.objects` with `{id, expected, current, object}`, the object as the caller
/// reads it (left out where the caller does not read it).
fn version_changed(
    host: &dyn Host,
    id: &str,
    expected: &Value,
    current: &Value,
    description: &str,
    hint: &str,
) -> String {
    let as_text = |x: &Value| match x {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let object = host.get(id).unwrap_or(Value::Null);
    error(
        "version.changed",
        description,
        json!({
            "id": id, "expected": as_text(expected), "current": as_text(current),
            "objects": [{ "id": id, "expected": expected, "current": current, "object": object }],
        }),
        hint,
    )
}

/// The mark of `data` in a cursor: 64 bits of FNV-1a over its JSON with the keys in order, as 16
/// hex digits.
///
/// A removal cannot carry the object's `_version` from one call to the next: its own orders give
/// the object new versions (deleting a dependency ends a link at the step's datum end
/// `predecessorLinks`), and the version an order writes is its transaction number, which the
/// kernel takes just before the commit, after the operation has answered. So each call compares
/// the mark of what the caller decided on instead, which the removal itself does not change.
///
/// The cursor comes from the caller, and so does the mark. This is a guard against changes made
/// between two calls, not a check of rights: a forged mark either differs, and the call refuses, or
/// equals the mark of the live object, which the caller could have read anyway (it reads the
/// object, and removing it needs more than that).
fn mark(data: &Value) -> String {
    fn canonical(v: &Value, out: &mut String) {
        match v {
            Value::Object(m) => {
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort();
                out.push('{');
                for k in keys {
                    out.push_str(&Value::String(k.clone()).to_string());
                    out.push(':');
                    canonical(&m[k], out);
                    out.push(',');
                }
                out.push('}');
            }
            Value::Array(a) => {
                out.push('[');
                for x in a {
                    canonical(x, out);
                    out.push(',');
                }
                out.push(']');
            }
            other => out.push_str(&other.to_string()),
        }
    }
    let mut text = String::new();
    canonical(data, &mut text);
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The cursor of a removal of `id` (a step or a project) at `phase` (`continue`, `move:0:`,
/// `check:…`), with the mark of the object as the carrier `sys` reads it now.
#[cfg(test)]
pub(crate) fn cursor_of(sys: &dyn Host, id: &str, phase: &str) -> String {
    let view = sys.get(id).unwrap();
    let data = if explicit_types(&view).contains(STEP) {
        own_data(sys, id, &view, STEP, &STEP_OWN_ENDS)
    } else {
        own_data(sys, id, &view, PROJECT, &PROJECT_OWN_ENDS)
    };
    format!("{}:{phase}", mark(&data.unwrap()))
}

/// A call with a cursor refuses with `version.changed`, as `check_versions` does, when the object
/// is no longer what the earlier calls saw: someone changed its attributes or its own references
/// since the previous call. Nothing has been written then. `expected` and `current` are marks, not
/// versions; `params.objects` carries the marks as well, and the object's `_version` as `version`.
fn check_mark(
    host: &dyn Host,
    id: &str,
    expected: Option<&str>,
    current: &str,
    view: &Value,
    hint: &str,
) -> Result<(), String> {
    match expected {
        Some(want) if want != current => {
            let e = version_changed(
                host,
                id,
                &json!(want),
                &json!(current),
                "the object changed since the removal began",
                hint,
            );
            let mut e: Value = serde_json::from_str(&e).map_err(|x| x.to_string())?;
            e["params"]["objects"][0]["version"] = view["_version"].clone();
            Err(e.to_string())
        }
        _ => Ok(()),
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
    /// Rooms found within `projects`.
    known: BTreeSet<String>,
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
        let Some((project, ..)) = &self.project else {
            return Ok(None);
        };
        if stage == FROZEN_STAGES && at.is_empty() {
            // the rooms the removal will delete must lie within `projects`; refused before the
            // project is archived
            let project = project.clone();
            let rooms: Vec<String> = self
                .view(holder)?
                .map(|v| {
                    one_ref(&v, "room")
                        .into_iter()
                        .chain(one_ref(&v, "attachedRoom"))
                        .collect()
                })
                .unwrap_or_default();
            let step = (holder != project).then_some(holder);
            need_reach(self.sys, &mut self.known, &project, step, &rooms)?;
        }
        let end = if stage < 4 { "room" } else { "attachedRoom" };
        let Some(room) = self.view(holder)?.and_then(|v| one_ref(&v, end)) else {
            return Ok((stage < 4).then(|| (4, String::new())));
        };
        let next_room = || (stage < 4).then(|| (4, String::new()));
        if stage.is_multiple_of(2) {
            // the objects lying in the room, page by page; plan and access are known by their types.
            // `at` is `<skip>,<page cursor>`: a unit that has read enough stops within its page
            let (skip, cursor) = match at.split_once(',') {
                Some((n, c)) => (n.parse::<usize>().unwrap_or(0), c),
                None => (0, at),
            };
            let start = self.sys.reads.get();
            let page = self.sys.room_children(&room, PAGE_SMALL, cursor)?;
            let objects = page["objects"].as_array().cloned().unwrap_or_default();
            for (i, obj) in objects.iter().enumerate().skip(skip) {
                if i > skip && self.sys.reads.get() - start >= UNIT_READS {
                    return Ok(Some((stage, format!("{i},{cursor}"))));
                }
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
                    Some(n) => (stage, format!("0,{n}")),
                    None => (stage + 1, String::new()),
                },
            ));
        }
        // the child rooms, which the kernel lists with the first page (at most 500), a part at a
        // time. Beyond those (`roomsMore`) a room is checked just before it is deleted, once the
        // rooms of its steps are gone (`clear_before_delete`)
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

/// Whether `room` is the module room `projects` (`top`) or lies below it, where the module's
/// account deletes; rooms found within are remembered in `known`.
fn within(
    sys: &dyn Host,
    top: &str,
    room: &str,
    known: &mut BTreeSet<String>,
) -> Result<bool, String> {
    let (mut cur, mut path) = (room.to_string(), vec![]);
    for _ in 0..32 {
        if cur == top || known.contains(&cur) {
            known.extend(path);
            return Ok(true);
        }
        path.push(cur.clone());
        match get_live(sys, &cur)?.and_then(|v| one_ref(&v, "parent")) {
            Some(p) => cur = p,
            None => return Ok(false),
        }
    }
    Ok(false)
}

/// Refuses with `projects.out_of_reach` when one of `rooms` lies outside `projects`: the module's
/// account could not delete it, so the removal stops before it writes.
fn need_reach(
    sys: &dyn Host,
    known: &mut BTreeSet<String>,
    project: &str,
    step: Option<&str>,
    rooms: &[String],
) -> Result<(), String> {
    let top = need_module_room(sys, ROOM_PROJECTS)?;
    for r in rooms {
        if !within(sys, &top, r, known)? {
            return Err(error(
                "projects.out_of_reach",
                "a room of the project lies outside the module room projects, where the module's account cannot delete it",
                json!({ "project": project, "step": step, "id": step.unwrap_or(project), "room": r }),
                "ask the tenant administrator to hang the room back below projects, then remove again",
            ));
        }
    }
    Ok(())
}

/// What one room holds just before it is deleted, as `clear_before_delete` found it.
struct Clearing {
    /// Placements here of objects that stay: deleting the room ends them, and they count as writes.
    ended: usize,
    /// The operations that end those of them that are own placements now, one at a time, as the
    /// room's deletion would.
    removes: Vec<Value>,
    /// The room holds more than one listing (500 objects, or more child rooms than listed).
    more: bool,
    /// The reads ran out before the listing was looked at in full; nothing is decided.
    cut: bool,
}

/// Just before `room` is deleted: what lies in it directly goes with it. Refuses with
/// `projects.rooms_not_empty` when something that is not part of the plan or of access lies only
/// in rooms that go now (`gone_rooms`) or are the project's own (`own`), or when a child room would
/// stay behind. Objects and rooms in `gone` are deleted or moved out in the same order; of those,
/// the objects not in `deleted` keep their placement here until the room goes. So nothing is
/// deleted that no check has seen, whatever the cursor said and whatever came into the room since
/// the checks. Objects that also lie elsewhere only lose their placement here, and each such
/// placement is counted (`ended`), since the kernel ends it with the room. Once the call's reads
/// reach `read_limit`, the listing is left unfinished (`cut`). When the room holds more than one
/// listing and nothing can be taken out of it, it is refused (`complete: false`).
#[allow(clippy::too_many_arguments)]
fn clear_before_delete(
    sys: &Counted,
    room: &str,
    gone_rooms: &BTreeSet<String>,
    gone: &BTreeSet<String>,
    deleted: &BTreeSet<String>,
    own: &mut dyn FnMut(&str) -> Result<bool, String>,
    hint: &str,
    read_limit: Option<usize>,
) -> Result<Clearing, String> {
    let page = sys.room_children(room, CLEAR_PAGE, "")?;
    let more = page["next"].as_str().is_some_and(|n| !n.is_empty()) || page["roomsMore"] == true;
    let (mut found, mut removes, mut ended, mut cut) = (vec![], vec![], 0, false);
    for obj in page["objects"].as_array().into_iter().flatten() {
        let Some(id) = obj["id"].as_str() else {
            continue;
        };
        if deleted.contains(id) || structural(obj) {
            continue;
        }
        if gone.contains(id) {
            // moved out in this order, by a placement elsewhere: its own placement here stays
            // until the room goes
            ended += 1;
            removes.push(json!({ "op": "remove", "id": id, "room": room }));
            continue;
        }
        if read_limit.is_some_and(|l| sys.reads.get() >= l) {
            cut = true;
            break;
        }
        let Some(v) = get_live(sys, id)? else {
            continue;
        };
        if is_plan_or_access(&v) {
            continue;
        }
        let mut only_here = true;
        for r in rooms_of(&v) {
            if !gone_rooms.contains(&r) && !own(&r)? {
                only_here = false;
                break;
            }
        }
        if only_here {
            found.push(id.to_string());
        } else {
            ended += 1;
            if own_rooms(&v).iter().any(|r| r == room) {
                removes.push(json!({ "op": "remove", "id": id, "room": room }));
            }
        }
    }
    found.extend(
        room_ids(&page, "rooms")
            .into_iter()
            .filter(|c| !gone_rooms.contains(c) && !gone.contains(c)),
    );
    if found.is_empty() && (!more || cut || !removes.is_empty()) {
        return Ok(Clearing {
            ended,
            removes,
            more,
            cut,
        });
    }
    let total = found.len();
    found.truncate(MAX_LISTED);
    Err(error(
        "projects.rooms_not_empty",
        "something that is not part of the plan lies only in the rooms the removal would delete",
        json!({ "items": found, "total": total, "complete": !more && !cut, "room": room }),
        hint,
    ))
}

/// What becomes of the rooms of a step (or of the project) in this call.
enum Fate {
    /// They are deleted with the step (or the project) now; the writes are taken.
    Delete,
    /// Too much lies in them that stays elsewhere: these operations end some of those placements
    /// first, and the step (or the project) waits for a later call.
    Shrink(Vec<Value>),
    /// They wait for the next call, which starts with them.
    Later,
}

/// Reads `rooms` again just before they would be deleted with `fixed` writes, and decides
/// (`clear_before_delete`). Every placement the deletion would end counts as a write. When the
/// deletion cannot fit into the write budget of a call, however fresh (or a room holds more than
/// one listing), the call ends as many of those placements as it may still write (at least one)
/// and deletes nothing more; a call that has done something already leaves that to the next one.
/// So no order goes past the budget by what lies in the rooms, and every call makes progress. Only
/// placements that are not the objects' own (by a rule, through a whole) cannot be ended first;
/// their count may still go past the budget once.
#[allow(clippy::too_many_arguments)]
fn settle_rooms(
    sys: &Counted,
    spend: &mut Spend,
    rooms: &[String],
    gone_rooms: &BTreeSet<String>,
    gone: &BTreeSet<String>,
    deleted: &BTreeSet<String>,
    own: &mut dyn FnMut(&str) -> Result<bool, String>,
    hint: &str,
    fixed: usize,
) -> Result<Fate, String> {
    // a call that has done something reads no further than its budget; the first unit reads all
    let read_limit = spend.progressed().then_some(READ_BUDGET);
    let (mut ended, mut removes, mut more) = (0, vec![], false);
    for r in rooms {
        let c = clear_before_delete(sys, r, gone_rooms, gone, deleted, own, hint, read_limit)?;
        if c.cut {
            return Ok(Fate::Later);
        }
        ended += c.ended;
        more |= c.more;
        removes.extend(c.removes);
    }
    if (more || fixed + ended > BUDGET) && !removes.is_empty() {
        if spend.progressed() {
            return Ok(Fate::Later);
        }
        removes.truncate(left(spend));
        spend.take(removes.len());
        return Ok(Fate::Shrink(removes));
    }
    Ok(if spend.take(fixed + ended) {
        Fate::Delete
    } else {
        Fate::Later
    })
}

/// The writes a call may still spend, at least one.
fn left(spend: &Spend) -> usize {
    BUDGET.saturating_sub(spend.spent).max(1)
}

/// The memberships of a group `lead` (in `participants` and wherever else it belongs): they are
/// deleted with the group. Read page by page.
fn lead_memberships(sys: &dyn Host, lead: &str) -> Result<Vec<String>, String> {
    all_ends(sys, lead, "groupMemberships")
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
/// or find the project archived): later calls leave the entries out, and the mark in the cursor
/// guards the step or the project between the calls (`check_mark`). A mismatch is refused as the
/// kernel refuses it, with `version.changed`.
fn check_versions(
    host: &dyn Host,
    sys: &dyn Host,
    expect: &Option<Map<String, Value>>,
) -> Result<(), String> {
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
            // the entries of `params.objects` carry numbers, as the kernel's do
            let want = as_text(want)
                .parse::<u64>()
                .map_or_else(|_| want.clone(), |n| json!(n));
            return Err(version_changed(
                host,
                id,
                &want,
                current,
                "the object changed since it was read",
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
/// step's group `lead` with its membership in `participants`, the step, its read room and its step
/// room, with the assignments in the rooms. Just before the rooms are deleted, the last call reads
/// them again and refuses with `projects.rooms_not_empty` if something lies only there (it came
/// after the move, or the cursor skipped it): nothing is deleted that was not moved. What lies
/// there and elsewhere as well loses its placement with the rooms; when that would go past the
/// budget, those placements are ended first, over calls of their own (`settle_rooms`). Every call
/// first refuses with `projects.out_of_reach` while a room of the step hangs outside `projects`.
/// Every state between two calls is a valid step with less in its rooms and fewer dependencies.
///
/// `expectVersions` is checked by the first call only (without `cursor`), and each entry goes
/// with the order of the first call that writes its object there; calls with `cursor` leave it
/// out. Instead, the cursor carries a mark of the step's own attributes and references (all but
/// its dependencies), and a call with `cursor` refuses with `version.changed` before it writes
/// when the step changed since the previous call (its name, dates, status, lead, …). The order
/// that deletes the step also expects its `_version` as the call read it (the kernel compares only
/// where an order writes the object); each call sends one order.
///
/// Returns `{done, cursor, deletedRoom, moved, removedDependencies}`, the counts of this call.
pub fn remove_step(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = param_str(params, "id").ok_or_else(|| bad_params("id", "give the ID of the step"))?;
    let (phase, expected_mark) = Phase::decode(params)?;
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
    let step_sys = sys.get(id)?;
    // the step as the earlier calls saw it; this call's own writes leave the mark as it is, so
    // it goes on into the cursor this call answers
    let step_mark = mark(&own_data(&sys, id, &step_sys, STEP, &STEP_OWN_ENDS)?);
    check_mark(
        host,
        id,
        expected_mark.as_deref(),
        &step_mark,
        &step_sys,
        "the step changed since its removal began: read it again, decide anew, and call removeStep again without cursor",
    )?;
    let step_rooms: Vec<String> = one_ref(&step_sys, "room")
        .into_iter()
        .chain(one_ref(&step_sys, "attachedRoom"))
        .collect();
    need_reach(
        &sys,
        &mut BTreeSet::new(),
        &project_id,
        Some(id),
        &step_rooms,
    )?;
    let outgoing = all_ends(&sys, id, "successorLinks")?;
    let incoming = all_ends(&sys, id, "predecessorLinks")?;
    let expect = if phase == Phase::Start {
        let mut checked: Vec<&str> = vec![id];
        checked.extend(outgoing.iter().map(String::as_str));
        checked.extend(incoming.iter().map(String::as_str));
        let expect = expected(&without_gone(&sys, params)?, &checked)?;
        check_versions(host, &sys, &expect)?;
        expect
    } else {
        None
    };
    // the order that deletes the step also expects it as this call read it: the kernel compares
    // the version where the order writes the object (it does not check an object the order does
    // not write). A change between two calls meets the mark of the next call
    let expect = guard_version(expect, id, &step_sys);
    let answer = |cursor: Option<Phase>, moved: usize, removed: usize, room: Option<String>| {
        json!({
            "done": cursor.is_none(),
            "cursor": cursor.and_then(|c| c.encode(&step_mark)),
            "deletedRoom": room,
            "moved": moved,
            "removedDependencies": removed,
        })
    };
    // (1) the check. A cursor of a later phase is taken as it comes: what the check guards against
    // the kernel refuses as well (it deletes no step a frozen item points to), and the last call
    // reads the rooms again before it deletes them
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
            known: BTreeSet::new(),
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
    let project = sys.get(&project_id)?;
    let project_room = one_ref(&project, "room").ok_or("project has no project room")?;
    // what lies only in the step's read room goes where only the carrier reads it: in the
    // project's read room it would become a project attachment that nothing links any more
    let attached_root = module_room(&sys, ROOM_ATTACHED)?;
    let rooms: [(Option<String>, Option<String>); 2] = [
        (one_ref(&step_sys, "room"), Some(project_room)),
        (one_ref(&step_sys, "attachedRoom"), attached_root),
    ];
    let own: BTreeSet<String> = step_rooms.iter().cloned().collect();
    let mut gone: BTreeSet<String> = std::iter::once(id.to_string())
        .chain(outgoing.iter().cloned())
        .chain(incoming.iter().cloned())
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
                // child rooms come with the first page (at most 500); one moved is no child any
                // more, so a page read again lists the next ones
                let mut moved_here = 0;
                for child in room_ids(&page, "rooms")
                    .into_iter()
                    .filter(|c| !own.contains(c))
                {
                    if !spend.take(1) {
                        full = true;
                        break;
                    }
                    ops.push(json!({ "op": "move", "id": child, "room": to }));
                    gone.insert(child);
                    moved += 1;
                    moved_here += 1;
                }
                if !full && page["roomsMore"] == true {
                    if moved_here == 0 {
                        // nothing listed can go, so a listing read again would show the same
                        return Err(error(
                            "projects.rooms_not_empty",
                            "the step's room holds more child rooms than one listing shows, and none of those listed can be moved",
                            json!({ "items": [], "total": 0, "complete": false, "room": room }),
                            "move the child rooms out of the step's room first",
                        ));
                    }
                    full = true;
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
                gone.insert(oid.to_string());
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
    // the rooms read again: what lies there and elsewhere as well loses its placement here with
    // the rooms, which counts; too much of it is taken out first, over calls of its own
    let mut last = false;
    if complete {
        let leads = all_ends(&sys, id, "stepLead")?.len();
        let deleted: BTreeSet<String> = std::iter::once(id.to_string())
            .chain(outgoing.iter().cloned())
            .chain(incoming.iter().cloned())
            .collect();
        match settle_rooms(
            &sys,
            &mut spend,
            &step_rooms,
            &own,
            &gone,
            &deleted,
            &mut |_| Ok(false),
            "something came into the step's rooms after it was moved out: call removeStep again without cursor",
            STEP_COST + PER_MEMBER * leads,
        )? {
            Fate::Delete => last = true,
            Fate::Shrink(removes) => {
                moved += removes.len();
                ops.extend(removes);
            }
            Fate::Later => {}
        }
    }
    if last {
        let mut tail = vec![];
        // the group first: while it exists, the hook guardDelete refuses deleting the step
        if let Some(lead) = find_group(&sys, id, LEAD)? {
            for m in lead_memberships(&sys, &lead)? {
                tail.push(json!({ "op": "delete", "id": m }));
                gone.insert(m);
            }
            tail.push(json!({ "op": "delete", "id": lead }));
            gone.insert(lead);
        }
        tail.push(json!({ "op": "delete", "id": id }));
        written.push(id.to_string());
        ops.extend(tail);
        ops.extend(
            step_rooms
                .iter()
                .map(|r| json!({ "op": "delete", "id": r })),
        );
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
/// `cursor`. The phases:
///
/// 1. The checks (`cursor` `check:…`), reading only, over the project and then its steps by ID: no
///    frozen item attached through `concerns` to the project or one of its steps
///    (`projects.has_frozen_items`), and nothing that is not part of the plan lying only in the
///    project's rooms (project room, read room, step rooms and their read rooms, and rooms below
///    them that are none of these; `projects.rooms_not_empty`). A cursor naming a holder that is
///    neither the project nor one of its steps is refused (`projects.bad_params`); one naming a
///    step deleted since starts the checks again.
/// 2. Once they pass, the project is archived as the carrier, unless it is archived already, so
///    that nobody taking part writes while it is taken down, and `removal` is set; that call
///    answers `archived: true` and `cursor: "<mark>:continue"` (a project archived already goes on
///    deleting in the same call).
/// 3. Deleting (`continue`, only while the project is archived): each call deletes as many steps
///    as the budget allows, each with its dependencies, its group `lead` and its two rooms; then
///    the memberships of the group `members`, a page per call; the last call deletes the group
///    `participants`, the project, its read room and its project room. Before a room is deleted it
///    is read again (`projects.rooms_not_empty` if something lies only in the project's rooms),
///    and every call refuses with `projects.out_of_reach` before it writes while a room it would
///    delete hangs outside `projects`.
///
/// Returns `{done, cursor, removedSteps, deletedRooms}` for this call, with `archived: true` and
/// `previousStatus` from the call that archived. `expectVersions` is checked by the first call
/// (without `cursor`) and again by the call that archives, if the caller sends it there too; it
/// goes with the archiving order. The other calls leave it out. Every cursor carries a mark of the
/// project's own attributes and references (all but `steps`), taken after the archiving where the
/// call archives; a call with `cursor` refuses with `version.changed` before it writes when the
/// project changed since the previous call. The archive keeps those taking part from writing, but
/// not an administrator of projects, and the checks before it may take several calls. The orders
/// that write the project (the one that begins the removal, the last one) also expect its
/// `_version` as the call read it; each call sends one order.
///
/// The call in which the checks pass writes a fresh value into the project's `removal`, which the
/// mark covers; taking the project out of the archive clears it (`reopenProject`, the hook
/// `settleAccess`). So a reopen ends the removal for good: no cursor from before goes on, also once
/// the project is archived again. While the checks run, the project's
/// status may still change through the hook `settleProject` (a step done meanwhile): the next call
/// then refuses, and the caller starts again.
pub fn remove_project(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id =
        param_str(params, "id").ok_or_else(|| bad_params("id", "give the ID of the project"))?;
    let (phase, expected_mark) = Phase::decode(params)?;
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
    let bad_cursor = || {
        bad_params(
            "cursor",
            "pass the cursor the previous call answered, or leave it out to start",
        )
    };
    if let Phase::Move(..) = phase {
        return Err(bad_cursor());
    }
    let expect = expected(params, &[id])?;
    let sys = Counted::new(boxed.as_ref());
    let mut spend = Spend::new(&sys);
    let project = sys.get(id)?;
    if phase == Phase::Delete && !archived(&project) {
        // someone reopened the project between two calls, or the checks have not run: that stops
        return Err(error(
            "projects.removal_interrupted",
            "the project was taken out of the archive while it was being removed",
            json!({ "id": id, "status": attr_str(&project, PROJECT, "status") }),
            "call removeProject again without cursor to start the removal anew",
        ));
    }
    // the project as the earlier calls saw it, archived by the call that archived it
    let project_data = own_data(&sys, id, &project, PROJECT, &PROJECT_OWN_ENDS)?;
    let project_mark = mark(&project_data);
    check_mark(
        host,
        id,
        expected_mark.as_deref(),
        &project_mark,
        &project,
        "the project changed since its removal began: read it again, decide anew, and call removeProject again without cursor",
    )?;
    let project_rooms: Vec<String> = one_ref(&project, "room")
        .into_iter()
        .chain(one_ref(&project, "attachedRoom"))
        .collect();
    let mut known = BTreeSet::new();
    need_reach(&sys, &mut known, id, None, &project_rooms)?;
    if phase == Phase::Start {
        check_versions(host, &sys, &expect)?;
    }
    // the orders that write the project (the one that starts the deletion, the last one) also
    // expect it as this call read it: the kernel compares the version where the order writes the
    // object. Each call sends at most one order, so no order expects a version its own call wrote
    let guard = guard_version(None, id, &project);
    let mut steps = all_ends(&sys, id, "steps")?;
    steps.sort_unstable();
    let answer = |cursor: Option<Phase>, removed: usize, rooms: Vec<String>| {
        json!({
            "done": cursor.is_none(),
            "cursor": cursor.and_then(|c| c.encode(&project_mark)),
            "removedSteps": removed,
            "deletedRooms": rooms,
        })
    };
    let mut checker = Checker {
        sys: &sys,
        project: Some((
            id.to_string(),
            project_rooms.clone(),
            steps.iter().cloned().collect(),
        )),
        views: BTreeMap::new(),
        own_room: BTreeMap::new(),
        frozen: vec![],
        frozen_total: 0,
        content: vec![],
        content_total: 0,
        known: BTreeSet::new(),
    };
    // the token and the mark of a removal that begins in this call on a project archived already
    let mut begin: Option<(String, String)> = None;
    if let Phase::Start | Phase::Check(..) = phase {
        let start = match &phase {
            Phase::Check(h, s, at) if h == id || steps.contains(h) => (h.clone(), *s, at.clone()),
            // another object than the project or one of its steps: not a cursor of this removal
            Phase::Check(h, ..) if get_live(&sys, h)?.is_some() => return Err(bad_cursor()),
            // a step deleted since: the checks start again
            _ => (id.to_string(), 0, String::new()),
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
        // the checks passed: this removal begins. A fresh `removal` on the project marks it, so
        // that no cursor of an earlier removal, interrupted by a reopen, goes on with this one
        let token = local("removal", id);
        let begun = with_attrs(
            &project_data,
            &[("status", "archived"), ("removal", token.as_str())],
        );
        if !archived(&project) {
            // the versions the caller read, checked again where the first write happens
            if phase != Phase::Start {
                check_versions(host, &sys, &expect)?;
            }
            sys.order(&with_versions(
                json!([{ "op": "update", "id": id, "types": { PROJECT: { "status": "archived", "removal": token } } }]),
                guard_version(expect, id, &project),
            ))?;
            let mut out = answer(Some(Phase::Delete), 0, vec![]);
            out["cursor"] = json!(Phase::Delete.encode(&mark(&begun)));
            out["archived"] = json!(true);
            out["previousStatus"] = json!(attr_str(&project, PROJECT, "status"));
            return Ok(out);
        }
        // archived already: the mark goes with the first order of the deletion below
        begin = Some((token, mark(&begun)));
    }
    let hint = "move these items to rooms of their own first, or archive the project instead of removing it";
    // (3) deleting, step by step while the budget lasts
    let (mut ops, mut deleted_rooms, mut deps_gone) = (vec![], vec![], BTreeSet::new());
    if let Some((token, _)) = &begin {
        spend.take(1);
        ops.push(json!({ "op": "update", "id": id, "types": { PROJECT: { "removal": token } } }));
    }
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
        let rooms: Vec<String> = one_ref(&v, "attachedRoom")
            .into_iter()
            .chain(one_ref(&v, "room"))
            .collect();
        need_reach(&sys, &mut known, id, Some(step), &rooms)?;
        let mut deps = all_ends(&sys, step, "successorLinks")?;
        deps.extend(all_ends(&sys, step, "predecessorLinks")?);
        let mut step_ops = vec![];
        let mut gone: BTreeSet<String> = BTreeSet::from([step.clone()]);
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
        if !complete {
            break;
        }
        // the rooms read again before anything of the step goes; what lies there and elsewhere
        // as well loses its placement with them, and too much of it is taken out first
        let gone_rooms: BTreeSet<String> = rooms.iter().cloned().collect();
        let mut seen = gone.clone();
        seen.extend(deps_gone.iter().cloned());
        let leads = all_ends(&sys, step, "stepLead")?.len();
        match settle_rooms(
            &sys,
            &mut spend,
            &rooms,
            &gone_rooms,
            &seen,
            &seen,
            &mut |x| checker.is_own_room(x),
            hint,
            STEP_COST + PER_MEMBER * leads,
        )? {
            Fate::Delete => {}
            Fate::Shrink(removes) => {
                ops.extend(removes);
                complete = false;
                break;
            }
            Fate::Later => {
                complete = false;
                break;
            }
        }
        // the group first: while it exists, the hook guardDelete refuses deleting the step
        if let Some(lead) = find_group(&sys, step, LEAD)? {
            for m in lead_memberships(&sys, &lead)? {
                step_ops.push(json!({ "op": "delete", "id": m }));
                gone.insert(m);
            }
            step_ops.push(json!({ "op": "delete", "id": lead }));
            gone.insert(lead);
        }
        step_ops.push(json!({ "op": "delete", "id": step }));
        for r in &rooms {
            step_ops.push(json!({ "op": "delete", "id": r }));
            deleted_rooms.push(r.clone());
        }
        ops.extend(step_ops);
        removed += 1;
        spend.units += 1;
    }
    // (4) once no step is left: the memberships of `members`, a page per call, so that the last
    // order stays small however many take part
    let mut last = complete && spend.room();
    if last && let Some(members) = find_group(&sys, id, MEMBERS)? {
        let page = sys.ends(&members, "memberships", 0, PAGE_SMALL)?;
        if !page.is_empty() {
            last = false;
            for m in page {
                if !spend.take(1) {
                    break;
                }
                ops.push(json!({ "op": "delete", "id": m }));
            }
        }
    }
    // the rooms of the steps deleted in this order are child rooms that go as well
    let gone_rooms: BTreeSet<String> = project_rooms
        .iter()
        .chain(&deleted_rooms)
        .cloned()
        .collect();
    if last {
        let gone = BTreeSet::from([id.to_string()]);
        let managers = all_ends(&sys, id, "projectManager")?.len();
        match settle_rooms(
            &sys,
            &mut spend,
            &project_rooms,
            &gone_rooms,
            &gone,
            &gone,
            &mut |x| checker.is_own_room(x),
            hint,
            PROJECT_COST + PER_MEMBER * managers,
        )? {
            Fate::Delete => {}
            Fate::Shrink(removes) => {
                ops.extend(removes);
                last = false;
            }
            Fate::Later => last = false,
        }
    }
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
        let writes_project = last || begin.is_some();
        sys.order(&with_versions(
            Value::Array(ops),
            if writes_project { guard } else { None },
        ))?;
    }
    let mut out = answer((!last).then_some(Phase::Delete), removed, deleted_rooms);
    if let Some((_, begun_mark)) = &begin
        && !last
    {
        out["cursor"] = json!(Phase::Delete.encode(begun_mark));
    }
    Ok(out)
}
