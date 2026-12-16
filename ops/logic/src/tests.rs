//! Tests against an in-memory host: references with both ends, deletion with parts, placements in
//! several rooms, rooms with their parents, and a set of objects the caller may not write (the
//! carrier may). Only the carrier places, removes and moves.

use super::*;
use std::cell::RefCell;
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
        "base:GroupMembership.group" => ("group", "memberships", false),
        "base:GroupMembership.member" => ("member", "groupMemberships", false),
        "base:Assignment.holder" => ("holder", "assignments", false),
        other => panic!("unknown reference {other}"),
    }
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
    /// Every order as (carrier?, ops).
    log: Vec<(bool, Value)>,
    /// The caller's account, if not `me`.
    caller_as: Option<String>,
    /// Whether orders run the module's hooks `settleAccess` (after) and `guardDelete` (before).
    hooks: bool,
}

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

struct Handle<'a> {
    fake: &'a Fake,
    carrier: bool,
}

fn not_found(id: &str) -> String {
    json!({ "error_id": "object.not_found", "params": { "id": id } }).to_string()
}

fn kernel_error(id: &str, params: Value) -> String {
    json!({ "error_id": id, "params": params }).to_string()
}

fn room_obj(parent: &str) -> Obj {
    Obj {
        room: parent.into(),
        types: vec![("base:Room".into(), false)],
        ..Default::default()
    }
}

impl Fake {
    /// The module rooms: `projects` below the root, `archive` and `attached` below it.
    fn new() -> Self {
        let f = Fake {
            state: RefCell::new(State::default()),
        };
        f.put("room-projects", room_obj("room-root"));
        f.room("room-archive", "room-projects");
        f.room("room-attached", "room-projects");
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

    /// The group named `projects:<owner>:<role>`, if any.
    fn find(&self, owner: &str, role: &str) -> Option<String> {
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

    fn put(&self, id: &str, o: Obj) {
        self.state.borrow_mut().objects.insert(id.into(), o);
    }

    /// A room below `parent`, with its parent link.
    fn room(&self, id: &str, parent: &str) {
        self.put(id, room_obj(parent));
        self.link("base:Room.parent", id, parent);
    }

    fn caller(&self) -> Handle<'_> {
        Handle {
            fake: self,
            carrier: false,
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
        for refs in s.objects.get_mut(target).unwrap().refs.values_mut() {
            refs.retain(|x| x != id);
        }
    }

    /// Hangs a room below another parent, with its parent link.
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
        self.state.borrow().all_rooms(id, 4)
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
            let id_err = if st.whole_rooms(id, 4).iter().any(|r| r == room) {
                "placement.owned"
            } else {
                "object.not_in_room"
            };
            return Err(kernel_error(id_err, json!({ "id": id, "room": room })));
        }
        let mut after = st.objects[id].clone();
        after.drop_own(room);
        let still = !after.placements().is_empty() || !st.whole_rooms(id, 4).is_empty();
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
        let mut s = self.state.borrow_mut();
        s.objects.remove(id);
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
            r => r.to_string(),
        };
        let s = |k: &str| op[k].as_str().map(String::from);
        match op["op"].as_str().unwrap() {
            "create" => {
                let id = {
                    let mut st = self.fake.state.borrow_mut();
                    st.next += 1;
                    format!("new{}", st.next)
                };
                let room = module_room(op["room"].as_str().unwrap());
                let (t, a) = op["types"].as_object().unwrap().iter().next().unwrap();
                self.fake.put(&id, obj(t, &room, a.clone()));
                created.insert(op["ref"].as_str().unwrap().into(), json!(id));
            }
            "link" => {
                let (from, to) = (
                    resolve(created, op["from"].as_str().unwrap()),
                    resolve(created, op["to"].as_str().unwrap()),
                );
                self.fake
                    .link(op["reference"].as_str().unwrap(), &from, &to);
            }
            "unlink" => {
                let (id, end, target) = (s("id").unwrap(), s("end").unwrap(), s("target").unwrap());
                self.fake.unlink(&id, &end, &target);
                // a part that would then lie in no room refuses the order
                if !self.fake.obj(&id).is_room() && self.fake.placed(&id).is_empty() {
                    return Err(kernel_error("object.last_room", json!({ "id": id })));
                }
            }
            "update" => {
                let id = s("id").unwrap();
                if !self.carrier && self.fake.state.borrow().read_only.contains(&id) {
                    return Err(kernel_error(
                        "rights.denied",
                        json!({ "id": id, "art": "write" }),
                    ));
                }
                let mut st = self.fake.state.borrow_mut();
                let o = st.objects.get_mut(&id).ok_or_else(|| not_found(&id))?;
                for (t, vals) in op["types"].as_object().unwrap() {
                    let part = o.attrs.entry(t.clone()).or_default();
                    for (k, v) in vals.as_object().unwrap() {
                        part.insert(k.clone(), v.clone());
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
            "delete" => {
                let id = s("id").unwrap();
                if !self.carrier {
                    let st = self.fake.state.borrow();
                    if st.read_only.contains(&id) || st.no_delete.contains(&id) {
                        return Err(kernel_error(
                            "rights.denied",
                            json!({ "id": id, "art": "delete" }),
                        ));
                    }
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
                            st.all_rooms(oid, 4) == vec![id.clone()]
                        }
                    });
                    if blocked {
                        return Err(kernel_error("room.not_empty", json!({ "id": id })));
                    }
                    for o in st.objects.values_mut().filter(|o| !o.is_room()) {
                        o.drop_own(&id);
                    }
                }
                self.fake.delete(&id);
            }
            other => panic!("unknown op {other}"),
        }
        Ok(())
    }
}

