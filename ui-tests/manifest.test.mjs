// Invariants of the module manifest (i3cm/module.ts) that the rights design rests on.
import { test } from "node:test";
import assert from "node:assert/strict";
import { profiles, operations, hooks, rooms, placements, carriers, schedules, folderTypes, roomKinds } from "../i3cm/module.ts";

const byName = Object.fromEntries(profiles.map((p) => [p.name, p]));
const assigned = ["member", "contributor", "manager", "lead", "planReader", "attachedReader"];
const data = ["archived"];
const within = (room, outer) => outer === "root" || room === outer || room.startsWith(`${outer}/`);
const grants = (p) => p.rights.filter((r) => r.sign === "+");

test("profiles carry no conditions and no minus rights", () => {
  for (const p of profiles) for (const r of p.rights) {
    assert.equal(r.when, undefined, `${p.name}: when`);
    assert.notEqual(r.sign, "-", `${p.name}: minus right`);
  }
});

test("seat profiles and the block name no room; only the block is meant for data; the others name one", () => {
  for (const p of profiles) {
    const isData = data.includes(p.name);
    const roomless = isData || assigned.includes(p.name);
    assert.equal(p.assign, isData ? "data" : undefined, `${p.name}: assign`);
    for (const r of p.rights) assert.equal(r.room === undefined, roomless, `${p.name}: room ${r.room}`);
  }
});

test("every seat is filled by the module's operations and holds seat profiles only", () => {
  const seatProfiles = new Set();
  for (const k of roomKinds) for (const s of k.seats) {
    assert.equal(s.fill, "operation", `${k.name}/${s.name}: fill`);
    for (const p of s.profiles) {
      assert.ok(assigned.includes(p), `${k.name}/${s.name}: ${p} is no seat profile`);
      seatProfiles.add(p);
    }
    if (s.operation) assert.ok(operations.some((o) => o.name === s.operation && !o.hookOnly), `${k.name}/${s.name}: operation ${s.operation}`);
  }
  assert.deepEqual([...seatProfiles].sort(), [...assigned].sort());
  assert.deepEqual(roomKinds.map((k) => k.name), ["project", "general", "step", "attached", "stepAttached", "area"]);
});

test("the module account holds every right of each profile it assigns, in every room below projects", () => {
  // the module assigns them at project rooms, step rooms and read rooms, all below `projects`
  const sys = grants(byName.system);
  for (const name of assigned) for (const r of grants(byName[name])) for (const art of r.art) for (const type of r.types) {
    const held = sys.some((s) => s.art.includes(art) && (s.types.includes("*") || s.types.includes(type)) && within("projects", s.room));
    assert.ok(held, `system lacks ${art} on ${type} below projects (from ${name})`);
  }
});

test("only the manager, administrators and the module account delete steps and folders; nobody is granted deleting projects", () => {
  // removeStep and removeFolder ask the caller for `delete` on the step or folder; the hook
  // guardDelete refuses deleting a step directly
  for (const p of profiles) for (const r of grants(p)) if (r.art.includes("delete") || r.art.includes("*")) {
    for (const t of ["projects:Project", "*"]) assert.ok(!r.types.includes(t), `${p.name} may delete ${t}`);
    if (!["manager", "admin", "system"].includes(p.name)) {
      for (const t of ["projects:Step", "projects:Folder"]) assert.ok(!r.types.includes(t), `${p.name} may delete ${t}`);
    }
  }
  for (const name of ["manager", "admin"]) for (const t of ["projects:Step", "projects:Folder"]) {
    assert.ok(grants(byName[name]).some((r) => r.art.includes("delete") && r.types.includes(t)), `${name} deletes ${t}`);
  }
});

