// A project with two steps a → b (lag 1) as the API answers it.
const stepObj = (id, version, start, finish) => ({ id, _version: version, parts: [{ type: "projects:Step", attributes: { name: id.toUpperCase(), start, finish, status: "planned", progress: 0 } }] });

export function scheduleRoutes({ missing = [] } = {}) {
  const steps = { a: stepObj("a", 11, "2026-12-01", "2026-12-05"), b: stepObj("b", 12, "2026-12-07", "2026-12-09") };
  const deps = { d1: { id: "d1", _version: 13, parts: [{ type: "projects:Dependency", attributes: { kind: "finish_start", lag: 1 } }] } };
  const all = { ...steps, ...deps };
  return {
    "GET /v1/objects/p": { body: { id: "p", _version: 5, parts: [{ type: "projects:Project", attributes: { name: "Build" } }] } },
    "GET /v1/objects/p/ends/steps?limit=201": { body: [{ id: "a" }, { id: "b" }] },
    "GET /v1/objects/a/ends/predecessorLinks?limit=200": { body: [] },
    "GET /v1/objects/a/ends/successorLinks?limit=200": { body: [{ id: "d1" }] },
    "GET /v1/objects/b/ends/predecessorLinks?limit=200": { body: [{ id: "d1" }] },
    "GET /v1/objects/b/ends/successorLinks?limit=200": { body: [] },
    "POST /v1/objects/batch": ({ body }) => ({
      body: { objects: body.ids.filter((id) => !missing.includes(id) && all[id]).map((id) => all[id]), missing: body.ids.filter((id) => missing.includes(id)) },
    }),
  };
}
