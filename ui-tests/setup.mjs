// node --import ./ui-tests/setup.mjs --test ui-tests/
import { register } from "node:module";
register("./hooks.mjs", import.meta.url);