/// The ends whose links and unlinks run the hook `settleAccess`, with the holder's type.
const ACCESS_ENDS: [(&str, &str); 4] = [
    ("projectMembers", PROJECT),
    ("projectManager", PROJECT),
    ("stepLead", STEP),
    ("stepProject", STEP),
];

impl Handle<'_> {
    fn hooks_on(&self) -> bool {
        self.fake.state.borrow().hooks
    }

    /// `guardDelete` before deleting a project or step.
    fn before_hook(&self, op: &Value) -> Option<Value> {
        if !self.hooks_on() || op["op"] != "delete" {
            return None;
        }
        let id = op["id"].as_str()?;
        let o = self.fake.state.borrow().objects.get(id)?.clone();
        let t = [PROJECT, STEP].into_iter().find(|t| o.has(t))?;
        Some(json!({ "phase": "before", "on": "delete", "type": t, "id": id }))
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
            "update" if op["types"].get(PROJECT).is_some() => Some(
                json!({ "phase": "after", "on": "update", "type": PROJECT, "id": op["id"], "op": op }),
            ),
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
        dispatch(self, op, &params).map(|_| ())
    }
}

impl Host for Handle<'_> {
    fn get(&self, id: &str) -> Result<Value, String> {
        let s = self.fake.state.borrow();
        let o = s.objects.get(id).ok_or_else(|| not_found(id))?;
        let rooms = if o.is_room() {
            vec![o.room.clone()]
        } else {
            s.all_rooms(id, 4)
        };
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
                    s.whole_rooms(id, 4)
                        .iter()
                        .map(|r| json!({ "room": r, "origin": "whole" })),
                )
                .collect()
        };
        Ok(json!({
            "id": id,
            "room": rooms.first(),
            "rooms": rooms,
            "placements": placements,
            "types": o.types.iter().filter(|(t, _)| shown(t)).map(|(t, i)| json!({ "type": t, "implied": i })).collect::<Vec<_>>(),
            "parts": o.attrs.iter().map(|(t, a)| json!({ "type": t, "attributes": a })).collect::<Vec<_>>(),
            "references": o.refs,
            "frozen": o.frozen,
        }))
    }

    fn ends(&self, id: &str, end: &str, offset: u32, limit: u32) -> Result<Vec<String>, String> {
        let s = self.fake.state.borrow();
        let o = s.objects.get(id).ok_or_else(|| not_found(id))?;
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
    }

    fn order(&self, ops: &Value) -> Result<Value, String> {
        self.fake
            .state
            .borrow_mut()
            .log
            .push((self.carrier, ops.clone()));
        let mut created = Map::new();
        let list = if ops.is_object() { &ops["ops"] } else { ops };
        let all = list.as_array().unwrap();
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
            if let Some(p) = self.before_hook(op) {
                self.run_hook("guardDelete", p)?;
            }
            self.apply(op, &mut created)?;
            if let Some(p) = self.after_hook(op, &created) {
                self.run_hook("settleAccess", p)?;
            }
        }
        Ok(Value::Object(created))
    }

    fn me(&self) -> String {
        if self.carrier {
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
        let want = filter["equals"]
            .as_object()
            .expect("the fake answers equals only");
        let s = self.fake.state.borrow();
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
        }))
    }

    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        let s = self.fake.state.borrow();
        if !s.objects.contains_key(id) {
            return Ok(false);
        }
        if self.carrier {
            return Ok(true);
        }
        let denied = match art.split('@').next().unwrap() {
            "write" => s.read_only.contains(id),
            "delete" => s.read_only.contains(id) || s.no_delete.contains(id),
            "read" => s.no_read.contains(id),
            _ => false,
        };
        Ok(!denied)
    }

    fn room_children(&self, room: &str, _limit: u32, _cursor: &str) -> Result<Value, String> {
        let s = self.fake.state.borrow();
        let objects: Vec<Value> = s
            .objects
            .iter()
            .filter(|(id, o)| !o.is_room() && s.all_rooms(id, 4).iter().any(|r| r == room))
            .map(|(id, _)| json!({ "id": id }))
            .collect();
        let rooms: Vec<Value> = s
            .objects
            .iter()
            .filter(|(_, o)| o.is_room() && o.room == room)
            .map(|(id, _)| json!({ "id": id }))
            .collect();
        Ok(json!({ "objects": objects, "rooms": rooms, "roomsMore": false, "next": null }))
    }

    fn system(&self) -> Result<Box<dyn Host + '_>, String> {
        Ok(Box::new(Handle {
            fake: self.fake,
            carrier: true,
        }))
    }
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

/// A commit hook as the kernel calls it: the first event at the top level, all in `triggers`.
fn commit(t: &str, id: &str, events: &[(&str, &str, &str)]) -> Value {
    let ts: Vec<Value> = events
        .iter()
        .map(|(on, end, other)| {
            let mut e = json!({ "phase": "commit", "on": on, "type": t, "id": id });
            if !end.is_empty() {
                e["end"] = json!(end);
                e["other"] = json!(other);
            }
            e
        })
        .collect();
    let mut p = ts[0].clone();
    p["triggers"] = json!(ts);
    p
}

