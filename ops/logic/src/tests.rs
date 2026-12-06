//! Tests against an in-memory host: references with both ends, deletion with parts, and a set of
//! objects the caller may not write (the carrier may).

use super::*;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// Reference name → (end at the holder, holder type, end at the target, part of the target?).
fn reference(name: &str) -> (&'static str, &'static str, bool) {
    match name {
        "projects:Project.projectManager" => ("projectManager", "managedProjects", false),
        "projects:Project.projectMembers" => ("projectMembers", "projectMemberships", false),
        "projects:Project.room" => ("room", "roomProject", false),
        "projects:Step.stepProject" => ("stepProject", "steps", true),
        "projects:Step.stepLead" => ("stepLead", "ledSteps", false),
        "projects:Step.room" => ("room", "roomStep", false),
        "projects:Project.stepRooms" => ("stepRooms", "stepRoomProject", false),
        "projects:Dependency.successor" => ("successor", "predecessorLinks", true),
        "projects:Dependency.predecessor" => ("predecessor", "successorLinks", false),
        "base:Room.parent" => ("parent", "children", false),
        "dms:Document.concerns" => ("concerns", "documents", false),
        "tasks:Task.concerns" => ("concerns", "relatedTasks", false),
        "tasks:Task.parent" => ("parent", "subtasks", true),
        other => panic!("unknown reference {other}"),
    }
}

#[derive(Clone, Default)]
struct Obj {
    room: String,
    types: Vec<(String, bool)>,
    attrs: BTreeMap<String, Map<String, Value>>,
    refs: BTreeMap<String, Vec<String>>,
    /// Ends whose targets are parts of this object (deleted with it).
    parts: BTreeSet<String>,
}

#[derive(Default)]
struct State {
    objects: BTreeMap<String, Obj>,
    next: u32,
    /// Objects the caller may not write (nor delete).
    read_only: BTreeSet<String>,
    /// Objects the caller may write but not delete.
    no_delete: BTreeSet<String>,
    /// Every order as (carrier?, ops).
    log: Vec<(bool, Value)>,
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

impl Fake {
    fn new() -> Self {
        let f = Fake {
            state: RefCell::new(State::default()),
        };
        f.put(
            "room-projects",
            Obj {
                room: "root".into(),
                types: vec![("base:Room".into(), false)],
                ..Default::default()
            },
        );
        f
    }