test("repairAccess asks for create on RoleKind in projects/roles, which of the profiles of people only admin holds", () => {
  const holds = (p) => grants(p).some((r) => (r.art.includes("create") || r.art.includes("*")) && (r.types.includes("projects:RoleKind") || r.types.includes("*")) && (r.room === undefined || within("projects/roles", r.room)));
  for (const p of profiles) {
    if (["system", "clerk"].includes(p.name)) continue;
    const all = [p, ...(p.includes ?? []).map((i) => byName[i.slice("projects:".length)])];
    assert.equal(all.some(holds), p.name === "admin", `${p.name}: create RoleKind`);
  }
});

test("nobody is granted taking Cancelled off; only administrators and the module's accounts attach NeedsRepair", () => {
  for (const p of profiles) for (const r of grants(p)) {
    if (r.art.includes("delete") || r.art.includes("*")) assert.ok(!r.types.includes("projects:Cancelled"), `${p.name} may take Cancelled off`);
    // the clerk queues the freeze of archiveProject (reason `archiving`) and takes it off again
    if (!["admin", "system", "clerk"].includes(p.name) && (r.art.includes("create") || r.art.includes("delete"))) {
      assert.ok(!r.types.includes("projects:NeedsRepair"), `${p.name} may change NeedsRepair`);
    }
  }
});

test("guardState watches every state type, and no placement rule reads the deprecated status", () => {
  for (const r of placements) assert.notEqual(r.on, "status", `${r.name}: a rule on the deprecated status`);
  const guarded = new Set(hooks.filter((h) => h.op === "guardState").map((h) => `${h.type} ${h.on}`));
  for (const t of ["projects:OnHold", "projects:Cancelled", "projects:Archived", "projects:NeedsRepair"]) {
    for (const on of ["create", "delete"]) assert.ok(guarded.has(`${t} ${on}`), `guardState lacks ${t} ${on}`);
  }
});

test("settleAccess links who attached a state type", () => {
  for (const t of ["projects:OnHold", "projects:Cancelled", "projects:Archived"]) {
    assert.ok(hooks.some((h) => h.op === "settleAccess" && h.type === t && h.on === "create" && h.phase === "after"), `settleAccess on attaching ${t}`);
  }
  for (const op of ["settleAccess", "guardState"]) {
    assert.ok(operations.find((o) => o.name === op).impersonates.includes("clerk"), `${op} knows the clerk`);
  }
});

test("exactly the operations that act through the clerk declare it", () => {
  // the kernel refuses a carrier the running operation does not declare (module.impersonate_denied)
  const viaClerk = operations.filter((o) => !o.hookOnly && (o.impersonates ?? []).includes("clerk")).map((o) => o.name).sort();
  assert.deepEqual(viaClerk, ["archiveProject", "cancelProject", "closeProject", "fileItem", "handOverProject", "moveStep", "removeParty", "reopenProject", "resumeProject"]);
});

test("no user profile places or removes; the clerk places only documents, tasks and steps", () => {
  // a folder that follows its new parent into other rooms moves through moveFolder, as `system`:
  // a `place` right of people would let them put any folder or dependency they read into the
  // rooms of their projects, unseen by every hook
  for (const p of profiles) {
    if (["system", "clerk"].includes(p.name)) continue;
    for (const r of grants(p)) for (const a of ["place", "remove", "*"]) assert.ok(!r.art.includes(a), `${p.name} has ${a}`);
  }
  const placeable = ["dms:Document", "dms:Rendition", "tasks:Task", "tasks:Deadline", "projects:Step"];
  for (const r of grants(byName.clerk)) {
    assert.ok(!r.art.includes("remove") && !r.art.includes("*"), "clerk removes");
    if (r.art.includes("place")) for (const t of r.types) assert.ok(placeable.includes(t), `clerk places ${t}`);
  }
});

test("blocks only in the profile archived, and the module account blocks nothing", () => {
  for (const p of profiles) for (const r of p.rights) if (r.sign === "block") assert.equal(p.name, "archived");
  assert.ok(byName.archived.rights.every((r) => r.sign === "block"));
  assert.ok(byName.system.rights.every((r) => r.sign === "+"));
});