fn check(f: &Fake, hook: &Value) -> Result<Value, String> {
    dispatch(&f.caller(), "checkSchedule", hook)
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
    assert_eq!(f.attr(p, PROJECT, "status"), json!("planned"));
    let orders = f.orders();
    assert!(
        !orders[0].0,
        "the project is created in the caller's identity"
    );
    assert!(
        orders[1..].iter().all(|(carrier, _)| *carrier),
        "rooms, groups and moves as the carrier"
    );
    // the end state keeps the room rules and the manager rule
    check(
        &f,
        &commit(
            PROJECT,
            p,
            &[
                ("create", "", ""),
                ("link", "room", r),
                ("link", "attachedRoom", &read),
            ],
        ),
    )
    .unwrap();
}

#[test]
fn create_project_builds_groups_memberships_and_assignments() {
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
        out["room"].as_str().unwrap().to_string(),
    );
    let read = f.refs(p, "attachedRoom")[0].clone();
    let members = f.find(p, "members").expect("group members");
    let manager = f.find(p, "manager").expect("group manager");
    let participants = f.find(p, "participants").expect("group participants");
    for g in [&members, &manager, &participants] {
        assert_eq!(f.obj(g).room, r, "groups lie in the project room");
    }
    assert_eq!(f.members(&members), vec!["ann"]);
    assert_eq!(f.members(&manager), vec!["me"]);
    let mut inside = f.members(&participants);
    inside.sort();
    let mut want = vec![members.clone(), manager.clone()];
    want.sort();
    assert_eq!(inside, want);
    let pair = |p: &str, room: &str| (p.to_string(), room.to_string());
    assert_eq!(
        f.assignments(&members),
        vec![
            pair("projects:member", &r),
            pair("projects:attachedReader", &read)
        ]
    );
    assert_eq!(
        f.assignments(&manager),
        vec![
            pair("projects:manager", &r),
            pair("projects:attachedReader", &read)
        ]
    );
    assert_eq!(
        f.assignments(&participants),
        vec![pair("projects:planReader", &r)]
    );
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
    let created = commit(PROJECT, &p, &[("create", "", "")]);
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
    relink(&f, &p, "projects:Project.projectManager", "dept");
    check(&f, &created).unwrap();
    // an administrator of projects names anyone
    relink(&f, &p, "projects:Project.projectManager", "bob");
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
        .order(&json!([{ "op": "create", "ref": "p", "room": "room-x", "types": { PROJECT: { "name": "X", "status": "planned" } } }]))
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
    check(
        &f,
        &commit(
            STEP,
            s,
            &[
                ("create", "", ""),
                ("link", "stepProject", "p"),
                ("link", "room", r),
            ],
        ),
    )
    .unwrap();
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
    let orders = f.orders();
    assert_eq!(orders.len(), 1);
    assert!(orders[0].0, "as the carrier");
    assert_eq!(orders[0].1["expectVersions"], json!({ "s1": 3 }));
    // the own placement in the old project room ends only once the step is no longer a part there
    let ops: Vec<(String, String)> = orders[0].1["ops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            (
                o["op"].as_str().unwrap().to_string(),
                o["room"]
                    .as_str()
                    .or(o["id"].as_str())
                    .or(o["from"].as_str())
                    .unwrap()
                    .to_string(),
            )
        })
        .collect();
    let want: Vec<(String, String)> = [
        ("place", "room-q"),
        ("unlink", "s1"),
        ("link", "s1"),
        ("remove", "room-p"),
        ("move", "room-q"),
        ("move", "att-q"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect();
    assert_eq!(ops, want);
    // the end state passes the commit check for a caller who writes both projects
    check(
        &f,
        &commit(
            STEP,
            "s1",
            &[("unlink", "stepProject", "p"), ("link", "stepProject", "q")],
        ),
    )
    .unwrap();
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
    assert_eq!(error_id(&e), "projects.not_permitted");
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

// ---------- checkSchedule: who changes the plan ----------

#[test]
fn check_schedule_relinking_a_step_needs_write_on_both_projects() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.project_named("q", "active");
    dispatch(
        &f.caller(),
        "moveStep",
        &json!({ "step": "s1", "project": "q" }),
    )
    .unwrap();
    let hook = commit(
        STEP,
        "s1",
        &[("unlink", "stepProject", "p"), ("link", "stepProject", "q")],
    );
    for read_only in ["p", "q"] {
        f.state.borrow_mut().read_only = BTreeSet::from([read_only.to_string()]);
        let e = check(&f, &hook).unwrap_err();
        assert_eq!(
            (error_id(&e).as_str(), status(&e)),
            ("projects.not_permitted", 404)
        );
    }
    f.state.borrow_mut().read_only.clear();
    check(&f, &hook).unwrap();
}

#[test]
fn check_schedule_refuses_a_step_relinked_without_its_rooms() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.project_named("q", "active");
    f.unlink("s1", "stepProject", "p");
    f.link("projects:Step.stepProject", "s1", "q");
    let e = check(
        &f,
        &commit(
            STEP,
            "s1",
            &[("unlink", "stepProject", "p"), ("link", "stepProject", "q")],
        ),
    )
    .unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_room");
    assert!(hint(&e).contains("moveStep"), "{e}");
}