    fn put(&self, id: &str, o: Obj) {
        self.state.borrow_mut().objects.insert(id.into(), o);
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

    fn link(&self, reference_name: &str, from: &str, to: &str) {
        let (fe, te, part) = reference(reference_name);
        let mut s = self.state.borrow_mut();
        s.objects
            .get_mut(from)
            .unwrap()
            .refs
            .entry(fe.into())
            .or_default()
            .push(to.into());
        let t = s.objects.get_mut(to).unwrap();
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

    fn delete(&self, id: &str) {
        let Some(o) = self.state.borrow().objects.get(id).cloned() else {
            return;
        };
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

    /// A project with room, and steps (name, start, finish, status).
    fn project(&self, steps: &[(&str, &str, &str, &str)]) {
        self.put(
            "room-p",
            Obj {
                room: "room-projects".into(),
                types: vec![("base:Room".into(), false)],
                ..Default::default()
            },
        );
        self.put(
            "p",
            obj(
                PROJECT,
                "room-p",
                json!({ "name": "Alpha", "status": "active" }),
            ),
        );
        self.link("projects:Project.room", "p", "room-p");
        for (id, start, finish, status) in steps {
            let room = format!("room-{id}");
            self.put(
                &room,
                Obj {
                    room: "room-p".into(),
                    types: vec![("base:Room".into(), false)],
                    ..Default::default()
                },
            );
            self.put(
                id,
                obj(
                    STEP,
                    "room-p",
                    json!({ "name": id, "start": start, "finish": finish, "status": status }),
                ),
            );
            self.link("projects:Step.stepProject", id, "p");
            self.link("projects:Step.room", id, &room);
            self.link("projects:Project.stepRooms", "p", &room);
        }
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

impl Host for Handle<'_> {
    fn get(&self, id: &str) -> Result<Value, String> {
        let s = self.fake.state.borrow();
        let o = s.objects.get(id).ok_or_else(|| not_found(id))?;
        Ok(json!({
            "id": id,
            "room": o.room,
            "types": o.types.iter().map(|(t, i)| json!({ "type": t, "implied": i })).collect::<Vec<_>>(),
            "parts": o.attrs.iter().map(|(t, a)| json!({ "type": t, "attributes": a })).collect::<Vec<_>>(),
            "references": o.refs,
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
        let resolve = |created: &Map<String, Value>, x: &str| {
            created
                .get(x)
                .and_then(Value::as_str)
                .unwrap_or(x)
                .to_string()
        };
        let list = if ops.is_object() { &ops["ops"] } else { ops };
        for op in list.as_array().unwrap() {
            match op["op"].as_str().unwrap() {
                "create" => {
                    let id = {
                        let mut s = self.fake.state.borrow_mut();
                        s.next += 1;
                        format!("new{}", s.next)
                    };
                    let room = match op["room"].as_str().unwrap() {
                        "projects" => "room-projects".to_string(),
                        r => r.to_string(),
                    };
                    let (t, a) = op["types"].as_object().unwrap().iter().next().unwrap();
                    self.fake.put(&id, obj(t, &room, a.clone()));
                    created.insert(op["ref"].as_str().unwrap().into(), json!(id));
                }
                "link" => {
                    let (from, to) = (
                        resolve(&created, op["from"].as_str().unwrap()),
                        resolve(&created, op["to"].as_str().unwrap()),
                    );
                    self.fake
                        .link(op["reference"].as_str().unwrap(), &from, &to);
                }
                "unlink" => {
                    let (id, end, target) = (
                        op["id"].as_str().unwrap(),
                        op["end"].as_str().unwrap(),
                        op["target"].as_str().unwrap(),
                    );
                    self.fake.unlink(id, end, target);
                }
                "update" => {
                    let id = op["id"].as_str().unwrap();
                    if !self.carrier && self.fake.state.borrow().read_only.contains(id) {
                        return Err(json!({ "error_id": "rights.denied", "params": { "id": id, "art": "write" } }).to_string());
                    }
                    let mut s = self.fake.state.borrow_mut();
                    let o = s.objects.get_mut(id).ok_or_else(|| not_found(id))?;
                    for (t, vals) in op["types"].as_object().unwrap() {
                        let part = o.attrs.entry(t.clone()).or_default();
                        for (k, v) in vals.as_object().unwrap() {
                            part.insert(k.clone(), v.clone());
                        }
                    }
                }
                "move" => {
                    let mut s = self.fake.state.borrow_mut();
                    s.objects.get_mut(op["id"].as_str().unwrap()).unwrap().room =
                        op["room"].as_str().unwrap().into();
                }
                "delete" => self.fake.delete(op["id"].as_str().unwrap()),
                other => panic!("unknown op {other}"),
            }
        }
        Ok(Value::Object(created))
    }

    fn rooms(&self) -> Result<Value, String> {
        Ok(json!({ "projects": "room-projects" }))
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
            _ => false,
        };
        Ok(!denied)
    }

    fn room_children(&self, room: &str, _limit: u32, _cursor: &str) -> Result<Value, String> {
        let s = self.fake.state.borrow();
        let is_room = |o: &Obj| o.types.iter().any(|(t, _)| t == "base:Room");
        let objects: Vec<Value> = s
            .objects
            .iter()
            .filter(|(_, o)| o.room == room && !is_room(o))
            .map(|(id, _)| json!({ "id": id }))
            .collect();
        let rooms: Vec<Value> = s
            .objects
            .iter()
            .filter(|(_, o)| o.room == room && is_room(o))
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

// ---------- createProject, addStep ----------

#[test]
fn create_project_makes_room_and_moves_project_into_it() {
    let f = Fake::new();
    f.put("mgr", Obj::default());
    let out = dispatch(
        &f.caller(),
        "createProject",
        &json!({ "name": "Alpha", "projectManager": "mgr" }),
    )
    .unwrap();
    let (p, r) = (
        out["project"].as_str().unwrap(),
        out["room"].as_str().unwrap(),
    );
    assert_eq!(f.obj(p).room, r);
    assert_eq!(f.obj(r).room, "room-projects");
    assert_eq!(f.obj(r).refs["parent"], vec!["room-projects"]);
    assert_eq!(f.obj(p).refs["room"], vec![r.to_string()]);
    assert_eq!(f.attr(p, PROJECT, "status"), json!("planned"));
    let orders = f.orders();
    assert!(
        !orders[0].0,
        "the project is created in the caller's identity"
    );
    assert!(
        orders[1..].iter().all(|(carrier, _)| *carrier),
        "rooms and moves as the carrier"
    );
}

#[test]
fn add_step_creates_step_and_room_without_writing_to_the_project() {
    let f = Fake::new();
    f.project(&[]);
    let out = dispatch(
        &f.caller(),
        "addStep",
        &json!({ "project": "p", "name": "Build", "start": "2026-12-01", "finish": "2026-12-05" }),
    )
    .unwrap();
    let (s, r) = (out["step"].as_str().unwrap(), out["room"].as_str().unwrap());
    assert_eq!(f.obj(s).room, "room-p");
    assert_eq!(f.obj(r).room, "room-p");
    assert_eq!(f.obj(s).refs["room"], vec![r.to_string()]);
    assert_eq!(f.obj(s).refs["stepProject"], vec!["p"]);
    assert_eq!(
        f.obj(r).refs["stepRoomProject"],
        vec!["p"],
        "the step room is linked to the project"
    );
    let orders = f.orders();
    assert!(
        !orders[0].0 && orders[0].1[0]["op"] == "create",
        "the caller's first order creates the step"
    );
    let room_order = orders
        .iter()
        .find(|(_, ops)| ops[0]["types"]["base:Room"].is_object())
        .unwrap();
    assert!(
        room_order.0
            && room_order
                .1
                .to_string()
                .contains("projects:Project.stepRooms"),
        "in the order that creates the room"
    );
    assert!(
        !orders
            .iter()
            .any(|(_, ops)| ops.to_string().contains("\"update\"")),
        "no write probe"
    );
}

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

// ---------- addDependency ----------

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

// ---------- checkSchedule ----------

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

// ---------- removeStep, removeProject ----------

#[test]
fn remove_step_deletes_dependencies_moves_items_and_deletes_the_empty_room() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "done"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
        ("s3", "2026-12-09", "2026-12-10", "planned"),
    ]);
    f.dependency("d12", "s1", "s2", 0);
    f.dependency("d23", "s2", "s3", 0);
    f.put("doc", obj(DOCUMENT, "room-s2", json!({ "title": "Plan" })));
    f.link("dms:Document.concerns", "doc", "s2");
    let out = dispatch(&f.caller(), "removeStep", &json!({ "id": "s2" })).unwrap();
    assert_eq!(out, json!({ "deletedRoom": "room-s2", "keptRoom": null }));
    assert!(!f.exists("s2") && !f.exists("d12") && !f.exists("d23"));
    assert!(!f.exists("room-s2"));
    assert_eq!(f.obj("doc").room, "room-p");
    // the caller deletes before the carrier moves
    let orders = f.orders();
    let first_carrier = orders.iter().position(|(c, _)| *c).unwrap();
    assert!(
        orders[..first_carrier]
            .iter()
            .any(|(_, ops)| ops.to_string().contains("\"delete\""))
    );
}

#[test]
fn remove_step_keeps_a_room_with_items_it_may_not_move() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    let mut mail = obj(DOCUMENT, "room-s1", json!({ "title": "Re: plan" }));
    mail.types = vec![("mail:Mail".into(), false)];
    f.put("mail", mail);
    f.link("dms:Document.concerns", "mail", "s1");
    f.put(
        "task",
        obj(TASK, "room-tasks", json!({ "subject": "Parent" })),
    );
    f.put("sub", obj(TASK, "room-s1", json!({ "subject": "Child" })));
    f.link("tasks:Task.parent", "sub", "task");
    f.link("tasks:Task.concerns", "sub", "s1");
    let out = dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap();
    assert_eq!(out, json!({ "deletedRoom": null, "keptRoom": "room-s1" }));
    assert_eq!(
        (f.obj("mail").room.as_str(), f.obj("sub").room.as_str()),
        ("room-s1", "room-s1")
    );
    assert!(f.exists("room-s1"));
}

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
fn remove_step_needs_delete_on_the_step() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.state.borrow_mut().no_delete.insert("s1".into());
    let e = dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    assert!(f.exists("s1") && f.orders().is_empty());
}

#[test]
fn remove_project_deletes_steps_and_empty_rooms_step_rooms_first() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "done"),
        ("s2", "2026-12-06", "2026-12-08", "cancelled"),
    ]);
    f.dependency("d12", "s1", "s2", 0);
    let out = dispatch(&f.caller(), "removeProject", &json!({ "id": "p" })).unwrap();
    assert!(!f.exists("p") && !f.exists("s1") && !f.exists("s2") && !f.exists("d12"));
    assert_eq!(
        out,
        json!({ "deletedRooms": ["room-s1", "room-s2", "room-p"], "keptRooms": [] })
    );
    assert!(!f.exists("room-p") && !f.exists("room-s1"));
    // the step rooms go in one order, the project room in a later one
    let deletes: Vec<Value> = f
        .orders()
        .into_iter()
        .filter(|(c, ops)| *c && ops.to_string().contains("\"delete\""))
        .map(|(_, ops)| ops)
        .collect();
    assert_eq!(
        deletes,
        vec![
            json!([{ "op": "delete", "id": "room-s1" }, { "op": "delete", "id": "room-s2" }]),
            json!([{ "op": "delete", "id": "room-p" }])
        ]
    );
    // the hooks the kernel then calls for the deleted closed steps end quietly
    dispatch(&f.caller(), "settleProject", &json!({ "id": "s1" })).unwrap();
    dispatch(&f.caller(), "onStepDone", &json!({ "id": "s1" })).unwrap();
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
fn remove_project_keeps_rooms_that_still_hold_something() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    f.put(
        "note",
        obj("other:Note", "room-s1", json!({ "text": "left behind" })),
    );
    let out = dispatch(&f.caller(), "removeProject", &json!({ "id": "p" })).unwrap();
    // room-s1 holds an object, so the project room still holds room-s1
    assert_eq!(
        out,
        json!({ "deletedRooms": ["room-s2"], "keptRooms": ["room-s1", "room-p"] })
    );
    assert!(f.exists("room-s1") && f.exists("room-p") && !f.exists("room-s2"));
}

