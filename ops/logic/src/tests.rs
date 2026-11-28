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
    /// Objects the caller may not write.
    read_only: BTreeSet<String>,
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
        let f = Fake { state: RefCell::new(State::default()) };
        f.put("room-projects", Obj { room: "root".into(), types: vec![("base:Room".into(), false)], ..Default::default() });
        f
    }

    fn put(&self, id: &str, o: Obj) {
        self.state.borrow_mut().objects.insert(id.into(), o);
    }

    fn caller(&self) -> Handle<'_> {
        Handle { fake: self, carrier: false }
    }

    fn obj(&self, id: &str) -> Obj {
        self.state.borrow().objects.get(id).cloned().unwrap_or_else(|| panic!("no object {id}"))
    }

    fn exists(&self, id: &str) -> bool {
        self.state.borrow().objects.contains_key(id)
    }

    fn attr(&self, id: &str, t: &str, k: &str) -> Value {
        self.obj(id).attrs.get(t).and_then(|a| a.get(k)).cloned().unwrap_or(Value::Null)
    }

    fn link(&self, reference_name: &str, from: &str, to: &str) {
        let (fe, te, part) = reference(reference_name);
        let mut s = self.state.borrow_mut();
        s.objects.get_mut(from).unwrap().refs.entry(fe.into()).or_default().push(to.into());
        let t = s.objects.get_mut(to).unwrap();
        t.refs.entry(te.into()).or_default().push(from.into());
        if part {
            t.parts.insert(te.into());
        }
    }

    fn delete(&self, id: &str) {
        let Some(o) = self.state.borrow().objects.get(id).cloned() else { return };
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
        self.put("room-p", Obj { room: "room-projects".into(), types: vec![("base:Room".into(), false)], ..Default::default() });
        self.put("p", obj(PROJECT, "room-p", json!({ "name": "Alpha", "status": "active" })));
        self.link("projects:Project.room", "p", "room-p");
        for (id, start, finish, status) in steps {
            let room = format!("room-{id}");
            self.put(&room, Obj { room: "room-p".into(), types: vec![("base:Room".into(), false)], ..Default::default() });
            self.put(id, obj(STEP, "room-p", json!({ "name": id, "start": start, "finish": finish, "status": status })));
            self.link("projects:Step.stepProject", id, "p");
            self.link("projects:Step.room", id, &room);
        }
    }

    fn dependency(&self, id: &str, pred: &str, succ: &str, lag: i64) {
        self.put(id, obj(DEPENDENCY, "room-p", json!({ "kind": "finish_start", "lag": lag })));
        self.link("projects:Dependency.successor", id, succ);
        self.link("projects:Dependency.predecessor", id, pred);
    }

    fn orders(&self) -> Vec<(bool, Value)> {
        self.state.borrow().log.clone()
    }
}

fn obj(t: &str, room: &str, attrs: Value) -> Obj {
    let mut o = Obj { room: room.into(), types: vec![(t.into(), false)], ..Default::default() };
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
        Ok(o.refs.get(end).map(|v| v.iter().skip(offset as usize).take(limit as usize).cloned().collect()).unwrap_or_default())
    }

    fn order(&self, ops: &Value) -> Result<Value, String> {
        self.fake.state.borrow_mut().log.push((self.carrier, ops.clone()));
        let mut created = Map::new();
        let resolve = |created: &Map<String, Value>, x: &str| created.get(x).and_then(Value::as_str).unwrap_or(x).to_string();
        for op in ops.as_array().unwrap() {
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
                    let (from, to) = (resolve(&created, op["from"].as_str().unwrap()), resolve(&created, op["to"].as_str().unwrap()));
                    self.fake.link(op["reference"].as_str().unwrap(), &from, &to);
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
                    s.objects.get_mut(op["id"].as_str().unwrap()).unwrap().room = op["room"].as_str().unwrap().into();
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

    fn system(&self) -> Result<Box<dyn Host + '_>, String> {
        Ok(Box::new(Handle { fake: self.fake, carrier: true }))
    }
}

fn error_id(e: &str) -> String {
    serde_json::from_str::<Value>(e).unwrap()["error_id"].as_str().unwrap().to_string()
}

