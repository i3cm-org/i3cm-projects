# Types

The module declares three types in the namespace `projects:` (`i3cm/types/projects.ts`).
`i3cm/index.ts` re-exports them, so other modules can declare references to them. How types,
references and decorators work in general is in the kernel's
[types.md](https://github.com/i3cm-org/i3cm-base/blob/main/docs/developer/types.md).

## `projects:Project`

| Attribute or reference | Type | Meaning |
|---|---|---|
| `name` | string, indexed | required |
| `description` | Markdown text | optional |
| `status` | `planned`, `active`, `on_hold`, `done`, `cancelled`, indexed | required; becomes `done` when its steps are finished and `active` again when that no longer holds, see [hooks.md](hooks.md#project-status) |
| `room` | reference to `base:Room`, end `roomProject`, `0..1` | the project's own room; one room belongs to at most one project |
| `projectManager` | reference to a carrier (account or group), end `managedProjects` | who manages the project; required |
| `projectMembers` | references to carriers, end `projectMemberships` | who takes part |
| `stepRooms` | references to `base:Room`, end `stepRoomProject`, `0..1` each | the rooms of the project's steps, kept by the module; they carry the rights to what lies in a step room (**planned** to be removed on kernel 0.12) |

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
| `room` | reference to `base:Room`, end `roomStep`, `0..1` | the step's own room, for what is attached to the step |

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

`openSteps` and `doneSteps` also drive hooks ([hooks.md](hooks.md#project-status)).

## Attached tasks and documents

The module declares no reference of its own to tasks or documents. Tasks (`tasks:Task`,
`tasks:Deadline`) and documents (`dms:Document`, `dms:Rendition`) carry their own reference
`concerns`, which may point to a project or a step. The views show them in the tabs *Tasks* and
*Documents*; [operations.md](operations.md#fileitem) explains `fileItem`, which attaches an item and
moves it into the right room in one call.

## Planned changes (kernel 0.12)

> **Planned.** `stepRooms` goes away; the project room becomes the only link between a project and
> the rooms of its steps. Projects get the status `archived`. Projects and steps get a reference
> `attachments` for frozen mails and documents, which cannot point to the project themselves, and
> a reference to their read room for attached items. The roles stay the references
> `projectManager`, `projectMembers` and `stepLead`. Names may change until it is built.
