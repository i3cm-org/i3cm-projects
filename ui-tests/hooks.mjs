// Resolve "@i3cm/ui" to the frame's module of a checkout of the base (I3CM_BASE: its product directory).
import { pathToFileURL } from "node:url";
import { join } from "node:path";

export async function resolve(specifier, context, next) {
  if (specifier === "@i3cm/ui") {
    const base = process.env.I3CM_BASE;
    if (!base) throw new Error("set I3CM_BASE to the product directory of the base (with ui/lib/i3cm-ui.js)");
    return { url: pathToFileURL(join(base, "ui/lib/i3cm-ui.js")).href, shortCircuit: true };
  }
  return next(specifier, context);
}
