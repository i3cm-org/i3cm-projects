# i3cm-projects

**i3cm brings agentic work to systems of record.** AI agents are fast, flexible and productive. Business software has to be traceable, true to its data and reliable. i3cm joins the two. Every change is a transaction and creates a new version, nothing is overwritten, and every state can be traced and restored. That makes it safe to let agents work directly on the data a business depends on. The same base scales from one person's knowledge store to replacing an ERP.

**Agents work the way they already do.** Today's agents are at home with Unix tools and file systems: `ls`, `cat`, `grep`, `find`, editors and pipes. i3cm meets them there instead of inventing a protocol of their own. The data appears as a file system, and Unix tools read and write it, with the same rights and the same versioning as the API. Agents need no adapter and no training on a new interface, so they work at full speed; our current tests confirm this.

**From notes to an application — if you want one.** Agents like to work in plain Markdown files: notes, decisions, task lists. In i3cm such a working folder is data from the first line — every file is an object with a type and a history — and it can stay that way: flexible, changed by agents and people as the work requires. When a way of working has proven itself, it can be turned into an application with rights, checks and a user interface, while the files remain the same objects. An existing wiki is brought in with one tool, and a mere pile of documents is first turned into such a wiki the way agents already do well.

**Quickstart.** One command starts i3cm on your machine: `podman run --rm -it -v $XDG_RUNTIME_DIR/podman/podman.sock:/run/podman.sock ghcr.io/i3cm-org/i3cm-start:<version> up single`. Details, Docker, macOS and Windows, and the start prompts for agents are in [i3cm-start](https://github.com/i3cm-org/i3cm-start) ([start prompts](https://github.com/i3cm-org/i3cm-start/tree/main/prompts)).

**Under heavy development.** i3cm is young and moves fast. Interfaces, data formats and module contracts are not stable yet, and by design they will change until 1.0. Pin exact versions and expect breaking changes.

**Built with agentic software engineering.** Agents write most of the code, tests and documentation. People set the direction, make the decisions and are responsible for the result. Agents built on other models than the one that wrote a change review it, and every design decision is recorded.

**Free as a base, open for business.** We believe that base software like this should be free: it opens up many possibilities and leaves users in control of their own systems. That is why i3cm is open source under Apache-2.0. We invite everyone to contribute general-purpose modules as open source too, and we also want specialised software on top of i3cm to be offered under commercial licenses. Apache-2.0 allows both, and its explicit patent grant protects everyone who uses or contributes to i3cm.

**Contributions welcome.** Ideas, questions, bug reports and code are all welcome. Topics where help is especially wanted are collected in the [Discussions](https://github.com/i3cm-org/i3cm-base/discussions). The [documentation](https://github.com/i3cm-org/i3cm-base/tree/main/docs) explains the concepts.

**This repository** is the `projects` module of [i3cm](https://github.com/i3cm-org/i3cm-base). Modules bring the business functions, such as tasks, documents and mail. The kernel provides objects, versions, rights and the interfaces for people and agents.

## What this repository contains

The projects module of i3cm, namespace `projects:`: project management with
graphical planning.

It provides projects and project steps, each with its own room; dates, durations,
dependencies between steps and milestones; access rules derived from project
membership and step responsibility instead of one group per project; and a Gantt
chart in which steps can be moved and resized by drag and drop. Every change made
in the chart is an ordinary request to the server, which validates it, for example
against a violated dependency. Tasks and documents attach to a project or a step.

Version 0.4.0, under development. The module requires the modules `base`, `tasks` and `dms`. Its
texts come in German and English (`de`, `en`).

## Types

- **`projects:Project`**: `name`, `description` (Markdown), `status` (`planned`, `active`,
  `on_hold`, `done`, `cancelled`), its room (`room`), who manages it (`projectManager`), who
  takes part (`projectMembers`) and the rooms of its steps (`stepRooms`, kept by the module);
  managers and members are accounts or groups.
- **`projects:Step`**: `name`, `description`, `start` and `finish` (calendar days, both
  inclusive), `milestone`, `status` (`planned`, `active`, `done`, `cancelled`), `progress`
  (percent), who leads it (`stepLead`) and its room. A step is a part of its project
  (`stepProject`) and is deleted with it. A milestone is a step with `milestone` set that starts
  and finishes on the same day.
- **`projects:Dependency`**: links a `predecessor` and a `successor` step of the same project,
  with `kind` (only `finish_start`) and `lag` in days. The successor starts at the earliest on the
  day after the predecessor finishes, plus the lag; a negative lag allows an overlap. A dependency
  is a part of its successor and is deleted with it.

Named filters: `activeProjects` (planned, active or on hold), `openSteps` (planned or active),
`doneSteps`, `closedSteps` (done or cancelled; offered for views, the module itself does not use
it).

## Rooms

The module has one room, `projects`. `createProject` creates a room for the project below it and
moves the project into that room; `addStep` creates the step in the project's room and a room for
the step below it. So projects and steps both lie in the project's room; the step's own room is
for what is attached to the step. `addDependency` creates the dependency in the room in which its
successor step lies, that is the project's room, not the step's own room. `fileItem` moves
documents and tasks into the room of the project or step they are attached to.

Access comes from the data: from who is named as manager, member or lead. The rooms add one
thing: whatever lies in a project room or a step room is shared with the people of that project or
step, whatever its type (see Profiles). Putting something into such a room shares it; moving it
out ends that.

Each step room is linked to its project through `stepRooms`. `addStep` makes the link, and when a
step is moved to another project, its room is relinked to the new one (the room itself stays where
it is in the room tree). A step room that is kept by `removeStep` because something still lies in
it stays linked, so the project's people keep reading what is in it. Step rooms made by version
0.3 have no link yet; `linkStepRooms` adds the missing ones.

These links decide who reaches what lies in a room, so they only ever name the module's own rooms.
At the end of every order, whoever made the links and however, these rules hold; otherwise the
order is refused (`projects.foreign_room`):

- a room newly linked to `stepRooms` is the room of one of the project's steps;
- a project's `room` lies directly below the module room and is no step room;
- a step's `room` is no project room and belongs to the step's project: linked to it through
  `stepRooms`, or, for a room made by 0.3 and not linked yet, directly below the project's room.

Moving a step to another project takes its room along, so it needs write on both projects
(`projects.not_permitted` otherwise).

From kernel 0.11.2 on, the kernel's own room rule already refuses linking a room through a
reference that decides rights unless the caller may write both ends. These checks stay beside it
as rules of this module: they also hold for callers who may write everything, such as a tenant
administrator, and keep the links to the module's own rooms.

## Profiles

Every condition counts the account itself and its groups.

| Profile | What it grants |
|---|---|
| `member` | Read the projects that name you as a member, their steps, dependencies and rooms, and the tasks and documents attached to these projects or their steps, wherever they lie. Read everything that lies in the project room or one of its step rooms, of any type (mails, images and renditions as well). |
| `lead` | Read and write the steps you lead and read their rooms. Create tasks and documents attached to such a step inside the module room; read the attached ones everywhere, write them inside the module room. Read everything that lies in the room of a step you lead; create and write tasks, deadlines and documents there. Read the project and all its steps, and the dependencies of the steps you lead, but do not change them. |
| `manager` | Read, write and delete the projects you manage, their steps and dependencies; create steps and dependencies in them; read their rooms. Create tasks and documents attached to the project or one of its steps inside the module room; read the attached ones everywhere, write them inside the module room. Read everything that lies in the project room or one of its step rooms; create and write tasks, deadlines and documents there. |
| `planner` | Create projects that name you as manager. Everything else follows from `manager`. |
| `admin` | Everything on all projects, steps, dependencies and rooms inside the module room, including moving objects in and out. |
| `system` | Only for the module's own account `projects:system`: creates and deletes rooms, moves items into them, sets a done step's progress and the project status. Never writes tasks or documents. |

Attached tasks and documents are readable wherever they lie, but writable only inside the module
room. Attaching an item from elsewhere never makes it writable. Through a room, only tasks,
deadlines and documents become writable; renditions, images and other modules' types stay with the
modules that keep them, and nothing becomes deletable. A right that holds only because of the room
never lets anyone move the item out.

## Operations

Call them with `POST /v1/modules/projects/ops/<name>`. Each one runs in one order: all or nothing.
All but `createProject` ask for the caller's rights before they write anything. `createProject`
asks nothing itself: it creates the project in the caller's identity, and the kernel decides by
the caller's right to create it (`planner`: only with the caller or one of its groups as manager;
`admin`: any project).

All but `createProject` take an optional `expectVersions` (`{"<id>": <version>}`) for the objects
they write; an entry for any other object is refused.

| Operation | Parameters | Needs | Does | Returns |
|---|---|---|---|---|
| `createProject` | `name`, `projectManager`; optional `status` (default `planned`), `projectMembers` (an ID or a list) | the right to create the project, decided by the kernel | creates the project and its room, moves the project into the room | `project`, `room` |
| `addStep` | `project`, `name`, `start`, `finish`; optional `status` (default `planned`), `milestone`, `stepLead` | write on the project | creates the step and its room, links the room to the project | `step`, `room` |
| `addDependency` | `predecessor`, `successor`; optional `kind` (default `finish_start`), `lag` (default 0) | write on the successor's project | checks same project, duplicates, cycles and dates, then creates the dependency | `dependency` |
| `removeStep` | `id` | write on the project, delete on the step | deletes the step and its dependencies; moves attached items from the step room into the project room; deletes the step room if it is empty | `deletedRoom`, `keptRoom` |
| `removeProject` | `id` | delete on the project | deletes the project with its steps and dependencies; deletes the step rooms and the project room that are empty | `deletedRooms`, `keptRooms` |
| `fileItem` | `item` (a document or task), `target` (a project or step) | write on the target and on the item | attaches the item and moves it into the target's room, see below | `linked`, `moved`, `room` or `reason` |
| `linkStepRooms` | `project` | write on the project | links the rooms of the project's steps that are not linked to it yet (`stepRooms`); calling it again links none | `linked` (how many) |

Rooms that still hold something are kept and named in the answer.

Errors of the module:

| `error_id` | Status | Meaning |
|---|---|---|
| `projects.bad_params` | 400 | a parameter is missing or has the wrong form |
| `projects.wrong_type` | 400 | an object is not of the expected type |
| `projects.unknown_operation` | 400 | no such operation |
| `projects.not_permitted` | 404 | the caller may not do this |
| `projects.dependency_exists` | 409 | the two steps are already linked |
| `projects.schedule_violated` | 422 | a schedule rule is broken; `params` name the `step`, the `rule` (`order`, `milestone`, `progress`, `project`, `dependency`) and, for a dependency, `dependency` and `earliestStart` |
| `projects.dependency_cycle` | 422 | a step depends on itself, or the dependency closes a cycle |
| `projects.too_many_dependencies` | 422 | a step has more than 500 dependencies on one side |
| `projects.too_many_steps` | 422 | the cycle check would visit more than 1000 steps |
| `projects.foreign_room` | 422 | a room linked as `room` or to `stepRooms` is not one of the project's own rooms; `params` name the `holder` (project or step) and the `room` |

## Hooks and schedule rules

The schedule is checked on the end state of every order that creates or updates a step, links a
step to a project, updates a dependency or links one of its ends. It does not matter whether the
order comes from an operation, the chart or a plain API call. An order that breaks a rule is
refused as a whole:

- A step starts on or before the day it finishes.
- A milestone starts and finishes on the same day.
- Progress lies between 0 and 100.
- A dependency links two different steps of the same project.
- A successor starts no earlier than the day after its predecessor finishes, plus the lag.
- Two steps are linked by at most one dependency, and dependencies form no cycle.

The date rule is not checked for a dependency while one of its two steps is cancelled. The other
rules still hold for it: both steps in the same project, no duplicate, no cycle.

Further hooks keep progress and status in line:

- A step that becomes `done` gets progress 100.
- When a step enters or leaves the open or the done steps, is deleted, or is linked to or unlinked
  from a project, the status of the project is settled: it becomes `done` when every step is done
  or cancelled and at least one is done; a `done` project for which this no longer holds becomes
  `active`. A project that is `cancelled` or `on_hold` is left alone.
- When a step is linked to another project, its room is relinked to that project (`stepRooms`).
- Rooms linked as `room` or to `stepRooms` must be the project's own rooms, and moving a step to
  another project needs write on both (see Rooms).

## Views

- **Projects** (`projects`): projects grouped by status. A project node has the attributes name,
  status and number of steps, its steps as sub nodes, and tabs for steps (name, start, finish,
  status, progress), members, manager, tasks and documents. Its snippet shows status, number of
  steps and the Gantt chart. A step node has the attributes name, start, finish, milestone, status
  and progress, and tabs for predecessors, successors, lead, tasks and documents. Its snippet
  shows start, finish, status and progress.
- **My steps** (`mySteps`): open steps you lead, grouped by status; same step node and snippet.
- **Milestones** (`milestones`): steps with `milestone` set, grouped by the month of their start;
  same step node, the snippet shows start and status.

## Gantt chart

The chart `<projects-gantt>` appears in two places: in the view **Projects** above the tabs of a
project, and on the tool page **Gantt**, where you choose the project from a list. The list offers
up to 100 projects: the planned, active and on-hold ones, or all projects if that filter cannot be
read.

Each step is a row, sorted by start and then by name, with its name and status. A step is a bar
with its progress filled in, a milestone is a diamond, a dependency is an arrow from the end of the
predecessor to the start of the successor. Done and cancelled steps are faded. A dashed line marks
today. The button **Weeks** / **Days** switches the scale; the browser remembers the choice.

Changing dates:

- **Mouse:** drag a bar to move it. Drag its left or right end to change start or finish; an end
  never passes the other one. A milestone only moves.
- **Keyboard:** bars can be focused with Tab. Left and Right move the bar by one day, Shift+Left
  and Shift+Right change the finish. Enter saves, Escape discards.
- **Move successors along** (on by default): when a step moves or grows, its successors move
  forward as far as their dependencies demand, over all levels. Nothing is pulled backward, and
  steps that already start late enough stay.

Changes first go into a draft. Changed bars get a dashed outline. A bar that breaks a date rule
turns red, as does the arrow of the broken dependency; the tooltip of the bar names the rule and
the earliest start. Like the server, it skips the date rule of a dependency while one of its steps
is cancelled; such a dependency also pulls no successor along. This check is feedback only, and
saving is not blocked by it. When the server refuses a step, that bar is marked
as well.

**Save** sends the whole draft as one order: one update per changed step with only the changed
dates, the versions the steps had when the chart was loaded, and an idempotency key. The server
checks rights and schedule rules and has the last word. After a successful save the chart loads
again. **Discard** drops the draft.

When the server refuses:

- Someone else changed a step meanwhile (`version.changed`), the step is gone, or you may not
  change it: the draft is dropped and the chart shows the current state, with a message of its
  own (the kernel's hint, which speaks of the API, is not shown).
- The server was busy or the steps are locked (`lock.held`, `order.retry`, `tenant.busy`): the
  draft stays; saving again repeats the same order with the same key.
- A schedule rule is broken or anything else: the draft stays, the message shows the reason and the
  server's hint, and you can correct the dates and save again.

## Tasks and documents

Tasks (`tasks:Task`, also with a deadline, `tasks:Deadline`) and documents (`dms:Document`, also
with a rendition, `dms:Rendition`) attach to a project or a step through their own reference
`concerns`. The project or step shows them in its tabs
**Tasks** and **Documents**.

`fileItem` does this in one call. It links `concerns` of the item to the target, unless it is
linked already, and moves the item into the room of the target (for a step without a room: the
project room). The caller needs write on the target and on the item. The answer says what
happened: `linked`, `moved` and the `room`, or the `reason` why the item was not moved:

- `already`: it lies in that room.
- `subtype`: it carries another explicit type than document, rendition, task or deadline; it is attached
  but stays where it is.
- `part`: it is a part of another object; it is attached but stays where it is.

Managers and leads may also create a task or document directly inside the module room when the
same order attaches it to their project or step, or without attaching it inside the project room
or step room they may write in.

## Known limits

- The chart shows at most 200 steps of a project and says so when there are more. Steps without
  start or finish and steps you cannot read are left out, and so are dependencies to them.
- Per step and side the chart reads at most 200 dependencies.
- A schedule check reads at most 500 dependencies on each side of a step, the cycle check visits
  at most 1000 steps; beyond that the order is refused.
- Rights paths of the platform have at most three steps. Images of a document (`dms:Image`) that
  lies outside the project's rooms are therefore readable for members and managers only when the
  document is attached to the project itself, not to one of its steps, and not for a step's lead.
  Images in a project room or step room are readable through the room.
- Who is only the lead of a step sees the whole plan in the Gantt chart, but only the arrows at the
  steps they lead: reading every dependency of the project would take a path of four steps. They
  can change only the steps they lead.
- Operations and hooks run under the kernel's limits for module code: 10 seconds per order and a
  chain of hooks and calls of at most 16. `removeProject`, `removeStep` and the schedule check read
  every step or dependency concerned one by one, so very large projects may hit the time limit;
  the order is then refused as a whole.
- A step room kept by `removeStep` stays linked to the project. Whoever may write another step
  of the same project and read that room can link it as that step's room; this stays within the
  project. A room an administrator creates directly below the module room passes the check for a
  project's room.
- The only kind of dependency is finish to start.
- The status of a project follows its steps only towards `done` and back to `active`; `planned`,
  `on_hold` and `cancelled` are set by hand.

## Layout

- `i3cm/module.ts` — module manifest: room, profiles, the module's account, operations, hooks, filters
- `i3cm/types/` — types; `i3cm/index.ts` re-exports them for other modules
- `i3cm/aspects/` — aspects (views)
- `i3cm/i18n/{de,en}.ftl` — texts
- `i3cm/ui/projects.html` — UI templates and the tool page
- `i3cm/ui/projects.ts`, `i3cm/ui/gantt.ts` — UI components (the Gantt chart)
- `i3cm/ui/lib/` — loading a schedule and the scheduling logic of the chart, without DOM
- `ops/logic/` — operations and hooks (Rust), free of host bindings, with unit tests
- `ops/component/` — the WebAssembly component that connects them to the kernel
- `ops/wit/` — copy of the kernel's WIT world
- `ui-tests/` — tests of the browser code

## Building

In the commands below `<base>` is the product directory of a checkout of the base, the one that
holds `tools/`, `types/` and `ui/`.

Prerequisites:

- Rust 1.85 or later (the crates use edition 2024) with the target `wasm32-wasip2`:
  `rustup target add wasm32-wasip2`. The component is generated with `wit-bindgen` 0.63, which
  Cargo fetches.
- Node 22.18 or later for the kernel's tools and the UI tests.
- Checkouts of the base and of the required modules `tasks` and `dms`.
- To run the module: a kernel that provides the interface `i3cm:module` 0.6.6 or later.

The module code is a WebAssembly component built against the kernel's WIT world `i3cm:module`
(version 0.6.6, copy in `ops/wit/`). Run the tests first (see [Testing](#testing)), then build it
without local paths in the artifact:

```sh
cd ops
RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$PWD=/src" \
  cargo build --release --target wasm32-wasip2
strings target/wasm32-wasip2/release/projects_ops.wasm | grep -c /home   # expect 0
```

Check types, aspects, profiles, texts, templates and the browser code with the kernel's type
compiler; it reports all issues with their positions as JSON:

```sh
cd <base>
node tools/typecat/typecat.mjs check types --module <this checkout> \
     --module <tasks checkout> --module <dms checkout>
```

The check also runs the server's own catalog check when it finds the server binary: give it with
`--server <i3cm-server binary>` or the variable `I3CM_SERVER`, otherwise `i3cm-server` is looked up
in `PATH`. When the server's check cannot run, the result carries the warning
`typecat.server_check_skipped`. `--server none` leaves the server's check out.

Pack with the kernel's `pack.mjs`, from the root of this repository:

```sh
node <base>/tools/typecat/pack.mjs <base>/types . \
     --wasm ops/target/wasm32-wasip2/release/projects_ops.wasm --version <version> --out <dir> \
     --module <tasks checkout> --module <dms checkout>
```

`<dir>` then holds the package `projects-<version>.tar.gz`. `pack.mjs` also translates the browser
code (`i3cm/ui/*.ts`, the Gantt chart `<projects-gantt>`) into the package and refuses to pack when
that code has errors. Without a signing key the package is unsigned.

Installing a package is the operator's task and activating the module the tenant administrator's;
both, and signing, are described in the kernel's developer documentation (`modules.md`: "Packaging
and signing", "Installing", "Activation"). An unsigned package is installed only by an instance
started for development.

## Testing

The operations and hooks have unit tests that run without the kernel:

```sh
cd ops
cargo test -p projects-logic
```

The tests of the browser code run without a browser, with Node 22.18 or later (it runs the
TypeScript sources directly). `I3CM_BASE` is the base's product directory; the frame's module
`@i3cm/ui` and the test helpers both come from there:

```sh
I3CM_BASE=<base> node --import ./ui-tests/setup.mjs --test ui-tests/*.test.mjs
```

## License

Apache-2.0, see [LICENSE](LICENSE).
