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
- To run the module: kernel 0.13.0-beta.7 or later with the features `folders`, `room-kinds`,
  `seats`, `blockers`, `clone`, `weak-references`, `link-replace`, `get-with`, `query-room`,
  `room-protect`, `host-room-protection`, `object-protected-by`, `hook-report` and `room-kind-later`
  (`minKernel` and `kernelFeatures` in the manifest; CI checks out the kernel at its tag
  v0.13.0-beta.7, `KERNEL_REF` in `.github/workflows/ci.yml`, for its tools typecat and `pack.mjs`) ([operator/README.md](../operator/README.md#requirements)).
  Earlier kernels kept the local names of an order (`ref` of `create`) for the whole order instead
  of one `order` call, which the module still works around (see
  [Local names](#local-names-in-orders)), and did not let a unique name (such as a group name) be
  used again after the object that held it was deleted.

## Crates

| Crate | Directory | Content |
|---|---|---|
| `projects-logic` | `ops/logic/` | operations and hooks in plain Rust behind a small host trait; all unit tests live here |
| `projects-ops` | `ops/component/` | the WebAssembly component (`cdylib`) that implements the trait with the kernel's WIT world; builds only for `wasm32-wasip2` |

`ops/wit/` holds a copy of the kernel's WIT world `i3cm:module` 0.13.0 (kernel v0.13.0-beta.7,
with `blockers`, `get-with`, `seat-holders`, `seats-of`, `may-caller` and `room-protection`). CI checks
against the kernel v0.13.0-beta.7.

## Local names in orders

Up to kernel 0.12.8 a local name in an order (the `ref` of a `create`) holds for the whole order of
a request: for every `order` call of the operation and of every hook that runs inside it. A name
used twice is refused with `order.duplicate_ref`. The module therefore makes each local name unique
on its own: `projects:<kind>:<anchor>:<nonce>:<counter>`, with the kind of object, the ID it hangs
on (the project, step or group), a random number drawn once per instance of the component and a
counter of that instance. The kernel starts a new instance for each operation and each hook, so a
hook that runs twice in one order draws a new number each time.

## Testing

The operations and hooks have unit tests that run without the kernel:

```sh
cd ops
cargo test -p projects-logic
cargo clippy -p projects-logic --all-targets -- -D warnings
```

They run against an in-memory stand-in for the kernel (`ops/logic/src/tests.rs`). It models what
the module relies on: references with both ends and parts deleted with their whole; placements in
several rooms with their origin (`own`, `rule`, `whole`), as `get` reports them in `placements`;
rooms with their parents and `room-children` in pages, child rooms up to a cap with `roomsMore`; the hooks `settleAccess` and `guardDelete`
running inside each order; an assignment accepted only alone in its order; group names unique in
the tenant; IDs as UUIDs; `query` by attribute, by page and by the module's named filters
`withOpenSteps` and `withDoneSteps`; local names of orders refused when used a second time (more
strictly than the kernel: for the stand-in's whole life, not only for one order); and the caller's
rights. Every order is logged and every read counted, so a test counts the writes and reads of one
call against the budgets (a removal of a project with 600 steps, each call within them; the reads
of adding a step to a project of 300 steps no more than to one of 10), and the lifecycle hook
`upgradeAccess` is driven over its sections the way the kernel does (`more`, `state`, `section`). One test reads `i3cm/module.ts` and checks that every operation the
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
removes, and the clerk places only documents, renditions, tasks, deadlines and steps; only the
profile `archived` blocks; rights name only the module's rooms or the root, and `includes` name the
module's profiles with their namespace (`projects:directory`); every hook-only operation has a
hook, and no other operation is called by one; exactly `removeStep`, `removeArea`,
`repairAccess`, `retryRepair`, `settleFinding`, `createProject` and `cloneProject` act as the granting account `system`, and no operation is
`humanOnly`; only the manager, administrators and the module's account delete steps and areas;
of the profiles of people only `admin` creates roles (the right `repairAccess`, `retryRepair` and
`settleFinding` ask for); the clerk holds no `grant`, creates nothing, writes only projects and freezes only
projects; only the manager, administrators and `system` freeze besides it, and only the project
and its state types; `guardFreeze` sees a freeze of every type of the module but `NeedsRepair` and the state
types; `system` is the first carrier; placement rules have unique names and
aim at the module's rooms or at room ends; the one schedule runs `repairQueue` every minute, an
operation that impersonates nobody and that a schedule may run, and the module account creates,
writes and takes off the `tasks:Task` part of a finding.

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
reports all issues with their positions as JSON. It reads `i3cm/module.ts` as data: every
declaration there must be a plain literal, without constants, helper functions or spreads, so the
manifest writes each profile and operation out in full.

> **Checked locally, not yet in CI.** The declarative part of 0.5.0 uses kernel 0.12 features: the
> block in the profile `archived`, the rights `place`, `remove` and `grant`, profiles with
> `assign: "data"`, placement rules, `humanOnly` operations and the `upgrade` hook. It passes the
> type compiler of kernel v0.12.8 without errors. The check runs in CI once the 0.12 packages of
> `tasks` and `dms` are published. The type compiler does not check the paths of named filters
> (such as `steps.status`); the server's catalog check does.
>
> From 0.6.0 no operation is `humanOnly`
> ([decision 0023](../decisions/0023-profile-rights-instead-of-human-only-operations.md)): each asks
> the caller for a right of its profiles. `createProject` (for the parties it names),
> `cloneProject` (the copy), `addStep`, `setStepLead`,
> `removeStep`, `moveFolder`, `removeArea`, `repairAccess`,
> `retryRepair` and `settleFinding` act as the granting account `system`, so the type compiler warns `operation.grants_without_human` for
> these ten; `removeFolder` runs as the caller and brings no such warning. The kernel refuses the
> grants such an operation would make for an invited agent itself
> (`grant.reserved`). It also warns `profile.user_moves` for `manager` and `admin`, which freeze
> for the check of `archiveProject`; the hook `guardFreeze` refuses every direct freeze. The type
> compiler of kernel 0.13.0-beta.5 reports these warnings and no error; `freeze` is given
> on the project and its state types only, not on `NeedsRepair` (`@noFreeze`).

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
and publishes it. A push to any other branch than the default one, and a manual run on any branch, also packs
the module, unsigned, as the job `package` with the same kernel tools and required modules, and
keeps it as the run's artifact `i3cm-package-<commit>` for 14 days, for runtime checks before a
tag. CI fetches the published packages of the required modules `tasks` and `dms`
(`module-deps` in `ci.yml`, each with its SHA-256); the type check and packing use them. The
module checkouts above (`--module`) may be given as these package files as well.
