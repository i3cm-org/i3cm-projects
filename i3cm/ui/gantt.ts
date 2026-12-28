import { I3cmElement, ApiError, el, svg } from "@i3cm/ui";
import { loadSchedule, type Schedule } from "./lib/load.ts";
import {
  applyEdit, check, changed, datesOf, dayNo, isoOf, orderFor, pull, rows, span,
  type Draft, type Edit, type Problem, type Step,
} from "./lib/schedule.ts";

const ROW = 28;
const HEAD = 36;
const LABEL = 220;
const ZOOM_KEY = "projects-gantt-zoom";

type Zoom = "day" | "week";

/** Colours from the frame's Fluent tokens, so light and dark follow the theme. */
const CSS = `
projects-gantt { display: block; font: inherit; }
.projects-gantt-toolbar { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; margin: 4px 0 8px; }
.projects-gantt-message.error { color: var(--colorPaletteRedForeground1, #b10e1c); }
.projects-gantt-message .hint, projects-gantt .hint { color: var(--colorNeutralForeground3, #616161); }
svg.projects-gantt text { fill: var(--colorNeutralForeground1, #242424); font-size: 12px; }
svg.projects-gantt text.day, svg.projects-gantt text.month { fill: var(--colorNeutralForeground3, #616161); font-size: 10px; }
svg.projects-gantt line.week { stroke: var(--colorNeutralStroke2, #e0e0e0); }
svg.projects-gantt line.today { stroke: var(--colorBrandForeground1, #0f6cbd); stroke-dasharray: 3 3; }
svg.projects-gantt .bar { cursor: grab; outline: none; }
svg.projects-gantt .bar .body, svg.projects-gantt .bar .diamond { fill: var(--colorBrandBackground2, #ebf3fc); stroke: var(--colorBrandStroke1, #0f6cbd); }
svg.projects-gantt .bar .progress { fill: var(--colorBrandBackground, #0f6cbd); opacity: .5; pointer-events: none; }
svg.projects-gantt .bar .edge { fill: transparent; cursor: ew-resize; }
svg.projects-gantt .bar.dirty .body, svg.projects-gantt .bar.dirty .diamond { stroke-width: 2; stroke-dasharray: 4 2; }
svg.projects-gantt .bar.closed { opacity: .55; }
svg.projects-gantt .bar.bad .body, svg.projects-gantt .bar.bad .diamond { fill: var(--colorPaletteRedBackground2, #f1bbbc); stroke: var(--colorPaletteRedBorder2, #c50f1f); }
svg.projects-gantt .bar:focus .body, svg.projects-gantt .bar:focus .diamond { stroke-width: 3; }
svg.projects-gantt .arrow { fill: none; stroke: var(--colorNeutralStroke1, #8a8a8a); }
svg.projects-gantt .arrow.bad { stroke: var(--colorPaletteRedBorder2, #c50f1f); }
svg.projects-gantt .arrowhead { fill: var(--colorNeutralStroke1, #8a8a8a); }
`;

/** Errors after which the draft is thrown away and the chart loaded again. */
const RELOAD = new Set(["version.changed", "rights.denied", "grant.reserved", "object.not_found"]);
/** Errors after which the draft stays and the next save repeats the order with the same idempotency key. */
const AGAIN = new Set(["lock.held", "order.retry", "tenant.busy"]);

function readZoom(): Zoom {
  try { return localStorage.getItem(ZOOM_KEY) === "week" ? "week" : "day"; } catch { return "day"; }
}
function writeZoom(z: Zoom): void {
  try { localStorage.setItem(ZOOM_KEY, z); } catch { /* no storage: the default applies next time */ }
}
const today = (): string => new Date().toISOString().slice(0, 10);
const newKey = (): string => globalThis.crypto?.randomUUID?.() ?? `${Date.now()}-${Math.random()}`;

/** A message above the chart: what happened, and the server's hint if there is one. */
interface Message { kind: "info" | "error"; text: string; hint?: string }

