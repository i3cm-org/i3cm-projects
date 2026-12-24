# Types

The module declares seven types in the namespace `projects:` (`i3cm/types/projects.ts`): the
project, its steps and their dependencies, and four types attached to a project for its state
(`OnHold`, `Cancelled`, `Archived`) and for work still to do (`NeedsRepair`). `i3cm/index.ts`
re-exports them, so other modules can declare references to them. How types,
references and decorators work in general is in the kernel's
[types.md](https://github.com/i3cm-org/i3cm-base/blob/main/docs/developer/types.md).

Project, step and dependency carry `@noFreeze`: a plan is a living record. A project that is closed
and kept is archived (`Archived` attached) instead of being frozen.

## `projects:Project`

| Attribute or reference | Type | Meaning |
|---|---|---|
| `name` | string, indexed | required |
| `description` | Markdown text | optional |
| `status` | `planned`, `active`, `on_hold`, `done`, `cancelled`, `archived`, indexed | deprecated, optional: new projects leave it empty, and `createProject` refuses it. Projects of earlier builds keep it until they are converted; until then `on_hold`, `cancelled` and `archived` here count as the state type of that name ([hooks.md](hooks.md#project-state)). `resumeProject`, `cancelProject` (ending a hold) and `reopenProject` clear the value they end |
| `room` | reference to `base:Room`, end `roomProject`, `0..1` | the project room, below `projects` (below `projects/archive` while archived); set by the module only |
| `attachedRoom` | reference to `base:Room`, end `attachedOfProject`, `0..1` | the project's read room below `projects/attached`, where attached items lie for reading; set by the module only |
| `projectManager` | reference to a carrier (account or group), end `managedProjects` | who manages the project; required |
| `projectMembers` | references to carriers, end `projectMemberships` | who takes part |
| `leadMayHandOver` | boolean, optional | `true`: a step's current lead may change the step's `stepLead` itself and so hand the step over ([hooks.md](hooks.md#who-may-appoint)); missing means `false` |
| `attachments` | references to any object, end `attachedToProjects` | items shared with the project for reading, frozen ones (a mail) included; see [operations.md](operations.md#attaching) |
| `removal` | text, optional | set by the module only, by the removal of projects in earlier builds; projects are no longer removed and nothing sets it any more. Cleared when the project leaves the archive; see [operations.md](operations.md#versions). Missing on projects that no removal has begun, also those from before 0.5.0 |

## `projects:Step`

| Attribute or reference | Type | Meaning |
|---|---|---|
| `name` | string, indexed | required |
| `description` | Markdown text | optional |
| `stepProject` | reference to `projects:Project`, end `steps`, `@partOf` | the project; the step is deleted with it |
| `start`, `finish` | calendar days, indexed | required; both inclusive |
| `milestone` | boolean | a milestone starts and finishes on the same day |
| `status` | `planned`, `active`, `done`, `cancelled`, indexed | required |
| `progress` | integer, percent | 0 to 100, written by hand; the Gantt chart shows a done step as complete |
| `stepLead` | reference to a carrier, end `ledSteps` | who leads the step |
| `room` | reference to `base:Room`, end `roomStep`, `0..1` | the step room, directly below the project room; set by the module only |
| `attachedRoom` | reference to `base:Room`, end `attachedOfStep`, `0..1` | the step's read room, directly below the project's read room; set by the module only |
| `attachments` | references to any object, end `attachedToSteps` | items shared with the step for reading, as at the project |

The four room references are `0..1`. The hook `settleAccess` sets them, as the module's account,
in the order that creates the project or first links the step to its project, whether that order
comes from `createProject`, `addStep` or a plain create through the API. No reference leads from a
project or step to its groups: the module finds them by name, `projects:<id>:<role>`
([decision 0012](../decisions/0012-group-names-carry-the-project-or-step-id.md)). The reference `stepRooms` of version
0.4.0 is gone; the room tree alone links a project to the rooms of its steps.

## `projects:Dependency`

| Attribute or reference | Type | Meaning |
|---|---|---|
| `successor` | reference to `projects:Step`, end `predecessorLinks`, `@partOf` | the later step; the dependency is deleted with it |
| `predecessor` | reference to `projects:Step`, end `successorLinks` | the earlier step |
| `kind` | `finish_start` | required; the only kind |
| `lag` | integer, days | optional, default 0; negative for an overlap |

The successor starts at the earliest on the day after the predecessor finishes, plus the lag. The
full set of rules is in [hooks.md](hooks.md#schedule-rules).

## State types

Each is attached to a project (`@requires(projects:Project)`) and taken off again; while attached it
is the record of when, by whom and why, and once taken off the project's versions keep it. The
operations set the time from the clock and link the caller's account; a direct attach gives the
time and may leave the account out (the project's versions name it in any case). Why so:

- The times are `DateTime` (a point in time, stored in UTC): the kernel has no local date-time,
  and when something was decided is an instant.
- The names differ per type (`heldSince`, `cancelledAt`, `archivedAt`, …): a name may occur only
  once within a module, and the named filters on `projects:Project` read them by name.
- Who (`…By`) is optional: a required reference must be linked in the same order as the attach,
  and the hook `guardState`, which runs before the attach, cannot check it. The operations link it
  in the same order as the attach, as the module's account. This matters for `archivedBy`: once
  `Archived` hangs, the block stops the manager's own writes, so nobody taking part can set it
  afterwards; a manager who archives directly links it in the same order or leaves it to the
  versions.

| Type | Attributes and references | Attached by | Taken off by |
|---|---|---|---|
| `projects:OnHold` | `heldSince` (date-time, required), `heldBy` (carrier, end `heldProjects`, optional), `holdReason` (Markdown, optional) | `holdProject`, or directly; only on a project that is neither cancelled nor archived | `resumeProject`, or directly |
| `projects:Cancelled` | `cancelledAt`, `cancelledBy` (end `cancelledProjects`), `cancelReason` | `cancelProject` (which ends a hold), or directly; not on an archived project, directly not on one on hold | nobody: work goes on in a copy |
| `projects:Archived` | `archivedAt`, `archivedBy` (end `archivedProjects`), `archiveReason` | `archiveProject`, or directly | `reopenProject` (the block stops the manager's own `delete`) |
| `projects:NeedsRepair` | `repairReason` (string, required), `failures` (integer), `lastError` (string); `@noFreeze` | an administrator of projects or the module's account | the same |

`state()` is the progress of the steps, overlaid by the state types in this rank: on hold, then
cancelled, then archived; the last one wins, and a frozen archived project is `closed`. Cancelling
does not stop anyone from writing; archiving does ([architecture.md](../architecture.md#archive)).
The rules for attaching and taking off are checked by the hook `guardState`
([hooks.md](hooks.md#project-state)).

## Named filters

| Filter | Type | Where |
|---|---|---|
| `activeProjects` | `projects:Project` | open projects: neither `Cancelled` nor `Archived` attached nor the deprecated `status` `cancelled` or `archived`, and not done (a step planned or active, or none done); on hold counts as open. The Gantt chart's project list |
| `openSteps` | `projects:Step` | `status in ('planned', 'active')` |
| `doneSteps` | `projects:Step` | `status = 'done'` |
| `closedSteps` | `projects:Step` | `status in ('done', 'cancelled')`; offered for views, the module does not use it |
| `archivedProjects` | `projects:Project` | `archivedAt.exists() or status = 'archived'`; offered for views |
| `withSteps` | `projects:Project` | `steps.exists()`: projects with a step |
| `withStartedSteps` | `projects:Project` | `steps.status in ('active', 'done')`: projects with a step begun or done |
| `withOpenSteps` | `projects:Project` | `steps.status in ('planned', 'active')`: projects with an open step |
| `withDoneSteps` | `projects:Project` | `steps.status = 'done'`: projects with a done step; offered for views |

A filter on `projects:Project` reads the attributes of the state types by name; they are absent
where the type is not attached. `projectState` asks `withSteps`, `withStartedSteps` and
`withOpenSteps` for one project at a time (one object each, by ID), so that computing the progress
does not read all its steps. A step's `status` is required, so the filters need no case for a step
without one. No hook binds a filter any more.

## Attached tasks and documents

Tasks (`tasks:Task`, `tasks:Deadline`) and documents (`dms:Document`, `dms:Rendition`) carry their
own reference `concerns`, which may point to a project or a step. The views show them in the tabs
*Tasks* and *Documents*. An item that can no longer change its own references, because it is
frozen, is attached from the project's or step's side through `attachments` instead.

- Items linked at `attachments` get a placement of the module's own in the read room of the
  project or step from the hook `settleAttachments`; unlinking takes back only that placement
  (**built**).
- A link at `concerns` alone places nothing in a read room: the kernel has no placement rule over
  this polymorphic end ([decision 0015](../decisions/0015-attachments-placed-only-by-the-module.md)).
- [operations.md](operations.md#fileitem) explains `fileItem`, which attaches an item and also
  places it in the project or step room, where the project's people work on it.