// ---------- fileItem ----------

#[test]
fn file_item_links_and_moves_a_rendered_document() {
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
        json!({ "linked": true, "moved": true, "room": "room-s1" })
    );
    assert_eq!(f.obj("doc").refs["concerns"], vec!["s1"]);
    assert_eq!(f.obj("doc").room, "room-s1");
    // a second call links nothing twice and does not move again
    let out = dispatch(
        &f.caller(),
        "fileItem",
        &json!({ "item": "doc", "target": "s1" }),
    )
    .unwrap();
    assert_eq!(
        out,
        json!({ "linked": false, "moved": false, "reason": "already" })
    );
    assert_eq!(f.obj("doc").refs["concerns"].len(), 1);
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
fn file_item_links_but_does_not_move_subtypes_and_parts() {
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
        json!({ "linked": true, "moved": false, "reason": "subtype" })
    );
    assert_eq!(f.obj("mail").room, "room-mail");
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
fn file_item_to_a_project_moves_into_the_project_room() {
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
}

// ---------- status hooks ----------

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
fn cancelled_and_on_hold_projects_keep_their_status() {
    for status in ["cancelled", "on_hold"] {
        let f = Fake::new();
        f.project(&[("s1", "2026-12-01", "2026-12-05", "done")]);
        f.state
            .borrow_mut()
            .objects
            .get_mut("p")
            .unwrap()
            .attrs
            .get_mut(PROJECT)
            .unwrap()
            .insert("status".into(), json!(status));
        dispatch(&f.caller(), "onStepDone", &json!({ "id": "s1" })).unwrap();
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
        ("fileItem", json!({ "item": "s1", "target": "s1" })),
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

// ---------- checks on the end state (phase commit) ----------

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

// ---------- expected versions ----------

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
fn file_item_already_linked_checks_the_version_on_the_move() {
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
        json!({ "linked": false, "moved": true, "room": "room-s1" })
    );
    let (carrier, ops) = f.orders().last().unwrap().clone();
    assert!(carrier);
    assert_eq!(ops["expectVersions"], json!({ "doc": 4 }));
}

// ---------- project status on moving and deleting steps ----------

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

// ---------- step rooms (rights over _room) ----------

/// A second project `q` with its room, without steps.
fn second_project(f: &Fake) {
    f.put(
        "room-q",
        Obj {
            room: "room-projects".into(),
            types: vec![("base:Room".into(), false)],
            ..Default::default()
        },
    );
    f.put(
        "q",
        obj(
            PROJECT,
            "room-q",
            json!({ "name": "Beta", "status": "active" }),
        ),
    );
    f.link("projects:Project.room", "q", "room-q");
}

#[test]
fn moving_a_step_to_another_project_moves_its_room_along() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    second_project(&f);
    // the kernel ends the old link and makes the new one; the hooks run for both
    f.unlink("s1", "stepProject", "p");
    f.link("projects:Step.stepProject", "s1", "q");
    dispatch(
        &f.caller(),
        "settleProject",
        &json!({ "id": "s1", "on": "unlink", "end": "stepProject", "other": "p" }),
    )
    .unwrap();
    dispatch(
        &f.caller(),
        "settleProject",
        &json!({ "id": "s1", "on": "link", "end": "stepProject", "other": "q" }),
    )
    .unwrap();
    assert_eq!(f.obj("room-s1").refs["stepRoomProject"], vec!["q"]);
    assert!(!f.obj("p").refs["stepRooms"].contains(&"room-s1".to_string()));
    assert_eq!(
        f.obj("room-s1").room,
        "room-p",
        "the room stays where it is in the tree"
    );
    // the same with the link hook first
    f.unlink("s2", "stepProject", "p");
    f.link("projects:Step.stepProject", "s2", "q");
    dispatch(
        &f.caller(),
        "settleProject",
        &json!({ "id": "s2", "on": "link", "end": "stepProject", "other": "q" }),
    )
    .unwrap();
    dispatch(
        &f.caller(),
        "settleProject",
        &json!({ "id": "s2", "on": "unlink", "end": "stepProject", "other": "p" }),
    )
    .unwrap();
    assert_eq!(f.obj("room-s2").refs["stepRoomProject"], vec!["q"]);
    assert!(
        f.orders().iter().all(|(carrier, _)| *carrier),
        "as the carrier"
    );
}

