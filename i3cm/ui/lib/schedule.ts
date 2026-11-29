// Pure scheduling logic of the Gantt chart, without DOM: days, moving bars, pulling successors,
// the date rules of the server hook (for feedback only), and the order that saves a draft.

/** A step as the chart shows it. Dates are calendar days (YYYY-MM-DD), both inclusive. */
export interface Step {
  id: string;
  version: number;
  name: string;
  start: string;
  finish: string;
  milestone: boolean;
  status: string;
  progress: number;
}

/** A finish-to-start dependency: `succ` starts at the earliest on the day after `pred` finishes, plus `lag`. */
export interface Dep {
  id: string;
  pred: string;
  succ: string;
  lag: number;
}

/** Start and finish of a step in a draft. */
export interface Dates {
  start: string;
  finish: string;
}

export type Draft = Map<string, Dates>;

const DAY = 86_400_000;

/** Day number of a date (days since 1970-01-01, UTC). */
export function dayNo(iso: string): number {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(iso);
  if (!m) throw new Error(`not a date: ${iso}`);
  return Math.round(Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3])) / DAY);
}

/** The date of a day number. */
export function isoOf(n: number): string {
  return new Date(n * DAY).toISOString().slice(0, 10);
}

export function addDays(iso: string, n: number): string {
  return isoOf(dayNo(iso) + n);
}

/** What a drag or key changes: the whole bar, its left edge or its right edge. */
export type Edit = "move" | "start" | "finish";

/** Dates after an edit by `delta` days. A milestone only moves; an edge never passes the other one. */
export function applyEdit(step: Step, d: Dates, edit: Edit, delta: number): Dates {
  if (step.milestone || edit === "move") return { start: addDays(d.start, delta), finish: addDays(d.finish, delta) };
  if (edit === "start") {
    const s = Math.min(dayNo(d.start) + delta, dayNo(d.finish));
    return { start: isoOf(s), finish: d.finish };
  }
  const f = Math.max(dayNo(d.finish) + delta, dayNo(d.start));
  return { start: d.start, finish: isoOf(f) };
}

/** The dates of a step: from the draft, else as loaded. */
export function datesOf(step: Step, draft: Draft): Dates {
  return draft.get(step.id) ?? { start: step.start, finish: step.finish };
}

/**
 * Move successors of the steps in `from` forward so that each starts on or after its earliest start.
 * Only steps reached from `from` move, only forward, never a predecessor; steps that already lie later
 * stay. A dependency with a cancelled end pulls nothing. It stops after as many rounds as there are
 * steps, so a cycle in old data cannot make it loop forever. Returns a new draft.
 */
export function pull(steps: Step[], deps: Dep[], draft: Draft, from: string[]): Draft {
  const byId = new Map(steps.map((s) => [s.id, s]));
  const out: Draft = new Map(draft);
  let moved = new Set(from);
  for (let round = 0; round < steps.length && moved.size > 0; round++) {
    const next = new Set<string>();
    for (const dep of deps) {
      if (!moved.has(dep.pred)) continue;
      const pred = byId.get(dep.pred);
      const succ = byId.get(dep.succ);
      if (!pred || !succ || pred.status === "cancelled" || succ.status === "cancelled") continue;
      const earliest = dayNo(datesOf(pred, out).finish) + 1 + dep.lag;
      const sd = datesOf(succ, out);
      const shift = earliest - dayNo(sd.start);
      if (shift > 0) {
        out.set(succ.id, { start: addDays(sd.start, shift), finish: addDays(sd.finish, shift) });
        next.add(succ.id);
      }
    }
    moved = next;
  }
  return out;
}

/** Why a step breaks a rule: start after finish, a milestone over more than one day, or a dependency. */
export interface Problem {
  rule: "order" | "milestone" | "dependency";
  dep?: string;
  earliest?: string;
}

/**
 * The date rules of the server hook, applied to the draft: problems per step id. As on the server,
 * the date rule of a dependency is skipped while one of its ends is cancelled. Progress, the
 * same-project rule, duplicates and cycles are left to the server.
 */
export function check(steps: Step[], deps: Dep[], draft: Draft): Map<string, Problem[]> {
  const out = new Map<string, Problem[]>();
  const add = (id: string, p: Problem) => out.set(id, [...(out.get(id) ?? []), p]);
  const byId = new Map(steps.map((s) => [s.id, s]));
  for (const s of steps) {
    const d = datesOf(s, draft);
    if (dayNo(d.start) > dayNo(d.finish)) add(s.id, { rule: "order" });
    if (s.milestone && d.start !== d.finish) add(s.id, { rule: "milestone" });
  }
  for (const dep of deps) {
    const pred = byId.get(dep.pred);
    const succ = byId.get(dep.succ);
    if (!pred || !succ || pred.status === "cancelled" || succ.status === "cancelled") continue;
    const earliest = dayNo(datesOf(pred, draft).finish) + 1 + dep.lag;
    if (dayNo(datesOf(succ, draft).start) < earliest) add(succ.id, { rule: "dependency", dep: dep.id, earliest: isoOf(earliest) });
  }
  return out;
}

/** The steps whose draft differs from what was loaded. */
export function changed(steps: Step[], draft: Draft): Step[] {
  return steps.filter((s) => {
    const d = draft.get(s.id);
    return d !== undefined && (d.start !== s.start || d.finish !== s.finish);
  });
}

export interface Order {
  ops: Array<{ op: "update"; id: string; types: { "projects:Step": Partial<Dates> } }>;
  expectVersions: Record<string, number>;
}

/** One order for the whole draft: an update per changed step, with only the changed dates, and its version. */
export function orderFor(steps: Step[], draft: Draft): Order {
  const ops: Order["ops"] = [];
  const expectVersions: Record<string, number> = {};
  for (const s of changed(steps, draft)) {
    const d = draft.get(s.id)!;
    const values: Partial<Dates> = {};
    if (d.start !== s.start) values.start = d.start;
    if (d.finish !== s.finish) values.finish = d.finish;
    ops.push({ op: "update", id: s.id, types: { "projects:Step": values } });
    expectVersions[s.id] = s.version;
  }
  return { ops, expectVersions };
}

/** Rows in display order: by start, then name. */
export function rows(steps: Step[], draft: Draft): Step[] {
  return [...steps].sort((a, b) => {
    const da = dayNo(datesOf(a, draft).start);
    const db = dayNo(datesOf(b, draft).start);
    return da - db || a.name.localeCompare(b.name);
  });
}

/** The span of days to show: from the earliest start to the latest finish, with a margin; around `today` when there are no steps. */
export function span(steps: Step[], draft: Draft, today: string, margin = 3): { from: number; to: number } {
  const days = steps.flatMap((s) => {
    const d = datesOf(s, draft);
    return [dayNo(d.start), dayNo(d.finish)];
  });
  if (days.length === 0) days.push(dayNo(today));
  return { from: Math.min(...days) - margin, to: Math.max(...days) + margin };
}
