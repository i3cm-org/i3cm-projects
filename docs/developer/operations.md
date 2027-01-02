# Operations

Operations are called with `POST /v1/modules/projects/ops/<name>` and a JSON body with the
parameters. Each call runs in one order: all or nothing. `removeStep` and
`repairAccess` do their work in sections over several calls, within a budget per call (see
[Sections and the write budget](#sections-and-the-write-budget)). The checks that hold for every write (the
schedule rules, the room rules) run as hooks and are described in [hooks.md](hooks.md); this page
covers what the operations add.

Each section says whether a feature is **built** in 0.5.0 (or from 0.6.0) or **not built yet**. Projects are not
deleted: the hook `guardDelete` refuses deleting a project for everyone
([hooks.md](hooks.md#deletes-and-the-upgrade)); a project that is done or was created by mistake is
completed (`closeProject`, shown as "Complete"), and a completed one can be archived for good
(`archiveProject`, shown as "Archive"). The operation names stay as they were.

## Rights

Rights come from the profiles and rooms (see
[decision 0020](../decisions/0020-rights-from-profiles-and-rooms-operations-are-comfort.md)).
Whoever holds the right writes directly, a person or an agent alike, and the hooks hold the
module's rules for every writer ([hooks.md](hooks.md)). The operations are **comfort**: they write
in the caller's identity what the caller may write directly, bundled in one call, and the hooks
check those writes exactly as they check a plain order. The module's two accounts:

- `projects:system` holds `grant`. It writes only in hooks (rooms, seats, placements in read
  rooms, the protection of a completed project's rooms) and in operations, after
  they checked the caller's right (among them `addStep` and `setStepLead` for the seat `lead`,
  `removeStep`, `removeArea`, `repairAccess`, and `moveFolder` for the link of a folder's new
  parent, which needs `place` in its rooms).
- `projects:clerk` holds no `grant`, creates nothing, places only documents, tasks and steps, takes
  `OnHold` and `Archived` off, clears the deprecated `status`, and lifts and sets the protection
  of a completed project (`protect` on the module's rooms, which a module's accounts hold without
  a profile, kernel 0.13.0-beta.7). Operations use it, after they checked the caller, only where
  the kernel offers the caller no right yet (table below).

| Operation | Writes as | Checked by |
|---|---|---|
| `cloneProject` | `projects:system`: the clone, and the hooks of the copy | the operation (the project's manager or `projects:admin`); `settleAccess` on the copy and on each cloned step and party, `checkPlan`, `checkParties` |
| `createProject` | the caller: the project; `projects:system`: the parties it names | the kernel (`create` in `projects`: `planner` or `admin`); `settleAccess` (who may name), `checkPlan` (manager rule), `checkParties` |
| `addStep` | the caller | `guardPlan` (write on the project), `checkPlan` |
| `addDependency` | the caller | `guardPlan` (write on the successor's project), `checkPlan` |
| `moveStep` | the clerk places the step in the new project room; the caller relinks it (a link with `replace`) | the operation (write on both projects, neither completed nor archived, no dependency), then `guardPlan` and `checkPlan` on the caller's relink |
| `fileItem` | the caller links `concerns` (or `attachments`) and files the item into a folder (`items`); the clerk places the item | the operation (write on the target and on the item's document or task part); `settleAttachments` for a frozen item |
| `holdProject` | the caller | `guardState` |
| `closeProject` | the caller attaches `Archived`; `projects:system` protects the rooms in the hook `settleAccess`; on a project whose protection was lifted the clerk protects it again | `guardState`; for the protection again the operation (the caller manages the project or holds `projects:admin` at it) |
| `cancelProject` | the caller attaches `Cancelled`; on a project on hold the clerk first ends the hold (unlinks `heldBy`, takes `OnHold` off) | `guardState`; for the hold the operation first, as at `resumeProject` |
| `resumeProject` | the clerk (unlinks `heldBy`, takes `OnHold` off; on a completed project it reopens it as `reopenProject` does, in the same order) | the operation (`delete` on `OnHold` for the caller, or the caller manages the project or holds `projects:admin` at it, read past the protection of a completed project) |
| `reopenProject` | the clerk (lifts the protection, unlinks `archivedBy`, takes `Archived` off); `projects:system` queues the project for repair in the hook | the operation (`delete` on `Archived` for the caller, or the role read past the protection) |
| `archiveProject` | the clerk, in two calls: the first lifts the protection and queues the freeze, the second freezes the project and protects it again (or the repair queue as the module's account) | the operation (`freeze` on the project, held by the manager and `projects:admin`, and by `base:admin` through `*`, or the role read past the protection; completed; not in the form of an earlier build; no open finding); `guardFreeze` lets only the clerk freeze a project |
| `handOverProject` | the caller; on a completed project the clerk, in one order that lifts the protection first and sets it again last | the operation (write on the project, or on a completed one the role read past the protection); `settleAccess` (who may name the manager), `checkParties` |
| `removeParty` | the caller (unlinks `who`, deletes the party); on a completed project the clerk, as for `handOverProject` | the operation (on a completed project the role: the manager or `projects:admin`); `settleAccess`, `guardParty`, `checkParties` |
| `removeFolder` | the caller | the operation (`delete` on the folder); `guardFolder` |
| `moveFolder` | `projects:system`: the link of the new parent with `replace` | the operation (who manages the folder's project and the new parent's project, neither archived nor closed; no cycle, at most 200 sub-folders; into another project as hanging a folder in); `guardFolder` lets the module's account through, `checkFolders` |
| `removeStep`, `removeArea`, `repairAccess`, `retryRepair`, `settleFinding` | `projects:system` | the operation: `delete` on the step (and write on the project), `delete` on the area; for `repairAccess`, `retryRepair` and `settleFinding` `create` on `projects:RoleKind` in `projects/roles` (only `projects:admin`; for one project also `projects:admin` at its room or above) |
| `repairQueue` (schedule) | `projects:system`, as the kernel runs schedules | `guardState` and the hooks of each write; a request runs it in the caller's identity and rights |
| `projectState` | reads only (data source); the clerk reads whether an earlier version archived the project (its group `archived`) | the kernel (read on the project) |

The clerk acts in three places, each for a reason the kernel sets:

- **Placing** (`fileItem`, `moveStep`). The kernel has no check on placing into a module's rooms
  yet, and placing runs no hooks. A `place` right in "General" would let anyone who writes there put
  any item they only read into it, where every contributor then writes it; a `place` right on steps
  would let a manager put a step of one project into another project's room. So `fileItem` stays
  the rule for filing, and `moveStep` places the step before the caller relinks it (linking a part
  to a whole it does not lie with yet needs `place` there).
- **Archiving** (`archiveProject`). The manager and `projects:admin` hold `freeze` on the project and
  its state types; under the protection of a completed project `may` answers `false` to everyone,
  so the operation reads the caller's role past it, as for reopening. Then the clerk lifts the
  protection, freezes the project and protects it again, in one order (the kernel refuses a
  freeze under a protection): the hook
  `guardFreeze` refuses a freeze of a project by anyone else, the manager and administrators
  included, so there is one way to close for everyone.
- **Taking a state type off** (`resumeProject`, `reopenProject`, the hold in `cancelProject`). The
  kernel keeps no link of a type an object no longer carries (`reference.type_lost`), so `heldBy`
  or `archivedBy` goes in the same order, and unlinking it needs `write` on the state type, which
  only the module's accounts hold. The clerk does both after the operation checked the caller.
  Every order a module operation sends runs in the open order of the call, so the whole call is
  one transaction: when the caller's own `Cancelled` is refused after the clerk ended the hold,
  the hold comes back with it.
- **Completed projects** (`reopenProject`, `resumeProject`, `handOverProject`, `removeParty`,
  `closeProject` after a lift). A completed project's rooms are protected against writing by the
  kernel: every write there is refused for everyone, the module's accounts included, and `may`
  answers `false`. The right to take the type off is `delete` on `Archived` and `OnHold`, held by
  the manager and `projects:admin`; the operations read it past the protection, from the
  assignments: the caller manages the project (a holder of its seat `manager`, also through
  groups) or holds `projects:admin` at the project, without a mask. Then the clerk lifts the
  protection and takes the type off, or writes the caller's change itself between lifting the
  protection and setting it again, all in one order of the call (the kernel lifts a protection only
  for the handle that lifted it, so a later order of the caller would still meet it). `guardState`,
  and for parties `settleAccess` and `guardParty`, let the clerk pass for that reason.
  A consequence: a `-` right the tenant administrator assigns against one manager at the project
  stops that manager's plain orders, but not these clerk paths, which read the role from the
  assignments and not the rights. To keep a manager out, take them out of the project's seat
  `manager` (hand the project over) instead.
- **Reading** (`handOverProject`, `moveStep`, `fileItem`, the state operations): the catalog of
  roles, the parties, the rooms and every type of an item, where the caller may not read them in
  full.

A refusal by an operation answers like a missing object (see
[decision 0009](../decisions/0009-check-the-caller-first-then-act-as-the-module.md)).

`createProject` creates the project in the caller's identity, and the kernel decides by the
caller's right to create it in `projects` (`planner` or `admin`). The hook `settleAccess` makes the
caller its manager (a default party, [hooks.md](hooks.md#parties)). The kernel fixes the rights
of a call when it starts: the manager's seat the hook gives the caller acts only from the
caller's next call, so a party the caller wrote in the same call would be refused
(`rights.denied`, `create` on `projects:Party`). The module's account therefore writes the parties
for another manager and for members in the project room, after reading as the module's account
that the caller manages the project it created (`projects.not_permitted` otherwise); the kernel refuses the seats this makes for an invited
agent (`grant.reserved`), as for the hooks. On the end state of the order, the manager rule in `checkPlan`
refuses a project that does not name the caller or one of its groups as manager, unless the
caller holds `projects:admin` at the project, and `checkParties` checks the parties
([hooks.md](hooks.md#access)). A planner may write the same orders directly.

Changing who is named at a party's `who`, and a step's lead, grants rights through the module's
account, so write on the project or step is not enough for it. The hook `settleAccess` checks it
for every order a person, an agent or a drone starts, `addStep` and `setStepLead` check it before
they seat, but not for the module's own orders (`removeStep`, `repairAccess`). `projectManager`,
`projectMembers` and `stepLead` derive from the seats and take no link (`attribute.derived`).
A step that already has its rooms is no longer linked to another project by a plain order: the
kernel wants `place` in the new project room for it, which only the clerk holds
([hooks.md](hooks.md#who-may-assign-roles)).

**Tasks on what the module deletes.** Anyone who may create `tasks:Task` in a project room may
attach a task to a step, a dependency, an area or a party there. The kernel asks `delete` on every
type of an object it deletes, and `tasks` from 0.8 gives a task its marker `tasks:Open` and the
record `tasks:Escalation`, on which the module's accounts hold no right (a profile cannot name
them while `tasks` 0.7 is installed: the kernel refuses a right on an unknown type). So wherever
the module deletes such an object (`removeStep` for the step and its dependencies, `removeArea`
for the area and its parties, the default party of the manager), the same order first takes the
task off: the links the task holds itself unlinked (assignees, editor, parent, series, current,
what it concerns, escalation targets), a `tasks:Deadline` and `tasks:Task` detached; the account
of `tasks` takes the marker and the record off with it. Lost with the object are the task itself
and its deadline. From 0.7.0 it unlinks no link that other tasks hold to it: while the task has
subtasks, occurrences of a series or a series whose current occurrence it is, the call refuses
with `projects.task_linked` (409, `params.id`, `params.ends`) and writes nothing; take
those tasks off it in `tasks` first. The finding, which `settleFinding` takes off the project, is
the module's own task: there every end of `tasks:Task` is unlinked, and subtasks become tasks of
their own. The module does not look for a task on the seats,
groups, memberships, assignments and rooms it deletes; the project is never deleted.

**Live references protect what the module deletes** (kernel 0.13.0-beta.1 on, [decision
0024](../decisions/0024-live-references-protect-and-no-clone-yet.md)). A delete keeps the links of
what it deletes, and the kernel refuses an order at its end with `object.referenced` while a
reference from a live object outside what the order deletes points at it; references held by
frozen objects and the kernel's records of rights (memberships, assignments) do not count. The
module releases its own references in the same order before it deletes (a party's `who`, the
parties of an area, the dependencies of other steps on a removed step), and asks the kernel's
`blockers`, by the caller's rights: before `removeStep` writes (a trial delete of the step), and right after the deletes of `removeStep` and `removeArea` about the whole order
(every delete in it, with the parts, seats and records that went along): what is left of references that
protect their target (a clone's `clonedFrom`, references of other modules not marked `@weak`, such
as a document's `concerns` with `dms` before 0.7.0-alpha.22) is refused with
`projects.referenced`, naming the blockers. It unlinks nothing of other modules: those links are
data of their holders, and some of them are required. The memberships, assignments and the
default party the hooks delete are pointed at by nothing of the module; there the kernel's own
refusal stands. The kernel lists no deleted objects at a reference end, so the module reads no
deleted dependency, party or area back, though their links stay. In the order that deleted an
object, `get` answers it as it was, marked `"deleted": true` (kernel 0.13.0-beta.2 on, for a
module that names such a `minKernel`); the module takes that as gone, as it takes
`object.not_found`. Weak references (`@weak`) do not protect: the kernel ends them with their
target and `blockers` does not list them. The module's own are `heldBy`, `cancelledBy` and
`archivedBy`; `tasks` 0.8.0-alpha.8 marks a task's `concerns` and assignees weak, `dms`
0.7.0-alpha.22 a document's `concerns`, so with those versions such items no longer keep a step
or area from being removed: the kernel ends their links. `removeStep` and `removeArea` count
the tasks assigned to a seat's group that ends with a room they delete (as far as the module's account reads them, at most 200 per group, `unassignedTasksCapped` beyond; `null` when that read fails, which never stops the removal) and answer
`unassignedTasks`. The kernel 0.13.0-beta.3 image bundles `dms` 0.5.4, where a document's
`concerns` still protects.

One consequence for people. An item attached to a live project or step (`attachments`) cannot be
deleted by its owner until the project's manager takes it off the project or step (unlinks it at
`attachments`). An account named at `heldBy`, `cancelledBy` or `archivedBy` can be deleted: the
link ends, and the state type stays without it.

**Agents.** No operation asks whether the caller is a person
([decision 0023](../decisions/0023-profile-rights-instead-of-human-only-operations.md)): each asks
for a right of the caller's profiles, and whoever holds it runs the operation. An agent a person
invited holds only copies of that person's assignments: with a copy of `projects:admin` it closes
and resumes archived projects, retries repairs (`retryRepair`), takes findings off
(`settleFinding`) and counts with `repairAccess`; the manager's
profile comes from a group and is never copied. Module code acting for an invited agent creates
and ends no assignment, group, membership, seat or token and moves no room: the kernel refuses with
`grant.reserved` (404, `params.reason` `delegated`, `params.type` the kind it would have written:
`base:Assignment`, `base:Group`, `base:GroupMembership`, `token` or `base:Room`), and that call's
order goes back. From kernel 0.13.0-beta.3 on this holds for deleting a group as well, also on the caller's
handle and from `blockers`; the kernel 0.13.0-beta.1 answered that as `rights.denied` with the same
`params.reason` `delegated`. That is known behaviour, not a check of the module: whatever rights were copied
to it, such an agent does not complete or reopen a project (reopening queues the repair, which
writes seats), nor take `Archived` off by a plain order, nor create a project, add, move or
remove a step (its rooms with the seat `lead`), name a step's lead, create or remove an area (the
project's manager sits in every area room), fill or empty a role with
access, or hand a project over; `repairAccess` by it stops where it would seat, unseat, or write an
assignment or a membership. Each call is one order: an operation that runs in several calls keeps what its
earlier calls wrote. So `removeStep` by an invited agent can leave the step without its
dependencies and with its content already moved to the project's room "General" before the call that deletes
the step is refused, and `repairAccess` with a `cursor` keeps the sections it finished; a person
finishes the step with a fresh `removeStep`, and the module does not ask up front. An agent account a tenant administrator made, named in a project's role,
works like a person in that role: as manager it names parties, hands the project over, adds steps
and changes the project's state. The kernel itself keeps invited agents from granting: it never
puts a delegated account into a group, never copies the assignments the module made, and refuses
module code acting for a delegated account to create or end an assignment or membership
(`grant.reserved`). As a rule, an invited agent fails at every order whose hook or operation
creates or ends an assignment or a membership: creating a project, `addStep`, `moveStep`,
`removeStep`, naming a step's lead, creating an area or an area entry, `removeArea`, naming or unnaming someone in a role with access, `handOverProject`,
reopening, whatever profile it holds. It can file items, hold, resume
and cancel a project, add dependencies, change dates and, with a copy of `projects:admin`, archive
a completed project, within the rights copied to it. An agent account of another module gets nothing from a profile that places, removes
or grants, and no membership from this module (`grant.agent_reserved`). Decision 0020 replaces
[decision 0013](../decisions/0013-granting-operations-only-on-a-persons-request.md).

## Versions

All operations except `createProject` take an optional `expectVersions`, a map
`{"<id>": <version>}` for objects the operation writes. When one of them has changed meanwhile, the
order is refused with the kernel's `version.changed`. An entry for an object the operation does not
write is refused with `projects.bad_params`, and its `params.checked` names the objects that may be
given. Without `expectVersions` and without a lock, the last writer wins.

The removal of a step checks `expectVersions` in its first call, the call without `cursor`, for
the step and its dependencies. The first call compares every entry with the object's `_version`
before it writes anything, and refuses a mismatch with `version.changed` (409, `params.id`,
`expected`, `current`), as the kernel would. This holds also where the first call writes none of
these objects (it only moves items, or only checks). When the first call writes these objects
itself, it also hands their entries to the kernel. Every call with a `cursor` leaves
`expectVersions` out. The removal's own writes change these versions (deleting a dependency
changes the step's). The version an order gives an object is its transaction number, which the
kernel takes when the order commits, after the call has answered, so no call can hand the next one
a version to compare.

Instead, each `cursor` carries a mark of the step as the call left it: the attributes of its part
of this module's type and the targets of its own references (`stepProject`, `stepLead`,
`attachments`, its rooms), but not its dependencies, which the removal itself deletes. The order in
which the kernel lists the targets does not count, and an end of more than 100 targets is read in
full. Every call with a `cursor` compares the mark with the step before it writes, and refuses a
mismatch with `version.changed` (409): someone renamed the step, moved its dates, changed its
status, progress or lead. Read the step again, decide anew, and start again without `cursor`. The
removal's own writes leave the mark as it is. The mark guards against changes between calls; it is
no check of rights. A mark of the caller's own making makes the call refuse, or matches the step as
the caller could read it anyway.

The refusal has the kernel's shape. `params.id`, `expected` and `current` are always strings.
`params.objects` holds one entry for the object. Where a version of `expectVersions` differs, the
entry is `{id, expected, current, object}` with the two versions as numbers, as the kernel gives
them. Where the mark differs, it is `{id, expected, current, version, object}`: `expected` and
`current` are the two marks (strings, not versions, unlike the kernel's numbers) and `version`
the object's `_version`. `object` is the object as the caller reads it, `null` where the caller
does not read it.

Within a call, the order that deletes the step expects it at the `_version` the call read at its
start. The kernel compares an expected version only where the order writes the object, against its
last committed version, so a change between the call's checks and that order is refused with
`version.changed`, and nothing is written; after that refusal, call again with the same cursor,
and the call compares the mark. The other orders carry no expected version of the step: a change
before them is met by the mark of the next call. Each call sends at most one order of its own, so
no order expects a version that an earlier order of the same call wrote.

Changes to other objects are not in the mark: an item placed into a room is met by reading the
rooms again ([the removals' cursor](#the-removals-cursor)), a protecting reference made
meanwhile by asking `blockers` again right after the deletes. `repairAccess` takes no `expectVersions`.

## Overview

| Operation | Parameters | Needs | Does | Returns |
|---|---|---|---|---|
| `cloneProject` | `project`; optional `name` (missing: the project's name), `expectVersions` (the project) | the project's manager or `projects:admin` at it (also on an archived or closed project) | copies the project as a new, active project in `projects`, see [below](#cloneproject) | `project` (the copy), `from`, `room` |
| `createProject` | `name`; optional `projectManager` (an ID; missing: the caller), `projectMembers` (an ID or a list of at most 10), `leadMayHandOver` (a boolean) | the right to create a project in `projects`; the caller or one of its groups as manager, or `projects:admin` | creates the project in `projects`; in the same order the hook `settleAccess` creates its rooms and seats its parties, moves the project into its project room and makes the caller its manager; a different manager and the members become parties (roles `projects:manager`, `projects:member`) in the project room | `project`, `room` (always given: read as the module's account) |
| `addStep` | `project`, `name`, `start`, `finish`; optional `status` (default `planned`), `milestone`, `stepLead` (an account or group) | write on the project; for `stepLead` the right to assign roles ([hooks.md](hooks.md#who-may-assign-roles)) | creates the step in the project room and links it to the project; in the same order `settleAccess` creates its step room and read room; then the module's account seats `stepLead` in `lead` | `step`, `room` |
| `setStepLead` | `step`, `lead` (an account or group; `null` or missing: nobody) | the right to assign roles at the step's project ([hooks.md](hooks.md#who-may-assign-roles)); | refused at a completed project (`projects.completed`) and at an archived one (`projects.frozen`); the module's account seats `lead` in the step room's seat `lead` and unseats the others, and brings `participants` of the project room and `informed` of the step's read room in step, see [below](#setsteplead) | `step`, `lead` |
| `addDependency` | `predecessor`, `successor`; optional `kind` (default `finish_start`), `lag` (default 0) | write on the successor's project | checks same project, duplicates, cycles and dates, then creates the dependency in the project room | `dependency` |
| `moveStep` | `step`, `project` (the project it moves to) | write on both projects; neither completed (`projects.completed`, 409) nor archived (`projects.frozen`) | moves the step with its step room and read room to the other project, see [below](#movestep) | `step`, `project`, `room` |
| `removeStep` | `id`; optional `cursor` | `delete` on the step and write on the project (the manager, `projects:admin`) | refuses on a completed project (`projects.completed`, 409, for everyone: the protection stops it), on an archived one (`projects.frozen`), on a cancelled one (`projects.state_conflict`: a cancelled project keeps its plan, as `guardPlan` keeps steps and dependencies from being linked there; the data of a step, its dates and status, stay open to whoever writes it) and while live references from outside point at the step (`projects.referenced`); otherwise, in sections, keeps what lies only in the step's rooms, deletes its dependencies, then the step and both its rooms (which ends the seat `lead`), see [below](#removestep) | `done`, `cursor`, `deletedRoom`, `moved`, `removedDependencies`; in the last call `unassignedTasks` |
| `fileItem` | `item` (a document or task), `target` (a project or step); optional `folder` (the project folder or a folder of the target's project), `area` (an area of that project) | write on the target; write on the item, or for a frozen item read; with `folder` write on the folder; with `area` the project's manager or `write` on projects of an administrator | attaches the item, files it into the folder, and places it in the area's room, the folder's default area, or else the project's room "General" or the step room, see [below](#fileitem) | `linked`, `placed`, `filed` (with `folder`), and `room` or `reason` |
| `holdProject` | `project`; optional `reason` | the project's seat `manager` (also through groups) or `projects:admin` (`guardState`) | attaches `OnHold` as the caller; refused for a cancelled or completed project, see [below](#project-state) | `project`, `states`, `changed` |
| `resumeProject` | `project` | as `holdProject`, also while the project is completed (then checked by the operation) | takes `OnHold` off; on a completed project it reopens it as well (the protection lifted, `Archived` off, the project queued for repair) | `project`, `states`, `changed`; `reopened` on a completed project |
| `cancelProject` | `project`; optional `reason` | as `holdProject` | attaches `Cancelled` and ends a hold; refused for a completed project | `project`, `states`, `changed` |
| `closeProject` ("Complete") | `project`; optional `reason` | as `holdProject` | attaches `Archived`; `settleAccess` protects the project room and the area rooms against writing in the same order; a project whose protection was lifted is protected again | `project`, `states`, `changed` |
| `reopenProject` | `project` | as `holdProject` (`delete` on `Archived`), checked by the operation | lifts the protection and takes `Archived` off, see [below](#reopenproject) | `project`, `states`, `changed`, `reopened` |
| `archiveProject` ("Archive") | `project`; optional `expectVersions` (the project) | `freeze` on the project (the manager, `projects:admin`), checked by the operation; the project completed | freezes the project for good with its parts, in two calls (the first lifts the protection and answers `pending: true`), see [below](#archiveproject) | `project`, `states`, `changed`, `closed`, `pending` |
| `handOverProject` | `project`, `to` (an account or group the caller reads); optional `expectVersions` (the project) | write on the project; `settleAccess` checks who may name the manager (whoever the manager party names, also through groups, or `projects:admin`). On a completed project the role is read past the protection, and the clerk writes the change in one order that lifts the protection first and sets it again last | the manager party names `to` instead (in the caller's own order: `to` linked at `who` with `replace: true`, which ends the earlier `who` in the same step; created where the project has none); the party's default mark ends. Refused with `projects.party_needs_account` for anything but an account or group, and with `seat.holder_invalid` (400, `params.reason` `deactivated`) for a deactivated account other than the current manager, which would get no seat (the hook `checkParties` refuses a direct relink of `who` the same way). The earlier manager's seats go with it, never refused for their number: in a project of 68 areas or more (3 + one per area, at most 70 unseats in one change), and in fewer where the call runs short of time (its seats end within 3.5 s of the hook's start, some 30 area unseats at 40 areas, 15 to 20 at 110), the rest of the earlier manager's area seats go with the repair queue, which takes such a project first, unseats before seats, one run a minute of up to about 28 unseats or 60 to 70 seats; on a host of two cores already at 50 areas (`pending: true`). The next manager gets the project's rooms at once; once the earlier manager's settle left seats to the queue, the next manager's area seats all go with the queue as well, whose next runs seat them | `project`, `manager`, `party`; `pending: true` where the project's seats are open in the repair queue after the order |
| `removeParty` | `party`; optional `expectVersions` (the party) | the rights of a plain order (`delete` on the party and the right to assign roles for a party that names someone in a role with access, `settleAccess`); on a completed project the project's manager or `projects:admin`, read past the protection | unlinks the party's `who` and deletes it in one order as the caller; on a completed project as the clerk, in one order between lifting and setting the protection; refused on a closed project (`projects.frozen`) | `party`, `project` |
| `removeArea` | `id`; optional `moveContent` (boolean), `cancel` (boolean), `expectVersions` (the area) | `delete` on the area (the manager, `projects:admin`); where the area is someone's only access (a filled party named for it, or a filled party of a role without access in the project that an entry opens the area to) also the right to assign roles at the project (the seat `manager` or `projects:admin`; `projects.not_permitted` with `params.art: "assignRoles"`): removing the area takes those people out; not while the project is archived | refuses an area with content in its room (folders that name it as their default area are no content: their link ends with the area; a folder that lies there of its own is content) (`projects.area_not_empty`); with `moveContent` what lies only in the area moves to the project's room "General" in the same order, where more roles may see it, and what lies elsewhere too only leaves the area. **Mind entries with access `none`:** a role that such an entry closed the area to reads "General" through its access in the project, so it sees everything `moveContent` moves there, content the area kept from it until then; move such content elsewhere first (or file it into another area), then remove the area. Then, in one order, the area's parties are emptied and deleted, the area (with its entries) and its room deleted, which ends the room's seats; refused with `projects.referenced` (the order goes back) while a live reference from outside that protects its target points at what it deletes, as the kernel's `blockers` names it right after the deletes (from `tasks` 0.8.0-alpha.8 and `dms` 0.7.0-alpha.22 on an item's `concerns` and a task's assignees are weak and do not count; with `dms` 0.5.4, as the kernel's image bundles it, a document's `concerns` still does); tasks assigned to a seat's group of the area lose that assignee and are counted. A group other than a seat's lying in the area's room is refused, also with `moveContent` (the kernel keeps a group in its room). The delete must fit into one call, estimated at 4 800 statements, about 4.5 s at most also on a host of two cores (the last call of a removal in parts measured 3.9 to 4.5 s there, its parts 2.7 to 4.15 s; 950, 2 per party of the project, 32 per seat of the area room, 90 per item moved or leaving and per folder losing the area, 400 per party named for the area; [hooks.md](hooks.md#areas)): an area for up to 113 parties fits, with or without a write entry (each person holds one seat of the room; in earlier 0.8.0 pre-release builds an entry for write gave each a second, and 58 fitted), in a project of 11 parties one with 38 items to move or 8 parties named for it. **A larger area goes in parts:** where only its seats are too many, the call marks the area `removing` and unseats as many holders of its room as must go first, at most 60 per call and as many as end within 3.5 s of the call's start (editors first; at least one; some 30 to 40, depending on the host and its load), answers `done: false`, and from then on the hooks seat nobody new there and nothing links into the area (`projects.area_removing`); call again until `done: true` (131 people: 20 seats to take off, two calls; 200 people: 94, three or four calls). `expectVersions` belongs to the call that marks the area: the mark changes its version, so leave it out on the calls after (or give the new version). A part asks the same rights as the removal in one call: `delete` on the area, and the right to assign roles only where the area is someone's only access (as above); so a small area removed in one call and a large one removed in parts need the same of the caller (in earlier 0.8.0 pre-release builds every part needed the right to assign roles, while one call did not). Before the first part writes anything, what would stop the last call is refused: a task on the area that other tasks link to (`projects.task_linked`), and a live reference that protects the area (`projects.referenced`; the kernel deletes the area with its entries on trial, about what deleting them takes, well below one part; the room is not tried, as its trial would end every seat of the room, as costly as the removal the parts avoid, so a reference at the room or its groups still stops the last call). The parties of the project named for the area are passed over there (the last call deletes them); a party of another project at the area stops the part. Each part writes the mark again and expects the area's version as it read it before the seats (with the caller's `expectVersions`, where given). A part the kernel refuses because a holder left the room meanwhile, or because the area changed since the call read it (a `cancel` meanwhile), answers `projects.seats_changed`: nothing was written, call again. **The way back:** `cancel: true` (the same rights as the parts) clears the mark and gives the seats back, as many as one order seats (132) and as end within 3.5 s of the call's start; the rest go with the repair queue, which the same order puts the project into (`NeedsRepair`, reason "seats left for the queue"; a project in the queue already goes back to its core for the seats and then on where it stood; the call holds the project before it reads it, so it waits for a run of the queue meanwhile, or after 5 s is refused with `order.retry`, call again), in parts, one a minute, or at once with another call with `cancel: true`. Until they are back, a change of the area's entries leaves the seats past one change's budget to the queue as well, and is refused with `projects.too_large` only where it unseats more than about 70 people. Where content or parties named for the area are too many even without seats, it is refused with `projects.too_large` before anything is written: move the content out and unname them first | `area`, `project`, `done`; with `done: true` also `moved`, `unassignedTasks`, `unassignedTasksCapped` when capped; with `done: false` `unseated` (this call) and `seats` (what the room still seats); with `cancel` instead `area`, `project`, `cancelled` (whether the mark was taken back), `seated` (seats changed now), `pending` (left for the repair queue) |
| `removeFolder` | `id` (a `projects:Folder`) | `delete` on the folder (the manager, `projects:admin`) | deletes the folder in the caller's identity; its sub-folders go with it as parts, the items it files stay where they lie. A project folder is not removed (`projects.wrong_type`; `guardFolder` refuses its delete); a folder with more than 150 sub-folders at all levels neither (`projects.too_large`, `params.max` 150: remove some of them first; a sub-folder deleted takes about 69 statements and 0.04 s, so fewer than a move takes along) | `folder`, `project` |
| `moveFolder` | `folder` (a `projects:Folder`), `parent` (the project folder or a folder of a project); optional `expectVersions` (the folder, the new parent) | the caller manages the folder's project and the new parent's project (the seat `manager`, also through groups, or `projects:admin`); neither archived nor closed | moves the folder with its sub-folders below `parent`, within its project or into another one, see [below](#movefolder) | `folder`, `parent`, `project` (the new parent's), `moved` |
| `projectState` | `project` | read on the project | data source: computes `progress()` and `state()`, see [below](#projectstate) | `project`, `progress`, `state`, `states`, `needsRepair` |
| `repairAccess` | optional `project`, `cursor`, `count` | `create` on `projects:RoleKind` in `projects/roles`, which of the profiles of people only `projects:admin` holds (without a mask); with `project` also read on it, and there `projects:admin` without a mask at the project's room or above suffices | reconciles a project's rooms, seats and placements in full, in sections, or only counts; without `project` counts across the tenant, see [below](#repairaccess) | `done`, `cursor`, `created`, `ended`, `moved`, `strandedItems`, `orphanRooms`, `failed`, `failedItems`; without `project` also `withoutSeats`, `items` |
| `retryRepair` | `project` | as `repairAccess` with `project` | puts a project the repair queue gave up on back into it: `failures`, `attemptAt` and `lastError` of `NeedsRepair` cleared, the position kept; the point `repair` of its finding stays until the repair is done; a project with `NeedsRepair` whose room is protected against writing by someone else is refused with `room.protected` (403) | `project`, `queued` (`false` without `NeedsRepair`) |
| `settleFinding` | `project` | as `retryRepair` | takes the project's finding (its `tasks:Task` part made by the module, role `projects:admin`) off as `projects:system`, with all its points, also from an archived project, whatever its subject or description say now (the role makes it the finding); a task part with another role stays; with a repair still open it clears `findingState` too; `tasks` lets nobody close a task with a role (`tasks.status_reserved`); a finding at a project whose room is protected against writing by someone else is refused with `room.protected` (403); a project without a finding answers `removed: false` and nothing is written, protected or not | `project`, `removed`, `points` (the keys the description still names), `needsRepair` |
| `repairQueue` | none | the schedule runs it every minute as `projects:system`; refused (`projects.not_permitted`) for an account that may not create rooms in `projects` | one project carrying `NeedsRepair` per run: marks an attempt, converts and reconciles it, counts a failed attempt, or writes the finding of a project it gave up on; a project whose seats are open (filter `repairSeats`) goes before the rest of the queue, and its seats go in parts bounded by the run's time (2.3 s from the run's hold, about 20 to 28 unseats a run depending on the host: 20 to 22 on a host of two cores, 25 to 26 on a faster one; up to about 60 to 70 seats, read on from the first area with seats open, `seatsFrom`); the unseats a change leaves go in a sweep over every area within a few runs ahead of any seat (`unseatsFrom`, `unseatsLeft`); after 3 sections in a row (`turns`) such a project gives way to any other project that waits, the projects with seats open taking turns in rounds and the rest getting one run a round, see [hooks.md](hooks.md#deletes-and-the-upgrade) | `project`, `phase`, and `position`, `failures`, `lastError` where they apply; `yielded: true` where a project in progress gave way to another |

All of these are **built**. `createProject` names at most 10 members in its own order, so that the
order stays small; further members are added as parties afterwards (`projects.bad_params`
otherwise); the caller must read every account or group it names (`projects.bad_params`
otherwise). Apart from `handOverProject` there is no operation for parties: the manager and
administrators of projects create, change and delete them directly
([types.md](types.md#parties-and-roles)). Areas and their entries are created the same way;
only their deletion goes through `removeArea` ([types.md](types.md#areas)). Folders too are
created, moved within the rooms they lie in, renamed and deleted directly by the manager and
administrators of projects ([types.md](types.md#folders)); `removeFolder` is a comfort. A folder
that would follow its new parent into rooms it does not lie in yet moves with `moveFolder`
only. The
project folder is created by the module with the project.

Not built yet: an upload operation for folders (the kernel declares `upload` in `folderTypes` but
does not call it yet).

`settleAccess`, `settleAttachments`, `checkPlan`, `guardPlan`, `guardState`,
`guardDelete`, `guardArea`, `guardFolder` and `upgradeAccess` are declared as operations too, because hooks call them. They are hook-only:
a direct call is refused. See [hooks.md](hooks.md).

## `moveStep`

Moves a step to another project. Neither project may be completed (`projects.completed`, 409,
for everyone: reopen it first) or archived (`projects.frozen`), and
the step must have no dependency (`projects.schedule_violated` with `rule: "project"`); remove its
dependencies first. In one order, the clerk places the step in the new project room (a step is a
part of its project, and linking a part to a whole it does not lie with yet needs `place` there,
which no profile hands out), and the caller links `stepProject` to the new project with
`"replace": true` in its own identity: the kernel ends the link to the old project in the same
step, running its unlink hooks first. `guardPlan` checks both, as an unlink and a link. The hook `settleAccess` then ends
the step's own placement in the old project room (otherwise the old project's manager would still
write it), hangs the step room and the read room below the new project's rooms, with everything
that lies in them, and moves the step's lead from the old project's seat `participants` to the
new one's (where it leads no other step there). Moving a step to the project it belongs to changes nothing.

Carrying the lead along is a role assignment in the new project: the lead comes to sit on its seat
`participants` and keeps the step's rooms, which now hang below the new project's. Write on the
project is not enough for that, since a profile given directly at the project room brings write
without the right to assign roles. So a step that has a lead (or holders on its read room) moves only
for a caller who may name a step's lead in the new project: whoever a manager party of that
project names, a member of it, an administrator of projects or the module's account
(`projects.not_permitted`, `params.art: "assignRoles"`). The step's own lead does not count here,
even where the new project lets a lead hand over. `moveStep` checks this before it writes
anything, and `settleAccess` checks it again after a direct relink of `stepProject`. A step
without a lead moves with write on both projects.

Relinking `stepProject` directly, without `moveStep` (a link with `replace`, or an unlink and
then a link; a plain link beside the old project is refused by the kernel with
`cardinality.violated`), needs write on both projects (`guardPlan`) and is refused for a step
that has its rooms while either project is completed (`projects.completed`, `guardPlan`, also for
an administrator of projects); the kernel refuses it without `place` in the new project room, which only the clerk
holds.

## `moveFolder`

Moves a folder of a project (`projects:Folder`) with its sub-folders below a new parent: the
project folder or another folder of the same project or of another one. A folder follows its
parent into its rooms (the project room, the room of the default area of a folder above it), and
linking it to a parent in rooms it does not lie in yet needs `place` on `projects:Folder` there,
which no profile of people holds: a `place` right would let whoever holds it put any folder or
dependency they read into the rooms of their projects, past every hook. So the operation checks
the caller first and then links `base:Folder.parent` to the new parent with `"replace": true` as
`projects:system`; `guardFolder` lets the module's account through, and `checkFolders` sees the
folder below a parent at the end of the order.

The checks, as the caller: it reads the folder and the new parent; the folder is a
`projects:Folder` (`projects.wrong_type`: the project folder does not move), the new parent the
project folder or a folder of a project (`projects.wrong_type`; `projects.folder_moves` for one
in no project); the caller manages the folder's project and the new parent's project, as
`guardFolder` asks for a move (`projects.not_permitted`, `params.art: "move"`); neither project is
completed (`projects.completed`, 409) or archived (`projects.frozen`, before the kernel would refuse
the frozen folders with `object.frozen`); the folder does not come below itself or one of its
sub-folders (`projects.folder_cycle`, 409) and brings at most 200 sub-folders at all levels along
(`projects.too_many_folders`, 409, `params.max` 200, as `guardFolder` bounds a move; 200 took
about 4 s and 8 000 statements). Into another
project it is judged as a folder hung in: it lies of its own only in rooms its new parent lies in
(`projects.folder_room`), only `projects:Folder`s hang below it (`projects.folder_plain`), and
neither it nor a folder below it names a default area of the old project
(`projects.area_foreign`: unlink it first); the sub-folders are counted once, in that walk, and a
sub-folder the module's account does not read, or one deleted in the same order, counts against
the 200 as well (as within the project), without anything below it being looked at. A folder that
hangs below `parent` already answers `moved: false` and writes nothing; the state of both projects
is checked before that, so in an archived project the call answers `projects.frozen` (in a completed
one `projects.completed`) even where nothing would change.
`expectVersions` may name the folder and the new parent. A folder in no project (made of its own
in a room, never hung in) is not hung in by the operation: create folders where they belong.

What hangs at a folder as its part moves with it. A folder that carries a task (`tasks:Task`
attached to it) keeps its subtasks, which are parts of that task: moved into another project,
they follow the folder into the new project's rooms. That is intended: the caller manages both
projects, and the subtasks belong to the folder's task wherever it lies.

A move within the rooms the folder lies in already, below another folder of the project room,
stays a plain link of the new parent with `replace` by the manager or an administrator of
projects ([hooks.md](hooks.md#folders)); where it would reach a room the folder does not lie in,
the kernel refuses it (`rights.denied`, `art: "place"`). A dependency follows its successor in the
same way: its successor is changed by deleting it and adding a new one (`addDependency`).

## Sections and the write budget

`removeStep`, `repairAccess`, the schedule `repairQueue` and the upgrade hook `upgradeAccess` split their
work into pieces and stop before a call would go past a budget of 50 writes (a starting value until
it is measured on a kernel); the removals also start no further unit once 150 reads are spent. The
budgets are the module's own: the kernel counts no writes, but gives each order (a run of a
schedule is one), and each section of a lifecycle hook, at most 10 s, 1 000 000 filter events and a call depth of 16, and an upgrade at
most 10 000 sections. The module's budgets are meant to keep each call well within the 10 s. A call
answers `done: false` when work is left; the caller calls again
with the same parameters and the `cursor` of the answer until `done` is `true`. Every call makes
progress: in the removals the first piece of work of a call is always done, however large; in
`repairAccess` and `repairQueue` the first write of a call always goes through, and a piece cut
short after it runs again in the next call and finds what is done. Every state between two calls
is a valid one: a step with fewer dependencies, a project with part of its access repaired.

The removal of a step estimates what a write sets off besides itself, since the kernel ends it with what is
deleted: deleting a step counts 10 (the step, its two rooms with the seat `lead` and the placements that
end with them) and 3 for each holder of the seat `lead`; each dependency 3 (from 0.7.1: the kernel's work for deleting one is several times that of a placement, so a call deletes at most 16); each placement or room moved 1; each placement that ends with a deleted room, of an item that also lies elsewhere, 1.

`repairAccess` and `repairQueue` count each operation of their orders as a write, each read as a
tenth of a write, and each piece of work they look at as a fifth of a write, so a project or step
that needs nothing costs little and a section still ends in time. Their pieces are small: a
project's own part (rooms and placements); each item at its `attachments`; each step's own part;
each item at the step's `attachments`; a page of 20 objects or child rooms when counting. The
seats of a project and its steps are brought in step outside the budget, as the hooks do.

The removal of a step reads in units as well: each unit of checking or moving looks at one page of
40 objects (of a reference end, or of a room). A unit starts only while reads are left, and the
first unit of a call always runs.

What still grows with the data, and may meet the kernel's time limit for one order:

- the pieces that cannot be split: the last call of `removeStep` deletes the step rooms with the
  seat `lead`, and `repairAccess` brings all seats of a project in step at once, outside its
  budget, reading the project's parties;
- the seat writes outside any budget: a change of a project's areas or of the access of their entries
  (the seats of every area room), and `repairAccess` (every seat of the project's rooms). Their
  cost grows with the number of rooms (steps, areas) and of seat holders; the runtime checks
  measure it ([runtime-checks.md](runtime-checks.md)) and give the sizes known to stay within the
  kernel's time limit;
- the list of a project's steps or attachments, which `repairAccess` reads once
  per call (one read for up to 500 IDs).

Adding a step does not grow with the project: `settleProject` asks the named filters
`withOpenSteps` and `withDoneSteps` for the one project instead of reading its steps, the lead
of a new step takes its seats one by one, and the cycle check of a new dependency searches from both ends at once,
so that appending to a long chain looks at the new step only.

### The removals' cursor

The `cursor` of `removeStep` carries the mark of the step (16
hexadecimal digits in lower case, see [Versions](#versions)) and the phase, `<mark>:<phase>`.
Pass it unchanged:

| `<phase>` | Phase |
|---|---|
| none (no `cursor`) | the first call: the checks begin |
| `check:<step>:<stage>:<position>` | the checks go on at the step, a stage (`0` its `documents`, `1` its `relatedTasks`) and a place in it; nothing has been written |
| `move:<room>:<position>` | what lies only in the step room (`0`) or its read room (`1`) is moved out |
| `continue` | deleting |

A cursor of another form, also one without the mark, is refused with `projects.bad_params`.
`removeStep` takes `move:` and `continue` as they come. Every cursor is refused with
`version.changed` when the mark no longer matches.

The checks write nothing: if one finds something, the call that finds it refuses with what it
found so far, and `params.complete` tells whether every page was checked (`false`: there may be
more; `params.total` then counts only what was found). Only once the checks passed does the
removal write: `removeStep` starts moving.

The cursor is no proof that the checks ran. Before a room is deleted, the call that deletes it
reads the room again (one listing of up to 500 objects, and its child rooms). It refuses with
`projects.rooms_not_empty` (`params.items`, `total`, `complete`, `room`) when something that is not
part of the plan or of access lies only in rooms the removal deletes, or when a child room would
stay behind.

What lies in the room and elsewhere as well only loses its placement here, and each such
placement counts as a write, since the kernel ends it with the room. When the rooms of a step
cannot be deleted within the write budget of a call together with what ends with
them, or a room holds more than one listing (500 objects), the rooms are not deleted yet. The
calls first end those placements themselves (as deleting the room would), as many as the write
budget allows per call, and delete the rooms once the rest fits; a call that has already done
something leaves this to the next call. Until then an item attached to the step or project may be
linked at `attachments` without its placement in the read room: the people of the step no longer
read it there, though the step is about to go anyway. Only when nothing can
be taken out of a room of more than one listing does it refuse with `complete: false`. Placements
that are not the item's own (by a placement rule or through a whole) cannot be ended first; they
still end with the room, and that one order may then go past the write budget. Reading a room again stops at the read budget of a call that has already
done something; the next call reads it first.

What the same call moves out, or deletes with the room, counts as gone. So nothing is deleted that
no check has seen, whatever the cursor says and whatever came into a room after the checks. A call
that refuses writes nothing. A protecting reference that comes to point at the step after the check, or a
`removeStep` cursor that skips the check, meets the same question once more: each call that
deletes asks the kernel's `blockers` right after its deletes, for what it deletes, and refuses with
`projects.referenced`; its order goes back. Without that the kernel would refuse the order at its
end (`object.referenced`). Other things the kernel refuses meanwhile (a lock) fail the call without
writing as well.

The kernel lists at most 500 child rooms of a room (`roomsMore` beyond) and offers no further page
of them. `removeStep` lists the child rooms of its rooms 500 at a time and moves as many as the
budget allows per call. When none of those listed can be moved, it refuses with
`projects.rooms_not_empty` (`complete: false`) instead of reading the same listing again.

`removeStep` refuses with `projects.out_of_reach` (409) before its first write when a room it would
delete hangs outside the module room `projects`, where the module's account cannot delete it. It
checks this at the start of every call, before the call writes.

## `setStepLead`

Sets who leads a step: `lead` names an account or a group, `null` or a missing `lead` leaves the
step without a lead. The step's lead is the seat `lead` of its step room, which the module alone
fills; the kernel derives `stepLead` from it, and a link at `stepLead` is refused
(`attribute.derived`). The caller reads the step and may assign roles at its project
([hooks.md](hooks.md#who-may-assign-roles)): the manager, a member, an administrator of projects, or the
current lead where the project has `leadMayHandOver`, in one call (no order of link and unlink to
keep). In every case the caller must also write the step (`write@projects:Step`), as linking
`stepLead` asked before 0.8.0-alpha.2: a member who only reads the plan names no lead. While no
manager party of the project names anyone, where anyone may assign roles, the caller must write the
project as well. Otherwise the call is refused with `projects.not_permitted`. A completed project
refuses it with `projects.completed`: its protection stops everyone. A closed project refuses
with `projects.frozen`. A caller who reads the step but not its project learns neither the
project's ID nor whether it is closed: every such refusal is `projects.not_permitted` with
`params.id` the step (0.8.0-alpha.3). A project or step another order holds a lock on refuses the change with the
kernel's `lock.held`, since the seat changes the derived `stepLead`.

The module's account seats the new lead and unseats the others; in the same call the lead takes
`informed` of the step's read room and `participants` of the project room, and a former lead who
leads no other step of the project leaves `participants`. Anything but an account or group is
refused with `projects.party_needs_account`. The seat names the operation, so the browser frame
calls it for the seat as well, with `{room, seat, holder, change}` and `change` `seat` or
`unseat`. `seat` needs a `holder` (the operation picks nobody itself; without one, or with another
`change`, it refuses with `projects.bad_params`); an `unseat` of a `holder` who does not lead the
step changes nothing, checks nothing and answers the current lead. Answers `{step, lead}`.

## `removeStep`

On a closed project (and so on a step of one, frozen with it) every call refuses with
`projects.frozen` before it reads further or writes anything, the first call and every call with
`cursor` alike: placing and moving are open at frozen objects, so without that check the removal
would move content out of the step's rooms and only its deletion would meet `object.frozen`. A
completed project that is not archived refuses it with `projects.completed` (409), for everyone:
reopen it first.

Refuses with `projects.referenced` (409) while live references from outside that protect their
target point at the step: a clone at `clonedFrom`, references of other modules not marked `@weak`
(from `tasks` 0.8.0-alpha.8 and `dms` 0.7.0-alpha.22 on an item's `concerns` and a task's assignees are weak and do not count; with `dms` 0.5.4, as the kernel's image bundles it, a document's `concerns` still does). From
kernel 0.13.0-beta.1 on, deleting keeps an object's links, and a live reference protects its
target: the kernel would refuse the order at its end with `object.referenced`. The first call asks
the kernel's `blockers` (a trial delete of the step, by the caller's rights) before anything is
written; `params.blockers` lists them as the kernel does (`{object, type, field, target}`, at most
100, only what the caller reads), `params.total`, `params.more_hidden` (others the caller does not
read). The dependencies of other steps on this one do not count: the removal deletes them. Frozen
items no longer hinder: references held by frozen objects do not count. Release the references
the blockers name, delete their holders, or set the step to `cancelled` instead. Items attached through the
step's `attachments` do not hinder either: that link lies on the step's side. A cursor `check:…` of
an earlier build starts the check again. Each later call that deletes asks once more right after
its deletes, about the whole order (its rooms and dependencies and what went along with them, the seat `lead`
with its group included). Tasks assigned to the group of the
seat `lead` lose that assignee when it ends (a weak reference from `tasks` 0.8.0-alpha.8 on); the last call
counts them first and answers `unassignedTasks` (at most 200 per group, `unassignedTasksCapped` beyond; `null` when that read fails, which never stops the removal).

Then, as the module's account, in sections (`cursor` `move:…`, then `continue`):

1. What lies only in the step room is placed in the project's room "General" (the project room for a project without it); rooms below the step room move
   there as well.
2. What lies only in the step's read room is placed directly in `projects/attached`, where no
   profile of this module except its account reaches it; rooms below it move there as well. Nobody gains read access by
   the removal ([decision 0011](../decisions/0011-strays-from-a-deleted-steps-read-room-go-to-projects-attached.md)).
   Items that also lie elsewhere only lose their placement in the deleted rooms. Seats are not
   moved; they end with the rooms.
3. The step's dependencies are deleted, on both sides: those whose predecessor it is and those
   whose successor it is.
4. In the last call, the step, its read room and its step room are deleted, which ends the seat
   `lead`; then the former lead leaves the project's seat `participants` where it leads no other
   step there. Just before, the call reads both rooms again
   ([the removals' cursor](#the-removals-cursor)).

The answer counts this call: `moved` the items and rooms of steps 1 and 2 and the placements it
ended in the step's rooms ahead of their deletion, `removedDependencies` the dependencies deleted.
`deletedRoom` names the step room in the last call and is `null` before.
While `done` is `false`, pass `cursor` in the next call, which leaves `expectVersions` out
([the removals' cursor](#the-removals-cursor)). A call with `cursor` refuses with `version.changed`
and writes nothing when the step itself changed since the previous call (its name, dates, status,
progress, lead, …; [Versions](#versions)). A small step is removed in one call.

## `repairAccess`

For administrators of projects: the operation asks the caller for `create` on `projects:RoleKind`
in the module room `projects/roles`, the right to keep the tenant's roles, which of the profiles
of people only `projects:admin` holds (without a mask; an invited agent through a copy of its
person's assignment). It lies outside every project room, and it is asked the same way with a
project and without one. On a completed project the call lifts the protection the module set and
sets it again at its end, in the same order. With `project` the caller
must also read the project, and an administrator of that project alone (`projects:admin` without
a mask at the project's room or a room above it) passes as well. An invited agent counts (`count: true`); a call that would create or
end an assignment or a membership stops with the kernel's `grant.reserved`, and nothing of that
call is written.
The module's hooks write only the difference a single change asks for, so drift does not heal by
itself: a seat left by its holder, a room hung elsewhere, a room without its kind.
`repairAccess` finds and repairs it.

With `project`, it brings the project to the state the hooks would have built, creating what is
missing and ending what is too much:

- the project room directly below `projects` (one an earlier version hung below
  `projects/archive` stays there while the project stays completed) and the read
  room directly below `projects/attached`, created if missing, hung back if elsewhere; the project
  lying of its own in its project room only;
- every room of the project and its steps, and every room it or its steps and dependencies lie in of
  their own, within the module room `projects` (see below);
- the seats of the project room, "General", the read room and every area room, with exactly the
  holders the parties name ([types.md](types.md#room-kinds-and-seats)); a group `archived` an
  earlier version left ends (converting an archived project: the protection is set instead);
- a room of the project without a kind that the module's account made (a build before
  0.8.0-alpha.2) gets its kind (kernel feature `room-kind-later`, counted in `kindsGiven`);
- (0.6.0) the project's room "General" below the project room, created if missing, and every
  area room of the project. These writes run outside the write budget of
  the call, and the counting mode (`count`) reports no difference at area rooms: it neither
  counts them nor repairs them;
- every item at the project's `attachments` that is a document or task with a placement of the
  module's own in the read room (the read check of whoever attached it is not made again: every link
  at `attachments` passed it when it was made, see [hooks.md](hooks.md#settleattachments));
- then each step by ID: the step and its dependencies lying of their own in the project room only,
  its step room and read room below the project's rooms, the seat `informed` of its read room and its
  lead in `participants`, and its `attachments` in its read room.

It works in sections: while `done` is `false`, call again with the `cursor` the answer gives. The
cursor is opaque; pass it as it comes. A cursor that leads to a step of another project, and a
cursor of the first build (such as `p`), are refused with `projects.bad_params`; start again
without one. `done: false` with `cursor: null` means the budget stopped
the project's own part before it ended: call again without `cursor`, and that part starts again.
Each part finds what exists, so repeating it does no harm. `count: true` writes nothing and counts
what a full run would create, end and move, in sections the same way; add up the answers. It
counts no seats: the seats are settled only when writing, outside the budget. After a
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

The counts, for this call: `created` rooms created, `ended` what ended, `moved` placements and
rooms set right; seats are brought in step without being counted. A room of the module that lacks
its kind (made by an earlier build) has no seats; the repair does not give it one (only the
kernel's lifecycle hooks may), so such a project stays without access until it is converted. A
project whose project room, read room or "General" has no kind, or another one, is left out before
anything of it is written, with `projects.room_without_kind` in `failedItems`, and the run goes on.
The seats are written outside the budget of the call, all at once per project; their cost grows
with the project's rooms and seat holders (see
[Sections and the write budget](#sections-and-the-write-budget)). After
the steps, the last calls also count
`strandedItems`, items lying only in the project's read rooms that neither the project nor one of
its steps links any more, and `orphanRooms`, rooms below the project room or read room that belong
to no project or step (step rooms of steps deleted in 0.4.0, or rooms moved there by `removeStep`);
of each of the two rooms the first 500 child rooms are looked at, as many as the kernel lists.

On a closed project the reconciliation changes no seat and leaves the group `archived` as it is:
the access ends through what an administrator keeps there.

Before the reconciliation, `repairAccess` converts a project of an earlier build as the repair
queue does (a removal begun, the deprecated `status`, see
[hooks.md](hooks.md#deletes-and-the-upgrade)), and moves what lies of its own in the project room
and is not of the plan into the room "General". Counting mode leaves the conversion out. The call
that ends a complete run and left nothing out (`failedItems` empty) takes `NeedsRepair` off the
project and the point `repair` out of its finding: this is how an administrator settles a project
the queue gave up on. A run whose earlier call left something out carries that in its cursor (it
starts with `!`), so its last call does not take `NeedsRepair` off. For a project the upgrade
from before 0.5.0 queued (`repairReason` `upgrade from before 0.5.0`) it links what `concerns`
names at `attachments`, as the queue does.

Without `project`, it writes nothing and counts across the tenant in sections along `cursor`:
`withoutSeats`, the projects whose project room is missing or has no kind `projects:project`
(the first 50 in `items`; `repairAccess` makes a missing room, a room without its kind needs the
conversion); a project whose counting
fails is listed in `failedItems` and the count goes on. Then it counts the module rooms:
`orphanRooms`, rooms below `projects` or `projects/archive` that are no project's room and rooms
below `projects/attached` that are no project's read room (of each module room the first 500 child
rooms, as many as the kernel lists), and `strandedItems`, items lying directly in
`projects/attached`, where only the module's account reads them. The counts are per call; add them
up.

## Project state

A project's state is a set of types attached to it: `projects:OnHold`, `projects:Cancelled`,
`projects:Archived` ([types.md](types.md#state-types)). The operations attach or take off the type
in the caller's identity, with the time from the clock; `reason` (text) goes into the type. The hook
`guardState` checks the caller (a holder of the project's seat `manager`, also through groups, or
a holder of `projects:admin` at the project) and the hook `settleAccess` links who attached it
(`heldBy`, `cancelledBy`, `archivedBy`). On a completed project the protection stops every write:
there `reopenProject` and `resumeProject` check the caller themselves, lift the protection and
take the type off as the clerk ([Rights](#rights)). Each
answers `states`, the state types that count afterwards (`on_hold`, `cancelled`, `archived`), and
`changed`. A call that would change nothing (holding a project on hold, archiving an archived one)
writes nothing and answers `changed: false`. `expectVersions` may name the project.

- `holdProject` is refused with `projects.state_conflict` (409) for a cancelled or completed project.
- `cancelProject` is refused for a completed project; it takes `OnHold` off in the same order,
  before it attaches `Cancelled` (attached directly, `Cancelled` is refused on a project on hold).
  Nothing takes `Cancelled` off again.
- `closeProject` ("Complete") leaves on hold and cancelled as they are. In the same order
  `settleAccess` protects the project room (with "General" and the step rooms below it) and the
  room of each area against writing (kernel feature `room-protect`); the read room below
  `projects/attached` stays open, and the project room stays below `projects`. Every other
  operation refuses a change to a completed project with `projects.completed` (409, `params.room`
  the protected room) before the kernel would (`room.protected`, 403). A completed project whose
  project room's protection an administrator lifted, once the module had protected it
  (`protectedAt` at `Archived`), counts as reopened (`projectState` answers
  `protectionLifted: true` and leaves `archived` out of `states`); `closeProject` protects it
  again as the clerk, and the repair queue takes `Archived` off where nobody does.

A manager may attach and take off the state types directly as well, by the same orders; the hook
`guardState` applies the same rules ([hooks.md](hooks.md#project-state)). A call with nothing to
change answers `changed: false` before any check, also to a caller who only reads the project;
`resumeProject` and `reopenProject` first ask whether the caller manages the project or
administers projects, and refuse anyone else (`projects.not_permitted`); for an invited agent,
whose account the module does not read, `may` with `write` on the project answers, so an
administrator's agent answers as its person does. A manager's agent holds no `write` on the
project (the manager's profile comes from a group, which is never copied) and gets
`projects.not_permitted`.

A project of an earlier build may hold its state in the deprecated `status` (`on_hold`,
`cancelled`, `archived`). It counts as the state type of that name; `resumeProject`, `cancelProject`
(ending a hold) and `reopenProject` clear the value they end, in the same order.

## `reopenProject`

Reopens a completed project: after checking that the caller manages the project or administers
projects, as the clerk it lifts the protection of its rooms, takes `Archived` off, clears a
deprecated `status` `archived` and clears `removal` ([Versions](#versions)), in one order. In the
same order `settleAccess` puts the project into the repair queue (`NeedsRepair`, reason "after
reopening"; a project queued already keeps its place): what the hooks and the upgrade passed over
while it was protected is caught up with. A project room an earlier version hung below
`projects/archive` hangs below `projects` again. On hold and cancelled stay. A project that is not
completed stays as it is: the answer has `reopened: false`. A `status`, which earlier builds took,
is refused with `projects.bad_params`: the progress follows from the steps. `resumeProject` on a
completed project does the same and takes `OnHold` off as well.

## `cloneProject`

Copies a project; work goes on in the copy, also for an archived or closed project. The caller is
the project's manager or an administrator of projects who may also create a project in `projects`
(the profile `planner` or `admin`: copying creates a project); `projects.not_permitted` otherwise,
before anything is written. `expectVersions` is compared with the project, which the copy does not
write (`version.changed`). Refused with `projects.not_converted` for a project an earlier build
left in its old form, with `projects.open_finding` while it carries its finding, and with
`projects.clone_has_subtasks` (409, `params.id` the part) while a task at a step, a party or a
dependency has subtasks:
the clone could take them along at every level. `tasks` refuses new subtasks under the task of a
step from 0.8.0-alpha.1 on (`tasks.subtask_not_allowed`), so only subtasks from an earlier `tasks`
reach this check.

The module's account `system` clones the project with the kernel's `clone` in `projects`, in one
order. The kernel creates every object of the clone in the rooms of the operation, `projects`,
fixed before any hook runs, which needs `create` on each of its types there; the copy first, then
its parts, parent first, each with its create hooks (`clonedFrom`). The hooks build the copy's
rooms and move each part into the copy's project room, where a part of its type lies, ending its
placement in `projects`. The caller's profiles hold neither the creates nor the placements for
steps and parties, so the operation acts as `system`. Accepted with it: the clone also takes over
values the caller could not read (of tasks at the steps, say); the caller reads the copy no further
than its roles in the copy reach, no more than it read before.

- the copy: its values (`name` replaced when given), three new rooms (project room, read room,
  "General") with their seats, as for a new project; no
  state type (`OnHold`, `Cancelled`, `Archived`), no `NeedsRepair`, no attachments, not frozen;
- each step: its values (dates, status, progress), in the copy's project room (and its step
  room through the rule `stepInRoom`), a step room and a read room below the copy's rooms, as a
  new step gets them, and no lead: a copy is a create like any other, so the copy's lead is set
  with `setStepLead` (in earlier 0.8.0 pre-release builds the copy took over the first lead of the source step);
- each dependency, between the copies of its two steps, in the copy's project room;
- each party: the same account or group in the same role, in the copy's project room, seated as
  its role says; the copy's manager is the project's manager, not necessarily the
  caller.

Tasks at the steps are not copied: copies need `tasks` 0.8.0-alpha.4 or later, which marks
`tasks:Task` (with `Open`, `Escalation` and `Tray`) `@noClone`, so a task at a step stays with the
original and the copy's steps carry none; `cloneProject` creates no tasks in the copy. With an older
`tasks` (0.8.0-alpha.3, bundled with kernel 0.13.0-beta.1) the clone would take a task at the
project, a step, a party or a dependency over: the operation finds it on the copy and refuses with
`projects.clone_refused` (409, `params.type` `tasks:Task`); the order goes back. A step with a
deadline is copied without it: from kernel 0.13.0-beta.3 on a clone also leaves out a type whose
prerequisite it leaves out (the deadline without its task; the kernel lists it in the clone's
`omitted.prerequisite`, which `cloneProject` does not pass on: it answers `{project, from,
room}`). Where the kernel still refuses a type left without what it requires
(`integrity.violated`, `type.precondition`, for a source that already misses it), the operation
answers `projects.clone_refused` (`params.type` the type, `params.violations` every violation the
kernel named).

In general a type of another module at the project or a step is taken over unless its module
marks it `@noClone`; one the module's account may not create in `projects` refuses the copy with
`projects.clone_refused` (409, `params.type`), translated from the kernel's `rights.denied`, and
nothing is written. Errors of the module's own hooks pass unchanged.

Copies go through `cloneProject`. A direct `clone` of a project in an order runs the same hooks in
the identity of the order: a cloned party that gives access names someone, which only the copy's
manager or an administrator of projects may do (`projects.not_permitted`, `art: assignRoles`), and
the kernel needs `create` on each type in `projects`. So only an administrator of projects clones
a project directly; the manager rule of `checkPlan` holds for such a copy as for any new project.

Copied with the project: its project folder with its folders (the kernel clones parts), without
the items they file and without their default area; each lies afterwards only in the copy's
project room.

Not copied: areas and their entries, the parties named for an area (areas are
`@notClonable`), attachments of the project and its steps, the finding, and what lies in the
project's rooms (documents, mails, tasks: they belong to the source). A task attached to a step is
copied by `tasks` with the step. As every write of access, the kernel refuses the copy for an
agent a person invited (`grant.reserved`); the order goes back.

## `archiveProject`

Archives a completed project for good (shown as "Archive"). After checking that the caller holds
`freeze` on the project, or, as under the protection `may` answers `false`, manages the project or
holds `projects:admin` at it (`projects.not_permitted` otherwise), it freezes the project with
its parts (parties, steps, dependencies, areas and their entries, the project folder and its
folders) and protects its rooms again, in **two calls**. The kernel freezes what an order marked at
the end of the whole call and checks each part against the protection as the call's caller read
it when the call began: a call that lifts the protection and freezes in the same run is refused
(`room.protected`, art `freeze`), whether it protects again or not. So:

1. on a completed project the clerk lifts the protection, asks `may` whether the project freezes
   now (for the handle that lifted it; otherwise `projects.not_freezable`, 409, and the call is
   taken back with the protection), marks `freezingSince` at `Archived` and queues the freeze
   (`NeedsRepair`, reason `archiving`). The answer has `closed: false, pending: true`;
   `projectState` answers `archiving: true`;
2. called again, the clerk takes that `NeedsRepair` off, freezes the project and protects its rooms
   again, in one order. The answer has `closed: true`.

Call it again right after `pending: true`. Where nobody does, the repair queue finishes it: it
marks the attempt, and in the next minute's run takes `NeedsRepair` off, freezes and protects
(phase `archived`); an attempt the kernel refused takes the archiving back, protects the rooms
again and clears `freezingSince` (phase `archiveTakenBack`), so the protection is never left lifted
for long. A refused attempt shows in the server log as a failed schedule run, and the take-back
comes with the run after it, so the rooms can stay unprotected for about two and a half minutes;
a second call in that state answers `projects.not_freezable`. The queue takes the archiving back as well where the run of
the minute after the mark did not come (a restart) or another repair took over the queue entry; the
project stays completed and protected, and `archiveProject` starts again. `closeProject` on a project being archived takes the archiving back as well. Between the
two calls the rooms are not protected. Documents and tasks are not frozen: the protection keeps
them read only. There is no bound on the project's size. Then:

- the project's links at its own data ends (parties' `who` and `role`, `attachments`, rooms, who
  attached a state type) show the state of that moment; the kernel lists them pinned to the
  version that froze the project;
- nothing attaches a type to the project or takes one off: it stays archived, and takes no
  `NeedsRepair`. `reopenProject`, `resumeProject` (on a closed project on hold), `fileItem` (to
  the project or one of its steps) and `removeStep` (of one of its steps, in every call) answer
  `projects.frozen`; every other change to the project or a part the kernel refuses with
  `object.frozen`;
- a link at an item's own `concerns` to the project or a step stays open all the same: that end is
  a datum of the item, not of the frozen project, and the kernel lets such links through. Made
  directly, past `fileItem`, it places nothing;
- its rooms stay protected, so the project is not filed elsewhere either, and its seats stay as
  they are (access ends through what an administrator keeps there, after lifting the protection;
  `repairAccess` creates no access there again, see [below](#repairaccess));
- work goes on in a copy.

Refused with `projects.state_conflict` for a project that is not completed (also one whose
protection was lifted, which counts as reopened: complete it again first), and with
`projects.not_converted` for a project an earlier build left in its old form (a deprecated
`status`, a removal begun, or the group `archived` of a version before 0.9.0): frozen, it would
keep that form.
Refused with `projects.open_finding` while the project's finding (its task part with the role
`projects:admin`) still hangs at the project; `settleFinding` takes it off first, so that no task is
frozen with the project.
While `NeedsRepair` hangs at the project, or the clerk's `may` answers `false` for `freeze` after
lifting the protection (work still to do at a part, a type of another module the clerk holds no
`freeze` on), the first call refuses with `projects.not_freezable` and the protection stays; finish
the work, then archive. An open task attached to a step is such work (its marker `tasks:Open` is
not frozen): close the task first; the manager cannot take it off. An archived (frozen) project
stays as it is: the answer has `changed: false`.

From kernel 0.13.0-beta.1 on, references held by frozen objects no longer protect their targets:
what a closed project or one of its parts points to (the accounts and groups at its parties'
`who`, the step leads, the accounts at `heldBy`, `cancelledBy` and `archivedBy`, the items at
`attachments`, its rooms) can be deleted, and the closed project then names a deleted target.
Only the roles of the catalog that one of its parties has stay: `guardRole` keeps every role a party
has (`projects.role_in_use`). On earlier kernels the kernel refused such deletes (`object.frozen`).

The parts point at each other as well (`stepProject`, `partyProject`, `areaProject`,
`accessArea`, the project folder's `project`, a folder's `parent`, `area` of a party, the two steps of a dependency), but they are
frozen with the project anyway. And `repairAccess` cannot rebuild links of the project itself (a
missing room) once it is closed.

## `projectState`

A data source (it writes nothing, whoever calls it): computes, in the caller's identity, for one
project the caller reads:

- `progress`: `none` without steps; `planned` while no step is active or done; `active` once one is
  and another one is still planned or active; `done` when none is planned or active any more;
- `state`: the progress, overlaid by on hold, cancelled and archived in this rank (the last one
  wins); `closed` for a frozen archived project;
- `states`: the state types that count, `needsRepair`: whether `NeedsRepair` is attached.

It asks three named filters for the one project instead of reading its steps, so the cost does not
grow with the number of steps ([hooks.md](hooks.md#project-state)). Nothing stores the progress: a
list of projects cannot be grouped by it, and a client asks `projectState` per project.

## `fileItem`

`fileItem` links the item's `concerns` to the target in the caller's identity, unless it is linked
already, and then, as the clerk, places the item in the target's room (the project's room "General", or the
step room). The item stays
in the rooms it lies in; it is placed, not moved. The answer says what happened: `linked` tells
whether this call made the link, `placed` whether it placed the item in the project or step room
(never the read room), with the `room`; otherwise
`reason` says why not:

- `already`: the item lies in that room already.
- `subtype`: the item carries another explicit type than document, rendition, task or deadline
  (for example a mail). The types `tasks` attaches to a task later (`tasks:Open` on an open task,
  `tasks:Escalation`) do not count: from kernel 0.13.0-beta.3 on placing needs the right on one
  type the item was created with, and they go along. It is linked but not placed, because everyone who reads the project room
  would then read its other parts too.
- `part`: the item is a part of another object; it is linked but not placed.

With `folder`, the item is also filed into that folder (`base:Folder.items`, a weak link: it
neither moves nor protects the item) in the caller's identity, unless it is filed there already;
`filed` (only in answers to a call with `folder`) says whether this call filed it. The folder must belong to the target's project
(`projects.folder_foreign`) and the caller must write it (`projects.not_permitted`). The room the
item is placed in is the room of `area` when given (an area of the target's project,
`projects.area_foreign`; only the manager or an administrator of projects names one,
`projects.not_permitted`), else the room of the folder's default area, else "General" or the step
room as above. An area without its room yet answers `projects.area_room_missing`.

The module tells a `subtype` by the explicit types it sees and a list of types known to go along;
it cannot see which types an item was created with. Where the kernel still refuses the placement
(`rights.denied`: no type the clerk may place was there from the start), the call fails with that
error and its whole order goes back, the link included: link and placement are one order, and a
refused write aborts it whatever the module answers, so the module does not turn that refusal
into a `reason`.
- `frozen`: the item is frozen and can no longer change its `concerns`. It is linked at the
  target's `attachments` instead and shared for reading only (placed in the target's read room);
  for this, read on the item is enough. This holds also for an item linked through `concerns`
  before it was frozen: that link places nothing, so it is linked at `attachments` as well.

A `subtype` or `part` item is not shared for reading by its `concerns` link: no placement rule
places items in read rooms ([decision 0015](../decisions/0015-attachments-placed-only-by-the-module.md)).
To share one, link it at the target's `attachments`.

The caller needs write on the target and, except for a frozen item, write on the item's document or
task part: filing makes the item writable for the project's people. Placing directly is not open:
no profile of the module places, and the kernel has no check on placing into a module's rooms yet
([Rights](#rights)), so `fileItem` stays the rule for filing.

Whether an item carries other types is judged on the clerk's view, not on the caller's, because a
view lists only the types its identity may read. The clerk reads every type in the root room, so it
sees every part of the item; it places only documents, renditions, tasks and deadlines, so the
kernel refuses any other explicit type as well.

To a closed project or a step of one, `fileItem` refuses with `projects.frozen`. A link at the
item's `concerns` made directly stays open, since that end is a datum of the item, not of the frozen
target; it places nothing ([`archiveProject`](#archiveproject)).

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
| `projects.not_permitted` | 404 | the caller may not do this; also for a change of a dependency without write on its project, moving a step between projects without write on both, attaching an item the caller cannot read in full, a new project that does not name the caller or one of its groups as manager (the manager rule), a change of a project's state (by operation or directly) by someone outside the project's seat `manager` without `projects:admin` at the project, `NeedsRepair` attached or taken off without `projects:admin`, naming someone at a party or as a step's lead, linking a party to a project the caller neither writes nor may assign roles in (`params.end: "partyProject"`, also for a party created into it with `sameWholeAs` or copied alone), or taking someone out of a role with access (unlinking `who`, linking or unlinking the role of a filled party where a role before or after gives access, removing an area that is someone's only access, an area coming to a project at `areaProject` or created into its areas, a party created marked `byDefault`), by someone who may not assign roles there (`params.art` is `assignRoles`, `params.end` names the end), and `setStepLead`, `addDependency`, `moveStep` and `removeStep` by a caller who reads the step but not its project |
| `projects.dependency_exists` | 409 | the two steps are already linked |
| `projects.rooms_not_empty` | 409 | `removeStep`: something that is not part of the plan lies only in the rooms the removal deletes, or a room to delete holds a child room or more than one listing; `params.items` (at most 50), `params.total`, `params.complete`, and `params.room` when found just before deleting a room. With `complete: false`, `total` counts only what was found so far. For `removeStep`: call it again without `cursor`, which moves out what came into the step's rooms |
| `projects.no_read_room` | 409 | an item is linked at `attachments` of a step or project that has no read room yet. A new step: link it to its project first (an earlier operation of the same order is enough). A project, or a step from before read rooms: an administrator runs `repairAccess` for the project |
| `projects.out_of_reach` | 409 | a room or own placement of the project or step lies outside the module room `projects`. In `repairAccess` it appears as `errorId` in `failedItems`, and the run goes on; in the repair queue as `lastError` of a failed attempt; `removeStep` answers with it before its first write (`params.project`, `step`, `id`, `room`). The tenant administrator hangs the room back, then an administrator of projects runs `repairAccess` or removes again |
| `projects.queue_refused` | 409 | hook `settleAccount` (0.8.0-alpha.6), on the update that switches an account on again: the module's account writes a project in which a party names the account, but may not put it into the repair queue (`params.project`, `params.art`: `create@projects:NeedsRepair` or `write@projects:NeedsRepair`); the update is refused. Expected only where the module's profile for its account was changed by hand: reinstall the module, then switch the account on again |
| `version.changed` | 409 | in `removeStep`: the first call (or the call that archives) found an object of `expectVersions` changed (`expected`, `current` versions), or a call with `cursor` found the step or project changed since the previous call, also reopened (`expected`, `current` marks); `params.id`, `params.objects`; nothing written. Read the object again and start again without `cursor`. The kernel gives the same when the step or project changes between a call's checks and the order that writes it; after that refusal, call again with the same cursor |
| `projects.referenced` | 409 | `removeStep`, `removeArea`: live references from outside that protect their target point at what the operation deletes (a clone's `clonedFrom`, references of other modules not marked `@weak`, such as a document's `concerns` with `dms` before 0.7.0-alpha.22); `params.ids` (the step or area only), `params.blockers` (at most 100, each `{object, type, field, target}`, as the kernel's `object.referenced` names them, by the caller's rights), `params.total`, `params.more_hidden`, `params.hidden_settings` and `params.total_capped` (when present). Release the references first; nothing is written |
| `projects.task_linked` | 409 | `removeStep`, `removeArea`, replacing the default party: a task attached to what the module would delete has subtasks, occurrences of a series or a series whose current occurrence it is; `params.id` (the object carrying the task), `params.ends` (`subtasks`, `occurrences`, `currentOf`). Those links are data of other tasks: take them off in `tasks` first; nothing is written |
| `projects.has_frozen_items` | 409 | up to 0.6.x, `removeStep`: frozen items were attached through `concerns`; from 0.7.0 no longer given (frozen references do not count) |
| `projects.completed` | 409 | (0.9.0; `projects.archived` up to 0.9.0-alpha.1) an operation that would change a completed project or a step of it (`addStep`, `setStepLead`, `addDependency`, `moveStep`, `removeStep`, `removeArea`, `removeFolder`, `moveFolder`, `fileItem`, …): its rooms are protected against writing; `params.id`, `params.room` the protected room. Reopen the project first (`reopenProject`), or go on in a copy |
| `room.protected` | 403 | (0.9.0: 403, as the kernel answers it from 0.13.0-beta.7 on) a write the kernel refuses under a protection: a direct order on a completed project, or an operation on a room someone else protected (`retryRepair`, `settleFinding`); `params.room` the protected room | Also a change that would unseat too many people in one order (`params.seats` the seat changes, `params.unseats` those that unseat, `params.cost`, `params.max` 12 000: at most about 70 unseated; seats past the budget go to the repair queue; a role's access in an area changed from write to read unseats each of its people there, while one changed from read to write moves them up, which counts as no unseat here, and leaves the moves past the budget to the queue whole), `removeArea` on an area whose content or parties named for it are too many to remove even once its seats are off (`params.id`, `params.parties`, `params.seats`, `params.items`, `params.named`, `params.cost`, `params.max` 4 800: move its content out and unname those parties first; too many seats alone are taken off in parts, `done: false`), and `removeFolder` on a folder with more than 150 sub-folders (`params.id`, `params.max`) |
| `projects.room_without_kind` | 409 | `repairAccess`: a room of the project (project room, read room, "General") has no kind or another one, so it has no seats (a room of a build before 0.8.0-alpha.2). It appears as `errorId` in `failedItems`, the project is left out before anything is written and the run goes on |
| `projects.not_deletable` | 409 | a delete of a project, by anyone: projects are completed, not deleted |
| `projects.state_conflict` | 409 | a step linked to or from a cancelled project or a dependency changed in one (`guardPlan`; the plan of a project on hold stays open), `OnHold` for a cancelled or archived project, `Cancelled` for an archived one or (attached directly) one on hold, `archiveProject` for a project that is not completed (or whose protection was lifted); `params.state` names the state present, `params.wanted` the change, in the names of the stored state (`archived` is a completed project, `closed` an archived one; `not archived` is not completed) |
| `projects.frozen` | 409 | (`projects.closed` up to 0.9.0-alpha.1) `reopenProject`, `resumeProject`, `fileItem` or `removeStep` on an archived (frozen) project or a step of one, before anything is written: work goes on in a copy |
| `projects.not_freezable` | 409 | (0.9.0-alpha.2) `archiveProject`: `NeedsRepair` hangs at the project, or once the protection is lifted the project or a part cannot be frozen (work still to do, a type of another module the module may not freeze); nothing is written, the protection stays. Finish the work, then archive |
| `projects.open_finding` | 409 | `archiveProject` for a project that still carries its finding (the module's task part, role `projects:admin`); run `settleFinding` first |
| `projects.not_converted` | 409 | `archiveProject` for a project an earlier build left in its old form (deprecated `status` or a removal begun) |
| `projects.freeze_with_project` | 409 | a freeze of a party, step, dependency, folder, area or entry on its own: they freeze only with their project (`archiveProject`) |
| `projects.role_frozen` | 409 | a freeze of a role of the catalog |
| `projects.cancel_final` | 409 | `Cancelled` taken off, or a deprecated `status` `cancelled` cleared, by anyone: a cancelled project goes on in a copy |
| `projects.status_deprecated` | 409 | a value written to the deprecated `status` of a project by anyone but the module's account: attach a state type or use the operations |
| `projects.state_on_create` | 409 | a new object given a state type or `NeedsRepair` at once: create the project, then attach |
| `projects.manager_count` | 409 | a project does not have exactly one manager, filled, on the end state of the order; `params.managers`, `params.parties` |
| `projects.role_cardinality` | 409 | more than one party of a role with cardinality `one` in a project |
| `projects.role_minimum` | 409 | fewer filled parties of a role than its `minimum`; `params.filled`, `params.minimum` |
| `projects.one_role` | 409 | a role linked to a party that has a role already: a party has one role; unlink the old role first, in the same order, then link the new one, or link it with `replace: true`; `params.id`, `params.roles` |
| `projects.party_filled` | 409 | a delete of a party that still names someone in a role with access, or such a party unlinked from its project or linked to another one: unlink `who` first, in the same order |
| `projects.end_fixed` | 409 | a link or unlink at an end the module keeps (the rooms of a project, a step or an area; `of` of a folder of projects; `of` of any folder to an object of the module) by anyone but the module's account; `params.type`, `params.id`, `params.end` ([reference policies](hooks.md#reference-policies)) |
| `projects.end_set` | 409 | a second link at an end that is set once (a party's `partyProject`), also by the module's account, or its unlink by anyone but the module's account: a party stays in its project until it is deleted |
| `projects.end_taken` | 409 | a link at an end of one target that names one already (a party's `area`, an entry's `accessRole`, a step's `stepProject`, a dependency's `successor` or `predecessor`, a folder's `defaultArea`), for everyone: unlink the current target first, in the same order, or link with `replace: true`; `params.current`. A kernel that checks the maximum at the link answers such a link with `cardinality.violated` before the module's guard, unless the guard refuses first |
| `projects.ambiguous` | 409 | an end of one target names more than one where the module reads it (within an order, past the guards); `params.end`, `params.targets` |
| `projects.role_in_use` | 409 | the access of a role changed, or the role deleted, while a party has the role |
| `projects.module_role` | 409 | the key, access, cardinality or minimum of one of the module's roles changed, or such a role deleted, by anyone but the module's account |
| `projects.ambiguous_value` | 422 | a create, update or attach gives an attribute the module guards (`status`, `byDefault`, `removing`, the attributes of `projects:RoleKind` and `NeedsRepair`) with different values under the declaring type's key and another key of a `projects:` type, or, without the declaring type's key, under several keys (`params.attribute`, `params.type`, `params.keys`): the kernel writes the one of the key it takes last, which a guard cannot tell. Where the declaring type's key gives it, an attribute of the same name under a type of another module is that type's own and the declaring type's value applies. Give the attribute once, under the type that declares it |
| `projects.use_operation` | 409 | a plain delete of a step or an area by anyone but the module's account, `removing` of an area set or cleared by anyone but the module's account (at a create or an update), or a plain freeze of a project; `params.operation` names `projects:removeStep`, `projects:removeArea` or `projects:archiveProject` |
| `projects.area_removing` | 409 | a link into an area `removeArea` takes apart in parts (`Area.removing`): a new entry, a party named for it (`Party.area`), a folder's `defaultArea`, `fileItem` into it (with `area`, or through a folder's default area); `params.area`. Link elsewhere, or take the removal back with `removeArea` and `cancel: true` |
| `projects.seats_changed` | 409 | `removeArea` in parts: a holder of the area room's seats left between the call's read and its order (the kernel refused the unseat, `seat.not_holder`), or the area alone changed since the call read it (`version.changed` naming only the area, on the version the part expects of its own); nothing was written, call again; `params.id` |
| `projects.area_not_empty` | 409 | `removeArea`: the area has content in its room without `moveContent`, or a group that is no seat's lies in its room; `params.content`, `params.groups` (such groups) |
| `projects.area_moves` | 409 | an area unlinked from its project or linked to another, or an entry linked to another area |
| `projects.entry_linked` | 409 | a delete of an entry still linked to its area: unlink `accessArea` first, in the same order |
| `projects.area_manager` | 409 | a party named for an area in the manager role |
| `projects.area_foreign` | 409 | a party named for an area of another project; a folder's `defaultArea`, or `fileItem`'s `area`, naming an area of another project; a folder, or a folder below it, moved into another project with a default area of the first |
| `projects.area_room_missing` | 409 | `fileItem`: the area to place the item in has no room yet; an administrator of projects runs `repairAccess` for the project |
| `projects.folder_foreign` | 409 | `fileItem`: the folder is not the project folder or a folder of the target's project |
| `projects.folder_moves` | 409 | a folder hung below a folder outside the project folder of its project, moved into another project by a plain link, or left without a parent at the end of an order that unlinked it (a move is a link of the new parent with `replace: true`) |
| `projects.foreign_type` | 409 | an object of the module would carry a type it may not carry beside its own: a type of another module other than a task (`tasks:Task`, `tasks:Deadline`, `tasks:Open`, `tasks:Escalation`), a second of the module's main types, a state type on anything but a project, `base:Folder` on anything but a folder; at an attach or a create, for everyone; `params.id`, `params.type`, `params.types` ([parts and wholes](hooks.md#parts-and-wholes)) |
| `projects.foreign_part` | 409 | an object of the module would become a part of another object through a part end of another type (a task's `parent`, a folder's `of`), at the link, at attaching a type of the module to an object linked so, or at a create with `sameWholeAs` of an object carrying a task; `params.id`, `params.end` |
| `projects.folder_plain` | 409 | a folder that is not a `projects:Folder` hung below one of the module's folders: a plain `base:Folder` (the kernel's route for sub-folders makes one with `"type": "base:Folder"`) or another module's folder; or a folder hung into a project with such a folder below it (`params.id` names that one); also a plain folder created with `sameWholeAs` one of the module's folders, refused by `checkFolders` at the end of the order |
| `projects.folder_cycle` | 409 | `moveFolder` would hang a folder below itself or one of its sub-folders |
| `projects.folder_room` | 409 | a folder hung into a project lies of its own in a room its new parent does not lie in (`params.allowed` lists the rooms it may lie in) |
| `projects.too_many_folders` | 409 | a folder hung into a project, or moved within it, has more than 200 sub-folders at all levels below it, more than the module checks within the time of a hook |
| `projects.folder_type_fixed` | 409 | the type `projects:Folder` detached from a folder |
| `projects.upgrade_unsupported` | 409 | the upgrade hook, for an upgrade from a version before 0.8.0, every 0.8.0 pre-release included (`0.8.0-alpha.4` comes before `0.8.0`), to 0.8.0 or a pre-release of it or later while the tenant has projects: the conversion of existing projects is not built yet, and the seats of earlier pre-release builds (`readers`, `writers`) are no longer declared, so the kernel neither lists them nor lets the module empty them. The same version installed again is no upgrade. The kernel keeps the new package and holds the module in that tenant (`module.upgrade_pending`) until the hook succeeds; the data stays, nobody gains rights. `GET /v1/modules` names the new version meanwhile; `/health` (`failed`) and the server log show the lock. Restore the backup, or install the earlier package again; the latter applies to the whole kernel, so do it only while no tenant has used the new version with projects (such a tenant would run on the earlier version without refusal) |
| `projects.folder_fixed` | 409 | a project folder created or attached (`params.op` `create` or `attach`), unlinked from or linked to a project, hung below another folder, or deleted, by anyone but the module's account; a project folder cloned other than along with its project (`params.op` `clone`) |
| `projects.too_many_areas` | 409 | a project has more than 200 areas, more than the module keeps in step |
| `projects.general_missing` | 409 | `removeArea` with `moveContent` in a project from before the room "General": an administrator of projects runs `repairAccess` for the project first |
| `projects.schedule_violated` | 422 | a schedule rule is broken; `params` name the `step`, the `rule` (`order`, `milestone`, `progress`, `project`, `dependency`) and, for a dependency, `dependency` and `earliestStart` |
| `projects.dependency_cycle` | 422 | a step depends on itself, or the dependency closes a cycle |
| `projects.too_many_dependencies` | 422 | a step has more than 500 dependencies on one side |
| `projects.too_many_steps` | 422 | the cycle check would visit more than 1000 steps |
| `projects.foreign_room` | 422 | a room of a project or step is not where it belongs, a project, step or new dependency lies of its own in a room where it does not belong, or a project was not created directly in `projects`; `params` name the `holder` and the `room` |
| `projects.party_needs_account` | 422 | a filled party of a role with access names neither an account nor a group |
| `projects.too_many_groups` | 422 | the caller belongs to more than 500 groups, more than the module looks through for the manager rule or a change of a project's state |

`projects.not_permitted` answers with 404, like the kernel does for objects the caller may not
read, so the answer does not reveal whether the object exists. A link hook answers it also for a
link at an object the module's account does not read, other than the new object of a create or
clone (`params.art: "link"`).

Answers of the kernel that the module's rules lead to (kernels after 0.13.0-beta.4.1):

| `error_id` | Status | When |
|---|---|---|
| `integrity.violated` with `cardinality.violated` | 409 | a plain link at an end of one target that names one already (a step's project, a party's `who`, a folder's `parent`, …), at that link: unlink first, or link with `replace: true` |
| `object.last_room` | 409 | an unlink that leaves a part in no room, such as a folder's only parent unlinked before the new one is linked: move it with a link with `replace: true` |
| `link.replace_refused` | 409 | a link with `replace` would end a link the caller may not end, at an object it cannot read, or a hook refused over such an object; nothing of that object is named |
| `unlink.refused` | 409 | the same for an unlink by end that names no `target` |
| `reference.not_found` | 404 | an unlink by end whose `target` the caller cannot read (kernels from 0.13.0-beta.5), whether a link to it exists or not; nothing is changed and no hook runs. The module's own unlinks name only targets its account reads |
| `link.replace_changed` | 409 | the links a link with `replace` ends changed while the hooks ran: send the order again |
| `create.link_refused`, `clone.link_refused` | 409 | a link hook of the module refused the link of a create with `sameWholeAs` or of a copy to a whole the caller cannot read (the module's reason is not named) |
| `delete.part_refused` | 409 | a delete hook of the module refused a part the delete takes along that the caller cannot read |
| `delete.parts_changed` | 409 | the parts of a deleted object changed while the hooks ran: send the order again |
| `partOf.kernel_object` | 409 | a room, group, membership, assignment or another kernel object linked as a part over one of the module's part references |

`link.replace_changed`, `delete.parts_changed` and `order.retry` ask the client to send the same
order again (with the same `Idempotency-Key`). The module's user interface writes only the dates of
steps and asks again on `lock.held`, `order.retry` and `tenant.busy`; it makes no links or
deletes.

No operation of the module is `humanOnly`: an agent or drone without the right an operation asks
for gets `projects.not_permitted`, as a person does.

## Limits

- A schedule check reads at most 500 dependencies on each side of a step; the cycle check visits
  at most 1000 steps. Beyond that the order is refused.
- `createProject` names at most 10 members.
- A folder hung into a project, or moved within it, brings at most 200 sub-folders along (all
  levels below it); the module reads each of them in the hook. Hang or move larger trees in part
  by part. `moveFolder` moves at most 200 along as well (`projects.too_many_folders`).
  `removeFolder` deletes at most 150 sub-folders with a folder (`projects.too_large`).
  Create at most about 50 folders in one order.
- `checkParties` counts at most 100 roles with a minimum.
- Lists in the parameters of an error name at most 50 entries, with the `total`.
- Operations and hooks run under the kernel's limits for module code (10 s per order and per
  section of a lifecycle hook, 1 000 000 filter events, a call depth of 16, at most 10 000
  sections of an upgrade). The operations in sections bound what one call writes and reads; what still grows with the data is listed in
  [Sections and the write budget](#sections-and-the-write-budget). Very large projects may hit the
  time limit there, and the order is then refused as a whole. The budget and its weights are
  estimates until measured on a kernel.
- The manager rule and `reopenProject` look through at most 500 groups of the
  caller.
- Completing a project protects its project room and each area room in the order of
  `closeProject` (one `protect` each); reopening and archiving lift and set the same rooms. No
  bound on the project's size applies; the repair queue takes a reopened project up afterwards.
- A seat is a role at a room, not a right (0.8.0): in an area room a person with access write sits
  on `editors` only, with access read on `informed` only, and the manager on `manager` only. A
  change of a role's access in an area from write to read therefore unseats each of its people
  from `editors` and seats them on `informed`, unseats first, in the same order; from read to write
  it moves each of them up, the unseat from `informed` and the seat on `editors` as one move,
  written in the same order or left to the queue together, never the unseat alone. A move up takes
  nobody's access: it counts as a seat and an unseat by weight (245) and time, but not as an unseat
  against the bound below, and is never refused for its size. A change of an area or of an area's
  entry that would take a seat from more than 70 people at once (fewer in an archived project) is
  refused before any seat is written (`projects.too_large` with `params.seats`, `params.unseats`, `params.cost`,
  `params.max` 12 000; 85 per person seated, 160 per person unseated, as unseating takes about
  78 ms against 26 ms; see [hooks.md](hooks.md#areas)); its seats past the budget (132 at most
  beside no unseat, 45 beside 45 unseats; about 45 moves up by weight, fewer by time) go to the repair queue (`NeedsRepair`,
  "seats left for the queue"), which gives them within its next runs. So a role's access in an
  area changed from write to read moves at most 70 people in one order; from read to write any
  number: the weight would allow about 45 at once, but the time sets the bound, the 3 s the module
  keeps to for seats at about 110 ms a move (30 ms a seat, 80 ms and more an unseat), and the rest
  goes whole with the queue. Measured on a host of two cores (kernel 0.13.0-beta.5) a run holds the project about 2.2 s, of which its reads take a share that grows with the project (about 1.1 s in a project of 100 people) and each move about 100 to 110 ms of the rest: 15 moves in one run at 40 people, 9 to 10 a run at 100, 12 to 17 a run for one person across 110 areas; plan with about 10 a run, a minute apart. A role change from read to
  write for 40 people in one area (40 moves, 750 + 40 x 245 = 10 550) moved 25 at once (2.9 s) and
  the other 15 in the queue's next work run; for 100 people 22 at once (3.1 s) and about 10 a run
  after that, about 9 minutes in all; for one person across 110 areas 13 at once (3.9 s) and the
  rest in seven runs; meanwhile those whose move waits
  keep `informed`. The way back, write to read, for the same 40 takes 3.1 to 4.6 s for its unseats
  alone on a host of two cores (78 to 116 ms each), beyond the 3.5 s the module keeps to: the seats
  on `informed` go to the queue at once, the unseats as far as 3.5 s go, and those unseated are on
  neither seat until the queue seats them on `informed`. An entry right after an area whose informed the queue is
  still seating is accepted as well (before, an entry member write at 131 members was refused
  with `seats` 176, 131 writers and 45 readers the queue held open). A refusal while the queue is
  open says `params.queued: true`, and waiting does not help, unless
  it also says `params.sweeping: true`: the queue is still taking unseats off the project (a
  person removed, a role changed from write to read), and some of the unseats counted may be
  ones it is about to write, so waiting until `unseatsLeft` is gone (a few runs) helps. An
  entry that gives more than 70 people
  write is therefore not removed, changed to read or to none, or given another role in one order
  (an entry that gives more than 70 people read, likewise, except changed to write); any other change
  that unseats (a party, a hand-over, a lead) is counted on the people it unseats. Taking one
  person's or group's access away is not refused for its size: an editor holds 4 seats and one per
  area, the manager 3 and one per area, so from 67 areas (an editor) or 68 (the manager) the seats of
  the project's rooms and the first area seats (70 in all at most, and only as many as end within
  3.5 s of the start of the hook's call, its reads included, the writes following the clock:
  some 15 to 20 at 110 areas, some 30 at 40) go at once and the rest in the next runs of the
  repair queue, which the same order puts the project into (`NeedsRepair`, reason "seats left for
  the queue"; it goes with the run that takes the last seat off): about 20 to 28 unseats a run
  (20 to 22 on a host of two cores, 25 to 26 on a faster one), one run a minute, so the 44 to 95
  area seats left of an editor at 110 areas take some two to five minutes (in earlier 0.8.0 pre-release builds, with two
  seats per area, 181 took about ten). A run takes access away first:
  the unseats a change leaves start a sweep (`NeedsRepair.unseatsFrom`, `unseatsLeft`), a round
  over every area from where the last one stood, in which a run reads the areas until half of the
  time left when its reading began (20 areas at least, within the run's bound) and writes the
  unseats it found before any seat (an area removed where the sweep stood starts the round anew
  from the first area); so every area is read within a few runs
  (110 areas at about 25 ms an area: three) however many seats people added left to the queue
  (before, a run read from the first area every time and stopped at half of its time among those
  seats, and a person removed from 110 areas still sat in the last 8 after 56 minutes). Right
  after the change, `unseatsLeft` is 1000 (`SWEEP_ALL`: a full round, not a number of areas); the
  round's first run sets it to the areas still to read. While a round is on, the queue seats only
  with the time its unseats leave, and where they fill its runs it seats nobody: people added to
  the project meanwhile get their area seats once the round is through (the project's rooms at
  once); a removal that leaves S area unseats holds them about `ceil(S / 22)` runs, one a minute,
  on a host of two cores (216 unseats in earlier 0.8.0 pre-release builds: about 10 minutes). Where
  the queue already has seats of the project open when a person is removed, the removal reads only
  the area rooms the person sits in (the kernel's `seats-of`), takes the seats of the project's
  rooms and about 0.5 s of area unseats at once (4 at 110 areas, 5 at 40) and leaves the rest to
  the queue: the kernel's 10 s hold for the whole order, while each change's own bound sees its
  own hook only. Such a removal took 2.2 s on a host of two cores for a person in 110 areas and
  about 0.8 s per person with few area seats (five in one order 4.25 s, seven 5.45 s; it took 2.7
  to 3.1 s while it read every area room, and seven in one order ran into `module.timeout`), so
  some seven people with few area seats fit into one order at little load, three or four who sit
  in many areas; adding a member while the queue is open took 1.6 s. That holds for a person with few area seats in other
  projects: `seats-of` names those as well, and only a read of each room tells them apart, so the
  removal looks up at most 24 such rooms and for at most 0.5 s, and leaves the rest to the
  queue's sweep. **In a large project, remove one person per order:**
  that is the fastest way; more removals in one order can still reach the kernel's limit
  (`module.timeout`, nothing written: repeat them in smaller orders). Adding people is bounded the
  same way, after the unseats: the seats at the project's rooms go at once, the area seats (a
  reader or writer sits in every area room its role reaches: one seat per area) only as many as end
  within 3 s of the hook's start (`ORDER_SEAT_ADD_MS`, half a second below the unseats' bound: one
  member at 110 areas took 4.93 s in all with 3.5 s, expected about 4.4 s now, some 60 area seats
  at once), and the queue seats the rest within the next runs (a run writes up to about 60 to 70
  seats where it reads on from the first area with seats open, `NeedsRepair.seatsFrom`); where the
  queue already has seats of the project open, a person linked to a party or a filled party linked
  to the project leaves all area seats to it, the first person of an order as well (so an order
  that adds several people to a project of many areas stays well within the 10 s; three members
  at 111 areas in one order ran into `module.timeout` before). The kernel counts a wait for a lock against
  the 10 s of the order, and a run of the queue holds the project about 3 s at most, so a removal
  that meets a run (about 3 s of waiting and 3.5 s of its own, measured with the earlier 4 s on a
  host of two cores: 6.7 to 8.5 s in all) stays below the 10 s; where
  an order still ends in `module.timeout` (400; several large changes in one order, a heavily
  loaded server), nothing was written: repeat it, as after `order.retry`. Until then that person still reads and
  writes in the remaining area rooms; where that cannot wait, deactivate the account in the
  kernel. From 0.8.0-alpha.5 on a deactivated account holds up no change and no run of the repair
  queue: the module gives it no new seat (the kernel refuses one from 0.13.0-beta.6 on), the
  unseats of the removal go on, and switched on again it gets its seats through the queue
  ([hooks.md](hooks.md#deactivated-accounts)). An area and a
  write entry in one order were accepted at 131 parties (20 381 statements, 6.7 s at little load,
  in earlier 0.8.0 pre-release builds, when the entry only added seats; now it moves each person
  from `informed` to `editors`, some 20 to 25 at once and the rest whole with the queue, about 10 a run), but keep such orders to about 60 people, or link the entries to the area before the
  area to its project, so that each person is seated once.
- `removeArea` removes an area in one call up to 4 800 estimated, about 4.5 s at most also on a
  host of two cores (measured 3.9 to 4.5 s for the last call of a removal in parts, parts up to
  4.15 s; 113 parties, with or without a write entry); a
  larger area goes in parts of at most 60 unseated holders
  per call, fewer where the call's reads took long (`done: false`), until the call that fits deletes it; `cancel: true` takes it back
  (132 seats given back at once at most, and as many as end within 3.5 s, the rest by the repair
  queue). Content and parties named for
  the area are not taken off in parts (`projects.too_large` where they alone pass the budget).
