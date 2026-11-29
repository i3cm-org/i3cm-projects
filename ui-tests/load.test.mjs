import { test } from "node:test";
import assert from "node:assert/strict";
import { loadSchedule, MAX_STEPS } from "../i3cm/ui/lib/load.ts";
import { scheduleRoutes } from "./fixture.mjs";

const { fakeApi } = await import(`${process.env.I3CM_BASE}/ui/lib/testing.js`);

test("steps come from ends and one batch read, dependencies from both ends of each step", async () => {
  const api = fakeApi(scheduleRoutes());
  const s = await loadSchedule(api, "p");
  assert.deepEqual(s.project, { id: "p", name: "Build", version: 5 });
  assert.deepEqual(s.steps.map((x) => [x.id, x.version, x.start, x.finish]), [["a", 11, "2026-12-01", "2026-12-05"], ["b", 12, "2026-12-07", "2026-12-09"]]);
  assert.deepEqual(s.deps, [{ id: "d1", pred: "a", succ: "b", lag: 1 }]);
  assert.equal(s.truncated, false);
  assert.equal(api.calls.filter((c) => c.path === "/v1/objects/batch").length, 2);
});

test("unreadable steps are left out, and a dependency to a step not shown is not drawn", async () => {
  const routes = scheduleRoutes({ missing: ["b"] });
  const s = await loadSchedule(fakeApi(routes), "p");
  assert.deepEqual(s.steps.map((x) => x.id), ["a"]);
  assert.deepEqual(s.deps, []);
});

test("more steps than one batch read takes are cut, with a note", async () => {
  const many = Array.from({ length: MAX_STEPS + 1 }, (_, i) => ({ id: `s${i}` }));
  const routes = scheduleRoutes();
  routes[`GET /v1/objects/p/ends/steps?limit=${MAX_STEPS + 1}`] = { body: many };
  for (let i = 0; i < MAX_STEPS; i++) for (const end of ["predecessorLinks", "successorLinks"]) routes[`GET /v1/objects/s${i}/ends/${end}?limit=${MAX_STEPS}`] = { body: [] };
  routes["POST /v1/objects/batch"] = ({ body }) => ({ body: { objects: body.ids.map((id) => ({ id, _version: 1, parts: [{ type: "projects:Step", attributes: { name: id, start: "2026-12-01", finish: "2026-12-01", status: "planned" } }] })), missing: [] } });
  const s = await loadSchedule(fakeApi(routes), "p");
  assert.equal(s.steps.length, MAX_STEPS);
  assert.equal(s.truncated, true);
});

test("more than one batch of dependencies is read in several batch reads", async () => {
  const routes = scheduleRoutes();
  const many = Array.from({ length: MAX_STEPS + 5 }, (_, i) => ({ id: `d${i}` }));
  routes[`GET /v1/objects/a/ends/successorLinks?limit=${MAX_STEPS}`] = { body: many };
  routes[`GET /v1/objects/b/ends/predecessorLinks?limit=${MAX_STEPS}`] = { body: many };
  const sizes = [];
  routes["POST /v1/objects/batch"] = ({ body }) => {
    sizes.push(body.ids.length);
    if (body.ids[0] === "a") return { body: { objects: scheduleRoutes()["POST /v1/objects/batch"]({ body }).body.objects, missing: [] } };
    return { body: { objects: body.ids.map((id) => ({ id, _version: 1, parts: [{ type: "projects:Dependency", attributes: { lag: 0 } }] })), missing: [] } };
  };
  const s = await loadSchedule(fakeApi(routes), "p");
  assert.equal(s.deps.length, MAX_STEPS + 5);
  assert.ok(sizes.every((n) => n <= MAX_STEPS));
});