#[test]
fn check_schedule_dependency_changes_need_write_on_the_project() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.dependency("d", "s1", "s2", 0);
    // a lead writes the successor, but not the project
    f.state.borrow_mut().read_only.insert("p".into());
    for hook in [
        commit(
            DEPENDENCY,
            "d",
            &[
                ("create", "", ""),
                ("link", "successor", "s2"),
                ("link", "predecessor", "s1"),
            ],
        ),
        commit(DEPENDENCY, "d", &[("update", "", "")]),
        commit(DEPENDENCY, "d", &[("link", "predecessor", "s1")]),
    ] {
        let e = check(&f, &hook).unwrap_err();
        assert_eq!(
            (error_id(&e).as_str(), status(&e)),
            ("projects.not_permitted", 404)
        );
    }
    // the lead's own step is no change of the plan's dependencies
    check(&f, &commit(STEP, "s2", &[("update", "", "")])).unwrap();
    f.state.borrow_mut().read_only.clear();
    check(&f, &commit(DEPENDENCY, "d", &[("update", "", "")])).unwrap();
}

// ---------- checkSchedule: rooms in their place ----------

#[test]
fn check_schedule_accepts_project_and_step_rooms_in_their_place() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    check(&f, &commit(PROJECT, "p", &[("update", "", "")])).unwrap();
    check(
        &f,
        &commit(PROJECT, "p", &[("link", "attachedRoom", "att-p")]),
    )
    .unwrap();
    check(&f, &commit(STEP, "s1", &[("link", "room", "room-s1")])).unwrap();
    check(
        &f,
        &commit(STEP, "s1", &[("link", "attachedRoom", "att-s1")]),
    )
    .unwrap();
    assert!(f.orders().is_empty(), "the check writes nothing");
}

#[test]
fn check_schedule_refuses_project_rooms_out_of_place() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.project_named("q", "active");
    f.put("room-dms", room_obj("room-root"));
    f.room("room-y", "room-projects");
    let hook = commit(PROJECT, "p", &[("update", "", "")]);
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
fn check_schedule_an_archived_project_room_lies_below_the_archive() {
    let f = Fake::new();
    f.project(&[]);
    let hook = commit(PROJECT, "p", &[("update", "", "")]);
    f.set("p", PROJECT, "status", json!("archived"));
    let e = check(&f, &hook).unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_room");
    assert!(hint(&e).contains("projects/archive"), "{e}");
    f.rehang("room-p", "room-archive");
    check(&f, &hook).unwrap();
    f.set("p", PROJECT, "status", json!("active"));
    assert_eq!(
        error_id(&check(&f, &hook).unwrap_err()),
        "projects.foreign_room"
    );
}

#[test]
fn check_schedule_refuses_step_rooms_out_of_place() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.room("room-y", "room-p");
    f.room("att-x", "room-p");
    let room_hook = commit(STEP, "s1", &[("link", "room", "x")]);
    // the project room, another step's room
    for room in ["room-p", "room-s2"] {
        relink(&f, "s1", "projects:Step.room", room);
        let e = check(&f, &room_hook).unwrap_err();
        assert_eq!(error_id(&e), "projects.foreign_room", "{room}");
    }
    // a room below the project room that is no one else's is in place
    relink(&f, "s1", "projects:Step.room", "room-y");
    check(&f, &room_hook).unwrap();
    let read_hook = commit(STEP, "s1", &[("link", "attachedRoom", "x")]);
    // the project's read room, another step's read room, a room below the project room
    for room in ["att-p", "att-s2", "att-x"] {
        relink(&f, "s1", "projects:Step.attachedRoom", room);
        let e = check(&f, &read_hook).unwrap_err();
        assert_eq!(error_id(&e), "projects.foreign_room", "{room}");
    }
}

#[test]
fn check_schedule_checks_every_trigger_of_an_order() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    relink(&f, "s1", "projects:Step.room", "room-p");
    // a plain update does not look at the rooms; the room event later in the order does
    check(&f, &commit(STEP, "s1", &[("update", "", "")])).unwrap();
    let e = check(
        &f,
        &commit(
            STEP,
            "s1",
            &[
                ("update", "", ""),
                ("unlink", "room", "room-s1"),
                ("link", "room", "room-p"),
            ],
        ),
    )
    .unwrap_err();
    assert!(e.contains("\"projects.foreign_room\""), "{e}");
}

// ---------- removeStep, removeProject ----------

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
    f.link("dms:Document.concerns", "doc", "s2");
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
        json!({ "done": true, "deletedRoom": "room-s2", "moved": 3, "removedDependencies": 1 })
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

#[test]
fn remove_step_needs_only_write_on_the_project() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.state.borrow_mut().no_delete.insert("s1".into());
    dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap();
    assert!(!f.exists("s1") && !f.exists("room-s1") && !f.exists("att-s1"));
}

#[test]
fn remove_project_deletes_steps_dependencies_and_all_rooms_children_first() {
    let f = Fake::new();
    f.admin();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "done"),
        ("s2", "2026-12-06", "2026-12-08", "cancelled"),
    ]);
    f.dependency("d12", "s1", "s2", 0);
    // an item that also lies elsewhere only loses this placement
    f.put(
        "shared",
        obj(DOCUMENT, "room-dms", json!({ "title": "Offer" })),
    );
    f.place("shared", "att-s1");
    let out = dispatch(&f.caller(), "removeProject", &json!({ "id": "p" })).unwrap();
    assert_eq!(
        out,
        json!({ "done": true, "removedSteps": 2, "deletedRooms": ["att-s1", "att-s2", "room-s1", "room-s2", "att-p", "room-p"] })
    );
    for id in [
        "p", "s1", "s2", "d12", "att-s1", "att-s2", "room-s1", "room-s2", "att-p", "room-p",
    ] {
        assert!(!f.exists(id), "{id}");
    }
    assert_eq!(f.placed("shared"), vec!["room-dms"]);
    let orders = f.orders();
    assert_eq!(orders.len(), 1);
    assert!(orders[0].0, "as the carrier, in one order");
    // the hooks the kernel then calls for the deleted closed steps end quietly
    dispatch(&f.caller(), "settleProject", &json!({ "id": "s1" })).unwrap();
    dispatch(&f.caller(), "onStepDone", &json!({ "id": "s1" })).unwrap();
}

