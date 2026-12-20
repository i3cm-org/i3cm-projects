# Building, checking, packing and testing

In the commands below `<base>` is a checkout of the base
([i3cm-base](https://github.com/i3cm-org/i3cm-base)), the directory that holds `tools/`, `types/`
and `ui/`.

## Prerequisites

- Rust 1.88 or later (the crates use edition 2024 and let chains) with the target `wasm32-wasip2`:
  `rustup target add wasm32-wasip2`. The component is generated with `wit-bindgen` 0.63, which
  Cargo fetches.
- Node 22.18 or later for the kernel's tools and the UI tests.
- Checkouts of the base and of the required modules `tasks` and `dms`.
- To run the module: a kernel of the 0.12 line, 0.12.4 or later (`minKernel` in the manifest).
  Version 0.5.0 is not released ([operator/README.md](../operator/README.md#requirements)).

## Crates

| Crate | Directory | Content |
|---|---|---|
| `projects-logic` | `ops/logic/` | operations and hooks in plain Rust behind a small host trait; all unit tests live here |
| `projects-ops` | `ops/component/` | the WebAssembly component (`cdylib`) that implements the trait with the kernel's WIT world; builds only for `wasm32-wasip2` |

`ops/wit/` holds a copy of the kernel's WIT world `i3cm:module` 0.11.0 from kernel v0.12.6 (kernel v0.12.8 still loads it), and
CI checks against the kernel v0.12.8.

## Testing

The operations and hooks have unit tests that run without the kernel:

```sh
cd ops
cargo test -p projects-logic
cargo clippy -p projects-logic --all-targets -- -D warnings
```

They run against an in-memory stand-in for the kernel (`ops/logic/src/tests.rs`). It models what
the module relies on: references with both ends and parts deleted with their whole; placements in
several rooms with their origin (`own`, `rule`, `whole`), as `get` reports them in `placements`,
and the placement rule of `concerns` taking back only its own placement; rooms with their parents;
the hooks `settleAccess` and `guardDelete` running inside each order; an assignment accepted only
alone in its order; group names unique in the tenant; `query` by attribute and by page; and the
caller's rights. Every order is logged, so a test counts the writes of one call against the write
budget, and the lifecycle hook `upgradeAccess` is driven over its sections the way the kernel does
(`more`, `state`, `section`). One test reads `i3cm/module.ts` and checks that every operation the
manifest declares is known to the code.

What only a real kernel can show (cascades, placements, locks, lifecycle sections, rights) is
listed as a test plan in [runtime-checks.md](runtime-checks.md).

The tests of the browser code and of the manifest run without a browser, on Node 22.18 or later, which runs the
TypeScript sources directly. `I3CM_BASE` is the base checkout; the frame's module `@i3cm/ui` and
the test helpers come from there:

```sh
I3CM_BASE=<base> node --import ./ui-tests/setup.mjs --test ui-tests/*.test.mjs
```

`ui-tests/manifest.test.mjs` checks invariants of `i3cm/module.ts` that the rights rest on: no
profile carries a condition or a minus right; the profiles the module assigns name no room and
carry `assign: "data"`, the others name a room; the module's account holds every right of each
profile it assigns; only the module's account deletes projects and steps; no user profile places or
removes; only the profile `archived` blocks; rights name only the module's rooms or the root; every
hook-only operation has a hook, and no other operation is called by one; exactly the operations
that grant through the module's account are `humanOnly` (`repairAccess` among them); placement
rules have unique names and aim at the module's rooms or at room ends.

## Building the component

Build it without local paths in the artifact:

```sh
cd ops
RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$PWD=/src" \
  cargo build --release --target wasm32-wasip2
strings target/wasm32-wasip2/release/projects_ops.wasm | grep -c /home   # expect 0
```

## Checking the declarative part

The kernel's type compiler checks types, views, profiles, texts, templates and the browser code and
reports all issues with their positions as JSON.

> **Not yet checked for 0.5.0.** The declarative part of 0.5.0 uses kernel 0.12 features: the block
> in the profile `archived`, the rights `place`, `remove` and `grant`, profiles with
> `assign: "data"`, placement rules, `humanOnly` operations and the `upgrade` hook. The type
> compiler check runs in CI once the 0.12 packages of `tasks` and `dms` are published.
>
> The type compiler warns with `operation.grants_without_human` for every operation of the module
> that is not `humanOnly`, because the module's account holds `grant`. This includes the hook
> operations, which cannot be `humanOnly`, and `addDependency` and `fileItem`. The warning is
> expected and accepted.

```sh
cd <base>
node tools/typecat/typecat.mjs check types --module <this checkout> \
     --module <tasks checkout> --module <dms checkout>
```

It also runs the server's own catalog check when it finds the server binary: give it with
`--server <i3cm-server binary>` or the variable `I3CM_SERVER`, otherwise `i3cm-server` is looked up
in `PATH`. When the server's check cannot run, the result carries the warning
`typecat.server_check_skipped`; `--server none` leaves it out.

## Packing

Pack with the kernel's `pack.mjs`, from the root of this repository:

```sh
node <base>/tools/typecat/pack.mjs <base>/types . \
     --wasm ops/target/wasm32-wasip2/release/projects_ops.wasm --version <version> --out <dir> \
     --module <tasks checkout> --module <dms checkout>
```

`<dir>` then holds `projects-<version>.tar.gz`. `pack.mjs` also translates the browser code into the
package and refuses to pack when that code has errors. Without a signing key the package is
unsigned.

## Continuous integration

`.github/workflows/ci.yml` runs on every push, using the shared workflows of the i3cm
organisation: format check, the UI tests, clippy, the component build and the unit tests. A tag
`v<major>.<minor>.<patch>` also packs the module and hands it to the release workflow, which signs
and publishes it. The type check is switched off in CI; it runs there once the packages of the
required modules are published, for 0.5.0 those of the 0.12 line.