test("rights name rooms of the module or the root, includes name existing profiles, qualified", () => {
  for (const p of profiles) {
    for (const r of p.rights) assert.ok(r.room === undefined || r.room === "root" || rooms.includes(r.room), `${p.name}: room ${r.room}`);
    for (const i of p.includes ?? []) {
      assert.ok(i.startsWith("projects:"), `${p.name} includes ${i}: name it with the namespace`);
      assert.ok(byName[i.slice("projects:".length)], `${p.name} includes ${i}`);
    }
  }
});

test("hook handlers are hook-only and each has a hook; requests reach only the other operations", () => {
  const hooked = new Set(hooks.map((h) => h.op));
  for (const o of operations) {
    if (o.hookOnly) assert.ok(hooked.has(o.name), `${o.name} has no hook`);
    else assert.ok(!hooked.has(o.name), `${o.name} runs as a hook but is not hook-only`);
  }
  for (const h of hooks) assert.ok(operations.some((o) => o.name === h.op), `hook op ${h.op} is not an operation`);
});

test("the granting account acts in hooks and in ten operations; no operation asks for a person; the clerk never grants", () => {
  // removeStep, removeArea and repairAccess act through `system` on rooms, groups, assignments
  // and content in ways no direct right covers yet, retryRepair on NeedsRepair, settleFinding on
  // the finding (tasks lets nobody close a task with a role), cloneProject on the copy's parts in
  // rooms the same order builds, each after asking
  // the caller's right; every other operation writes as the caller, or through the clerk where the
  // kernel offers the caller no right. Whoever holds the right of a profile runs the operation, a
  // person or an agent alike
  // addStep and setStepLead seat a step's lead, which only the module's operations may;
  // moveFolder links a folder's new parent, which asks `place` in its rooms
  const viaSystem = ["addStep", "cloneProject", "createProject", "moveFolder", "removeStep", "removeArea", "repairAccess", "retryRepair", "settleFinding", "setStepLead"];
  for (const o of operations) {
    const imp = o.impersonates ?? [];
    if (!o.hookOnly) assert.equal(imp.includes("system"), viaSystem.includes(o.name), `${o.name}: impersonates system`);
    assert.equal(o.humanOnly, undefined, `${o.name}: humanOnly`);
    for (const c of imp) assert.ok(carriers.some((x) => x.name === c), `${o.name}: unknown carrier ${c}`);
  }
  // `system` first: the kernel applies the placement rules as the first carrier
  assert.deepEqual(carriers.map((c) => c.name), ["system", "clerk"]);
  assert.deepEqual(carriers.find((c) => c.name === "clerk").profiles, ["clerk"]);
  for (const r of byName.clerk.rights) {
    assert.equal(r.sign, "+", "clerk: plus rights only");
    assert.ok(!r.art.includes("grant") && !r.art.includes("*"), "clerk grants");
    // parties: the change of parties on a completed project (handOverProject, removeParty), which
    // the clerk writes in the order that lifts the protection
    const parties = r.types.length === 1 && r.types[0] === "projects:Party";
    if (parties) {
      assert.deepEqual([...r.art].sort(), ["create", "delete", "write"], "clerk changes parties");
      continue;
    }
    // NeedsRepair: the freeze of archiveProject, queued by its first call, taken off by its second
    if (r.types.length === 1 && r.types[0] === "projects:NeedsRepair") {
      assert.deepEqual([...r.art].sort(), ["create", "delete"], "clerk queues the freeze");
      continue;
    }
    assert.ok(!r.art.includes("create"), "clerk creates");
    if (r.art.includes("write")) assert.deepEqual(r.types, ["projects:Project", "projects:OnHold", "projects:Archived"], "clerk writes only projects, and holds and archives for their `by` link");
    if (r.art.includes("freeze")) assert.deepEqual(r.types, ["projects:Project", "projects:OnHold", "projects:Cancelled", "projects:Archived", "projects:NeedsRepair"], "clerk freezes only projects");
    if (r.art.includes("delete")) assert.deepEqual(r.types, ["projects:OnHold", "projects:Archived"], "clerk takes off only holds and archives");
  }
  // the manager and administrators hold `freeze` on projects, for the check of archiveProject, and
  // `system` with them, since it assigns the manager's profile; nobody else, and nobody on
  // anything but the project and its state types (NeedsRepair is never frozen)
  const freezable = ["projects:Project", "projects:OnHold", "projects:Cancelled", "projects:Archived"];
  for (const p of profiles.filter((x) => x.name !== "clerk")) for (const r of p.rights ?? []) {
    if (r.sign !== "+" || !(r.art ?? []).includes("freeze")) continue;
    assert.ok(["manager", "admin", "system"].includes(p.name), `${p.name} freezes`);
    assert.deepEqual(r.types, freezable, `${p.name} freezes only projects`);
  }
  for (const name of ["manager", "admin"]) assert.ok(grants(byName[name]).some((r) => r.art.includes("freeze")), `${name} holds freeze`);
  assert.equal(byName.clerk.includes, undefined, "clerk includes no profile");
});