#[test]
fn remove_project_refuses_while_own_content_lies_only_in_its_rooms() {
    let f = Fake::new();
    f.admin();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.put(
        "note",
        obj("other:Note", "room-s1", json!({ "text": "left behind" })),
    );
    f.put(
        "both",
        obj(DOCUMENT, "room-p", json!({ "title": "Minutes" })),
    );
    f.place("both", "att-s1");
    f.put(
        "shared",
        obj(DOCUMENT, "room-dms", json!({ "title": "Offer" })),
    );
    f.place("shared", "room-p");
    f.room("room-z", "att-p");
    // an object without explicit types is no part of the plan
    f.put(
        "bare",
        Obj {
            room: "room-p".into(),
            ..Default::default()
        },
    );
    let e = dispatch(&f.caller(), "removeProject", &json!({ "id": "p" })).unwrap_err();
    assert_eq!(
        (error_id(&e).as_str(), status(&e)),
        ("projects.rooms_not_empty", 409)
    );
    let params = &serde_json::from_str::<Value>(&e).unwrap()["params"];
    let mut items: Vec<String> = serde_json::from_value(params["items"].clone()).unwrap();
    items.sort();
    assert_eq!(items, vec!["bare", "both", "note", "room-z"]);
    assert_eq!(params["total"], json!(4));
    assert!(f.exists("p") && f.orders().is_empty());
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
fn settle_attachments_keeps_the_last_placement_and_one_through_concerns() {
    let f = Fake::new();
    f.project(&[]);
    f.put("lone", obj(TASK, "att-p", json!({ "subject": "Call" })));
    settle_attachments(&f, PROJECT, "p", "unlink", "lone").unwrap();
    assert_eq!(f.placed("lone"), vec!["att-p"]);
    f.put(
        "doc",
        obj(DOCUMENT, "room-dms", json!({ "title": "Offer" })),
    );
    f.place("doc", "att-p");
    f.link("dms:Document.concerns", "doc", "p");
    settle_attachments(&f, PROJECT, "p", "unlink", "doc").unwrap();
    assert_eq!(f.placed("doc"), vec!["room-dms", "att-p"]);
    assert!(f.orders().is_empty());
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
fn cancelled_on_hold_and_archived_projects_keep_their_status() {
    for status in ["cancelled", "on_hold", "archived"] {
        let f = Fake::new();
        f.project(&[("s1", "2026-12-01", "2026-12-05", "done")]);
        f.set("p", PROJECT, "status", json!(status));
        dispatch(&f.caller(), "onStepDone", &json!({ "id": "s1" })).unwrap();
        dispatch(&f.caller(), "settleProject", &json!({ "id": "s1" })).unwrap();
        assert_eq!(f.attr("p", PROJECT, "status"), json!(status));
    }
}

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
        ("removeProject", json!({})),
        ("fileItem", json!({ "item": "s1", "target": "s1" })),
        ("settleAttachments", attach_hook(PROJECT, "p", "link", "s1")),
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
fn create_project_refuses_many_members_and_an_archived_start() {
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
    assert!(hint(&e).contains("projectMembers afterwards"), "{e}");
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
fn file_item_leaves_a_frozen_item_linked_through_concerns() {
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
        json!({ "linked": false, "placed": false, "reason": "frozen" })
    );
    assert!(f.refs("s1", "attachments").is_empty());
    assert!(f.orders().is_empty());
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

// ---------- checkSchedule: schedule rules ----------

#[test]
fn check_schedule_rules() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.dependency("d", "s1", "s2", 0);
    let check = |id: &str, t: &str| {
        dispatch(
            &f.caller(),
            "checkSchedule",
            &json!({ "phase": "after", "on": "update", "type": t, "id": id }),
        )
    };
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
    assert_eq!(rule(&check("dx", DEPENDENCY).unwrap_err()), "project");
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
    // a lag of -1 makes it valid again, and a changed lag is checked through the dependency hook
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
    assert_eq!(rule(&check("d", DEPENDENCY).unwrap_err()), "dependency");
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
fn check_schedule_reads_as_carrier_and_ignores_deleted_steps() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    dispatch(
        &f.caller(),
        "checkSchedule",
        &json!({ "type": STEP, "id": "gone" }),
    )
    .unwrap();
    assert!(f.orders().is_empty(), "the check writes nothing");
}

#[test]
fn check_schedule_on_a_dependency_refuses_self_duplicate_and_cycle() {
    let commit = |f: &Fake, id: &str| {
        dispatch(
            &f.caller(),
            "checkSchedule",
            &json!({ "phase": "commit", "on": "link", "type": DEPENDENCY, "id": id, "end": "successor", "triggers": ["link"] }),
        )
    };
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
fn check_schedule_sees_only_the_end_state() {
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
        dispatch(&f.caller(), "checkSchedule", &json!({ "phase": "commit", "on": "update", "type": STEP, "id": id, "triggers": ["update"] })).unwrap();
    }
}

#[test]
fn check_schedule_keeps_the_schedule_rules_when_a_room_event_comes_first() {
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
    let e = dispatch(
        &f.caller(),
        "checkSchedule",
        &commit(
            STEP,
            "s1",
            &[("link", "room", "room-s1"), ("update", "", "")],
        ),
    )
    .unwrap_err();
    assert!(e.contains("\"projects.schedule_violated\""), "{e}");
}

// ---------- removing, rights, versions, status ----------

#[test]
fn remove_step_leaves_the_project_status_to_the_hooks() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "done"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    dispatch(&f.caller(), "removeStep", &json!({ "id": "s2" })).unwrap();
    assert_eq!(f.attr("p", PROJECT, "status"), json!("active"));
    // the kernel then calls settleProject for the step that left @openSteps by being deleted
    let old = json!({ "id": "s2", "references": { "stepProject": ["p"] } });
    dispatch(&f.caller(), "settleProject", &json!({ "phase": "after", "on": "leave", "filter": "@openSteps", "type": STEP, "id": "s2", "deleted": true, "old": old })).unwrap();
    assert_eq!(f.attr("p", PROJECT, "status"), json!("done"));
}

#[test]
fn remove_refused_without_write_on_the_project() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.state.borrow_mut().read_only.insert("p".into());
    assert_eq!(
        error_id(&dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap_err()),
        "projects.not_permitted"
    );
    assert_eq!(
        error_id(&dispatch(&f.caller(), "removeProject", &json!({ "id": "p" })).unwrap_err()),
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
fn step_done_sets_progress_and_project_status() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "done"),
        ("s2", "2026-12-06", "2026-12-08", "cancelled"),
    ]);
    dispatch(&f.caller(), "onStepDone", &json!({ "id": "s1" })).unwrap();
    assert_eq!(f.attr("s1", STEP, "progress"), json!(100));
    assert_eq!(f.attr("p", PROJECT, "status"), json!("done"));
    // nothing to do the second time
    let n = f.orders().len();
    dispatch(&f.caller(), "onStepDone", &json!({ "id": "s1" })).unwrap();
    assert_eq!(f.orders().len(), n);
}