/**
 * Gantt chart of one project: bars for steps, diamonds for milestones, arrows for dependencies.
 * Dragging or the arrow keys change a draft; saving sends one order with expected versions, and the
 * server's hook has the last word. In a snippet the project is the shown object; with the attribute
 * `picker` (tool page) the user chooses it.
 *
 * Mouse: drag a bar to move it, drag one of its ends to change start or finish; a milestone only
 * moves. Keys on a focused bar: Left and Right move it by a day, with Shift they change the finish,
 * Enter saves, Escape discards the draft. While a save runs, mouse and keys are ignored.
 *
 * The local check is feedback only. Like the server it skips the date rule of a dependency while
 * one of its ends is cancelled.
 */
export class GanttElement extends I3cmElement {
  schedule: Schedule | null = null;
  draft: Draft = new Map();
  problems = new Map<string, Problem[]>();
  /** The step the server named in its refusal, drawn like one that breaks a rule: `params.step` of a schedule refusal, else `params.id` of a kernel error. */
  refused = new Set<string>();
  message: Message | null = null;
  pullSuccessors = true;
  zoom: Zoom = readZoom();
  projects: Array<{ id: string; displayName: string }> | null = null;
  chosen: string | null = null;
  saving = false;
  /** progress() and state() of the project, from the data source projectState; null while unknown. */
  projectState: { progress: string; state: string } | null = null;
  #loadedFor: string | null = null;
  #loading: Promise<void> | null = null;
  #key: string | null = null;
  #drag: { id: string; edit: Edit; x: number; base: Draft } | null = null;
  #focus: string | null = null;

  get projectId(): string | null {
    return this.getAttribute("picker") !== null ? this.chosen : (this.context?.id ?? null);
  }

