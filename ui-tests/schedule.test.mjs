import { test } from "node:test";
import assert from "node:assert/strict";
import { addDays, applyEdit, check, dayNo, isoOf, orderFor, pull, rows } from "../i3cm/ui/lib/schedule.ts";

const step = (id, start, finish, extra = {}) => ({ id, version: 10, name: id, start, finish, milestone: false, status: "planned", progress: 0, ...extra });
const dep = (pred, succ, lag = 0) => ({ id: `${pred}>${succ}`, pred, succ, lag });

test("days count across months and years", () => {
  assert.equal(dayNo("1970-01-02"), 1);
  assert.equal(isoOf(dayNo("2026-12-31") + 1), "2027-01-01");
  assert.equal(addDays("2028-02-28", 1), "2028-02-29");
  assert.throws(() => dayNo("1.12.2026"));
});

test("a bar moves, its edges change one date and never pass each other", () => {
  const s = step("a", "2026-12-01", "2026-12-05");
  const d = { start: s.start, finish: s.finish };
  assert.deepEqual(applyEdit(s, d, "move", 2), { start: "2026-12-03", finish: "2026-12-07" });
  assert.deepEqual(applyEdit(s, d, "finish", -1), { start: "2026-12-01", finish: "2026-12-04" });
  assert.deepEqual(applyEdit(s, d, "start", 1), { start: "2026-12-02", finish: "2026-12-05" });
  assert.deepEqual(applyEdit(s, d, "finish", -9), { start: "2026-12-01", finish: "2026-12-01" });
  assert.deepEqual(applyEdit(s, d, "start", 9), { start: "2026-12-05", finish: "2026-12-05" });
});

test("a milestone stays one day long whatever edge is dragged", () => {
  const m = step("m", "2026-12-10", "2026-12-10", { milestone: true });
  assert.deepEqual(applyEdit(m, { start: m.start, finish: m.finish }, "finish", 3), { start: "2026-12-13", finish: "2026-12-13" });
});

test("pulling moves successors over two levels, with lag, and leaves later ones alone", () => {
  const steps = [step("a", "2026-12-01", "2026-12-05"), step("b", "2026-12-06", "2026-12-08"), step("c", "2026-12-11", "2026-12-12"), step("late", "2026-12-30", "2026-12-31")];
  const deps = [dep("a", "b"), dep("b", "c", 2), dep("a", "late")];
  const draft = pull(steps, deps, new Map([["a", { start: "2026-12-03", finish: "2026-12-07" }]]), ["a"]);
  assert.deepEqual(draft.get("b"), { start: "2026-12-08", finish: "2026-12-10" });
  assert.deepEqual(draft.get("c"), { start: "2026-12-13", finish: "2026-12-14" });
  assert.equal(draft.has("late"), false);
});

test("pulling ends on a cycle in old data", () => {
  const steps = [step("a", "2026-12-01", "2026-12-02"), step("b", "2026-12-03", "2026-12-04")];
  const deps = [dep("a", "b"), dep("b", "a")];
  const draft = pull(steps, deps, new Map([["a", { start: "2026-12-02", finish: "2026-12-03" }]]), ["a"]);
  assert.ok(dayNo(draft.get("a").start) >= dayNo("2026-12-02"));
});

test("pulling starts only from the moved step and leaves other gaps alone", () => {
  const steps = [step("a", "2026-12-01", "2026-12-05"), step("b", "2026-12-03", "2026-12-04"), step("x", "2026-12-01", "2026-12-01")];
  const draft = pull(steps, [dep("a", "b")], new Map([["x", { start: "2026-12-02", finish: "2026-12-02" }]]), ["x"]);
  assert.equal(draft.has("b"), false, "b already broke the rule; moving x does not touch it");
});

test("the check finds each rule of the server hook", () => {
  const steps = [step("a", "2026-12-01", "2026-12-05"), step("b", "2026-12-05", "2026-12-08"), step("m", "2026-12-01", "2026-12-02", { milestone: true }), step("x", "2026-12-09", "2026-12-08")];
  const p = check(steps, [dep("a", "b")], new Map());
  assert.deepEqual(p.get("b"), [{ rule: "dependency", dep: "a>b", earliest: "2026-12-06" }]);
  assert.deepEqual(p.get("m"), [{ rule: "milestone" }]);
  assert.deepEqual(p.get("x"), [{ rule: "order" }]);
  assert.equal(p.has("a"), false);
  assert.equal(check(steps, [dep("a", "b", -1)], new Map()).has("b"), false, "a negative lag allows an overlap");
});

test("the order holds only changed steps, only changed dates, and their versions", () => {
  const steps = [step("a", "2026-12-01", "2026-12-05"), { ...step("b", "2026-12-06", "2026-12-08"), version: 77 }, step("c", "2026-12-09", "2026-12-10")];
  const draft = new Map([["a", { start: "2026-12-01", finish: "2026-12-05" }], ["b", { start: "2026-12-06", finish: "2026-12-09" }]]);
  assert.deepEqual(orderFor(steps, draft), {
    ops: [{ op: "update", id: "b", types: { "projects:Step": { finish: "2026-12-09" } } }],
    expectVersions: { b: 77 },
  });
});

test("dependencies of cancelled steps count neither in the check nor when pulling", () => {
  const steps = [step("a", "2026-12-01", "2026-12-05", { status: "cancelled" }), step("b", "2026-12-03", "2026-12-04")];
  assert.equal(check(steps, [dep("a", "b")], new Map()).has("b"), false);
  assert.equal(pull(steps, [dep("a", "b")], new Map([["a", { start: "2026-12-02", finish: "2026-12-06" }]]), ["a"]).has("b"), false);
});

test("rows are sorted by the draft's start, then by name", () => {
  const steps = [step("b", "2026-12-01", "2026-12-02"), step("a", "2026-12-01", "2026-12-02"), step("c", "2026-11-01", "2026-11-02")];
  assert.deepEqual(rows(steps, new Map([["c", { start: "2026-12-05", finish: "2026-12-06" }]])).map((s) => s.id), ["a", "b", "c"]);
});
