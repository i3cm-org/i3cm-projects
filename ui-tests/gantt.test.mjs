import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { scheduleRoutes } from "./fixture.mjs";

const { fakeApi, installDom, settle } = await import(`${process.env.I3CM_BASE}/ui/lib/testing.js`);
installDom();
const { translator } = await import("@i3cm/ui");
await import("../i3cm/ui/projects.ts");
const en = await readFile(new URL("../i3cm/i18n/en.ftl", import.meta.url), "utf8");

async function gantt(routes) {
  const g = document.connect(document.createElement("projects-gantt"));
  Object.assign(g, { api: fakeApi(routes), context: { id: "p", attrs: {} }, lang: "en", theme: "light", t: translator({ en }, "en") });
  await settle();
  await settle();
  return g;
}

test("the chart loads the project and a key press moves a bar and pulls its successor", async () => {
  const g = await gantt(scheduleRoutes());
  assert.equal(g.schedule.steps.length, 2);
  g.onKey({ key: "ArrowRight", shiftKey: false, preventDefault() {} }, "a");
  assert.deepEqual(g.draft.get("a"), { start: "2026-12-02", finish: "2026-12-06" });
  assert.deepEqual(g.draft.get("b"), { start: "2026-12-08", finish: "2026-12-10" }, "b starts the day after a finishes plus lag 1");
});

test("saving sends one order with expected versions, reloads and tells the frame", async () => {
  const routes = scheduleRoutes();
  routes["POST /v1/orders"] = { body: { txn: 99 } };
  const g = await gantt(routes);
  const events = [];
  g.addEventListener("i3cm-changed", (e) => events.push(e.detail));
  g.edit("b", "finish", 2);
  assert.equal(await g.save(), true);
  const order = g.api.calls.find((c) => c.path === "/v1/orders");
  assert.deepEqual(order.body, { ops: [{ op: "update", id: "b", types: { "projects:Step": { finish: "2026-12-11" } } }], expectVersions: { b: 12 } });
  assert.ok(order.headers["Idempotency-Key"]);
  assert.deepEqual(events, [{ ids: ["b"] }]);
  assert.equal(g.draft.size, 0);
});

test("a changed version throws the draft away and loads again", async () => {
  const routes = scheduleRoutes();
  routes["POST /v1/orders"] = { status: 409, body: { error_id: "version.changed", description: "changed", hint: "read again", params: { id: "b" } } };
  const g = await gantt(routes);
  g.edit("b", "move", 1);
  const before = g.api.calls.length;
  assert.equal(await g.save(), false);
  await settle();
  assert.equal(g.draft.size, 0);
  assert.ok(g.api.calls.slice(before).some((c) => c.path === "/v1/objects/p"), "loaded again");
  assert.equal(g.message.kind, "error");
  assert.equal(g.message.hint, undefined, "the kernel's hint speaks of the API; the chart's own text replaces it");
});

test("a refusal of the schedule rule keeps the draft and marks the step", async () => {
  const routes = scheduleRoutes();
  routes["POST /v1/orders"] = { status: 422, body: { error_id: "projects.schedule_violated", description: "rule", hint: "start later", params: { step: "b", rule: "dependency" } } };
  const g = await gantt(routes);
  g.pullSuccessors = false;
  g.edit("b", "move", -3);
  assert.ok(g.problems.get("b")?.some((p) => p.rule === "dependency"), "red before saving");
  assert.equal(await g.save(), false);
  assert.equal(g.draft.size, 1);
  assert.ok(g.refused.has("b"));
  assert.equal(g.message.hint, "start later");
});

test("a busy server keeps the idempotency key for the next try", async () => {
  let n = 0;
  const routes = scheduleRoutes();
  routes["POST /v1/orders"] = () => (++n === 1 ? { status: 409, body: { error_id: "lock.held", description: "held" } } : { body: {} });
  const g = await gantt(routes);
  g.edit("a", "move", 1);
  await g.save();
  await g.save();
  const keys = g.api.calls.filter((c) => c.path === "/v1/orders").map((c) => c.headers["Idempotency-Key"]);
  assert.equal(keys.length, 2);
  assert.equal(keys[0], keys[1]);
});

test("the toolbar shows the project's state from projectState, and the chart works without it", async () => {
  const routes = scheduleRoutes();
  routes["POST /v1/modules/projects/ops/projectState"] = { body: { project: "p", progress: "active", state: "on_hold", states: ["on_hold"], needsRepair: false } };
  const g = await gantt(routes);
  assert.deepEqual(g.projectState, { progress: "active", state: "on_hold" });
  assert.match(g.querySelector(".projects-gantt-state").textContent, /On hold/);
  const call = g.api.calls.find((c) => c.path === "/v1/modules/projects/ops/projectState");
  assert.deepEqual(call.body, { project: "p" });
  const bare = await gantt(scheduleRoutes());
  assert.equal(bare.projectState, null);
  assert.equal(bare.schedule.steps.length, 2);
  assert.equal(bare.querySelector(".projects-gantt-state"), null);
});

test("saving a move asks the state again", async () => {
  const routes = scheduleRoutes();
  routes["POST /v1/orders"] = { body: { txn: 99 } };
  let n = 0;
  routes["POST /v1/modules/projects/ops/projectState"] = () => ({ body: { project: "p", progress: ++n === 1 ? "planned" : "active", state: n === 1 ? "planned" : "active" } });
  const g = await gantt(routes);
  assert.equal(g.projectState.state, "planned");
  g.onKey({ key: "ArrowRight", shiftKey: false, preventDefault() {} }, "a");
  assert.equal(await g.save(), true);
  assert.equal(g.api.calls.filter((c) => c.path === "/v1/modules/projects/ops/projectState").length, 2);
  assert.equal(g.projectState.state, "active");
});