  override update(): void {
    if (this.getAttribute("picker") !== null && this.projects === null) void this.loadProjects();
    const id = this.projectId;
    if (id && id !== this.#loadedFor) void this.reload();
    else this.render();
  }

  async loadProjects(): Promise<void> {
    this.projects = [];
    const base = "/v1/types/projects:Project/objects?limit=100";
    try {
      this.projects = await (await this.api(`${base}&where=${encodeURIComponent("@projects:activeProjects")}`)).json();
    } catch {
      try { this.projects = await (await this.api(base)).json(); } catch (e) { this.fail(e); }
    }
    this.render();
  }

  /** Load the project again and drop the draft. A message stays. */
  async reload(): Promise<void> {
    const id = this.projectId;
    if (!id) { this.render(); return; }
    this.#loadedFor = id;
    this.projectState = null;
    const run = (async () => {
      try {
        // plan and state side by side; the state is asked again on every load, after a save too
        const [schedule, state] = await Promise.all([loadSchedule(this.api, id), this.loadState(id)]);
        this.schedule = schedule;
        this.projectState = state;
        this.draft = new Map();
        this.refused = new Set();
        this.#key = null;
        this.recheck();
      } catch (e) {
        this.schedule = null;
        this.fail(e);
      }
    })();
    this.#loading = run;
    await run;
    if (this.#loading === run) this.#loading = null;
    this.render();
  }

  /** The state of the project as the module computes it; null if it cannot be asked (the chart works without). */
  async loadState(id: string): Promise<{ progress: string; state: string } | null> {
    try {
      const r = await this.api("/v1/modules/projects/ops/projectState", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ project: id }),
      });
      const a = (await r.json()) as { progress?: unknown; state?: unknown };
      return typeof a.state === "string" ? { progress: String(a.progress ?? ""), state: a.state } : null;
    } catch {
      return null;
    }
  }

  recheck(): void {
    this.problems = this.schedule ? check(this.schedule.steps, this.schedule.deps, this.draft) : new Map();
  }

  /** Change one step of the draft, then pull its successors if that is switched on. */
  edit(id: string, edit: Edit, delta: number, base: Draft = this.draft): void {
    const s = this.schedule?.steps.find((x) => x.id === id);
    if (!s || !this.schedule) return;
    const next: Draft = new Map(base);
    next.set(id, applyEdit(s, datesOf(s, base), edit, delta));
    this.draft = this.pullSuccessors ? pull(this.schedule.steps, this.schedule.deps, next, [id]) : next;
    this.#key = null;
    this.refused = new Set();
    this.recheck();
    this.render();
  }

  discard(): void {
    this.draft = new Map();
    this.refused = new Set();
    this.message = null;
    this.#key = null;
    this.recheck();
    this.render();
  }

  /** Save the draft as one order, also when the local check shows problems: the server decides. Returns true when it was written. */
  async save(): Promise<boolean> {
    if (!this.schedule || this.saving) return false;
    const order = orderFor(this.schedule.steps, this.draft);
    if (order.ops.length === 0) return false;
    this.#key ??= newKey();
    this.saving = true;
    this.render();
    try {
      await this.api("/v1/orders", {
        method: "POST",
        headers: { "Content-Type": "application/json", "Idempotency-Key": this.#key },
        body: JSON.stringify(order),
      });
      const ids = order.ops.map((o) => o.id);
      this.message = { kind: "info", text: this.t("projects-ui-saved", { count: ids.length }) };
      this.saving = false;
      await this.reload();
      this.changed({ ids });
      return true;
    } catch (e) {
      this.saving = false;
      this.refusal(e);
      return false;
    }
  }

  /** Show a refusal of the server and decide what happens to the draft. */
  refusal(e: unknown): void {
    if (!(e instanceof ApiError)) { this.fail(e); this.render(); return; }
    const id = e.error_id ?? "";
    const text = this.t(`projects-ui-error-${id.replace(/[^a-z0-9]+/g, "-")}`);
    const known = !text.startsWith("projects-ui-error-");
    // the kernel's hints speak of the API (fields, requests); with an own text the chart shows only
    // that. The module's own hints (projects.*) are written for people and are shown.
    const hint = id.startsWith("projects.") || !known ? (e.hint ?? undefined) : undefined;
    this.message = { kind: "error", text: known ? text : (e.description ?? id), hint };
    if (RELOAD.has(id)) { void this.reload(); return; }
    if (!AGAIN.has(id)) this.#key = null;
    // the schedule hook names the step in `step`, the kernel's errors in `id`
    const named = e.params?.step ?? e.params?.id;
    const step = typeof named === "string" ? named : null;
    if (step) this.refused = new Set([step]);
    this.render();
  }

  fail(e: unknown): void {
    if (e instanceof ApiError) this.message = { kind: "error", text: e.description ?? e.error_id ?? String(e.status), hint: e.hint ?? undefined };
    else this.message = { kind: "error", text: String(e) };
  }

  // ---- drawing -------------------------------------------------------------------------------

  render(): void {
    const kids: Node[] = [el("style", {}, CSS), this.toolbar()];
    if (this.message) {
      kids.push(el("div", { class: `projects-gantt-message ${this.message.kind}`, role: this.message.kind === "error" ? "alert" : "status" },
        this.message.text, this.message.hint ? el("div", { class: "hint" }, this.message.hint) : null));
    }
    if (!this.projectId) kids.push(el("p", {}, this.t("projects-ui-choose")));
    else if (!this.schedule) kids.push(el("p", {}, this.#loading ? this.t("projects-ui-loading") : ""));
    else if (this.schedule.steps.length === 0) kids.push(el("p", {}, this.t("projects-ui-empty")));
    else {
      if (this.schedule.truncated) kids.push(el("p", { class: "hint" }, this.t("projects-ui-truncated", { count: this.schedule.steps.length })));
      kids.push(this.chart(this.schedule));
    }
    this.replaceChildren(...kids);
    if (this.#focus) (this.querySelector(`[data-step="${this.#focus}"]`) as HTMLElement | SVGElement | null)?.focus?.();
  }

  toolbar(): HTMLElement {
    const dirty = this.schedule ? changed(this.schedule.steps, this.draft).length : 0;
    const items: Array<Node | null> = [];
    if (this.getAttribute("picker") !== null) {
      const select = el("select", {
        "aria-label": this.t("projects-ui-project"),
        onchange: (ev: Event) => { this.chosen = (ev.target as HTMLSelectElement).value || null; this.update(); },
      }, el("option", { value: "" }, this.t("projects-ui-choose")),
      ...(this.projects ?? []).map((p) => el("option", { value: p.id, selected: p.id === this.chosen }, p.displayName)));
      items.push(select);
    }
    items.push(
      el("button", { type: "button", disabled: dirty === 0 || this.saving, onclick: () => void this.save() }, this.t("projects-ui-save")),
      el("button", { type: "button", disabled: dirty === 0 || this.saving, onclick: () => this.discard() }, this.t("projects-ui-discard")),
      el("label", {}, el("input", { type: "checkbox", checked: this.pullSuccessors, onchange: (ev: Event) => { this.pullSuccessors = (ev.target as HTMLInputElement).checked; } }), " ", this.t("projects-ui-pull")),
      el("button", { type: "button", "aria-pressed": String(this.zoom === "week"), onclick: () => { this.zoom = this.zoom === "day" ? "week" : "day"; writeZoom(this.zoom); this.render(); } },
        this.t(this.zoom === "day" ? "projects-ui-week" : "projects-ui-day")),
    );
    if (this.projectState) {
      items.push(el("span", { class: "projects-gantt-state", "data-state": this.projectState.state },
        this.t("projects-ui-state", { state: this.t(`projects-ui-state-${this.projectState.state}`) })));
    }
    return el("div", { class: "projects-gantt-toolbar" }, ...items);
  }

  chart(sc: Schedule): HTMLElement {
    const px = this.zoom === "day" ? 24 : 6;
    const list = rows(sc.steps, this.draft);
    const { from, to } = span(sc.steps, this.draft, today());
    const width = LABEL + (to - from + 1) * px;
    const height = HEAD + list.length * ROW;
    const x = (day: number) => LABEL + (day - from) * px;
    const rowOf = new Map(list.map((s, i) => [s.id, i]));
    const parts: Node[] = [];

    // header: months, and days in the day view
    for (let d = from; d <= to; d++) {
      const iso = isoOf(d);
      if (iso.endsWith("-01") || d === from) parts.push(svg("text", { x: x(d) + 2, y: 12, class: "month" }, iso.slice(0, 7)));
      if (this.zoom === "day") parts.push(svg("text", { x: x(d) + px / 2, y: 28, class: "day", "text-anchor": "middle" }, String(Number(iso.slice(8)))));
      else if (new Date(d * 86_400_000).getUTCDay() === 1) parts.push(svg("line", { x1: x(d), x2: x(d), y1: 18, y2: height, class: "week" }));
    }
    const t = dayNo(today());
    if (t >= from && t <= to) parts.push(svg("line", { x1: x(t) + px / 2, x2: x(t) + px / 2, y1: HEAD - 4, y2: height, class: "today" }));

    list.forEach((s, i) => {
      const y = HEAD + i * ROW;
      parts.push(svg("text", { x: 4, y: y + ROW / 2 + 4, class: "label" }, `${s.name} · ${this.t(`projects-Step-status-${s.status}`)}`));
      parts.push(this.bar(s, y, x, px));
    });

    // arrows from the predecessor's end to the successor's start
    for (const dep of sc.deps) {
      const pi = rowOf.get(dep.pred), si = rowOf.get(dep.succ);
      if (pi === undefined || si === undefined) continue;
      const p = list[pi], s = list[si];
      const x1 = x(dayNo(datesOf(p, this.draft).finish)) + px;
      const y1 = HEAD + pi * ROW + ROW / 2;
      const x2 = x(dayNo(datesOf(s, this.draft).start));
      const y2 = HEAD + si * ROW + ROW / 2;
      const bad = (this.problems.get(s.id) ?? []).some((q) => q.dep === dep.id);
      const mid = x1 + 6;
      parts.push(svg("path", { d: `M${x1},${y1} H${mid} V${y2} H${x2 - 2}`, class: bad ? "arrow bad" : "arrow", "marker-end": "url(#projects-gantt-head)" }));
    }

    const defs = svg("defs", {}, svg("marker", { id: "projects-gantt-head", viewBox: "0 0 6 6", refX: "5", refY: "3", markerWidth: "6", markerHeight: "6", orient: "auto" },
      svg("path", { d: "M0,0 L6,3 L0,6 z", class: "arrowhead" })));
    const root = svg("svg", { width, height, viewBox: `0 0 ${width} ${height}`, class: `projects-gantt ${this.theme ?? "light"}`, role: "group", "aria-label": sc.project.name }, defs, ...parts);
    const box = el("div", { class: "projects-gantt-scroll", style: "overflow-x:auto" }, root);
    box.addEventListener("pointermove", (ev) => this.onMove(ev as PointerEvent, px));
    box.addEventListener("pointerup", () => this.onUp());
    box.addEventListener("pointercancel", () => this.onUp());
    return box;
  }

  bar(s: Step, y: number, x: (d: number) => number, px: number): SVGElement {
    const d = datesOf(s, this.draft);
    const x0 = x(dayNo(d.start));
    const x1 = x(dayNo(d.finish)) + px;
    const probs = this.problems.get(s.id) ?? [];
    const bad = probs.length > 0 || this.refused.has(s.id);
    const dirty = this.draft.has(s.id) && (d.start !== s.start || d.finish !== s.finish);
    const cls = ["bar", bad ? "bad" : "", dirty ? "dirty" : "", s.status === "done" || s.status === "cancelled" ? "closed" : ""].filter(Boolean).join(" ");
    const title = svg("title", {}, [`${s.name}: ${d.start} – ${d.finish}`, ...probs.map((p) => this.t(`projects-ui-rule-${p.rule}`, { earliest: p.earliest ?? "" }))].join("\n"));
    const label = this.t("projects-ui-bar", { name: s.name, start: d.start, finish: d.finish });
    const common = { "data-step": s.id, tabindex: "0", role: "slider", "aria-label": label, "aria-valuetext": `${d.start} – ${d.finish}`, class: cls };
    const g = svg("g", common, title);
    const cy = y + ROW / 2;
    if (s.milestone) {
      const cx = x0 + px / 2, r = 8;
      g.append(svg("path", { d: `M${cx},${cy - r} L${cx + r},${cy} L${cx},${cy + r} L${cx - r},${cy} z`, class: "diamond" }));
    } else {
      const w = Math.max(x1 - x0, 2);
      g.append(svg("rect", { x: x0, y: y + 6, width: w, height: ROW - 12, rx: 3, class: "body" }));
      if (s.progress > 0) g.append(svg("rect", { x: x0, y: y + 6, width: (w * Math.min(s.progress, 100)) / 100, height: ROW - 12, rx: 3, class: "progress" }));
      g.append(svg("rect", { x: x0, y: y + 6, width: 6, height: ROW - 12, class: "edge", "data-edit": "start" }));
      g.append(svg("rect", { x: x1 - 6, y: y + 6, width: 6, height: ROW - 12, class: "edge", "data-edit": "finish" }));
    }
    g.addEventListener("pointerdown", (ev) => this.onDown(ev as PointerEvent, s.id));
    g.addEventListener("keydown", (ev) => this.onKey(ev as KeyboardEvent, s.id));
    g.addEventListener("focus", () => { this.#focus = s.id; });
    return g;
  }

  // ---- input ---------------------------------------------------------------------------------

  onDown(ev: PointerEvent, id: string): void {
    if (this.saving) return;
    const target = ev.target as Element | null;
    const edit = (target?.getAttribute?.("data-edit") as Edit | null) ?? "move";
    this.#drag = { id, edit, x: ev.clientX, base: new Map(this.draft) };
    this.#focus = id;
    try { (ev.currentTarget as Element | null)?.closest?.(".projects-gantt-scroll")?.setPointerCapture?.(ev.pointerId); } catch { /* capture is a convenience */ }
    ev.preventDefault();
  }

  onMove(ev: PointerEvent, px: number): void {
    const d = this.#drag;
    if (!d) return;
    const delta = Math.round((ev.clientX - d.x) / px);
    this.edit(d.id, d.edit, delta, d.base);
  }

  onUp(): void {
    this.#drag = null;
  }

  onKey(ev: KeyboardEvent, id: string): void {
    if (this.saving) return;
    this.#focus = id;
    if (ev.key === "ArrowRight" || ev.key === "ArrowLeft") {
      this.edit(id, ev.shiftKey ? "finish" : "move", ev.key === "ArrowRight" ? 1 : -1);
      ev.preventDefault();
    } else if (ev.key === "Enter") {
      void this.save();
      ev.preventDefault();
    } else if (ev.key === "Escape") {
      this.discard();
      ev.preventDefault();
    }
  }
}
