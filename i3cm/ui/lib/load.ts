// Loading a project's schedule through the frame's api, without DOM.
import type { Dep, Step } from "./schedule.ts";

/** The frame's authenticated fetch (rejects with an ApiError). */
export type Api = (path: string, init?: RequestInit) => Promise<Response>;

/** At most this many objects per batch read (the server's limit). */
export const MAX_STEPS = 200;
/** At most this many requests at the same time. */
const PARALLEL = 6;

export interface Schedule {
  project: { id: string; name: string; version: number };
  steps: Step[];
  deps: Dep[];
  /** True when the project has more steps than are shown. */
  truncated: boolean;
}

interface ObjectJson {
  id: string;
  _version: number;
  types?: Array<{ type: string; displayName?: string }>;
  parts?: Array<{ type: string; attributes: Record<string, unknown> }>;
}

const json = async <T>(api: Api, path: string, init?: RequestInit): Promise<T> => (await (await api(path, init)).json()) as T;

/** The attributes of one type part of an object. */
export function part(o: ObjectJson, type: string): Record<string, unknown> {
  return o.parts?.find((p) => p.type === type)?.attributes ?? {};
}

async function batch(api: Api, ids: string[]): Promise<ObjectJson[]> {
  if (ids.length === 0) return [];
  const r = await json<{ objects: ObjectJson[] }>(api, "/v1/objects/batch", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ ids }),
  });
  return r.objects;
}

/** Run `f` over `items`, at most `n` at a time, results in order. */
async function pool<T, R>(items: T[], n: number, f: (t: T) => Promise<R>): Promise<R[]> {
  const out: R[] = new Array(items.length);
  let next = 0;
  const worker = async () => {
    while (next < items.length) {
      const i = next++;
      out[i] = await f(items[i]);
    }
  };
  await Promise.all(Array.from({ length: Math.min(n, items.length) }, worker));
  return out;
}

const ends = (api: Api, id: string, end: string) =>
  json<Array<{ id: string }>>(api, `/v1/objects/${encodeURIComponent(id)}/ends/${end}?limit=${MAX_STEPS}`);

export function stepOf(o: ObjectJson): Step {
  const a = part(o, "projects:Step");
  return {
    id: o.id,
    version: o._version,
    name: String(a.name ?? ""),
    start: String(a.start ?? ""),
    finish: String(a.finish ?? ""),
    milestone: a.milestone === true,
    status: String(a.status ?? ""),
    progress: typeof a.progress === "number" ? a.progress : 0,
  };
}

/** Load a project, its steps (with versions) and the dependencies between them. */
export async function loadSchedule(api: Api, projectId: string): Promise<Schedule> {
  const p = await json<ObjectJson>(api, `/v1/objects/${encodeURIComponent(projectId)}`);
  const pa = part(p, "projects:Project");
  const list = await json<Array<{ id: string }>>(api, `/v1/objects/${encodeURIComponent(projectId)}/ends/steps?limit=${MAX_STEPS + 1}`);
  const truncated = list.length > MAX_STEPS;
  const steps = (await batch(api, list.slice(0, MAX_STEPS).map((s) => s.id))).map(stepOf).filter((s) => s.start && s.finish);
  const shown = new Set(steps.map((s) => s.id));

  // the REST answers carry no references: the two ends of each dependency come from the two lists
  const succOf = new Map<string, string>();
  const predOf = new Map<string, string>();
  await pool(steps, PARALLEL, async (s) => {
    const [asSucc, asPred] = await Promise.all([ends(api, s.id, "predecessorLinks"), ends(api, s.id, "successorLinks")]);
    for (const d of asSucc) succOf.set(d.id, s.id);
    for (const d of asPred) predOf.set(d.id, s.id);
  });
  const depIds = [...succOf.keys()].filter((id) => predOf.has(id) && shown.has(predOf.get(id)!));
  const depObjects = await batch(api, depIds);
  const deps: Dep[] = depObjects.map((o) => {
    const lag = part(o, "projects:Dependency").lag;
    return { id: o.id, pred: predOf.get(o.id)!, succ: succOf.get(o.id)!, lag: typeof lag === "number" ? lag : 0 };
  });

  return { project: { id: p.id, name: String(pa.name ?? ""), version: p._version }, steps, deps, truncated };
}