#[test]
fn a_step_without_room_or_already_linked_changes_nothing() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.put("s0", obj(STEP, "room-p", json!({ "name": "s0", "start": "2026-12-01", "finish": "2026-12-01", "status": "planned" })));
    f.link("projects:Step.stepProject", "s0", "p");
    dispatch(
        &f.caller(),
        "settleProject",
        &json!({ "id": "s0", "on": "link", "end": "stepProject", "other": "p" }),
    )
    .unwrap();
    dispatch(
        &f.caller(),
        "settleProject",
        &json!({ "id": "s1", "on": "link", "end": "stepProject", "other": "p" }),
    )
    .unwrap();
    dispatch(
        &f.caller(),
        "settleProject",
        &json!({ "id": "gone", "on": "unlink", "end": "stepProject", "other": "p" }),
    )
    .unwrap();
    assert!(
        !f.orders()
            .iter()
            .any(|(_, ops)| ops.to_string().contains("stepRooms"))
    );
}

#[test]
fn link_step_rooms_links_only_what_is_missing() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    second_project(&f);
    // as from 0.3: no link; and one room still linked to another project
    f.unlink("p", "stepRooms", "room-s1");
    f.unlink("p", "stepRooms", "room-s2");
    f.link("projects:Project.stepRooms", "q", "room-s2");
    let out = dispatch(&f.caller(), "linkStepRooms", &json!({ "project": "p" })).unwrap();
    assert_eq!(out["linked"], json!(2));
    assert_eq!(f.obj("room-s1").refs["stepRoomProject"], vec!["p"]);
    assert_eq!(f.obj("room-s2").refs["stepRoomProject"], vec!["p"]);
    assert!(f.obj("q").refs["stepRooms"].is_empty());
    let n = f.orders().len();
    assert_eq!(
        dispatch(&f.caller(), "linkStepRooms", &json!({ "project": "p" })).unwrap()["linked"],
        json!(0)
    );
    assert_eq!(f.orders().len(), n, "nothing written the second time");
}

