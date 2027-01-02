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
| Types | `i3cm/types/projects.ts` | `projects:Project`, `projects:Step`, `projects:Dependency` with their references, and the types attached to a project for its state (`OnHold`, `Cancelled`, `Archived`) and for work still to do (`NeedsRepair`); see [developer/types.md](developer/types.md) |
| Manifest | `i3cm/module.ts` | the rooms `projects`, `projects/archive`, `projects/attached`, `projects/roles` and `projects/folders`, the profiles, the module's accounts `projects:system` and `projects:clerk`, the operations, the hooks and the named filters |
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
3. Before each write, `guardPlan` (phase `before`) checks that the writer may change the plan
   there, and `guardState` that the writer may change the project's state and that the states go
   together. Before the order commits, the module's transaction hook `checkPlan` runs once per type
   on its end state, with every project, step and dependency the order changed, and checks the
   schedule rules, the room rules and the manager rule ([developer/hooks.md](developer/hooks.md)).
   One broken rule refuses the whole order.
4. Hooks of phase `after` settle derived values in the same order: the rooms, seats, memberships
   and assignments of the project, the protection of a completed project's rooms, and the
   placement of attached items. At the end of the order the kernel applies the module's placement
   rule `stepInRoom`. Nothing stores a project's progress: it is computed from the steps when asked
   (`projectState`).
5. The order commits as one transaction; every changed object gets a new version.

Because the rules sit in hooks on the end state, they hold for every way of writing: an operation,
the chart, a direct `PATCH`, a file written through the file system. The operations add what a
single write cannot do: checking a cycle before the dependency exists, moving a step with its
rooms to another project, placing items in a project's rooms, changing a project's state or seats
while the protection of a completed project stops every writer, and cleaning up rooms and groups
when steps go.

## Rooms

The module owns five rooms: `projects`, `projects/archive`, `projects/attached`, `projects/roles`
and `projects/folders`.

```text
projects                  module room
├── <project>             project room: the project, its steps, dependencies, parties and
│   │                     areas, the project folder and its folders
│   ├── General           the project's content without an area (documents, mails, tasks)
│   ├── <step>            step room: what belongs to the step
│   └── <step>
├── archive               rooms of projects archived before 0.9.0 stay below it
├── roles                 the catalog of roles
├── folders               the area rooms of every project, side by side
│   ├── <area>
│   └── <area>
└── attached              root of the read rooms
    └── <project>         read room of the project: items attached to it
        └── <step>        read room of the step: items attached to it
```