#[test]
fn reopening_or_cancelling_the_last_done_step_reopens_the_project() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "done"),
        ("s2", "2026-12-06", "2026-12-08", "cancelled"),
    ]);
    dispatch(&f.caller(), "settleProject", &json!({ "id": "s1" })).unwrap();
    assert_eq!(f.attr("p", PROJECT, "status"), json!("done"));
    f.state
        .borrow_mut()
        .objects
        .get_mut("s1")
        .unwrap()
        .attrs
        .get_mut(STEP)
        .unwrap()
        .insert("status".into(), json!("cancelled"));
    dispatch(&f.caller(), "settleProject", &json!({ "id": "s1" })).unwrap();
    assert_eq!(f.attr("p", PROJECT, "status"), json!("active"));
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

#[test]
fn moving_a_step_to_another_project_settles_both() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "done"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.put(
        "q",
        obj(
            PROJECT,
            "room-projects",
            json!({ "name": "Beta", "status": "done" }),
        ),
    );
    // s2 is linked to q instead of p: p is left with done steps only, q gets an open one
    f.state
        .borrow_mut()
        .objects
        .get_mut("s2")
        .unwrap()
        .refs
        .insert("stepProject".into(), vec!["q".into()]);
    f.state
        .borrow_mut()
        .objects
        .get_mut("p")
        .unwrap()
        .refs
        .get_mut("steps")
        .unwrap()
        .retain(|x| x != "s2");
    f.state
        .borrow_mut()
        .objects
        .get_mut("q")
        .unwrap()
        .refs
        .insert("steps".into(), vec!["s2".into()]);
    dispatch(&f.caller(), "settleProject", &json!({ "phase": "after", "on": "unlink", "type": STEP, "id": "s2", "end": "stepProject", "other": "p" })).unwrap();
    dispatch(&f.caller(), "settleProject", &json!({ "phase": "after", "on": "link", "type": STEP, "id": "s2", "end": "stepProject", "other": "q" })).unwrap();
    assert_eq!(f.attr("p", PROJECT, "status"), json!("done"));
    assert_eq!(f.attr("q", PROJECT, "status"), json!("active"));
}

#[test]
fn a_deleted_step_without_a_readable_old_state_settles_nothing() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "done")]);
    dispatch(&f.caller(), "settleProject", &json!({ "on": "leave", "type": STEP, "id": "gone", "deleted": true, "old": { "references": {} } })).unwrap();
    dispatch(
        &f.caller(),
        "settleProject",
        &json!({ "on": "leave", "type": STEP, "id": "gone", "deleted": true }),
    )
    .unwrap();
    assert!(f.orders().is_empty());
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
        &json!({ "name": "Alpha", "projectManager": "me", "projectMembers": ["ann"], "status": "active" }),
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

#[test]
fn add_step_builds_the_group_lead_and_its_assignments() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let room = f.refs(&s, "room")[0].clone();
    let read = f.refs(&s, "attachedRoom")[0].clone();
    let lead = f.find(&s, "lead").expect("group lead");
    assert_eq!(f.obj(&lead).room, room);
    assert_eq!(f.members(&lead), vec!["lee"]);
    assert_eq!(
        f.assignments(&lead),
        vec![
            ("projects:lead".to_string(), room.clone()),
            ("projects:attachedReader".to_string(), read)
        ]
    );
    let participants = f.find(&p, "participants").unwrap();
    assert!(f.members(&participants).contains(&lead));
    // the step lies of its own in the project room only
    let own = f.obj(&s).placements();
    assert_eq!(own, f.refs(&p, "room"));
}

