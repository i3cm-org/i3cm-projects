# Operations

Operations are called with `POST /v1/modules/projects/ops/<name>` and a JSON body with the
parameters. Each call runs in one order: all or nothing. `removeStep`, `removeProject` and
`repairAccess` do their work in sections over several calls, within a budget per call (see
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

The removals in sections check `expectVersions` in their first call, the call without `cursor`.
`removeStep` takes the step and its dependencies, `removeProject` the project. The first call
compares every entry with the object's `_version` before it writes anything, and refuses a
mismatch with `version.changed` (409, `params.id`, `expected`, `current`), as the kernel would. This
holds also where the first call writes none of these objects (it only moves items, or finds the
project archived already, or only checks, as it does for a large project). When the first call
writes these objects itself, it also hands their entries to the kernel.

`removeProject` checks `expectVersions` once more in the call that archives the project, if the
caller sends it there too: when the checks took several calls, that call compares the entries
again before it archives and hands them to the kernel with the archiving order. A caller who
repeats the same parameters with each `cursor` is therefore protected up to the first write. The
other calls with a `cursor` leave `expectVersions` out; in `removeStep` every call with a `cursor`
does. The removal's own writes change these versions (deleting a dependency changes the step's,
archiving changes the project's, deleting a step changes the project's as well). The version an
order gives an object is its transaction number, which the kernel takes when the order commits,
after the call has answered, so no call can hand the next one a version to compare.

Instead, each `cursor` carries a mark of the step or the project as the call left it: the
attributes of its part of this module's type and the targets of its own references, for example
the step's `stepProject`, `stepLead` and `attachments` or the project's `projectManager`,
`projectMembers` and `attachments`, but not those the removal itself deletes (the step's
dependencies, the project's steps). The order in which the kernel lists the targets does not
count, and an end of more than 100 targets is read in full. Every call with a `cursor` compares
the mark with the object before it writes, and refuses a mismatch with `version.changed` (409):
someone renamed the step, moved its dates, changed its status, progress or lead, or renamed the
project or changed its manager or members, or reopened it. Read the object again, decide anew,
and start again without `cursor`. The removal's own writes leave the mark as it is (the call in
which the checks pass answers the mark of the project as it leaves it). The mark guards against
changes between calls; it is no check of rights. A mark of the caller's own making makes the call
refuse, or matches the object as the caller could read it anyway.

Reopening ends a removal for good, also when the project is archived again with nothing else
changed. The call of `removeProject` in which the checks pass writes a fresh value into the
project's attribute `removal` (with the archiving, or into a project archived already), and the
mark covers it. Taking the project out of the archive in any way (`reopenProject`, or a plain
order that changes its status) clears `removal`. A cursor of the removal before the reopen then no
longer matches, whether or not the project is archived again (by hand or otherwise), and is
refused with `version.changed` (with `projects.removal_interrupted` while the project is not
archived and the cursor is `continue`). Starting again without `cursor` begins a new removal with
a new value. Projects of earlier versions have no `removal` until a removal begins.

