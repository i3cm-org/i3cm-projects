# i3cm-projects

The projects module of i3cm, namespace `projects:`: project management with
graphical planning.

It provides projects and project steps, each with its own room; dates, durations,
dependencies between steps and milestones; access rules derived from project
membership and step responsibility instead of one group per project; and a Gantt
chart in which steps can be moved and resized by drag and drop. Every change made
in the chart is an ordinary request to the server, which validates it, for example
against a violated dependency. Tasks and documents attach to a project or a step.

This repository holds the module. Work in progress; nothing here is released yet.

## Layout

- `i3cm/module.ts` — module manifest
- `i3cm/types/` — types
- `i3cm/aspects/` — aspects
- `i3cm/i18n/{de,en}.ftl` — texts
- `i3cm/ui/<namespace>.html` — UI templates
- `i3cm/ui/*.ts` — UI components (the Gantt chart)
- `ops/` — operations and hooks (Rust, WebAssembly)

## Building

The module code is a WebAssembly component built against the kernel's WIT world `i3cm:module`
(copy in `ops/wit/`). Build it without local paths in the artifact, and check before packing:

```sh
cd ops
cargo test -p projects-logic
RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$PWD=/src" \
  cargo build --release --target wasm32-wasip2
strings target/wasm32-wasip2/release/projects_ops.wasm | grep -c /home   # expect 0
```

Pack with the kernel's `tools/typecat/pack.mjs` and `--wasm ops/target/wasm32-wasip2/release/projects_ops.wasm`.

The browser code (`i3cm/ui/*.ts`, the Gantt chart `<projects-gantt>`) is checked and translated by the
kernel's `typecat check` and `pack.mjs`. Its tests run with Node 22 or later, against the frame's
module `@i3cm/ui` of a checkout of the base:

```sh
I3CM_BASE=<base checkout>/product node --import ./ui-tests/setup.mjs --test ui-tests/*.test.mjs
```

## License

Apache-2.0, see [LICENSE](LICENSE).