fn rule(e: &str) -> String {
    serde_json::from_str::<Value>(e).unwrap()["params"]["rule"].as_str().unwrap_or("").to_string()
}

fn hint(e: &str) -> String {
    serde_json::from_str::<Value>(e).unwrap()["hint"].as_str().unwrap_or("").to_string()
}

// ---------- createProject, addStep ----------

#[test]
fn create_project_makes_room_and_moves_project_into_it() {
    let f = Fake::new();
    f.put("mgr", Obj::default());
    let out = dispatch(&f.caller(), "createProject", &json!({ "name": "Alpha", "projectManager": "mgr" })).unwrap();
    let (p, r) = (out["project"].as_str().unwrap(), out["room"].as_str().unwrap());
    assert_eq!(f.obj(p).room, r);
    assert_eq!(f.obj(r).room, "room-projects");
    assert_eq!(f.obj(r).refs["parent"], vec!["room-projects"]);
    assert_eq!(f.obj(p).refs["room"], vec![r.to_string()]);
    assert_eq!(f.attr(p, PROJECT, "status"), json!("planned"));
    let orders = f.orders();
    assert!(!orders[0].0, "the project is created in the caller's identity");
    assert!(orders[1..].iter().all(|(carrier, _)| *carrier), "rooms and moves as the carrier");
}

#[test]
fn add_step_creates_step_and_room_after_probing_the_project() {
    let f = Fake::new();
    f.project(&[]);
    let out = dispatch(&f.caller(), "addStep", &json!({ "project": "p", "name": "Build", "start": "2026-12-01", "finish": "2026-12-05" })).unwrap();
    let (s, r) = (out["step"].as_str().unwrap(), out["room"].as_str().unwrap());
    assert_eq!(f.obj(s).room, "room-p");
    assert_eq!(f.obj(r).room, "room-p");
    assert_eq!(f.obj(s).refs["room"], vec![r.to_string()]);
    assert_eq!(f.obj(s).refs["stepProject"], vec!["p"]);
    assert_eq!(f.orders()[0], (false, json!([{ "op": "update", "id": "p", "types": { PROJECT: { "name": "Alpha" } } }])));
}

#[test]
fn add_step_refused_without_write_on_the_project() {
    let f = Fake::new();
    f.project(&[]);
    f.state.borrow_mut().read_only.insert("p".into());
    let e = dispatch(&f.caller(), "addStep", &json!({ "project": "p", "name": "Build", "start": "2026-12-01", "finish": "2026-12-05" })).unwrap_err();
    assert_eq!(error_id(&e), "rights.denied");
    assert!(f.orders().iter().all(|(carrier, _)| !carrier), "never switches to the carrier");
}

#[test]
fn add_step_checks_its_own_dates_first() {
    let f = Fake::new();
    f.project(&[]);
    let e = dispatch(&f.caller(), "addStep", &json!({ "project": "p", "name": "x", "start": "2026-12-05", "finish": "2026-12-01" })).unwrap_err();
    assert_eq!((error_id(&e).as_str(), rule(&e).as_str()), ("projects.schedule_violated", "order"));
    let e = dispatch(&f.caller(), "addStep", &json!({ "project": "p", "name": "x", "start": "2026-12-01", "finish": "2026-12-02", "milestone": true })).unwrap_err();
    assert_eq!(rule(&e), "milestone");
    assert!(f.orders().is_empty());
}

// ---------- addDependency ----------

#[test]
fn add_dependency_links_two_steps() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned"), ("s2", "2026-12-06", "2026-12-08", "planned")]);
    let out = dispatch(&f.caller(), "addDependency", &json!({ "predecessor": "s1", "successor": "s2" })).unwrap();
    let d = out["dependency"].as_str().unwrap();
    assert_eq!(f.obj(d).refs["successor"], vec!["s2"]);
    assert_eq!(f.obj(d).refs["predecessor"], vec!["s1"]);
    assert_eq!(f.attr(d, DEPENDENCY, "lag"), json!(0));
}

