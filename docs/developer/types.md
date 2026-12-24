# Types

The module declares three types in the namespace `projects:` (`i3cm/types/projects.ts`).
`i3cm/index.ts` re-exports them, so other modules can declare references to them. How types,
references and decorators work in general is in the kernel's
[types.md](https://github.com/i3cm-org/i3cm-base/blob/main/docs/developer/types.md).

All three types carry `@noFreeze`: a plan is a living record. A project that is closed and kept
gets the status `archived` instead of being frozen.

## `projects:Project`

| Attribute or reference | Type | Meaning |
|---|---|---|
| `name` | string, indexed | required |
| `description` | Markdown text | optional |
| `status` | `planned`, `active`, `on_hold`, `done`, `cancelled`, `archived`, indexed | required; becomes `done` when its steps are finished and `active` again when that no longer holds, see [hooks.md](hooks.md#project-status); `archived`: closed and kept, nobody taking part writes in its rooms any more ([architecture.md](../architecture.md#archive)); `reopenProject` takes it out of the archive |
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
| `progress` | integer, percent | 0 to 100; set to 100 when the step becomes done |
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

## Named filters

| Filter | Type | Where |
|---|---|---|
| `activeProjects` | `projects:Project` | `status in ('planned', 'active', 'on_hold')` |
| `openSteps` | `projects:Step` | `status in ('planned', 'active')` |
| `doneSteps` | `projects:Step` | `status = 'done'` |
| `closedSteps` | `projects:Step` | `status in ('done', 'cancelled')`; offered for views, the module does not use it |
| `archivedProjects` | `projects:Project` | `status = 'archived'`; offered for views |
| `withOpenSteps` | `projects:Project` | `steps.status in ('planned', 'active')`: projects with an open step |
| `withDoneSteps` | `projects:Project` | `steps.status = 'done'`: projects with a done step |

`openSteps` and `doneSteps` also drive hooks ([hooks.md](hooks.md#project-status)).
`settleProject` asks `withOpenSteps` and `withDoneSteps` for one project at a time (one object
each, by ID), so that settling a project's status does not read all its steps. A step's `status`
is required, so `withOpenSteps` needs no case for a step without one.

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
