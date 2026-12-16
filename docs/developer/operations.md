# Operations

Operations are called with `POST /v1/modules/projects/ops/<name>` and a JSON body with the
parameters. Each call runs in one order: all or nothing. `removeStep`, `removeProject` and
`repairAccess` do their work in sections over several calls, within a write budget per call (see
[Sections and the write budget](#sections-and-the-write-budget)). The checks that hold for every write (the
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
module's own orders (`moveStep`, `removeStep`, `removeProject`, `reopenProject`, `repairAccess`).
Not checked yet:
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

The operations in sections check each entry in the call that writes its object. `removeStep` takes
the step and its dependencies: a dependency is checked by the call that deletes it, the step by the
last call, and entries for objects an earlier call deleted are dropped, so the caller repeats the
same parameters. `removeProject` takes the project, checked by the call that archives it and by the
last call. `repairAccess` takes no `expectVersions`.

## Overview

| Operation | Parameters | Needs | Does | Returns |
|---|---|---|---|---|
| `createProject` | `name`, `projectManager`; optional `status` (default `planned`, not `archived`), `projectMembers` (an ID or a list of at most 10) | the right to create a project in `projects`; the caller or one of its groups as manager, or `projects:admin` | creates the project in `projects` and links manager and members; in the same order the hook `settleAccess` creates its rooms, groups and assignments and moves the project into its project room | `project`, `room` |
| `addStep` | `project`, `name`, `start`, `finish`; optional `status` (default `planned`), `milestone`, `stepLead` | write on the project | creates the step in the project room and links it to the project; in the same order `settleAccess` creates its step room, read room, group and assignments | `step`, `room` |
| `addDependency` | `predecessor`, `successor`; optional `kind` (default `finish_start`), `lag` (default 0) | write on the successor's project | checks same project, duplicates, cycles and dates, then creates the dependency in the project room | `dependency` |
| `moveStep` | `step`, `project` (the project it moves to) | write on both projects | moves the step with its step room and read room to the other project, see [below](#movestep) | `step`, `project`, `room` |
| `removeStep` | `id` | write on the project | refuses while frozen items are attached to the step; otherwise, in sections, keeps what lies only in the step's rooms, deletes its dependencies, then its group `lead`, the step and both its rooms, see [below](#removestep) | `done`, `deletedRoom`, `moved`, `removedDependencies` |
| `removeProject` | `id` | membership in the project's group `manager` (also through groups) or `projects:admin`, also while the project is archived | refuses while frozen items are attached or the project's rooms hold content of their own; otherwise archives the project, then deletes in sections its steps with their rooms, then its groups, the project and its rooms, see [below](#removeproject) | `done`, `removedSteps`, `deletedRooms`, and `archived` from the call that archived |
| `fileItem` | `item` (a document or task), `target` (a project or step) | write on the target; write on the item, or for a frozen item read | attaches the item and places it in the target's room, see [below](#fileitem) | `linked`, `placed`, and `room` or `reason` |
| `reopenProject` | `project`; optional `status` (default `active`; also `planned`, `on_hold`, `done`, `cancelled`) | membership in the project's group `manager` (also through groups) or `projects:admin`, also while the project is archived | takes an archived project out of the archive, see [below](#reopenproject) | `project`, `status`, `reopened` |
| `repairAccess` | optional `project`, `cursor`, `count` | `projects:admin` without a mask at the project's room or a room above it (without `project`, or for a project without a room: at `projects` or above) | reconciles a project's rooms, groups, memberships, assignments and placements in full, in sections, or only counts; without `project` counts across the tenant, see [below](#repairaccess) | `done`, `cursor`, `created`, `ended`, `moved`, `duplicateGroups`, `decoyGroups`, `strandedItems`, `orphanRooms` |

All of these are **built**. `createProject` links at most 10 members in its own order, so that the
order stays small; further members are linked through `projectMembers` afterwards
(`projects.bad_params` otherwise).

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

## Sections and the write budget

No call fails for the amount of data it has to handle. `removeStep`, `removeProject` and
`repairAccess` estimate the writes of each piece of work before they do it and stop before the
call would go past the budget of 50 writes (a starting value until it is measured on a kernel). A
call answers `done: false` when work is left; the caller calls again with the same parameters (and
`cursor`, where the answer has one) until `done` is `true`. The first piece of work of a call is
always done, however large, so every call makes progress. Every state between two calls is a valid
one: a step with fewer dependencies, an archived project with fewer steps, a project with part of
its access repaired.

The estimate counts what a write sets off besides itself: deleting a step counts 10 (the step, its
group `lead` with its memberships and assignments, its two rooms and the placements that end with
them), each dependency 1, each placement or room moved 1; the last call of `removeProject` counts 16
and one per member. `repairAccess` counts each operation of its orders and 1 for every project or
step it looks at.

## `removeStep`

Refuses with `projects.has_frozen_items` while a frozen item is attached to the step through its
`concerns` (at the step's `documents` or `relatedTasks`); `params.items` lists up to 50 as `{id,
holder}`, `params.total` their number. Set the step to `cancelled` instead. A frozen item attached
through the step's `attachments` does not hinder: that link lies on the step's side and ends with
it. The check runs at every call, before anything is written.

Then, as the module's account, in sections:

1. What lies only in the step room is placed in the project room; rooms below the step room move
   there as well.
2. What lies only in the step's read room is placed directly in `projects/attached`, where no
   profile of this module except its account reaches it; rooms below it move there as well. Nobody gains read access by
   the removal ([decision 0011](../decisions/0011-strays-from-a-deleted-steps-read-room-go-to-projects-attached.md)).
   Items that also lie elsewhere only lose their placement in the deleted rooms. Groups,
   memberships and assignments are not moved; they end with the rooms.
3. The step's dependencies are deleted, on both sides: those whose predecessor it is and those
   whose successor it is.
4. In the last call, the step's group `lead` is deleted (while it exists, `guardDelete` refuses
   deleting the step), then the step, its read room and its step room.

The answer counts this call: `moved` the items and rooms of steps 1 and 2, `removedDependencies`
the dependencies deleted. `deletedRoom` names the step room in the last call and is `null` before.

## `removeProject`

Only a member of the project's group `manager` (also through groups) or a holder of
`projects:admin` at the project removes a project, also while it is archived; whoever only writes the project
does not. Every call first checks, before it writes anything:

- No frozen item is attached through `concerns` to the project or one of its steps; otherwise
  `projects.has_frozen_items` with the list, as for `removeStep`. Archive the project instead.
  Frozen items at `attachments` do not hinder.
- Nothing that is not part of the plan lies only in the project's rooms (project room, read room,
  step rooms and their read rooms); groups, memberships and assignments do not count. Otherwise
  `projects.rooms_not_empty`; `params.items` names up to 50 of them, `params.total` their number.
  Move them to rooms of their own first, or keep the project.

The first call then sets the project's status to `archived` as the module's account, unless it is
archived already, and answers `done: false, archived: true`: from here on nobody taking part writes
in the project while it is taken down. Each further call deletes as many steps as the budget
allows, by the order of the project's `steps`, each with its dependencies, its group `lead` (while
it exists, `guardDelete` refuses deleting the step), the step, its read room and its step room. The
last call deletes the group `participants` (while it exists, `guardDelete` refuses deleting the
project), the project, its read room and its project room; the other groups, memberships and
assignments end with the rooms they lie in. `removedSteps` and `deletedRooms` count this call.

If a check fails between two calls (a new frozen attachment), the project stays archived with the
steps that are left; the removed ones do not come back. Reopen it with `reopenProject`, or remove
the cause and call again.

Module code cannot read locks, so there is no pre-check for them: a lock held by another caller
refuses the order with the kernel's `lock.held`, in `removeStep` as well.

## `repairAccess`

For administrators of projects (`projects:admin` without a mask at the project's room or a room
above it; for a project without a project room, and without `project`, at `projects` or above).
The module's hooks write only the difference a single change asks for, so drift does not heal by
itself: a group deleted by hand, a room hung elsewhere, a member added past the module.
`repairAccess` finds and repairs it.

With `project`, it brings the project to the state the hooks would have built, creating what is
missing and ending what is too much:

- the project room directly below `projects` (below `projects/archive` while archived) and the read
  room directly below `projects/attached`, created if missing, hung back if elsewhere; the project
  lying of its own in its project room only;
- the groups `members`, `manager` and `participants` in the project room, with exactly the
  memberships the project names (`projectMembers`, `projectManager`; `participants` holds
  `members`, `manager` and the `lead` of each step), and exactly the module's assignments on them
  (other profiles' assignments stay);
- every item at the project's `attachments` with a placement of the module's own in the read room;
- then each step by ID: the step and its dependencies lying of their own in the project room only,
  its step room and read room below the project's rooms, its group `lead` with its two assignments
  and the memberships of `stepLead`, `lead` in `participants`, and its `attachments` in its read
  room.

It works in sections: while `done` is `false`, call again with the `cursor` the answer gives
(`null` means the project's own part starts again; each part finds what exists, so repeating it
does no harm). `count: true` writes nothing and counts in one call what a full run would create,
end and move. After a complete run, a second one answers `created: 0, ended: 0, moved: 0`.

The counts, for this call: `created` objects created (rooms, groups, memberships, assignments),
`ended` memberships and assignments ended, `moved` placements and rooms set right; `decoyGroups`
groups that carry the module's name for this project or its steps but lie outside their owner's
room. Such a decoy blocks the module's group, because group names are unique in a tenant: the
module does not try to create its group beside it, it leaves that group's memberships and
assignments out and reports the decoy; the tenant administrator removes or renames the decoy and
runs `repairAccess` again ([decision 0012](../decisions/0012-group-names-carry-the-project-or-step-id.md)).
`duplicateGroups` counts second groups of one name in the owner's room, which the kernel's unique
names rule out (expected 0). After the steps, the call that finishes also counts
`strandedItems`, items lying only in the project's read rooms that neither the project nor one of
its steps links any more, and `orphanRooms`, rooms below the project room or read room that belong
to no project or step (step rooms of steps deleted in 0.4.0, or rooms moved there by `removeStep`).

Without `project`, it writes nothing and counts across the tenant, 100 projects per call along
`cursor`: `withoutParticipants`, the projects without their group `participants` (the first 50 in
`items`; run `repairAccess` on each), and `decoyGroups` for the project groups. The first call also
counts the module rooms: `orphanRooms`, rooms below `projects` or `projects/archive` that are no
project's room and rooms below `projects/attached` that are no project's read room, and
`strandedItems`, items lying directly in `projects/attached`, where only the module's account reads
them.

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
  item, for frozen and other items alike (**built**). The hook `settleAttachments` gives the item a
  placement of the module's own in the read room, also when the item lies there already through
  `concerns`, and on unlink ends only that own placement; the two placements stand side by side and
  end each on its own, so the item stays in the read room while either link lasts
  ([hooks.md](hooks.md#settleattachments)). Only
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
| `projects.has_frozen_items` | 409 | `removeStep` or `removeProject`: frozen items are attached through `concerns` to the step, or to the project or one of its steps; `params.items` (at most 50, each `{id, holder}`), `params.total` |
| `projects.group_missing` | 409 | a new step cannot join its project's group `participants`, because the group is missing; `params.project`, `params.group` (its name). An administrator runs `repairAccess` for the project |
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

## Limits

- A schedule check reads at most 500 dependencies on each side of a step; the cycle check visits
  at most 1000 steps. Beyond that the order is refused.
- `createProject` links at most 10 members.
- Lists in the parameters of an error name at most 50 entries, with the `total`.
- Operations and hooks run under the kernel's limits for module code (time per order, depth of a
  chain of hooks and calls). `removeStep`, `removeProject` and `repairAccess` write in sections
  within the budget, but every call still reads what its checks need (the step's or project's
  items, all steps of a project for the frozen check), and the schedule check reads every step and
  dependency concerned; very large projects may hit the time limit, and the order is then refused
  as a whole. The budget of 50 writes is an estimate until measured on a kernel.
- Some pieces of work do not split: the last call of `removeProject` ends the project's groups
  with all their memberships in one order, however many members the project has, and the last call
  of `removeStep` ends the group `lead` with all its memberships.
- The manager rule, `reopenProject` and `removeProject` look through at most 500 groups of the
  caller.