#[test]
fn add_dependency_refuses_cycles_also_with_negative_lag() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned"), ("s2", "2026-12-03", "2026-12-08", "planned"), ("s3", "2026-12-04", "2026-12-09", "planned")]);
    f.dependency("d12", "s1", "s2", -3);
    f.dependency("d23", "s2", "s3", -5);
    let e = dispatch(&f.caller(), "addDependency", &json!({ "predecessor": "s3", "successor": "s1", "lag": -20 })).unwrap_err();
    assert_eq!(error_id(&e), "projects.dependency_cycle");
    let e = dispatch(&f.caller(), "addDependency", &json!({ "predecessor": "s1", "successor": "s1" })).unwrap_err();
    assert_eq!(error_id(&e), "projects.dependency_cycle");
}

#[test]
fn add_dependency_refuses_duplicates_and_late_successors() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned"), ("s2", "2026-12-05", "2026-12-08", "planned")]);
    let e = dispatch(&f.caller(), "addDependency", &json!({ "predecessor": "s1", "successor": "s2" })).unwrap_err();
    assert_eq!(rule(&e), "dependency");
    assert!(hint(&e).contains("earliest start"));
    assert_eq!(serde_json::from_str::<Value>(&e).unwrap()["params"]["earliestStart"], json!("2026-12-06"));
    dispatch(&f.caller(), "addDependency", &json!({ "predecessor": "s1", "successor": "s2", "lag": -1 })).unwrap();
    let e = dispatch(&f.caller(), "addDependency", &json!({ "predecessor": "s1", "successor": "s2", "lag": -1 })).unwrap_err();
    assert_eq!(error_id(&e), "projects.dependency_exists");
}

#[test]
fn add_dependency_refuses_steps_of_two_projects() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.put("q", obj(PROJECT, "room-projects", json!({ "name": "Beta", "status": "active" })));
    f.put("t1", obj(STEP, "room-projects", json!({ "name": "t1", "start": "2026-12-10", "finish": "2026-12-11", "status": "planned" })));
    f.link("projects:Step.stepProject", "t1", "q");
    let e = dispatch(&f.caller(), "addDependency", &json!({ "predecessor": "s1", "successor": "t1" })).unwrap_err();
    assert_eq!(rule(&e), "project");
}

// ---------- checkSchedule ----------

#[test]
fn check_schedule_rules() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned"), ("s2", "2026-12-06", "2026-12-08", "planned")]);
    f.dependency("d", "s1", "s2", 0);
    let check = |id: &str, t: &str| dispatch(&f.caller(), "checkSchedule", &json!({ "phase": "after", "on": "update", "type": t, "id": id }));
    check("s1", STEP).unwrap();
    check("s2", STEP).unwrap();
    // move s1 later: the successor now starts too early
    f.state.borrow_mut().objects.get_mut("s1").unwrap().attrs.get_mut(STEP).unwrap().insert("finish".into(), json!("2026-12-06"));
    assert_eq!(rule(&check("s1", STEP).unwrap_err()), "dependency");
    // a cancelled predecessor does not count
    f.state.borrow_mut().objects.get_mut("s1").unwrap().attrs.get_mut(STEP).unwrap().insert("status".into(), json!("cancelled"));
    check("s2", STEP).unwrap();
    f.state.borrow_mut().objects.get_mut("s1").unwrap().attrs.get_mut(STEP).unwrap().insert("status".into(), json!("active"));
    // a lag of -1 makes it valid again, and a changed lag is checked through the dependency hook
    f.state.borrow_mut().objects.get_mut("d").unwrap().attrs.get_mut(DEPENDENCY).unwrap().insert("lag".into(), json!(-1));
    check("d", DEPENDENCY).unwrap();
    f.state.borrow_mut().objects.get_mut("d").unwrap().attrs.get_mut(DEPENDENCY).unwrap().insert("lag".into(), json!(2));
    assert_eq!(rule(&check("d", DEPENDENCY).unwrap_err()), "dependency");
    // own rules
    f.state.borrow_mut().objects.get_mut("s2").unwrap().attrs.get_mut(STEP).unwrap().insert("progress".into(), json!(120));
    let e = check("s2", STEP).unwrap_err();
    assert_eq!(rule(&e), "progress");
    assert!(hint(&e).contains("0 to 100"));
}

