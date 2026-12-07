# Architecture

The module consists of a declarative part that the kernel compiles into its catalog, a WebAssembly
component with the operations and hooks, and browser code for the Gantt chart. All three talk to
the kernel only through its documented interfaces; the module keeps no state of its own outside
the objects it stores.

```mermaid
flowchart TB
  subgraph Package["Package projects-<version>.tar.gz"]
    Decl["Declarative part (TypeScript)<br/>types, profiles, rooms, carrier,<br/>filters, views, texts, templates"]
    Wasm["WebAssembly component<br/>operations and hooks (Rust)"]
    UI["Browser code<br/>&lt;projects-gantt&gt;"]
  end
  subgraph Kernel["Kernel"]
    Cat["Catalog and rights"]
    Run["Module runtime"]
    API["REST API"]
  end
  Decl --> Cat
  Wasm --> Run
  UI -->|requests through the frame| API
  Run -->|reads and writes in the caller's order| Cat
```

## Parts

| Part | Where | What it does |
|---|---|---|
| Types | `i3cm/types/projects.ts` | `projects:Project`, `projects:Step`, `projects:Dependency` with their references; see [developer/types.md](developer/types.md) |
| Manifest | `i3cm/module.ts` | the rooms `projects`, `projects/archive` and `projects/attached`, the profiles, the module's account `projects:system`, the operations, the hooks and the named filters |
| Views | `i3cm/aspects/projects.ts` | the views *Projects*, *My steps* and *Milestones* |
| Texts | `i3cm/i18n/{de,en}.ftl` | German and English texts of the views, the chart and its messages |
| Templates | `i3cm/ui/projects.html` | snippets of the views and the tool page *Gantt* |
| Browser code | `i3cm/ui/projects.ts`, `i3cm/ui/gantt.ts`, `i3cm/ui/lib/` | the Gantt chart; loading a schedule and the scheduling logic are free of DOM and tested on their own |
| Operations and hooks | `ops/logic/` | all business logic in plain Rust, free of host bindings, with unit tests |
| Component | `ops/component/` | the thin WebAssembly component that binds the logic to the kernel's WIT world `i3cm:module` |

## How a change flows

1. A caller (a person in the UI, the Gantt chart, an agent, a script) sends an order: an operation
   of the module, or plain object writes through the API.
2. The kernel checks the caller's rights for every write against the profiles.
3. Before the order commits, the module's hooks of phase `commit` run on its end state and check
   the schedule rules and the room rules ([developer/hooks.md](developer/hooks.md)). One broken
   rule refuses the whole order.
4. Hooks of phase `after` and filter hooks settle derived values in the same order: the progress
   of a done step, the status of the project and the placement of attached items (and, once the
   kernel supports it, the groups, memberships and assignments of the project).
5. The order commits as one transaction; every changed object gets a new version.

Because the rules sit in hooks on the end state, they hold for every way of writing: an operation,
the chart, a direct `PATCH`, a file written through the file system. The operations add what a
single write cannot do: creating rooms, checking a cycle before the dependency exists, moving a
step with its rooms to another project, placing items in a project's rooms, and cleaning up rooms
when steps or projects go.

## Rooms

The module owns three rooms: `projects`, `projects/archive` and `projects/attached`.

```text
projects                  module room
├── <project>             project room: the project, its steps and dependencies, the
│   │                     project's own documents and tasks
│   ├── <step>            step room: what belongs to the step
│   └── <step>
├── archive               archived project rooms lie below it
└── attached              root of the read rooms
    └── <project>         read room of the project: items attached to it
        └── <step>        read room of the step: items attached to it
```

- **Built:** `createProject` creates the project room below `projects` and the read room below
  `projects/attached`; `addStep` creates the step room below the project room and the step's read
  room below the project's read room. On an instance both operations are refused for now, because
  creating a project or step triggers the access hooks that wait for the kernel. Only the module's
  account links these rooms
  (`room`, `attachedRoom`), and `checkSchedule` checks on every order that each lies where it
  belongs ([developer/hooks.md](developer/hooks.md#room-rules)).
- The read rooms lie in a branch of their own because rights flow down the room tree: below the
  project room, the manager's write would reach what is only attached. Attached items stay
  readable only ([decision 0002](decisions/0002-attached-items-writable-only-in-the-module-room.md)).
- An item lies in several rooms at once. Filing an item into a project (`fileItem`) places it in
  the project or step room in addition to where it lies; attaching it places it in a read room.

## Rights

Profiles carry no conditions on the kernel 0.12 line. Rights come from profiles assigned to groups
at rooms, and they flow down the room tree; rights on a whole apply to its parts. See
[decision 0008](decisions/0008-rights-through-room-assignments.md).

- Each project room holds the groups `members`, `manager` and `participants` (everyone taking
  part: `members`, `manager` and the `lead` group of every step); each step room holds a group
  `lead`. Their memberships follow `projectMembers`, `projectManager` and `stepLead`.
- The module's account assigns the profiles `member`, `manager`, `lead`, `planReader`,
  `attachedReader` and, while a project is archived, the block `archived` to these groups at the
  project room, the step rooms and the read rooms. The table is in
  [tenant-admin/README.md](tenant-admin/README.md#who-gets-which-profile).
- The tenant administrator assigns only `planner`, `admin` and `directory`.

**Built:** the profiles, the rooms and the module's account with the rights it needs. **Waits for
the kernel** (support for groups, memberships and assignments in orders): creating the groups,
keeping their memberships and assigning the profiles (`settleAccess`), the full reconciliation
(`repairAccess`, and `upgradeAccess` after an upgrade), and the rule that a project is created only
with the caller or one of its groups as manager. Until then the module's profiles reach nobody
through the data, and 0.5.0 is not to be activated in a tenant.

The module's account `projects:system` creates, moves and deletes the rooms and places and removes
items. It acts only inside operations that have checked the caller first, and inside hooks
([decision 0009](decisions/0009-check-the-caller-first-then-act-as-the-module.md)).

## Attaching

- **Frozen items**, such as an imported mail, can no longer change their own references. Projects
  and steps therefore hold a reference `attachments` on their side, open to items that are not
  frozen as well. Whoever writes the project or step and reads every part of the item of the five
  readable types (document, rendition, image, task, deadline) may attach it; the hook
  `settleAttachments` places it in the read room and ends that placement on unlink. What is
  attached to a project is read by its members and manager, what is attached to a step also by the
  step's lead. **Built.** See
  [decision 0010](decisions/0010-attaching-shares-only-what-the-caller-reads.md).
- **Tasks and documents** point to a project or step through their own reference `concerns`.
  Placing them in the read room is the job of the kernel's placement rules `attachedDocument` and
  `attachedTask`. **Waits for placement rules;** until then an item attached through `concerns` is
  shared with the project only when `fileItem` places it in the project or step room.

## Archive

A project with the status `archived` is closed and kept: its room lies below `projects/archive`,
and the block `archived` at `participants` keeps everyone taking part from writing, creating and
deleting there. The status is built and the room check already expects the archive branch. Moving
the room there is the placement rule `archiveProject` (**waits for placement rules**), and the
block and `reopenProject` need assignments in orders (**wait for the kernel**). Until then setting
a project to `archived` is refused with `projects.foreign_room`, because its room is not where an
archived project's room belongs.

## Limits by design

- Dates are calendar days; there are no working calendars, hours or resources.
- The only kind of dependency is finish to start, with a lag in days.
- Operations and hooks run under the kernel's limits for module code (time per order, depth of a
  chain of hooks). The module adds its own limits for reading dependencies and steps; see
  [developer/operations.md](developer/operations.md#limits).