- **Built:** the hook `settleAccess` creates, in the order that creates a project, its project
  room below `projects` and its read room below `projects/attached`, and moves the project into its
  project room. In the order that first links a step to its project, it creates the step room below
  the project room and the step's read room below the project's read room. `createProject` and
  `addStep` set these orders off; a plain create through the API does the same. Only the module's
  account links these rooms (`room`, `attachedRoom`), and `checkPlan` checks on every order
  that each lies where it belongs ([developer/hooks.md](developer/hooks.md#room-rules)).
- A project lies of its own only in its project room, a step only in its project's room, and a
  dependency only in the project room. The placement rule `stepInRoom` places every step in its
  step room as well. **Built.**
- The read rooms lie in a branch of their own because rights flow down the room tree: below the
  project room, the manager's write would reach what is only attached. Attached items stay
  readable only ([decision 0002](decisions/0002-attached-items-writable-only-in-the-module-room.md)).
- An item lies in several rooms at once. Filing an item into a project (`fileItem`) places it in
  the project's room "General" or in the step room in addition to where it lies; attaching it
  places it in a read room.
- Area rooms lie below `projects/folders`, not below the project room: rights flow down the room
  tree and are only ever added, so below the project room every role that reads the project would
  read the area too, and no entry could narrow it. The module assigns at each area room what
  the roles, the entries and the area's parties give there
  ([decision 0019](decisions/0019-folders-have-rooms-beside-the-project-room.md)).

## Rights

Profiles carry no conditions on the kernel 0.12 line. Rights come from profiles assigned to groups
at rooms, and they flow down the room tree; rights on a whole apply to its parts. See
[decision 0008](decisions/0008-rights-through-room-assignments.md).

- Who takes part is data: the parties of a project (`projects:Party`), each in a role of the
  catalog `projects:RoleKind` (module room `projects/roles`) with an access `none`, `read` or
  `write`. The hook `checkParties` checks on the end state of every order that a project has
  exactly one manager and fits the cardinality and minimum of every role.
- Every room the module makes has a kind with seats (kernel features `room-kinds` and `seats`):
  the project room (`manager`, `members`, `participants`), "General" (`editors`), a step room
  (`lead`), the read rooms (`informed`) and an area room (`manager`, `informed`, `editors`). A
  seat is a role at a room, not a right: each seat carries every profile its role needs, and a
  person sits on the one seat of their role there (an editor of an area on `editors` only). The
  module's account seats the parties and step leads there; the kernel keeps a group per seat with
  the seat's profiles (`member`, `contributor`, `manager`, `lead`, `planReader`, `attachedReader`)
  assigned at its room, and derives `projectManager`, `projectMembers` and `stepLead` from the
  seats. The table is in [tenant-admin/README.md](tenant-admin/README.md#who-gets-which-profile).
- A completed project is protected against writing by the kernel, at its project room and every
  area room; versions before 0.9.0 used a group of the module's own, `projects:<id>:archived`,
  with the block `archived` instead, which the repair queue converts
  ([decision 0026](decisions/0026-seats-of-room-kinds-replace-the-modules-groups.md),
  [decision 0027](decisions/0027-completed-projects-are-protected-rooms.md)).
- The tenant administrator assigns only `planner`, `admin` and `directory`.

**Built:** the profiles, the rooms with their kinds, the module's account with the rights it
needs, filling the seats (`settleAccess`, `setStepLead`), the rule that a project is created only
with the caller or one of its groups as manager (the manager rule in `checkPlan`), and the rule on
who may name parties and step leads: the project's manager or an administrator, for a lead also a
member, because naming grants rights ([developer/hooks.md](developer/hooks.md#who-may-assign-roles)), and the full
reconciliation. The hooks write only the difference a single change asks for, so drift does not
heal by itself: an administrator repairs a project with `repairAccess`, and the lifecycle hook
`upgradeAccess` reconciles every project when a new version comes into a tenant, the upgrade from
0.4.0 included. Both create what is missing and end what is too much, in sections within a write
budget ([developer/operations.md](developer/operations.md#repairaccess),
[developer/hooks.md](developer/hooks.md#deletes-and-the-upgrade)). A project or step can have a
room outside `projects`, out of the module account's reach. It is left out and reported before
anything of it is written, and the run goes on. The upgrade from a version before 0.5.0 also links
the items whose `concerns` named a project or step at its `attachments`, once, so that members keep
reading them.

## Projects are kept, steps are removed in sections

Projects are not deleted: a project that is done or was created by mistake is completed, and the
hook `guardDelete` refuses deleting a project for everyone, an administrator of projects and the
module's own account included. Documents, mails and tasks in a project are deleted on their own
([decision 0016](decisions/0016-projects-are-never-deleted-plan-checks-run-as-a-transaction-hook.md)).

Removing a step can touch many objects, and module code has a fixed time per order.
`removeStep` and `repairAccess` therefore work in sections: each call does what fits into a budget
of writes and reads and answers `done: false` until the work is done, and every state between two
calls is a valid one. `removeStep` first checks, in sections and writing nothing, that no frozen
item is attached through `concerns`; then it moves what lies only in the step's rooms out of them
and deletes the step with its dependencies and rooms
([developer/operations.md](developer/operations.md#sections-and-the-write-budget)). Before a room is
deleted it is read again, so nothing is deleted that no check has seen, whatever the cursor says.
The cursor also carries a mark of the step being removed: a call with the cursor refuses with
`version.changed` when someone changed the step since the previous call.
**Built.**

Rights come from the profiles and rooms: whoever holds the right writes directly, a person or an
agent alike, and the hooks hold the module's rules for every writer. The operations are comfort:
they write in the caller's identity what the caller may write directly
([decision 0020](decisions/0020-rights-from-profiles-and-rooms-operations-are-comfort.md), from
0.6.0). The module's account `projects:system` creates, moves and deletes the rooms, groups,
memberships and assignments and places and removes items in read rooms. It reads every type in the
root room. It acts only inside hooks and inside three operations that first ask the caller for a
right of its profiles (`removeStep`, `removeArea`, `repairAccess`). A second account,
`projects:clerk`, never grants:
after an operation has checked the caller, it places documents and tasks into a project's room
"General" or a step room (`fileItem`) and a step into the project room it moves to (`moveStep`),
lifts the protection of a completed project and takes `Archived` or `OnHold` off (`reopenProject`,
`resumeProject`), lifts and sets it around a change of seats (`handOverProject`, `removeParty`),
and freezes a completed project for good between lifting and setting it (`archiveProject`), the things the kernel offers the caller no
right for yet ([decision 0009](decisions/0009-check-the-caller-first-then-act-as-the-module.md)).
No operation asks whether the caller is a person: each asks for a right of a profile (`freeze` on
the project for `archiveProject`, `delete` on the state type for `reopenProject` and
`resumeProject`, read past the protection, `delete` on the step or area, `create` on
the catalog of roles for `repairAccess`;
[decision 0023](decisions/0023-profile-rights-instead-of-human-only-operations.md)). Agents get
rights by assignment; the kernel keeps invited agents from granting.

## Attaching

- **Frozen items**, such as an imported mail, can no longer change their own references. Projects
  and steps therefore hold a reference `attachments` on their side, open to items that are not
  frozen as well. Whoever writes the project or step and reads every part of the item of the five
  readable types (document, rendition, image, task, deadline) may attach it; the hook
  `settleAttachments` keeps a placement of its own in the read room while the link lasts. What is
  attached to a project is read by its members and manager, what is attached to a step also by the
  step's lead. **Built.** See
  [decision 0010](decisions/0010-attaching-shares-only-what-the-caller-reads.md).
- **Tasks and documents** point to a project or step through their own reference `concerns`.
  That link says what an item is about, but places nothing in a read room: the kernel has no
  placement rule over this polymorphic end, so sharing for reading goes only through
  `attachments` (or `fileItem`), with the check above
  ([decision 0015](decisions/0015-attachments-placed-only-by-the-module.md)). `fileItem` links
  `concerns` and places the item in the project or step room, where the project's people work on
  it.

## Completing and archiving

A project's state is a set of types attached to it: `OnHold`, `Cancelled`, `Archived`. Its progress
(planned, active, done) is computed from its steps and stored nowhere
([decision 0017](decisions/0017-project-state-is-attached-types-progress-is-computed.md)). A project
with `Archived` attached is **completed** (shown as "Complete") and kept: its project room and its
area rooms are protected against writing by the kernel's room protection, so everyone keeps
reading and nobody writes, creates, deletes or freezes there, the module's own accounts included
([decision 0027](decisions/0027-completed-projects-are-protected-rooms.md)). Completing is
attaching `Archived` (`closeProject`, or directly by the manager); the hook `settleAccess` protects
the rooms in the same order. The project room stays below `projects`, the read room below
`projects/attached` stays open. `reopenProject` lifts the protection and takes `Archived` off as
the clerk, for a holder of the project's seat `manager` or a holder of `projects:admin` at the
project (an unmasked assignment at the project's room or a room above it), and the hook puts the
project into the repair queue for what was passed over meanwhile. Where the module itself has to
write under its protection (the repair, a change of seats, archiving) it lifts the protection and
sets it again in the same transaction. A protection an administrator lifts by hand counts as
reopening. A cancelled project is not protected: it stays readable and writable until it is
completed, and it stays cancelled. A completed project can be **archived** for good
(`archiveProject`, shown as "Archive"): the clerk lifts the protection in a first call, and a second
call (or the repair queue) freezes the project (the kernel freezes its parts with it) and protects
it again; the kernel checks the parts of a freeze against the protection as a call began, so one
call cannot do both. Its links then show the
state of that moment, nothing is attached to it or taken off, and work goes on in a copy. Nothing
else freezes the module's objects: the hook `guardFreeze` refuses it
([decision 0021](decisions/0021-projects-are-frozen-only-when-closed.md)). Projects of earlier
builds hold their state in the deprecated attribute `status` until they are converted; it counts
as the state type of that name. **Built.**

## Limits by design

- Dates are calendar days; there are no working calendars, hours or resources.
- The only kind of dependency is finish to start, with a lag in days.
- Operations and hooks run under the kernel's limits for module code (10 s per order and per
  lifecycle section, 1 000 000 filter events, a call depth of 16, 10 000 sections). The module adds
  its own limits for reading dependencies and steps and a budget of writes and reads per call for
  the operations in sections; see
  [developer/operations.md](developer/operations.md#limits).
