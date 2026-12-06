# Architecture

The module consists of a declarative part that the kernel compiles into its catalog, a WebAssembly
component with the operations and hooks, and browser code for the Gantt chart. All three talk to
the kernel only through its documented interfaces; the module keeps no state of its own outside
the objects it stores.

```mermaid
flowchart TB
  subgraph Package["Package projects-<version>.tar.gz"]
    Decl["Declarative part (TypeScript)<br/>types, profiles, room, carrier,<br/>filters, views, texts, templates"]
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
| Manifest | `i3cm/module.ts` | the room `projects`, the profiles, the module's account `projects:system`, the operations, the hooks and the named filters |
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
   the schedule rules and the room links ([developer/hooks.md](developer/hooks.md)). One broken
   rule refuses the whole order.
4. Hooks of phase `after` and filter hooks settle derived values in the same order: the progress
   of a done step and the status of the project.
5. The order commits as one transaction; every changed object gets a new version.

Because the rules sit in hooks on the end state, they hold for every way of writing: an operation,
the chart, a direct `PATCH`, a file written through the file system. The operations add what a
single write cannot do: creating rooms, checking a cycle before the dependency exists, moving
attached items, and cleaning up rooms when steps or projects go.

## Rooms and rights (built)

The module owns one room, `projects`. Each project gets a room below it, each step a room below
the project's room. Projects and steps lie in the project's room; a step's own room is for what is
attached to the step.

Rights come from profiles whose conditions follow the data: who is named in `projectManager`,
`projectMembers` or `stepLead`, directly or through a group. On top of that, whatever lies in a
project room or a step room is shared with the people of that project or step. The details are in
[tenant-admin/README.md](tenant-admin/README.md).

The module's account `projects:system` creates and deletes the rooms and moves attached items. It
acts only inside operations that have checked the caller first, and inside hooks.

## Planned: rights through room assignments (kernel 0.12)

> **Planned.** The kernel 0.12 line drops conditions on profiles. Rights then come only from
> profiles assigned to groups at rooms, and they flow down the room tree. Version 0.4.0 does not
> load on that line. The rework is drafted but not yet approved or built; names and details may
> change, and the open questions are listed in
> [decision 0008](decisions/0008-rights-through-room-assignments.md#open-questions).

The planned design, in short:

- Each project room gets groups for its members, its managers and everyone taking part, and each
  step room a group for the step's lead; the module creates them and keeps their memberships in
  line with `projectManager`, `projectMembers` and `stepLead`.
- Profiles are assigned to these groups at the project room and the step rooms, so a step's lead
  reaches the step room but not the rooms of other steps.
- Tasks and documents attached to a project or step stay readable for its people; how (a filing
  rule of the kernel, a separate read room) is open.
- Open as well: whether removing a project archives it first, whether archiving is a status only
  or also moves the room, and operations to move a step, reopen a project and repair a project's
  assignments.
- The reference `stepRooms`, which exists only to carry rights, goes away.

This depends on kernel features that are still being built: creating rooms, groups, memberships
and assignments from module code within an order, group names that are unique per room, rights
evaluated on the end state of an order, protection of room references, and filing rules for
attached items.

## Limits by design

- Dates are calendar days; there are no working calendars, hours or resources.
- The only kind of dependency is finish to start, with a lag in days.
- Operations and hooks run under the kernel's limits for module code (time per order, depth of a
  chain of hooks). The module adds its own limits for reading dependencies and steps; see
  [developer/operations.md](developer/operations.md#limits).
