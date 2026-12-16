# Operations

Operations are called with `POST /v1/modules/projects/ops/<name>` and a JSON body with the
parameters. Each one runs in one order: all or nothing. The checks that hold for every write (the
schedule rules, the room rules) run as hooks and are described in [hooks.md](hooks.md); this page
covers what the operations add.

Each section says whether a feature is **built** in 0.5.0 or **not built yet**.

## Rights

All operations except `createProject` first check whether the caller may do what the operation
does on the objects concerned. Most ask the kernel. `reopenProject` and `removeProject` instead
read, as the module's account, whether the caller belongs to the project's group `manager` (also
through groups) or holds `projects:admin` at the project, because in an archived project the
block stops the manager's own write. `projects:admin` counts only as an assignment without a mask at the project's room or a room
above it; an agent's masked, read-only copy does not count. Only then does the module's account `projects:system` create, move or delete
rooms and groups and place or remove items, which the caller could not do alone. A refusal answers
like a missing object (see
[decision 0009](../decisions/0009-check-the-caller-first-then-act-as-the-module.md)).

`createProject` checks nothing itself: it creates the project in the caller's identity, and the
kernel decides by the caller's right to create it in `projects` (`planner` or `admin`). On the end
state of the order, the manager rule in `checkSchedule` refuses a project that does not name the
caller or one of its groups as manager, unless the caller holds `projects:admin` at the project
([hooks.md](hooks.md#access)).

Changing who is named at `projectMembers`, `projectManager` or `stepLead` grants rights through
the module's account, so write on the project or step is not enough for it. The hook
`settleAccess` checks it for every order a person, an agent or a drone starts, but not for the
module's own orders (`moveStep`, `removeStep`, `removeProject`, `reopenProject`). Not checked yet:
linking a step that already has its rooms to another project by a plain order adds the step's
`lead` to that project's `participants` with write on both projects alone. See
[hooks.md](hooks.md#who-may-appoint).

The operations that make or end memberships, assignments or the block through the module's
account run only on a person's own request (`humanOnly`): `createProject`, `addStep`, `moveStep`,
`removeStep`, `removeProject`, `reopenProject` and `repairAccess`. The kernel refuses these
operations for agents and drones (`operation.human_only`). This closes only the operations: a plain
order that sets off `settleAccess` still grants through the module's account, see
[decision 0013](../decisions/0013-granting-operations-only-on-a-persons-request.md).
`addDependency` and `fileItem` are open to agents
([decision 0013](../decisions/0013-granting-operations-only-on-a-persons-request.md)).

## Versions

All operations except `createProject` take an optional `expectVersions`, a map
`{"<id>": <version>}` for objects the operation writes. When one of them has changed meanwhile, the
order is refused with the kernel's `version.changed`. An entry for an object the operation does not
write is refused with `projects.bad_params`, and its `params.checked` names the objects that may be
given. Without `expectVersions` and without a lock, the last writer wins.

## Overview

| Operation | Parameters | Needs | Does | Returns |
|---|---|---|---|---|
| `createProject` | `name`, `projectManager`; optional `status` (default `planned`, not `archived`), `projectMembers` (an ID or a list of at most 10) | the right to create a project in `projects`; the caller or one of its groups as manager, or `projects:admin` | creates the project in `projects` and links manager and members; in the same order the hook `settleAccess` creates its rooms, groups and assignments and moves the project into its project room | `project`, `room` |
| `addStep` | `project`, `name`, `start`, `finish`; optional `status` (default `planned`), `milestone`, `stepLead` | write on the project | creates the step in the project room and links it to the project; in the same order `settleAccess` creates its step room, read room, group and assignments | `step`, `room` |
| `addDependency` | `predecessor`, `successor`; optional `kind` (default `finish_start`), `lag` (default 0) | write on the successor's project | checks same project, duplicates, cycles and dates, then creates the dependency in the project room | `dependency` |
| `moveStep` | `step`, `project` (the project it moves to) | write on both projects | moves the step with its step room and read room to the other project, see [below](#movestep) | `step`, `project`, `room` |
| `removeStep` | `id` | write on the project | deletes the step's group `lead`, the step and its dependencies and both its rooms; what lies only in them is kept, see [below](#removestep) | `done`, `deletedRoom`, `moved`, `removedDependencies` |
| `removeProject` | `id` | membership in the project's group `manager` (also through groups) or `projects:admin`, also while the project is archived | refuses while the project's rooms hold content of their own; otherwise deletes the project's groups, the project with its steps and dependencies, and all its rooms, see [below](#removeproject) | `done`, `removedSteps`, `deletedRooms` |
| `fileItem` | `item` (a document or task), `target` (a project or step) | write on the target; write on the item, or for a frozen item read | attaches the item and places it in the target's room, see [below](#fileitem) | `linked`, `placed`, and `room` or `reason` |
| `reopenProject` | `project`; optional `status` (default `active`; also `planned`, `on_hold`, `done`, `cancelled`) | membership in the project's group `manager` (also through groups) or `projects:admin`, also while the project is archived | takes an archived project out of the archive, see [below](#reopenproject) | `project`, `status`, `reopened` |

All of these are **built**. `createProject` links at most 10 members in its own order, so that the
order stays small; further members are linked through `projectMembers` afterwards
(`projects.bad_params` otherwise).

`repairAccess` is declared in the manifest but **not built yet**; it answers
`projects.unknown_operation`. It is to let an administrator reconcile the rooms, groups,
memberships and assignments of a project in full, or only count what it would change.

`settleAccess`, `settleAttachments`, `checkSchedule`, `onStepDone`, `settleProject`, `guardDelete`
and `upgradeAccess` are declared as operations too, because hooks call them. They are hook-only:
a direct call is refused. See [hooks.md](hooks.md).

## `moveStep`

Moves a step to another project. Neither project may be archived (`projects.not_permitted`), and
the step must have no dependency (`projects.schedule_violated` with `rule: "project"`); remove its
dependencies first. As the module's account, in one order, it places the step in the new project
room, relinks `stepProject`, ends the step's own placement in the old project room if it has one
(otherwise the old project's manager would still write it), and hangs the step room and the read
room below the new project's rooms, with everything that lies in them. In the same order the hook
`settleAccess` moves the step's group `lead` from the old project's `participants` to the new
one's. Moving a step to the project it belongs to changes nothing.

Relinking `stepProject` directly, without `moveStep`, is refused by `checkSchedule` unless the
caller writes both projects; it also fails the room rules, because the step's rooms stay below the
old project.

## `removeStep`

As the module's account, in one order:

1. What lies only in the step room is placed in the project room; rooms below the step room move
   there as well.
2. What lies only in the step's read room is placed directly in `projects/attached`, where no
   profile of this module except its account reaches it; rooms below it move there as well. Nobody gains read access by
   the removal ([decision 0011](../decisions/0011-strays-from-a-deleted-steps-read-room-go-to-projects-attached.md)).
3. Items that also lie elsewhere only lose their placement in the deleted rooms. Groups,
   memberships and assignments are not moved; they end with the rooms.
4. The dependencies whose predecessor the step is are deleted; those whose successor it is are
   parts of the step and go with it. Then the step's group `lead` is deleted (while it exists,
   `guardDelete` refuses deleting the step), then the step, its read room and its step room.

`moved` counts the items and rooms of steps 1 and 2. `done` is always `true` in 0.5.0.

## `removeProject`

Only a member of the project's group `manager` (also through groups) or a holder of
`projects:admin` at the project removes a project, also while it is archived; whoever only writes the project
does not. Refuses with `projects.rooms_not_empty` while something that is not part of the plan
lies only in the project's rooms (project room, read room, step rooms and their read rooms);
groups, memberships and assignments do not count. `params.items` names up to 50 of them,
`params.total` their number. Move them to rooms of their own first, or keep the project. Otherwise,
as the module's account, it deletes the group `participants` (while it exists, `guardDelete`
refuses deleting the project), the project with its steps and dependencies, then the step read
rooms, the step rooms, the project's read room and the project room; the other groups, memberships
and assignments end with the rooms they lie in. `done` is always `true` in 0.5.0.

**Not built yet:** archiving the project first, so that nobody taking part writes while it is
taken down; refusing while frozen items are attached, with the list of what blocks; and working in
sections within a write budget, answering `done: false` until the caller has called often enough.
The same pre-check and sections are planned for `removeStep`. Module code cannot read locks, so
there is no pre-check for them: a lock held by another caller refuses the order with the kernel's
`lock.held`.

## `reopenProject`

Takes an archived project out of the archive. The caller belongs to the project's group `manager`
(also through groups) or holds `projects:admin` at the project; this is read as the module's
account, because the block of the archive also stops the manager's own write. As the module's account it sets the
status to `status` (default `active`). In the same order `settleAccess` ends the block `archived`,
and the placement rule `archiveProject` hangs the project room below `projects` again. A project
that is not archived stays as it is: the answer has `reopened: false` and its current status.
`expectVersions` may name the project.

## `fileItem`

`fileItem` links the item's `concerns` to the target, unless it is linked already, and then, as the
module's account, places the item in the target's room (the project or step room). The item stays
in the rooms it lies in; it is placed, not moved. The answer says what happened: `linked` tells
whether this call made the link, `placed` whether it placed the item, with the `room`; otherwise
`reason` says why not:

- `already`: the item lies in that room already.
- `subtype`: the item carries another explicit type than document, rendition, task or deadline
  (for example a mail). It is linked but not placed, because everyone who reads the project room
  would then read its other parts too.
- `part`: the item is a part of another object; it is linked but not placed.
- `frozen`: the item is frozen and can no longer change its `concerns`. It is linked at the
  target's `attachments` instead and shared for reading only; for this, read on the item is
  enough. An item linked through `concerns` before it was frozen is left as it is.

The caller needs write on the target and, except for a frozen item, write on the item's document or
task part: filing makes the item writable for the project's people.

Whether an item carries other types is judged on the view of the module's account, not on the
caller's, because a view lists only the types its identity may read. The module's account reads
every type in the root room, so it sees every part of the item.

## Attaching

Besides `fileItem`, items can be attached to a project or step for reading only:

- Through the item's own `concerns`, with write on the item. The placement rules
  `attachedDocument` and `attachedTask` place such an item in the read room of the project or step
  while the link lasts (**built**).
- Through `attachments` of the project or step, with write on the project or step and read on the
  item, for frozen and other items alike (**built**). The
  hook `settleAttachments` places the item in the read room and ends that placement on unlink. Only
  items with a document or task part can be attached (`projects.wrong_type`), and only by a caller
  who reads every part of the item of the five readable types (document, rendition, image, task, deadline) (`projects.not_permitted`): whoever shares
  passes on only the reading they have
  ([decision 0010](../decisions/0010-attaching-shares-only-what-the-caller-reads.md)).

## Errors

Every error carries a `hint` in English with the next step.

| `error_id` | Status | Meaning |
|---|---|---|
| `projects.bad_params` | 400 | a parameter is missing or has the wrong form, or `expectVersions` names an object the operation does not write |
| `projects.wrong_type` | 400 | an object is not of the expected type: a step or project where one is required, a target that is neither project nor step, an item that is neither document nor task |
| `projects.unknown_operation` | 400 | no such operation |
| `projects.not_permitted` | 404 | the caller may not do this; also for a project that is archived in `moveStep`, a change of a dependency without write on its project, moving a step between projects without write on both, attaching an item the caller cannot read in full, a new project that does not name the caller or one of its groups as manager (the manager rule), `reopenProject` or `removeProject` by someone outside the project's group `manager` without `projects:admin` at the project, and a link or unlink at `projectMembers`, `projectManager` or `stepLead` by someone who may not appoint there (`params.art` is `appoint`, `params.end` names the end) |
| `projects.dependency_exists` | 409 | the two steps are already linked |
| `projects.rooms_not_empty` | 409 | something that is not part of the plan lies only in the project's rooms; `params.items` (at most 50), `params.total` |
| `projects.use_operation` | 409 | a plain delete of a project or step; `params.operation` names `projects:removeProject` or `projects:removeStep` |
| `projects.schedule_violated` | 422 | a schedule rule is broken; `params` name the `step`, the `rule` (`order`, `milestone`, `progress`, `project`, `dependency`) and, for a dependency, `dependency` and `earliestStart` |
| `projects.dependency_cycle` | 422 | a step depends on itself, or the dependency closes a cycle |
| `projects.too_many_dependencies` | 422 | a step has more than 500 dependencies on one side |
| `projects.too_many_steps` | 422 | the cycle check would visit more than 1000 steps |
| `projects.foreign_room` | 422 | a room of a project or step is not where it belongs, a project, step or new dependency lies of its own in a room where it does not belong, or a project was not created directly in `projects`; `params` name the `holder` and the `room` |
| `projects.too_many_groups` | 422 | the caller belongs to more than 500 groups, more than the module looks through for the manager rule, `reopenProject` or `removeProject` |

`projects.not_permitted` answers with 404, like the kernel does for objects the caller may not
read, so the answer does not reveal whether the object exists.

An agent or drone calling one of the operations that run only on a person's own request gets the
kernel's `operation.human_only`.

Planned with the features not built yet: `projects.has_frozen_items` (409) for the pre-check of the
removals.

## Limits

- A schedule check reads at most 500 dependencies on each side of a step; the cycle check visits
  at most 1000 steps. Beyond that the order is refused.
- `createProject` links at most 10 members.
- Lists in the parameters of an error name at most 50 entries, with the `total`.
- Operations and hooks run under the kernel's limits for module code (time per order, depth of a
  chain of hooks and calls). `removeProject`, `removeStep` and the schedule check read every step,
  dependency or room entry concerned one by one, so very large projects may hit the time limit;
  the order is then refused as a whole. Working in sections, which avoids this, is not built yet.
- The manager rule, `reopenProject` and `removeProject` look through at most 500 groups of the
  caller.