#[test]
fn links_at_members_manager_and_lead_make_and_end_one_membership() {
    let f = Fake::new();
    let (p, s) = built(&f);
    f.put("bo", obj("base:PersonAccount", "room-root", json!({})));
    let members = f.find(&p, "members").unwrap();
    let lead = f.find(&s, "lead").unwrap();
    let sys = f.caller();
    sys.order(&json!([{ "op": "link", "reference": "projects:Project.projectMembers", "from": p, "to": "bo" }])).unwrap();
    assert_eq!(f.members(&members), vec!["ann", "bo"]);
    sys.order(&json!([{ "op": "unlink", "id": p, "end": "projectMembers", "target": "ann" }]))
        .unwrap();
    assert_eq!(f.members(&members), vec!["bo"]);
    sys.order(&json!([{ "op": "unlink", "id": s, "end": "stepLead", "target": "lee" }]))
        .unwrap();
    assert!(f.members(&lead).is_empty());
    sys.order(
        &json!([{ "op": "link", "reference": "projects:Step.stepLead", "from": s, "to": "bo" }]),
    )
    .unwrap();
    assert_eq!(f.members(&lead), vec!["bo"]);
    // unlinking what is not a member is no error
    dispatch(&f.caller(), "settleAccess", &json!({ "phase": "after", "on": "unlink", "type": PROJECT, "id": p, "end": "projectMembers", "other": "nobody" })).unwrap();
}

#[test]
fn archiving_blocks_participants_and_reopen_lifts_it() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let participants = f.find(&p, "participants").unwrap();
    let room = f.refs(&p, "room")[0].clone();
    let blocked = |f: &Fake| {
        f.assignments(&participants)
            .contains(&("projects:archived".to_string(), room.clone()))
    };
    f.caller()
        .order(
            &json!([{ "op": "update", "id": p, "types": { PROJECT: { "status": "archived" } } }]),
        )
        .unwrap();
    assert!(blocked(&f));
    // a second update keeps one block
    f.caller()
        .order(&json!([{ "op": "update", "id": p, "types": { PROJECT: { "name": "Alpha 2" } } }]))
        .unwrap();
    assert_eq!(
        f.assignments(&participants)
            .iter()
            .filter(|(x, _)| x == "projects:archived")
            .count(),
        1
    );
    // the manager reopens it even though the block stops its write
    f.state.borrow_mut().read_only.insert(p.clone());
    let out = dispatch(&f.caller(), "reopenProject", &json!({ "project": p })).unwrap();
    assert_eq!(
        out,
        json!({ "project": p, "status": "active", "reopened": true })
    );
    assert!(!blocked(&f));
    let again = dispatch(
        &f.caller(),
        "reopenProject",
        &json!({ "project": p, "status": "planned" }),
    )
    .unwrap();
    assert_eq!(again["reopened"], json!(false));
    assert_eq!(f.attr(&p, PROJECT, "status"), json!("active"));
}

#[test]
fn reopen_project_only_for_the_manager_group_or_an_admin() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.caller()
        .order(
            &json!([{ "op": "update", "id": p, "types": { PROJECT: { "status": "archived" } } }]),
        )
        .unwrap();
    // `me` leaves the group manager
    f.caller()
        .order(&json!([{ "op": "unlink", "id": p, "end": "projectManager", "target": "me" }]))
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
        &json!({ "name": "Beta", "projectManager": "me", "status": "active" }),
    )
    .unwrap()["project"]
        .as_str()
        .unwrap()
        .to_string();
    let lead = f.find(&s, "lead").unwrap();
    dispatch(&f.caller(), "moveStep", &json!({ "step": s, "project": q })).unwrap();
    assert!(
        !f.members(&f.find(&p, "participants").unwrap())
            .contains(&lead)
    );
    assert!(
        f.members(&f.find(&q, "participants").unwrap())
            .contains(&lead)
    );
    assert_eq!(f.obj(&s).placements(), f.refs(&q, "room"));
}

#[test]
fn deleting_past_the_operations_is_refused_and_the_operations_delete() {
    let f = Fake::new();
    let (p, s) = built(&f);
    let caller = f.caller();
    let sys = caller.system().unwrap();
    for id in [&s, &p] {
        let e = sys
            .order(&json!([{ "op": "delete", "id": id }]))
            .unwrap_err();
        assert_eq!(
            (error_id(&e), status(&e)),
            ("projects.use_operation".into(), 409),
            "{id}"
        );
    }
    let lead = f.find(&s, "lead").unwrap();
    let step_room = f.refs(&s, "room")[0].clone();
    dispatch(&f.caller(), "removeStep", &json!({ "id": s })).unwrap();
    assert!(!f.exists(&s) && !f.exists(&lead) && !f.exists(&step_room));
    assert!(
        f.members(&f.find(&p, "participants").unwrap()).len() == 2,
        "lead left participants"
    );
    // archived: the manager still removes it; groups and assignments end with the rooms
    f.caller()
        .order(
            &json!([{ "op": "update", "id": p, "types": { PROJECT: { "status": "archived" } } }]),
        )
        .unwrap();
    f.state.borrow_mut().read_only.insert(p.clone());
    dispatch(&f.caller(), "removeProject", &json!({ "id": p })).unwrap();
    assert!(!f.exists(&p));
    assert!(f.find(&p, "participants").is_none() && f.find(&p, "members").is_none());
    assert!(f.assignments("me").is_empty() && f.refs("me", "groupMemberships").is_empty());
}