#[test]
fn link_step_rooms_needs_write_on_the_project() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.state.borrow_mut().read_only.insert("p".into());
    let e = dispatch(&f.caller(), "linkStepRooms", &json!({ "project": "p" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.not_permitted");
    let e = dispatch(&f.caller(), "linkStepRooms", &json!({ "project": "s1" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.wrong_type");
}

#[test]
fn a_step_room_kept_after_remove_step_stays_linked() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    // something the carrier may not move: a mail
    f.put(
        "m",
        Obj {
            room: "room-s1".into(),
            types: vec![("mail:Mail".into(), false), ("dms:Document".into(), true)],
            ..Default::default()
        },
    );
    let out = dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap();
    assert_eq!(out["keptRoom"], json!("room-s1"));
    assert_eq!(f.obj("room-s1").refs["stepRoomProject"], vec!["p"]);
}

// ---------- stepRooms only for the project's own step rooms ----------

fn link_hook(project: &str, room: &str) -> Value {
    json!({ "phase": "commit", "on": "link", "type": PROJECT, "id": project, "end": "stepRooms", "other": room })
}

#[test]
fn check_schedule_accepts_the_room_of_an_own_step() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    dispatch(&f.caller(), "checkSchedule", &link_hook("p", "room-s1")).unwrap();
    assert!(f.orders().is_empty(), "the check writes nothing");
}

#[test]
fn check_schedule_refuses_a_room_that_is_no_room_of_an_own_step() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    // the project room itself, a room of no step, and the room of a step of another project
    f.put(
        "room-x",
        Obj {
            room: "room-projects".into(),
            types: vec![("base:Room".into(), false)],
            ..Default::default()
        },
    );
    f.put(
        "q",
        obj(
            PROJECT,
            "room-projects",
            json!({ "name": "Beta", "status": "active" }),
        ),
    );
    f.put(
        "room-t",
        Obj {
            room: "room-projects".into(),
            types: vec![("base:Room".into(), false)],
            ..Default::default()
        },
    );
    f.put("t", obj(STEP, "room-projects", json!({ "name": "t", "start": "2026-12-01", "finish": "2026-12-02", "status": "planned" })));
    f.link("projects:Step.stepProject", "t", "q");
    f.link("projects:Step.room", "t", "room-t");
    for room in ["room-p", "room-x", "room-t"] {
        f.link("projects:Project.stepRooms", "p", room);
        let e = dispatch(&f.caller(), "checkSchedule", &link_hook("p", room)).unwrap_err();
        assert!(e.contains("\"projects.foreign_room\""), "{room}: {e}");
        assert!(e.contains("\"status\":422"), "{e}");
    }
    // a link that is gone again by the end of the order needs no check
    dispatch(&f.caller(), "checkSchedule", &link_hook("p", "room-gone")).unwrap();
}

// ---------- project and step rooms stay in the module's room tree ----------

fn room_hook(t: &str, id: &str, room: &str) -> Value {
    json!({ "phase": "commit", "on": "link", "type": t, "id": id, "end": "room", "other": room })
}

/// The fixture's rooms with their parents: the module room, the project room below it, the step
/// rooms below the project room.
fn tree(f: &Fake) {
    f.put(
        "room-projects",
        Obj {
            room: "room-root".into(),
            types: vec![("base:Room".into(), false)],
            ..Default::default()
        },
    );
    f.link("base:Room.parent", "room-p", "room-projects");
    f.link("base:Room.parent", "room-s1", "room-p");
}

#[test]
fn check_schedule_accepts_project_and_step_rooms_in_their_place() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    tree(&f);
    dispatch(
        &f.caller(),
        "checkSchedule",
        &room_hook(PROJECT, "p", "room-p"),
    )
    .unwrap();
    dispatch(
        &f.caller(),
        "checkSchedule",
        &room_hook(STEP, "s1", "room-s1"),
    )
    .unwrap();
    assert!(f.orders().is_empty(), "the check writes nothing");
}

#[test]
fn check_schedule_refuses_project_and_step_rooms_from_elsewhere() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    tree(&f);
    // a room of another module, and a room below the module room that is no room of this project
    f.put(
        "room-dms",
        Obj {
            room: "room-root".into(),
            types: vec![("base:Room".into(), false)],
            ..Default::default()
        },
    );
    f.put(
        "room-y",
        Obj {
            room: "room-projects".into(),
            types: vec![("base:Room".into(), false)],
            ..Default::default()
        },
    );
    f.link("base:Room.parent", "room-y", "room-projects");
    f.unlink("p", "room", "room-p");
    f.link("projects:Project.room", "p", "room-dms");
    let e = dispatch(
        &f.caller(),
        "checkSchedule",
        &room_hook(PROJECT, "p", "room-dms"),
    )
    .unwrap_err();
    assert!(e.contains("\"projects.foreign_room\""), "{e}");
    f.unlink("p", "room", "room-dms");
    f.link("projects:Project.room", "p", "room-p");
    f.unlink("s1", "room", "room-s1");
    f.link("projects:Step.room", "s1", "room-y");
    let e = dispatch(
        &f.caller(),
        "checkSchedule",
        &room_hook(STEP, "s1", "room-y"),
    )
    .unwrap_err();
    assert!(e.contains("\"projects.foreign_room\""), "{e}");
    // the end state counts, not the event: a hook naming the old room refuses as well
    let e = dispatch(
        &f.caller(),
        "checkSchedule",
        &room_hook(STEP, "s1", "room-s1"),
    )
    .unwrap_err();
    assert!(e.contains("\"projects.foreign_room\""), "{e}");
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

#[test]
fn check_schedule_checks_every_trigger_of_an_order() {
    let f = Fake::new();
    f.project(&[
        ("s1", "2026-12-01", "2026-12-05", "planned"),
        ("s2", "2026-12-06", "2026-12-08", "planned"),
    ]);
    tree(&f);
    // update first, then the step's room swapped for the project room
    f.unlink("s1", "room", "room-s1");
    f.link("projects:Step.room", "s1", "room-p");
    let e = dispatch(
        &f.caller(),
        "checkSchedule",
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
    f.unlink("s1", "room", "room-p");
    f.link("projects:Step.room", "s1", "room-s1");
    // two stepRooms links in one order: an own one first, then a foreign room
    f.put(
        "room-q",
        Obj {
            room: "room-projects".into(),
            types: vec![("base:Room".into(), false)],
            ..Default::default()
        },
    );
    f.link("projects:Project.stepRooms", "p", "room-q");
    let e = dispatch(
        &f.caller(),
        "checkSchedule",
        &commit(
            PROJECT,
            "p",
            &[
                ("link", "stepRooms", "room-s1"),
                ("link", "stepRooms", "room-q"),
            ],
        ),
    )
    .unwrap_err();
    assert!(e.contains("\"projects.foreign_room\""), "{e}");
}

#[test]
fn check_schedule_keeps_the_schedule_rules_when_a_room_event_comes_first() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    tree(&f);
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

#[test]
fn check_schedule_accepts_a_room_from_before_step_rooms_below_the_project_room() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    tree(&f);
    f.unlink("p", "stepRooms", "room-s1");
    dispatch(
        &f.caller(),
        "checkSchedule",
        &commit(
            STEP,
            "s1",
            &[("update", "", ""), ("link", "room", "room-s1")],
        ),
    )
    .unwrap();
}

#[test]
fn moving_a_step_needs_write_on_both_projects() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    tree(&f);
    f.put(
        "q",
        obj(
            PROJECT,
            "room-projects",
            json!({ "name": "Beta", "status": "active" }),
        ),
    );
    // the step and its room moved to q, as the order and settleProject leave it
    f.unlink("s1", "stepProject", "p");
    f.link("projects:Step.stepProject", "s1", "q");
    f.unlink("p", "stepRooms", "room-s1");
    f.link("projects:Project.stepRooms", "q", "room-s1");
    let hook = commit(
        STEP,
        "s1",
        &[("unlink", "stepProject", "p"), ("link", "stepProject", "q")],
    );
    f.state.borrow_mut().read_only.insert("q".into());
    let e = dispatch(&f.caller(), "checkSchedule", &hook).unwrap_err();
    assert!(e.contains("\"projects.not_permitted\""), "{e}");
    f.state.borrow_mut().read_only.clear();
    f.state.borrow_mut().read_only.insert("p".into());
    let e = dispatch(&f.caller(), "checkSchedule", &hook).unwrap_err();
    assert!(e.contains("\"projects.not_permitted\""), "{e}");
    f.state.borrow_mut().read_only.clear();
    dispatch(&f.caller(), "checkSchedule", &hook).unwrap();
}