#[test]
fn check_schedule_reads_as_carrier_and_ignores_deleted_steps() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    dispatch(&f.caller(), "checkSchedule", &json!({ "type": STEP, "id": "gone" })).unwrap();
    assert!(f.orders().is_empty(), "the check writes nothing");
}

// ---------- removeStep, removeProject ----------

#[test]
fn remove_step_deletes_dependencies_moves_items_and_keeps_the_room() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "done"), ("s2", "2026-12-06", "2026-12-08", "planned"), ("s3", "2026-12-09", "2026-12-10", "planned")]);
    f.dependency("d12", "s1", "s2", 0);
    f.dependency("d23", "s2", "s3", 0);
    f.put("doc", obj(DOCUMENT, "room-s2", json!({ "title": "Plan" })));
    f.link("dms:Document.concerns", "doc", "s2");
    let out = dispatch(&f.caller(), "removeStep", &json!({ "id": "s2" })).unwrap();
    assert_eq!(out["keptRoom"], json!("room-s2"));
    assert!(!f.exists("s2") && !f.exists("d12") && !f.exists("d23"));
    assert!(f.exists("room-s2"));
    assert_eq!(f.obj("doc").room, "room-p");
    // the caller deletes before the carrier moves
    let orders = f.orders();
    let first_carrier = orders.iter().position(|(c, _)| *c).unwrap();
    assert!(orders[..first_carrier].iter().any(|(_, ops)| ops.to_string().contains("\"delete\"")));
}

#[test]
fn remove_step_settles_the_project() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "done"), ("s2", "2026-12-06", "2026-12-08", "planned")]);
    dispatch(&f.caller(), "removeStep", &json!({ "id": "s2" })).unwrap();
    assert_eq!(f.attr("p", PROJECT, "status"), json!("done"));
}

#[test]
fn remove_project_deletes_steps_and_keeps_rooms() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "done"), ("s2", "2026-12-06", "2026-12-08", "cancelled")]);
    f.dependency("d12", "s1", "s2", 0);
    let out = dispatch(&f.caller(), "removeProject", &json!({ "id": "p" })).unwrap();
    assert!(!f.exists("p") && !f.exists("s1") && !f.exists("s2") && !f.exists("d12"));
    assert_eq!(out["keptRooms"], json!(["room-p", "room-s1", "room-s2"]));
    // the hooks the kernel then calls for the deleted closed steps end quietly
    dispatch(&f.caller(), "settleProject", &json!({ "id": "s1" })).unwrap();
    dispatch(&f.caller(), "onStepDone", &json!({ "id": "s1" })).unwrap();
}

#[test]
fn remove_refused_without_write_on_the_project() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.state.borrow_mut().read_only.insert("p".into());
    assert_eq!(error_id(&dispatch(&f.caller(), "removeStep", &json!({ "id": "s1" })).unwrap_err()), "rights.denied");
    assert_eq!(error_id(&dispatch(&f.caller(), "removeProject", &json!({ "id": "p" })).unwrap_err()), "rights.denied");
    assert!(f.exists("s1"));
}

// ---------- fileItem ----------

#[test]
fn file_item_links_and_moves_a_rendered_document() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    let mut doc = obj(DOCUMENT, "room-dms", json!({ "title": "Offer" }));
    doc.types.push(("dms:Rendition".into(), false));
    f.put("doc", doc);
    let out = dispatch(&f.caller(), "fileItem", &json!({ "item": "doc", "target": "s1" })).unwrap();
    assert_eq!(out, json!({ "linked": true, "moved": true, "room": "room-s1" }));
    assert_eq!(f.obj("doc").refs["concerns"], vec!["s1"]);
    assert_eq!(f.obj("doc").room, "room-s1");
    // a second call links nothing twice and does not move again
    let out = dispatch(&f.caller(), "fileItem", &json!({ "item": "doc", "target": "s1" })).unwrap();
    assert_eq!(out, json!({ "linked": false, "moved": false, "reason": "already" }));
    assert_eq!(f.obj("doc").refs["concerns"].len(), 1);
}