The refusal has the kernel's shape. `params.id`, `expected` and `current` are always strings.
`params.objects` holds one entry for the object. Where a version of `expectVersions` differs, the
entry is `{id, expected, current, object}` with the two versions as numbers, as the kernel gives
them. Where the mark differs, it is `{id, expected, current, version, object}`: `expected` and
`current` are the two marks (strings, not versions, unlike the kernel's numbers) and `version`
the object's `_version`. `object` is the object as the caller reads it, `null` where the caller
does not read it.

Within a call, the orders that write the step or the project expect it at the `_version` the call
read at its start: in `removeStep` the order that deletes the step, in `removeProject` the order in
which the checks pass (it archives the project or writes `removal`) and the order that deletes the
project. The kernel compares an expected version only where the order writes the object, against
its last committed version, so a change between the call's checks and such an order is refused
with `version.changed`, and nothing is written; after that refusal, call again with the same
cursor, and the call compares the mark. The other orders carry no expected version of the step or
project: a change before them is met by the mark of the next call, and neither is deleted except
in an order that expects it. Each call sends at most one order of its own, so no order expects a
version that an earlier order of the same call wrote. Hooks that write the project in the same
order (`settleProject` for a deleted step) do not interfere: the kernel checks when it first locks
the object.

Changes to other objects are not in the mark: an item placed into a room is met by reading the
rooms again ([the removals' cursor](#the-removals-cursor)), a frozen item linked through
`concerns` by the kernel's refusal to delete. A `continue` cursor of `removeProject` on a project
taken out of the archive meanwhile is refused with `projects.removal_interrupted` before the mark
is compared; any cursor after a reopen meets a changed mark (`version.changed`). While the
checks of `removeProject` run over several calls, the project's status may still change by itself
(the hook `settleProject` sets it when its steps are all done); the next call then refuses with
`version.changed`, and the caller starts again. `repairAccess` takes no `expectVersions`.

## Overview

| Operation | Parameters | Needs | Does | Returns |
|---|---|---|---|---|
| `createProject` | `name`, `projectManager`; optional `status` (default `planned`, not `archived`), `projectMembers` (an ID or a list of at most 10), `leadMayHandOver` (a boolean) | the right to create a project in `projects`; the caller or one of its groups as manager, or `projects:admin` | creates the project in `projects` and links manager and members; in the same order the hook `settleAccess` creates its rooms, groups and assignments and moves the project into its project room | `project`, `room` |
| `addStep` | `project`, `name`, `start`, `finish`; optional `status` (default `planned`), `milestone`, `stepLead` | write on the project | creates the step in the project room and links it to the project; in the same order `settleAccess` creates its step room, read room, group and assignments | `step`, `room` |
| `addDependency` | `predecessor`, `successor`; optional `kind` (default `finish_start`), `lag` (default 0) | write on the successor's project | checks same project, duplicates, cycles and dates, then creates the dependency in the project room | `dependency` |
| `moveStep` | `step`, `project` (the project it moves to) | write on both projects | moves the step with its step room and read room to the other project, see [below](#movestep); refused with `projects.group_missing` while that project lacks its group `participants` | `step`, `project`, `room` |
| `removeStep` | `id`; optional `cursor` | write on the project | refuses while frozen items are attached to the step; otherwise, in sections, keeps what lies only in the step's rooms, deletes its dependencies, then its group `lead`, the step and both its rooms, see [below](#removestep) | `done`, `cursor`, `deletedRoom`, `moved`, `removedDependencies` |
| `removeProject` | `id`; optional `cursor` | membership in the project's group `manager` (also through groups) or `projects:admin`, also while the project is archived | refuses while frozen items are attached or the project's rooms hold content of their own; otherwise archives the project, then deletes in sections its steps with their rooms, then its groups, the project and its rooms, see [below](#removeproject) | `done`, `cursor`, `removedSteps`, `deletedRooms`, and `archived` and `previousStatus` from the call that archived |
| `fileItem` | `item` (a document or task), `target` (a project or step) | write on the target; write on the item, or for a frozen item read | attaches the item and places it in the target's room, see [below](#fileitem) | `linked`, `placed`, and `room` or `reason` |
| `reopenProject` | `project`; optional `status` (default `active`; also `planned`, `on_hold`, `done`, `cancelled`) | membership in the project's group `manager` (also through groups) or `projects:admin`, also while the project is archived | takes an archived project out of the archive, see [below](#reopenproject) | `project`, `status`, `reopened` |
| `repairAccess` | optional `project`, `cursor`, `count` | `projects:admin` without a mask at `projects` or a room above it, or at the project's room or a room above it (without `project`: at `projects` or above) | reconciles a project's rooms, groups, memberships, assignments and placements in full, in sections, or only counts; without `project` counts across the tenant, see [below](#repairaccess) | `done`, `cursor`, `created`, `ended`, `moved`, `duplicateGroups`, `duplicateGroupIds`, `keptGroupIds`, `decoyGroups`, `strandedItems`, `orphanRooms`, `failed`, `failedItems` |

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

`removeStep`, `removeProject`, `repairAccess` and the upgrade hook `upgradeAccess` split their
work into pieces and stop before a call would go past a budget of 50 writes (a starting value until
it is measured on a kernel); the removals also start no further unit once 150 reads are spent. The
budgets are the module's own: the kernel counts no writes, but gives each order, and each section
of a lifecycle hook, at most 10 s, 1 000 000 filter events and a call depth of 16, and an upgrade at
most 10 000 sections. The module's budgets are meant to keep each call well within the 10 s. A call
answers `done: false` when work is left; the caller calls again
with the same parameters and the `cursor` of the answer until `done` is `true`. Every call makes
progress: in the removals the first piece of work of a call is always done, however large; in
`repairAccess` and `upgradeAccess` the first write of a call always goes through, and a piece cut
short after it runs again in the next call and finds what is done. Every state between two calls
is a valid one: a step with fewer dependencies, an archived project with fewer steps, a
project with part of its access repaired.

The removals estimate what a write sets off besides itself, since the kernel ends it with what is
deleted: deleting a step counts 10 (the step, its group `lead` with its membership in
`participants` and its assignments, its two rooms and the placements that end with them) and 3 for
each carrier named at `stepLead`; each dependency 1; each placement or room moved 1; the last call
of `removeProject` counts 16 and 3 for each carrier named at `projectMembers` or `projectManager`;
each placement that ends with a deleted room, of an item that also lies elsewhere, 1.

`repairAccess` and `upgradeAccess` count each operation of their orders as a write, each read as a
tenth of a write, and each piece of work they look at as a fifth of a write, so a project or step
that needs nothing costs little and a section still ends in time. Their pieces are small: a
project's own part (rooms, groups, the memberships of `members` and `manager`, assignments); each
item at its `attachments`; each step's own part; each item at the step's `attachments`; a page of
20 memberships of `participants`; a page of 20 objects or child rooms when counting.

The removals read in units as well: each unit of checking or moving looks at one page of 40
objects (of a reference end, or of a room), each unit of deleting at one step. A unit starts only
while reads are left, and the first unit of a call always runs. A unit that checks the objects of
a room stops within its page once it has read 80 times (an object that lies in many rooms costs a
read per room); the next unit goes on at the object after the last one it checked.

What still grows with the data, and may meet the kernel's time limit for one order:

- the piece that cannot be split: the last call of `removeStep` ends the group `lead` with its
  memberships, and the own part of a project in `repairAccess` reads all memberships of `members`
  and `manager` in every call that works on it (its writes are cut by the budget). `removeProject`
  ends the memberships of `members` in calls of their own, up to 40 per call, before its last
  call, so that the last order stays small however many take part;
- the list of a project's steps or attachments, which `repairAccess` and the removals read once
  per call (one read for up to 500 IDs).

Adding a step does not grow with the project: `settleProject` asks the named filters
`withOpenSteps` and `withDoneSteps` for the one project instead of reading its steps, the lead
group of a new step joins `participants` without reading that group's memberships (they are read
from the member's side), and the cycle check of a new dependency searches from both ends at once,
so that appending to a long chain looks at the new step only.

### The removals' cursor

The `cursor` of `removeStep` and `removeProject` carries the mark of the step or project (16
hexadecimal digits in lower case, see [Versions](#versions)) and the phase, `<mark>:<phase>`.
Pass it unchanged:

| `<phase>` | Phase |
|---|---|
| none (no `cursor`) | the first call: the checks begin |
| `check:<holder>:<stage>:<position>` | the checks go on at a holder (the step, or the project and then each step by ID), a stage and a place in it; nothing has been written. In the stages over a room's objects the position is `<skip>,<page>`: the page of the room and how many of its objects are checked already |
| `move:<room>:<position>` | `removeStep` only: what lies only in the step room (`0`) or its read room (`1`) is moved out |
| `continue` | deleting; in `removeProject` first the steps, then the memberships of `members`, then the rest |

A cursor of another form, also one without the mark, is refused with `projects.bad_params`; so
is a `move:` cursor in `removeProject`, and a `check:` cursor of `removeProject` that names an
object other than the project or one of its steps. A `check:` cursor naming a step that no longer
exists starts the checks again. `continue` in `removeProject` is taken only while the project is
archived (otherwise `projects.removal_interrupted`). `removeStep` takes `move:` and `continue` as
they come. Every cursor is refused with `version.changed` when the mark no longer matches.

The checks write nothing: if one finds something, the call that finds it refuses with what it
found so far, and `params.complete` tells whether all holders were checked (`false`: there may be
more; `params.total` then counts only what was found). Only once every holder passed does the
removal write: `removeStep` starts moving, `removeProject` archives the project.

The cursor is no proof that the checks ran. Before a room is deleted, the call that deletes it
reads the room again (one listing of up to 500 objects, and its child rooms). It refuses with
`projects.rooms_not_empty` (`params.items`, `total`, `complete`, `room`) when something that is not
part of the plan or of access lies only in rooms the removal deletes or in the project's own rooms,
or when a child room would stay behind.

What lies in the room and elsewhere as well only loses its placement here, and each such
placement counts as a write, since the kernel ends it with the room. When the rooms of a step (or
of the project) cannot be deleted within the write budget of a call together with what ends with
them, or a room holds more than one listing (500 objects), the rooms are not deleted yet. The
calls first end those placements themselves (as deleting the room would), as many as the write
budget allows per call, and delete the rooms once the rest fits; a call that has already done
something leaves this to the next call. Until then an item attached to the step or project may be
linked at `attachments` without its placement in the read room: the people of the step or project
no longer read it there, though the step or project is about to go anyway. Only when nothing can
be taken out of a room of more than one listing does it refuse with `complete: false`. Placements
that are not the item's own (by a placement rule or through a whole) cannot be ended first; they
still end with the room, and that one order may then go past the write budget. Reading a room again stops at the read budget of a call that has already
done something; the next call reads it first.

What the same call moves out, or deletes with the room, counts as gone. So nothing is deleted that
no check has seen, whatever the cursor says and whatever came into a room after the checks. A call
that refuses writes nothing. A new frozen item, or a `removeStep` cursor that skips the check for
frozen items, meets the kernel itself: by its documentation it refuses to delete a step or project
that a frozen item points to (`object.frozen`), and the call fails without writing. This has not
yet run on a kernel (runtime check C38c). Other things the kernel refuses meanwhile (a lock) fail
the call without writing as well.

The kernel lists at most 500 child rooms of a room (`roomsMore` beyond) and offers no further page
of them. The checks look at those. A room with more is checked in full just before it is deleted,
once the rooms of the project's steps are gone, and a room whose listing still has more is not
deleted. `removeStep` lists the child rooms of its rooms 500 at a time and moves as many as the
budget allows per call. When none of those listed can be moved, it refuses with
`projects.rooms_not_empty` (`complete: false`) instead of reading the same listing again.

Both removals refuse with `projects.out_of_reach` (409) before their first write when a room they
would delete hangs outside the module room `projects`, where the module's account cannot delete
it. `removeProject` finds it during the checks, before it archives the project. `removeStep`
checks it at the start of every call, before a call writes.

## `removeStep`

Refuses with `projects.has_frozen_items` while a frozen item is attached to the step through its
`concerns` (at the step's `documents` or `relatedTasks`); `params.items` lists up to 50 as `{id,
holder}`, `params.total` their number, `params.complete` whether every page was checked. Set the
step to `cancelled` instead. A frozen item attached through the step's `attachments` does not
hinder: that link lies on the step's side and ends with it. The check runs in sections
(`cursor` `check:…`), before anything is written.

Then, as the module's account, in sections (`cursor` `move:…`, then `continue`):

1. What lies only in the step room is placed in the project room; rooms below the step room move
   there as well.
2. What lies only in the step's read room is placed directly in `projects/attached`, where no
   profile of this module except its account reaches it; rooms below it move there as well. Nobody gains read access by
   the removal ([decision 0011](../decisions/0011-strays-from-a-deleted-steps-read-room-go-to-projects-attached.md)).
   Items that also lie elsewhere only lose their placement in the deleted rooms. Groups,
   memberships and assignments are not moved; they end with the rooms.
3. The step's dependencies are deleted, on both sides: those whose predecessor it is and those
   whose successor it is.
4. In the last call, the step's group `lead` is deleted with its membership in `participants`
   (while it exists, `guardDelete` refuses deleting the step), then the step, its read room and
   its step room. Just before, the call reads both rooms again
   ([the removals' cursor](#the-removals-cursor)).

The answer counts this call: `moved` the items and rooms of steps 1 and 2 and the placements it
ended in the step's rooms ahead of their deletion, `removedDependencies` the dependencies deleted.
`deletedRoom` names the step room in the last call and is `null` before.
While `done` is `false`, pass `cursor` in the next call, which leaves `expectVersions` out
([the removals' cursor](#the-removals-cursor)). A call with `cursor` refuses with `version.changed`
and writes nothing when the step itself changed since the previous call (its name, dates, status,
progress, lead, …; [Versions](#versions)). A small step is removed in one call.

## `removeProject`

Only a member of the project's group `manager` (also through groups) or a holder of
`projects:admin` at the project removes a project, also while it is archived; whoever only writes
the project does not. The first calls check, in sections (`cursor` `check:…`) and before
anything is written:

- No frozen item is attached through `concerns` to the project or one of its steps; otherwise
  `projects.has_frozen_items` with the list, as for `removeStep`. Archive the project instead.
  Frozen items at `attachments` do not hinder.
- Nothing that is not part of the plan lies only in the project's rooms (project room, read room,
  step rooms and their read rooms); groups, memberships and assignments do not count. Otherwise
  `projects.rooms_not_empty`; `params.items` names up to 50 of them, `params.total` their number,
  `params.complete` whether every holder was checked. Move them to rooms of their own first, or
  keep the project.

The call in which the checks pass then sets the project's status to `archived` as the module's
account, unless it is archived already, and writes a fresh value into `removal`
([Versions](#versions)). It answers `done: false, archived: true, cursor: "<mark>:continue"` with
`previousStatus`, the status the project had; a project archived already is not archived again,
and the same call goes on deleting. From here on nobody taking part writes in the project while
it is taken down, and a caller who stops can give the project back its status with
`reopenProject` and `status: previousStatus`. Each further call deletes as many steps as the budget
allows, by the ID of the steps, each with its dependencies, its group `lead` with its membership in
`participants` (while the group exists, `guardDelete` refuses deleting the step), the step, its
read room and its step room. Then the memberships of the group `members` are deleted, up to 40
per call. From then on the members no longer reach the project: if it is reopened now, an
administrator of projects (`projects:admin`) runs `repairAccess` for it to give them back their
membership. The last call deletes the group `participants` (while it exists, `guardDelete` refuses
deleting the project), the project, its read room and its project room; the other groups,
memberships and assignments end with the rooms they lie in. `removedSteps` and `deletedRooms` count
this call.

Every room is read again just before it is deleted
([the removals' cursor](#the-removals-cursor)). Something that came into the project's rooms after
the checks refuses that call with `projects.rooms_not_empty`, and something the kernel refuses to
delete with the rooms (a lock, a new frozen item) fails it; the call writes nothing. The project
stays archived with the steps that are left, and the removed ones do not come back. Reopen it with
`reopenProject`, or remove the cause and call again with the `cursor`.

If someone takes the project out of the archive between two calls (`reopenProject`), the next call
with a `continue` cursor is refused with `projects.removal_interrupted` (409) and changes nothing:
reopening stops the removal for good: once the project is archived again, by hand or otherwise,
the old cursor meets the changed mark (`version.changed`), since reopening cleared `removal`. To
remove the project after all, start again without `cursor`. A project changed in another way
between two calls (an administrator of projects writes in an archived project as well, and the
checks before archiving may take several calls) refuses the next call with `version.changed` and
changes nothing ([Versions](#versions)).

Module code cannot read locks, so there is no pre-check for them: a lock held by another caller
refuses the order with the kernel's `lock.held`, in `removeStep` as well.

## `repairAccess`

For administrators of projects: `projects:admin` without a mask at the module room `projects` or a
room above it, which reaches every project, also one whose project room hangs elsewhere; or at the
project's room or a room above it, for that project. Without `project`, only the first counts.
The module's hooks write only the difference a single change asks for, so drift does not heal by
itself: a group deleted by hand, a room hung elsewhere, a member added past the module.
`repairAccess` finds and repairs it.

With `project`, it brings the project to the state the hooks would have built, creating what is
missing and ending what is too much:

- the project room directly below `projects` (below `projects/archive` while archived) and the read
  room directly below `projects/attached`, created if missing, hung back if elsewhere; the project
  lying of its own in its project room only;
- every room of the project and its steps, and every room it or its steps and dependencies lie in of
  their own, within the module room `projects` (see below);
- the groups `members`, `manager` and `participants` in the project room, with exactly the
  memberships the project names (`projectMembers`, `projectManager`; `participants` holds
  `members`, `manager` and the `lead` of each step), and exactly the module's assignments on them
  (other profiles' assignments stay);
- every item at the project's `attachments` that is a document or task with a placement of the
  module's own in the read room (the read check of whoever attached it is not made again: every link
  at `attachments` passed it when it was made, see [hooks.md](hooks.md#settleattachments));
- then each step by ID: the step and its dependencies lying of their own in the project room only,
  its step room and read room below the project's rooms, its group `lead` with its two assignments
  and the memberships of `stepLead`, `lead` in `participants`, and its `attachments` in its read
  room.

It works in sections: while `done` is `false`, call again with the `cursor` the answer gives. The
cursor is opaque; pass it as it comes. A cursor that leads to a step of another project, and a
cursor of the first build (such as `p`), are refused with `projects.bad_params`; start again
without one. `done: false` with `cursor: null` means the budget stopped
the project's own part before it ended: call again without `cursor`, and that part starts again.
Each part finds what exists, so repeating it does no harm. `count: true` writes nothing and counts
what a full run would create, end and move, in sections the same way; add up the answers. After a
complete run, a second one answers `created: 0, ended: 0, moved: 0`.

A step that breaks a schedule rule (it ends before it starts, or a dependency's dates do not hold)
is left out: setting its rooms right would set off the schedule check, which would refuse the
whole order. It is counted in `failed` and listed in `failedItems` (at most 50, each `{project,
step, errorId}`); correct its dates and run `repairAccess` again. The items at a left-out step's
`attachments` are left out with it.

A project or step whose project room, step room, read room or own placement (or one of a step's
dependencies) lies outside the module room `projects` is out of reach: the module's account moves
and removes only there, and the kernel would refuse with `rights.denied`. It is left out before
anything of it is written, with `projects.out_of_reach` in `failedItems` (`step` is `null` for the
project's own part, which leaves out the whole project). A left-out step's attachments are left out
with it. The tenant administrator hangs the room back below `projects` (or ends the placement
there), then an administrator of projects runs `repairAccess` again.

The counts, for this call: `created` objects created (rooms, groups, memberships, assignments),
`ended` memberships and assignments ended, `moved` placements and rooms set right; `decoyGroups`
groups that carry the module's name for this project or its steps but lie outside their owner's
room. Such a decoy blocks the module's group, because group names are unique in a tenant: the
module does not try to create its group beside it, it leaves that group's memberships and
assignments out and reports the decoy; the tenant administrator removes or renames the decoy and
runs `repairAccess` again ([decision 0012](../decisions/0012-group-names-carry-the-project-or-step-id.md)).
`duplicateGroups` counts second groups of one name in the owner's room, which the kernel's unique
names rule out (expected 0): the group with the lowest ID stays the module's, the others lose the
module's assignments and are named in `duplicateGroupIds` (at most 50), the ones kept in
`keptGroupIds`; their memberships stay until the tenant administrator deletes them. After the steps, the last calls also count
`strandedItems`, items lying only in the project's read rooms that neither the project nor one of
its steps links any more, and `orphanRooms`, rooms below the project room or read room that belong
to no project or step (step rooms of steps deleted in 0.4.0, or rooms moved there by `removeStep`);
of each of the two rooms the first 500 child rooms are looked at, as many as the kernel lists.

Without `project`, it writes nothing and counts across the tenant in sections along `cursor`:
`withoutParticipants`, the projects without their group `participants` (the first 50 in `items`;
run `repairAccess` on each), and `decoyGroups` for the project groups; a project whose counting
fails is listed in `failedItems` and the count goes on. Then it counts the module rooms:
`orphanRooms`, rooms below `projects` or `projects/archive` that are no project's room and rooms
below `projects/attached` that are no project's read room (of each module room the first 500 child
rooms, as many as the kernel lists), and `strandedItems`, items lying directly in
`projects/attached`, where only the module's account reads them. The counts are per call; add them
up.

## `reopenProject`

Takes an archived project out of the archive. The caller belongs to the project's group `manager`
(also through groups) or holds `projects:admin` at the project; this is read as the module's
account, because the block of the archive also stops the manager's own write. As the module's
account it sets the status to `status` (default `active`) and clears `removal`, which ends a
removal under way ([Versions](#versions)). In the same order `settleAccess` ends the block
`archived` (and clears `removal` as well when the project leaves the archive by a plain order),
and the placement rule `archiveProject` hangs the project room below `projects` again. A project
that is not archived stays as it is: the answer has `reopened: false` and its current status.
`expectVersions` may name the project.

## `fileItem`

`fileItem` links the item's `concerns` to the target, unless it is linked already, and then, as the
module's account, places the item in the target's room (the project or step room). The item stays
in the rooms it lies in; it is placed, not moved. The answer says what happened: `linked` tells
whether this call made the link, `placed` whether it placed the item in the project or step room
(never the read room), with the `room`; otherwise
`reason` says why not:

- `already`: the item lies in that room already.
- `subtype`: the item carries another explicit type than document, rendition, task or deadline
  (for example a mail). It is linked but not placed, because everyone who reads the project room
  would then read its other parts too.
- `part`: the item is a part of another object; it is linked but not placed.
- `frozen`: the item is frozen and can no longer change its `concerns`. It is linked at the
  target's `attachments` instead and shared for reading only (placed in the target's read room);
  for this, read on the item is enough. This holds also for an item linked through `concerns`
  before it was frozen: that link places nothing, so it is linked at `attachments` as well.

A `subtype` or `part` item is not shared for reading by its `concerns` link: no placement rule
places items in read rooms ([decision 0015](../decisions/0015-attachments-placed-only-by-the-module.md)).
To share one, link it at the target's `attachments`.

The caller needs write on the target and, except for a frozen item, write on the item's document or
task part: filing makes the item writable for the project's people.

Whether an item carries other types is judged on the view of the module's account, not on the
caller's, because a view lists only the types its identity may read. The module's account reads
every type in the root room, so it sees every part of the item.

## Attaching

Besides `fileItem`, items are attached to a project or step for reading only through
`attachments` of the project or step, with write on the project or step and read on the item, for
frozen and other items alike. The hook `settleAttachments` places the item in the read room, a
placement of the module's own, and on unlink ends only that placement
([hooks.md](hooks.md#settleattachments)). A link at the item's own `concerns` alone places nothing
in a read room ([decision 0015](../decisions/0015-attachments-placed-only-by-the-module.md)). The
upgrade from a version before 0.5.0 links the items whose `concerns` named a project or step at
its `attachments` once, so that what members read in 0.4.0 stays shared
([the upgrade](hooks.md#deletes-and-the-upgrade)). Later upgrades and the repair never do this.

A step can be given attachments only once it has its read room, that is once it is linked to its
project; an earlier operation of the same order is enough, since the hooks run after each
operation (`projects.no_read_room` otherwise). Only items with a document or task part can be
attached (`projects.wrong_type`), and only by a caller who reads every part of the item of the five
readable types (document, rendition, image, task, deadline) (`projects.not_permitted`): whoever
shares passes on only the reading they have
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
| `projects.rooms_not_empty` | 409 | `removeStep` or `removeProject`: something that is not part of the plan lies only in the rooms the removal deletes or in the project's rooms, or a room to delete holds a child room or more than one listing; `params.items` (at most 50), `params.total`, `params.complete`, and `params.room` when found just before deleting a room. With `complete: false`, `total` counts only what was found so far. For `removeStep`: call it again without `cursor`, which moves out what came into the step's rooms |
| `projects.no_read_room` | 409 | an item is linked at `attachments` of a step or project that has no read room yet. A new step: link it to its project first (an earlier operation of the same order is enough). A project, or a step from before read rooms: an administrator runs `repairAccess` for the project |
| `projects.out_of_reach` | 409 | a room or own placement of the project or step lies outside the module room `projects`. In `repairAccess` and the upgrade it appears as `errorId` in `failedItems`, and the run goes on; `removeStep` and `removeProject` answer with it before their first write (`params.project`, `step`, `id`, `room`). The tenant administrator hangs the room back, then an administrator of projects runs `repairAccess` or removes again |
| `projects.removal_interrupted` | 409 | `removeProject` was called with `cursor: "<mark>:continue"`, but the project is not archived: someone reopened it, or it was never archived by this removal; start again without `cursor` |
| `version.changed` | 409 | in `removeStep` or `removeProject`: the first call (or the call that archives) found an object of `expectVersions` changed (`expected`, `current` versions), or a call with `cursor` found the step or project changed since the previous call, also reopened (`expected`, `current` marks); `params.id`, `params.objects`; nothing written. Read the object again and start again without `cursor`. The kernel gives the same when the step or project changes between a call's checks and the order that writes it; after that refusal, call again with the same cursor |
| `projects.upgrade_failed` | 400 | the upgrade hook stopped at a project: `params.project`, `params.step`, `params.position`, the original `params.errorId` and the whole error in `params.cause` |
| `projects.has_frozen_items` | 409 | `removeStep` or `removeProject`: frozen items are attached through `concerns` to the step, or to the project or one of its steps; `params.items` (at most 50, each `{id, holder}`), `params.total`, `params.complete` (whether every holder was checked; with `false`, `total` counts only what was found so far) |
| `projects.group_missing` | 409 | a new step, or a step moved there, cannot join its project's group `participants`, because the group is missing; `params.project`, `params.group` (its name). An administrator runs `repairAccess` for the project; if that reports a decoy group of the same name, the tenant administrator removes or renames the decoy first, which `repairAccess` cannot do |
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
- Operations and hooks run under the kernel's limits for module code (10 s per order and per
  section of a lifecycle hook, 1 000 000 filter events, a call depth of 16, at most 10 000
  sections of an upgrade). The operations in sections bound what one call writes and reads; what still grows with the data is listed in
  [Sections and the write budget](#sections-and-the-write-budget). Very large projects may hit the
  time limit there, and the order is then refused as a whole. The budget and its weights are
  estimates until measured on a kernel.
- The manager rule, `reopenProject` and `removeProject` look through at most 500 groups of the
  caller.
