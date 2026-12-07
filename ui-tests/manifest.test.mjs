// Invariants of the module manifest (i3cm/module.ts) that the rights design rests on.
import { test } from "node:test";
import assert from "node:assert/strict";
import { profiles, operations, hooks, rooms } from "../i3cm/module.ts";

const byName = Object.fromEntries(profiles.map((p) => [p.name, p]));
const assigned = ["member", "manager", "lead", "planReader", "attachedReader"];
const within = (room, outer) => outer === "root" || room === outer || room.startsWith(`${outer}/`);
const grants = (p) => p.rights.filter((r) => r.sign === "+");

test("profiles carry no conditions and no minus rights", () => {
  for (const p of profiles) for (const r of p.rights) {
    assert.equal(r.when, undefined, `${p.name}: when`);
    assert.notEqual(r.sign, "-", `${p.name}: minus right`);
  }
});

test("the module account holds every right of each profile it assigns", () => {
  const sys = grants(byName.system);
  for (const name of assigned) for (const r of grants(byName[name])) for (const art of r.art) for (const type of r.types) {
    const held = sys.some((s) => s.art.includes(art) && (s.types.includes("*") || s.types.includes(type)) && within(r.room, s.room));
    assert.ok(held, `system lacks ${art} on ${type} at ${r.room} (from ${name})`);
  }
});

test("only the module account deletes projects and steps", () => {
  for (const p of profiles) {
    if (p.name === "system") continue;
    for (const r of grants(p)) if (r.art.includes("delete") || r.art.includes("*")) {
      for (const t of ["projects:Project", "projects:Step", "*"]) assert.ok(!r.types.includes(t), `${p.name} may delete ${t}`);
    }
  }
});

test("no user profile places or removes", () => {
  for (const p of profiles) {
    if (p.name === "system") continue;
    for (const r of grants(p)) for (const a of ["place", "remove", "*"]) assert.ok(!r.art.includes(a), `${p.name} has ${a}`);
  }
});

test("blocks only in the profile archived, and the module account blocks nothing", () => {
  for (const p of profiles) for (const r of p.rights) if (r.sign === "block") assert.equal(p.name, "archived");
  assert.ok(byName.archived.rights.every((r) => r.sign === "block"));
  assert.ok(byName.system.rights.every((r) => r.sign === "+"));
});

test("rights name rooms of the module or the root, includes name existing profiles", () => {
  for (const p of profiles) {
    for (const r of p.rights) assert.ok(r.room === "root" || rooms.includes(r.room), `${p.name}: room ${r.room}`);
    for (const i of p.includes ?? []) assert.ok(byName[i], `${p.name} includes ${i}`);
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