#[test]
fn file_item_needs_write_on_item_and_target() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    f.put("doc", obj(DOCUMENT, "room-dms", json!({ "title": "Offer" })));
    f.state.borrow_mut().read_only.insert("doc".into());
    assert_eq!(error_id(&dispatch(&f.caller(), "fileItem", &json!({ "item": "doc", "target": "s1" })).unwrap_err()), "rights.denied");
    f.state.borrow_mut().read_only = BTreeSet::from(["s1".to_string()]);
    assert_eq!(error_id(&dispatch(&f.caller(), "fileItem", &json!({ "item": "doc", "target": "s1" })).unwrap_err()), "rights.denied");
    assert_eq!(f.obj("doc").room, "room-dms");
    assert!(f.orders().iter().all(|(carrier, _)| !carrier));
}

#[test]
fn file_item_links_but_does_not_move_subtypes_and_parts() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "planned")]);
    let mut mail = obj(DOCUMENT, "room-mail", json!({ "title": "Re: offer" }));
    mail.types = vec![("mail:Mail".into(), false), (DOCUMENT.into(), true)];
    f.put("mail", mail);
    let out = dispatch(&f.caller(), "fileItem", &json!({ "item": "mail", "target": "p" })).unwrap();
    assert_eq!(out, json!({ "linked": true, "moved": false, "reason": "subtype" }));
    assert_eq!(f.obj("mail").room, "room-mail");
    f.put("task", obj(TASK, "room-tasks", json!({ "subject": "Parent" })));
    f.put("sub", obj(TASK, "room-tasks", json!({ "subject": "Child" })));
    f.link("tasks:Task.parent", "sub", "task");
    let out = dispatch(&f.caller(), "fileItem", &json!({ "item": "sub", "target": "s1" })).unwrap();
    assert_eq!(out["reason"], json!("part"));
}

#[test]
fn file_item_to_a_project_moves_into_the_project_room() {
    let f = Fake::new();
    f.project(&[]);
    let mut task = obj(TASK, "room-tasks", json!({ "subject": "Call" }));
    task.types.push(("tasks:Deadline".into(), false));
    f.put("task", task);
    let out = dispatch(&f.caller(), "fileItem", &json!({ "item": "task", "target": "p" })).unwrap();
    assert_eq!(out["room"], json!("room-p"));
}

// ---------- status hooks ----------

#[test]
fn step_done_sets_progress_and_project_status() {
    let f = Fake::new();
    f.project(&[("s1", "2026-12-01", "2026-12-05", "done"), ("s2", "2026-12-06", "2026-12-08", "cancelled")]);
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
    f.project(&[("s1", "2026-12-01", "2026-12-05", "done"), ("s2", "2026-12-06", "2026-12-08", "cancelled")]);
    dispatch(&f.caller(), "settleProject", &json!({ "id": "s1" })).unwrap();
    assert_eq!(f.attr("p", PROJECT, "status"), json!("done"));
    f.state.borrow_mut().objects.get_mut("s1").unwrap().attrs.get_mut(STEP).unwrap().insert("status".into(), json!("cancelled"));
    dispatch(&f.caller(), "settleProject", &json!({ "id": "s1" })).unwrap();
    assert_eq!(f.attr("p", PROJECT, "status"), json!("active"));
}

#[test]
fn cancelled_and_on_hold_projects_keep_their_status() {
    for status in ["cancelled", "on_hold"] {
        let f = Fake::new();
        f.project(&[("s1", "2026-12-01", "2026-12-05", "done")]);
        f.state.borrow_mut().objects.get_mut("p").unwrap().attrs.get_mut(PROJECT).unwrap().insert("status".into(), json!(status));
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
        ("addDependency", json!({ "predecessor": "s1", "successor": "s1" })),
        ("fileItem", json!({ "item": "s1", "target": "s1" })),
        ("nothing", json!({})),
    ] {
        let e = dispatch(&f.caller(), op, &params).unwrap_err();
        assert!(!hint(&e).is_empty(), "{op}: {e}");
    }
}