test("placement rules have unique names and aim at the module's rooms or at room ends", () => {
  const names = placements.map((r) => r.name);
  assert.equal(new Set(names).size, names.length);
  for (const r of placements) {
    assert.ok(r.name && !r.name.includes(":"), `bad name ${r.name}`);
    assert.ok(["place", "reparent"].includes(r.action), `${r.name}: action`);
    for (const f of [r.target, r.fallback]) {
      if (f?.startsWith("@")) assert.ok(rooms.includes(f.slice(1)), `${r.name}: ${f} is not a room of the module`);
    }
    assert.equal(r.room !== undefined, r.action === "reparent", `${r.name}: room only with reparent`);
    // the kernel waives the fallback only for a reference trigger with a minimum of 1; none of the
    // module's triggers is one (room, concerns and status may all be empty)
    assert.ok(r.fallback?.startsWith("@"), `${r.name}: needs a fallback room`);
  }
});

test("parties: settleAccess follows every end of a party, checkParties runs once per order, a filled party is not deleted directly", () => {
  const settled = new Set(hooks.filter((h) => h.op === "settleAccess" && h.type === "projects:Party").map((h) => `${h.on} ${h.end}`));
  for (const end of ["partyProject", "role", "who", "area"]) for (const on of ["link", "unlink"]) assert.ok(settled.has(`${on} ${end}`), `settleAccess lacks ${on} ${end}`);
  const check = hooks.find((h) => h.op === "checkParties");
  assert.equal(check.phase, "transaction");
  assert.equal(check.type, "projects:Project");
  assert.ok(check.on.includes("part"), "checkParties must see a changed party as a part of its project");
  assert.ok(hooks.some((h) => h.op === "guardDelete" && h.type === "projects:Party" && h.on === "delete" && h.phase === "before"));
  assert.ok(hooks.some((h) => h.op === "guardRole" && h.type === "projects:RoleKind" && h.on === "update"));
  assert.ok(hooks.some((h) => h.op === "checkParties" && h.type === "projects:Party" && h.phase === "transaction"), "checkParties on parties");
  for (const on of ["link", "unlink"]) assert.ok(hooks.some((h) => h.op === "guardParty" && h.on === on && h.end === "partyProject" && h.phase === "before"), `guardParty ${on}`);
  assert.ok(hooks.some((h) => h.on === "activate" && h.op === "setupRoles"));
  // only the manager, administrators and the module's accounts create or delete parties
  for (const p of profiles) for (const r of grants(p)) {
    if (!["manager", "admin", "system", "clerk"].includes(p.name) && (r.art.includes("create") || r.art.includes("delete"))) {
      assert.ok(!r.types.includes("projects:Party"), `${p.name} may change parties`);
    }
  }
});

