# Operations

Operations are called with `POST /v1/modules/projects/ops/<name>` and a JSON body with the
parameters. Each one runs in one order: all or nothing. The checks that hold for every write (the
schedule rules, the room links) run as hooks and are described in [hooks.md](hooks.md); this page
covers what the operations add.

## Rights

All operations except `createProject` first ask the kernel whether the caller may do what the
operation does on the objects concerned. Only then does the module's account `projects:system`
create or delete rooms and move items, which the caller could not do alone. A refusal answers like
a missing object (see [decision 0009](../decisions/0009-check-the-caller-first-then-act-as-the-module.md)).

`createProject` checks nothing itself: it creates the project in the caller's identity, and the
kernel decides by the caller's right to create it. A `planner` may create a project only with
itself or one of its groups as manager; an `admin` may create any project.

## Versions

All operations except `createProject` take an optional `expectVersions`, a map
`{"<id>": <version>}` for objects the operation writes. When one of them has changed meanwhile, the
order is refused with the kernel's `version.changed`. An entry for an object the operation does not
write is refused with `projects.bad_params`. Without `expectVersions` and without a lock, the last
writer wins.

## Overview

| Operation | Parameters | Needs | Does | Returns |
|---|---|---|---|---|
| `createProject` | `name`, `projectManager`; optional `status` (default `planned`), `projectMembers` (an ID or a list) | the right to create the project | creates the project and its room below `projects`, moves the project into it | `project`, `room` |
| `addStep` | `project`, `name`, `start`, `finish`; optional `status` (default `planned`), `milestone`, `stepLead` | write on the project | creates the step in the project's room and a room for the step below it, links that room to the project (`stepRooms`) | `step`, `room` |
| `addDependency` | `predecessor`, `successor`; optional `kind` (default `finish_start`), `lag` (default 0) | write on the successor's project | checks same project, duplicates, cycles and dates, then creates the dependency in the project's room | `dependency` |
| `removeStep` | `id` | write on the project, delete on the step | deletes the step and its dependencies; moves attached items from the step room into the project room; deletes the step room if it is empty | `deletedRoom`, `keptRoom` |
| `removeProject` | `id` | delete on the project | deletes the project with its steps and dependencies; deletes the step rooms and the project room that are empty | `deletedRooms`, `keptRooms` |
| `fileItem` | `item` (a document or task), `target` (a project or step) | write on the target and on the item | attaches the item and moves it into the target's room | `linked`, `moved`, `room` or `reason` |
| `linkStepRooms` | `project` | write on the project | links the rooms of the project's steps that are not linked yet; calling it again links none | `linked` (how many) |

Rooms that still hold something are kept and named in the answer.

`checkSchedule`, `onStepDone` and `settleProject` are declared as operations too, because hooks
call them; they are meant for hooks only and not for direct calls.

## `fileItem`

`fileItem` links the item's `concerns` to the target, unless it is linked already, and moves the
item into the target's room (for a step without a room: the project room). The answer says what
happened: `linked`, `moved` and the `room`, or the `reason` why the item was not moved:

- `already`: it lies in that room.
- `subtype`: it carries another explicit type than document, rendition, task or deadline; it is
  attached but stays where it is.
- `part`: it is a part of another object; it is attached but stays where it is.

## `linkStepRooms`

Step rooms made by version 0.3 have no link to their project. `linkStepRooms` adds the missing
links; it is safe to call again.

## Errors

Every error carries a `hint` in English with the next step.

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

`projects.not_permitted` answers with 404, like the kernel does for objects the caller may not
read, so the answer does not reveal whether the object exists.

## Limits

- A schedule check reads at most 500 dependencies on each side of a step; the cycle check visits
  at most 1000 steps. Beyond that the order is refused.
- Operations and hooks run under the kernel's limits for module code: on the 0.11 line 10 seconds
  per order and a chain of hooks and calls of at most 16. `removeProject`, `removeStep` and the schedule
  check read every step or dependency concerned one by one, so very large projects may hit the
  time limit; the order is then refused as a whole.

## Planned operations (kernel 0.12)

> **Planned.** `moveStep` moves a step to another project. `removeProject` first archives a project
> (its room moves below an archive branch and a lock makes it read-only); a further call deletes it,
> and `reopenProject` reopens an archived project. `repairAccess` lets an administrator repair the
> groups and assignments of a project, in sections, with a mode that only counts. An
> administrator's removal may break locks. `fileItem` files an item in the project's room in
> addition to where it lies, instead of moving it. `linkStepRooms` goes away with `stepRooms`.
> `removeProject` refuses while its rooms hold content of their own, both removals refuse while
> frozen attachments would be lost, and they name what blocks them; `removeStep` moves other
> content up to the project's room. Names and
> parameters may change until it is built.