#[test]
fn check_schedule_refuses_a_step_or_dependency_placed_outside_the_project_room() {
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
    let hook = commit(STEP, "s1", &[("create", "", "")]);
    check(&f, &hook).unwrap();
    f.place("s1", "room-o");
    assert_eq!(
        error_id(&check(&f, &hook).unwrap_err()),
        "projects.foreign_room"
    );
    f.dependency("d", "s1", "s2", 0);
    f.state.borrow_mut().objects.get_mut("d").unwrap().room = "room-o".into();
    let e = check(&f, &commit(DEPENDENCY, "d", &[("create", "", "")])).unwrap_err();
    assert_eq!(error_id(&e), "projects.foreign_room");
}

#[test]
fn a_group_of_the_modules_name_outside_the_owners_room_is_not_the_modules() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let real = f.find(&p, "manager").unwrap();
    // someone makes a group of the same name elsewhere, with a smaller id
    f.room("room-o", "room-projects");
    let name = format!("projects:{p}:manager");
    f.put(
        "aaa-decoy",
        obj("base:Group", "room-o", json!({ "name": name })),
    );
    let caller = f.caller();
    let sys = caller.system().unwrap();
    assert_eq!(
        access::find_group(sys.as_ref(), &p, "manager").unwrap(),
        Some(real.clone())
    );
    // with the real group gone, the decoy is still not taken
    f.delete(&real);
    assert_eq!(
        access::find_group(sys.as_ref(), &p, "manager").unwrap(),
        None
    );
}

#[test]
fn a_link_that_replaces_the_lead_drops_the_old_one_from_the_group() {
    let f = Fake::new();
    let (_, s) = built(&f);
    f.put("bo", obj("base:PersonAccount", "room-root", json!({})));
    let lead = f.find(&s, "lead").unwrap();
    // the kernel replaces the single target without an unlink hook
    relink(&f, &s, "projects:Step.stepLead", "bo");
    dispatch(
        &f.caller(),
        "settleAccess",
        &json!({ "phase": "after", "on": "link", "type": STEP, "id": s, "end": "stepLead", "other": "bo" }),
    )
    .unwrap();
    assert_eq!(f.members(&lead), vec!["bo"]);
}

#[test]
fn projects_admin_counts_only_unmasked_and_at_or_above_the_project() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let (q, _) = built(&f);
    f.put("bob", obj("base:PersonAccount", "room-root", json!({})));
    relink(&f, &p, "projects:Project.projectManager", "bob");
    let created = commit(PROJECT, &p, &[("create", "", "")]);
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
    // ann is a member: write on the project, but no say over who takes part
    f.state.borrow_mut().caller_as = Some("ann".into());
    for (reference, to) in [
        ("projects:Project.projectManager", "ann"),
        ("projects:Project.projectMembers", "eve"),
    ] {
        let e = f
            .caller()
            .order(&json!([{ "op": "link", "reference": reference, "from": p, "to": to }]))
            .unwrap_err();
        assert_eq!(
            (error_id(&e), status(&e)),
            ("projects.not_permitted".into(), 404),
            "{reference}"
        );
    }
    let e = f
        .caller()
        .order(&json!([{ "op": "unlink", "id": p, "end": "projectManager", "target": "me" }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert_eq!(f.members(&manager), vec!["me"]);
    // but a member names a step's lead
    f.caller().order(&json!([{ "op": "link", "reference": "projects:Step.stepLead", "from": s, "to": "eve" }])).unwrap();
    assert!(f.members(&lead).contains(&"eve".to_string()));
    // someone outside the project does not, not even through a new step
    f.state.borrow_mut().caller_as = Some("eve".into());
    let e = f
        .caller()
        .order(&json!([{ "op": "unlink", "id": s, "end": "stepLead", "target": "lee" }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    let room = f.refs(&p, "room")[0].clone();
    let e = f
        .caller()
        .order(&json!([
            { "op": "create", "ref": "t", "room": room, "types": { STEP: { "name": "T", "start": "2026-12-01", "finish": "2026-12-02", "status": "planned" } } },
            { "op": "link", "reference": "projects:Step.stepLead", "from": "t", "to": "eve" },
            { "op": "link", "reference": "projects:Step.stepProject", "from": "t", "to": p },
        ]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}

#[test]
fn a_project_whose_manager_group_is_empty_takes_a_manager_from_anyone_who_writes_it() {
    let f = Fake::new();
    let (p, _) = built(&f);
    f.caller()
        .order(&json!([{ "op": "unlink", "id": p, "end": "projectManager", "target": "me" }]))
        .unwrap();
    f.state.borrow_mut().caller_as = Some("ann".into());
    f.caller().order(&json!([{ "op": "link", "reference": "projects:Project.projectManager", "from": p, "to": "ann" }])).unwrap();
    assert_eq!(f.members(&f.find(&p, "manager").unwrap()), vec!["ann"]);
}

#[test]
fn a_built_project_without_its_manager_group_does_not_open_appointing() {
    let f = Fake::new();
    let (p, _) = built(&f);
    let manager = f.find(&p, "manager").unwrap();
    f.delete(&manager);
    f.state.borrow_mut().caller_as = Some("ann".into());
    let e = f
        .caller()
        .order(&json!([{ "op": "link", "reference": "projects:Project.projectManager", "from": p, "to": "ann" }]))
        .unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
}