test("areas: settleAccess follows areas and entries, guardArea keeps them in place, only the manager, administrators and the module account create them", () => {
  const settled = (t) => new Set(hooks.filter((h) => h.op === "settleAccess" && h.type === t).map((h) => `${h.on} ${h.end ?? ""}`.trim()));
  const area = settled("projects:Area");
  for (const on of ["link", "unlink"]) assert.ok(area.has(`${on} areaProject`), `settleAccess lacks Area ${on} areaProject`);
  const entry = settled("projects:AreaAccess");
  for (const end of ["accessArea", "accessRole"]) for (const on of ["link", "unlink"]) assert.ok(entry.has(`${on} ${end}`), `settleAccess lacks AreaAccess ${on} ${end}`);
  assert.ok(entry.has("update"), "settleAccess lacks AreaAccess update");
  for (const t of ["projects:Area", "projects:AreaAccess"]) {
    assert.ok(hooks.some((h) => h.op === "guardArea" && h.type === t && h.on === "delete" && h.phase === "before"), `guardArea on deleting ${t}`);
    assert.ok(hooks.some((h) => h.op === "checkParties" && h.type === t && h.phase === "transaction"), `checkParties on ${t}`);
  }
  assert.ok(rooms.includes("projects/folders"));
  // the manager deletes entries (unlinked first); areas only through removeArea
  assert.ok(grants(byName.manager).some((r) => r.art.includes("delete") && r.types.includes("projects:AreaAccess")), "manager deletes entries");
  assert.ok(grants(byName.system).some((r) => r.art.includes("delete") && r.types.includes("projects:AreaAccess")), "system deletes entries");
  for (const p of profiles) for (const r of grants(p)) {
    if (!["manager", "admin", "system"].includes(p.name) && (r.art.includes("create") || r.art.includes("delete"))) {
      for (const t of ["projects:Area", "projects:AreaAccess"]) assert.ok(!r.types.includes(t), `${p.name} may change ${t}`);
    }
  }
});

test("folders: the project folder is the module's folder type, made with the project; guardFolder keeps folders in their project", () => {
  assert.deepEqual(folderTypes, [{ type: "ProjectFolder", children: "projects:Folder" }]);
  const after = (t) => hooks.some((h) => h.op === "settleAccess" && h.type === t && h.on === "create" && h.phase === "after");
  for (const t of ["projects:ProjectFolder", "projects:Folder"]) assert.ok(after(t), `settleAccess on creating ${t}`);
  const guarded = (t) => new Set(hooks.filter((h) => h.op === "guardFolder" && h.type === t && h.phase === "before").map((h) => `${h.on} ${h.end ?? ""}`.trim()));
  // on base:Folder only `link parent`, so that no plain folder hangs in a project: every hook on
  // base:Folder runs for every module's folders, and stops them while the module is held
  assert.deepEqual([...guarded("base:Folder")], ["link parent"]);
  const top = guarded("projects:ProjectFolder");
  for (const x of ["create", "link project", "unlink project", "unlink parent", "update", "delete"]) assert.ok(top.has(x), `guardFolder lacks ProjectFolder ${x}`);
  const folder = guarded("projects:Folder");
  for (const x of ["unlink parent", "update", "link defaultArea", "unlink defaultArea", "delete"]) assert.ok(folder.has(x), `guardFolder lacks Folder ${x}`);
  // a folder with a default area lies in the area's room as well
  const rule = placements.find((r) => r.name === "folderInArea");
  assert.equal(rule?.type, "projects:Folder");
  assert.equal(rule?.target, "defaultArea.room");
  // nobody but the module account deletes a project folder. It is created by the module account
  // and, for a direct copy of a project (the kernel's clone creates every part with the caller's
  // rights), by the administrator of projects, who creates every part of a project; guardFolder
  // refuses every other create and every attach of the type. The planner creates projects only:
  // it could not create their parties, steps and folders in a copy either
  const createsFolders = (p) => grants(p).some((r) => r.art.includes("create") && r.types.includes("projects:ProjectFolder"));
  for (const p of profiles) for (const r of grants(p)) {
    if (p.name !== "system" && (r.art.includes("delete") || r.art.includes("*"))) {
      assert.ok(!r.types.includes("projects:ProjectFolder"), `${p.name} may delete project folders`);
    }
  }
  assert.deepEqual(profiles.filter(createsFolders).map((p) => p.name).sort(), ["admin", "system"]);
  for (const t of ["projects:Party", "projects:Step", "projects:Dependency", "projects:Folder"]) {
    assert.ok(grants(profiles.find((p) => p.name === "admin")).some((r) => r.art.includes("create") && r.types.includes(t)), `admin creates ${t} for a copy`);
  }
  // the right on the module's folder types covers their base:Folder part: no profile names
  // base:Folder, which would reach the folders of every module in the same rooms
  for (const p of profiles) for (const r of p.rights) assert.ok(!r.types.includes("base:Folder"), `${p.name} names base:Folder`);
  // only the manager, administrators and the module account create folders
  for (const p of profiles) for (const r of grants(p)) {
    if (!["manager", "admin", "system"].includes(p.name) && r.art.includes("create")) {
      for (const t of ["projects:Folder", "base:Folder"]) assert.ok(!r.types.includes(t), `${p.name} may create ${t}`);
    }
  }
});

test("guardFreeze sees every freeze of the project, its parts and the roles; only archiveProject freezes, through the clerk, and the repair queue finishing it", () => {
  for (const t of ["Project", "Step", "Dependency", "Party", "ProjectFolder", "Folder", "Area", "AreaAccess", "RoleKind"]) {
    assert.ok(hooks.some((h) => h.op === "guardFreeze" && h.type === `projects:${t}` && h.on === "freeze" && h.phase === "before"), `guardFreeze on ${t}`);
  }
  const close = operations.find((o) => o.name === "archiveProject");
  assert.deepEqual(close.impersonates, ["clerk"]);
  assert.deepEqual(operations.find((o) => o.name === "guardFreeze").impersonates, ["clerk", "system"]);
});

test("the repair queue is the one schedule: every minute, an operation that neither impersonates nor is hook-only or for people only", () => {
  assert.deepEqual(schedules, [{ op: "repairQueue", rrule: "FREQ=MINUTELY" }]);
  const op = operations.find((o) => o.name === "repairQueue");
  assert.ok(op, "repairQueue is an operation");
  assert.ok(!op.hookOnly && !op.humanOnly && !op.directOnly && !op.dataSource, "a schedule can run it");
  assert.equal(op.impersonates, undefined, "it runs as the schedule's carrier, impersonating nobody");
  // the finding: the module account attaches, writes and takes off the task part
  const sys = grants(byName.system);
  for (const art of ["create", "write", "delete"])
    assert.ok(sys.some((r) => r.art.includes(art) && r.types.includes("tasks:Task") && r.room === "projects"), `system ${art} tasks:Task`);
  // administrators settle a finding through settleFinding, not through a right on tasks
  assert.ok(!grants(byName.admin).some((r) => r.types.includes("tasks:Task")), "admin holds no right on tasks:Task");
});

test("a copy: cloneProject acts as system, cloned steps and parties build their access", () => {
  const clone = operations.find((o) => o.name === "cloneProject");
  assert.deepEqual(clone.impersonates, ["system"]);
  for (const t of ["projects:Project", "projects:Step", "projects:Party", "projects:Dependency"]) {
    assert.ok(hooks.some((h) => h.op === "settleAccess" && h.type === t && h.on === "create" && h.phase === "after"), `settleAccess on creating ${t}`);
  }
});
