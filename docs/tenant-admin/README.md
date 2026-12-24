# Setting up the module in a tenant

> **Status:** 0.5.0 is in development and not released. It needs kernel 0.12.4 or later. Its
> access hooks, the removals in sections, the repair of drifted access (`repairAccess`) and the
> upgrade from 0.4.0 (`upgradeAccess`) are built: on such a kernel it creates, changes, moves,
> archives, reopens and removes projects and steps, keeping their groups and assignments. It is
> unit-tested; a first run on a kernel showed findings, and the fixes have not run on a kernel yet. For production use
> 0.4.0 ([tag v0.4.0](https://github.com/i3cm-org/i3cm-projects/tree/v0.4.0)) on the kernel 0.11
> line.

A tenant administrator activates the module and assigns three of its profiles. The rights of the
people who work in projects follow from the data: the module keeps groups in each project's rooms
in line with who is named as manager, member or lead, and assigns its profiles to these groups. How
profiles, rooms, groups and assignments work in general is in the kernel's
[tenant administration guide](https://github.com/i3cm-org/i3cm-base/blob/main/docs/tenant-admin/README.md)
and [profiles-and-rights.md](https://github.com/i3cm-org/i3cm-base/blob/main/docs/tenant-admin/profiles-and-rights.md).

This page describes version 0.5.0 of the module, for the kernel 0.12 line; 0.5.0 is not released yet. Keeping the
groups and assignments, repairing them and the upgrade from 0.4.0 are built but have not run on a
kernel yet; do not activate 0.5.0 in a tenant used for production.

## Activating

```sh
curl -X POST -H "Authorization: Bearer $TOKEN" "$SERVER/v1/modules/projects/activate"
```

Activation needs `tasks` and `dms` active (they are, in every tenant). It creates the rooms
`projects`, `projects/archive` and `projects/attached`, the module's profiles and its account
`projects:system`. It assigns no profile to people.

## Who gets which profile

The tenant administrator assigns these three:

| Profile | Assign to | Grants |
|---|---|---|
| `directory` | everyone who works with projects | read accounts and groups (`base:Carrier`) in the root room, so that people can be named as manager, member or lead; without it nobody can link a member |
| `planner` | people who start projects; includes `directory` | create projects in `projects`. A planner must name itself or one of its groups (also through groups) as manager, or the module refuses the project; the rest follows from `manager` |
| `admin` | the people who look after all projects; includes `directory` | read, write and create projects, steps and dependencies in the module room, delete dependencies, read the rooms there; name anyone as manager, member or lead; reopen any project with `reopenProject`; steps are deleted only through `removeStep`, projects never; tasks and documents in the project rooms only as far as other profiles allow |

The module's account assigns the others, each to a group the module keeps in the project's rooms.
These profiles name no room and are meant for data (`assign: "data"`); nobody assigns them by
hand. The groups are named `projects:<project or step id>:<role>`, for example
`projects:<project id>:members`, because group names are unique in a tenant
([decision 0012](../decisions/0012-group-names-carry-the-project-or-step-id.md)).

| Profile | Assigned at | To the group | Grants there and below |
|---|---|---|---|
| `member` | project room | `members` (everyone at `projectMembers`) | read everything in the project room and its step rooms |
| `manager` | project room | `manager` (the carrier at `projectManager`) | read everything; write the project; create and write steps and dependencies; delete dependencies; create and write documents, tasks and deadlines |
| `lead` | step room | `lead` of the step (the carrier at `stepLead`) | read everything in the step room; write the step; create and write documents, tasks and deadlines |
| `planReader` | project room | `participants` (the groups `members`, `manager` and every step's `lead`) | read projects, steps and dependencies, nothing else; so a step's lead reads the whole plan but not the rooms of other steps |
| `attachedReader` | project's read room; step's read room | `members` and `manager` at the project's read room; the step's `lead` at the step's read room | read documents, renditions, images, tasks and deadlines attached to the project or step |
| `archived` | project room, only while the project is archived | `participants` | a block: nobody taking part writes, creates or deletes in the project's rooms |

Rights on a whole apply to its parts, so whoever reads or writes a project reads or writes its
steps and dependencies. Members also read the groups, memberships and assignments in the project
room, so they see who takes part. Who is removed from `projectMembers`, `projectManager` or
`stepLead` loses the rights from the project when the order ends.

Writing the project is not enough to change who takes part, because such a link grants rights.
Members and the manager are named by a member of the project's group `manager` or by a holder of
`admin` at the project; a step's lead also by a member of the project and, where the project has
`leadMayHandOver` set, by the step's current lead. The lead hands the step over in one order: first
the link of the new lead, then the unlink of itself (the other way round is refused). It loses its
say once it has left. `admin` counts only as an
assignment without a mask at the project's room or a room above it. While a project has no
manager, anyone who writes it may name one; so when the last manager leaves, an administrator
should name a new one
([developer/hooks.md](../developer/hooks.md#who-may-appoint)). Changing a dependency needs write
on the project, even for the lead of its successor.

`system` belongs to the module's own account and is assigned by activation. It creates, moves and
deletes the rooms, keeps the groups and assignments, places items in the rooms, and sets a done
step's progress and the project's status. It reads every type in the root room, so that it sees
every part of an item before placing it. It holds every right of the profiles it assigns,
including create and write on documents, tasks and deadlines in the project rooms, because the
kernel lets an account assign only rights it holds itself; it uses them only to place items, never
to create or write tasks or documents. It is not subject to the block of the archive.

The operations that make or end memberships, assignments or the block through the module's account
(`createProject`, `addStep`, `moveStep`, `removeStep`, `reopenProject`,
`repairAccess`) run only on a person's own request; agents and drones cannot create projects or
steps through these operations. This closes only the operations. A plain order that creates a
project or links a member still sets off the module's hook, which grants as the module's account;
the kernel refuses that only for invited agents. A drone or a module's agent account that holds
`planner` can still create a project by a plain order, so assign `planner` only to people
([decision 0013](../decisions/0013-granting-operations-only-on-a-persons-request.md)).

## Rooms

- `projects`: the module room. Each project gets a project room below it, each step a step room
  below its project's room. The project, its steps and dependencies lie in the project room.
- `projects/attached`: each project gets a read room below it, each step a read room below its
  project's read room. Attached items lie there for reading.
- `projects/archive`: the project room of an archived project lies below it; the placement rule
  `archiveProject` moves it there and back.
- Whatever lies in a project room or step room is readable for the people of that project or step,
  whatever its type: placing something in such a room shares it, ending that placement ends the
  sharing. Only tasks, deadlines and documents become writable through a room, and only for the
  manager and the step's lead; renditions, images and other modules' types stay read-only, and
  nothing but dependencies becomes deletable.

## Attached tasks and documents

Who reads attached items: what is attached to a project is read by the groups assigned at
the project's read room, that is the project's members and its manager; what is attached to a
step is read by those and by the step's lead, through the step's read room. A step's lead who is
not a member does not read what is attached to the project.

Attached tasks and documents are readable this way, but
writable only where they are worked on in the project's rooms. Attaching an item from elsewhere
never makes it writable. To make an item a working item of the project, use `fileItem`: it attaches
the item and places it in the project or step room in addition to where it lies, and it needs write
on the item. See [decision 0002](../decisions/0002-attached-items-writable-only-in-the-module-room.md).

Items are shared for reading only through `attachments` of the project or step: whoever writes
the project or step and reads the item in full may share it, with the readers named above. This
holds for mails and other frozen items and for every other item; `fileItem` takes this way for a
frozen item. Linking an item's own `concerns` to a project or step says what it is about, but
shares nothing: it does not place the item in a read room
([decision 0015](../decisions/0015-attachments-placed-only-by-the-module.md)). An item of another
type, such as a mail, that `fileItem` only links (answer `reason: "subtype"` or `"part"`) is not
shared either; link it at `attachments` to share it. See [decision 0010](../decisions/0010-attaching-shares-only-what-the-caller-reads.md).
The upgrade from a version before 0.5.0 linked the items whose `concerns` named a project or step at its
`attachments` once, so that members kept reading what they read in 0.4.0.

## Archived projects

A project set to `archived` is closed and kept: everyone taking part keeps reading but no longer
writes, creates or deletes in its rooms, also not objects that lie there and elsewhere. An
administrator who also takes part in the project is blocked like everyone else. A manager of the
project or an administrator takes it out of the archive with `reopenProject`. Projects are not
deleted, archived ones neither: deleting a project is refused for everyone, administrators
included. Documents, mails and tasks in a project are deleted on their own.

## Repairing access

The module keeps groups and assignments in step with each change, but it does not notice changes
made past it: a group deleted or moved by hand, a room hung elsewhere, a membership added directly.
A holder of `projects:admin` (without a mask, at `projects` or above, or at the project's room or
above for one project) finds and repairs such drift with the operation `repairAccess`:

- `{}`: counts only, across the tenant, in sections (pass the answer's `cursor` until `done`, and
  add up the counts): the projects without their group `participants` (`withoutParticipants`, the
  first 50 in `items`), groups that carry the name of a module group but lie elsewhere
  (`decoyGroups`), then rooms that belong to no project (`orphanRooms`) and items lying directly in
  `projects/attached` (`strandedItems`).
- `{"project": "<project id>", "count": true}`: counts what a repair of that project would create, end
  and move, and writes nothing; in sections as well.
- `{"project": "<project id>"}`: repairs the project in full, in sections; while the answer has
  `done: false`, call again with its `cursor` (when that is `null`, call again without one). It
  recreates missing rooms, groups, memberships and assignments, ends memberships and module assignments that nothing calls for, and sets rooms and
  placements right, also for the project's steps. After a complete repair, a second one answers
  `created: 0, ended: 0, moved: 0`.

A group that carries the name of one of the module's groups but lies outside its project or step
room blocks the module's own group, because group names are unique in a tenant. `repairAccess`
does not touch it; it reports it in `decoyGroups` and leaves out that group's memberships and
assignments. Remove or rename the decoy, then repair again. A step cannot be added to or moved into
a project whose group `participants` is missing (`projects.group_missing`); repair the project
first, after removing a decoy of that name if `repairAccess` reports one.
A step whose dates break a schedule rule is left out and listed in `failedItems`; correct it and
repair again. A project or step whose room hangs outside `projects` (or that lies of its own in a
room outside it) is left out as well, with `projects.out_of_reach`, before anything of it is
written: the module's account moves and removes only below `projects`. Hang the room back below
`projects`, then repair again. Details are in [developer/operations.md](../developer/operations.md#repairaccess).

## Partly removed projects

Earlier builds of 0.5.0 removed projects with `removeProject`; that operation is gone. A project
that such a build left partly removed cannot be removed further: reopen it with `reopenProject`
and run `repairAccess` for it, as described below. The rest of this section describes how that
removal worked.

`removeProject` works over several calls
([developer/operations.md](../developer/operations.md#removeproject)). The first calls only check
and write nothing. The call in which the checks pass archives the project. The calls after it
delete the steps a few at a time, in the order of their IDs. Once no step is left, they end the
memberships of the group `members`, up to 40 per call. The last call deletes the project with its
groups and rooms. A call that is refused writes nothing, so the project stays as the last answered
call left it. A removal stops halfway when the caller stops calling, or when a call is refused:
something lies only in one of the project's rooms (`projects.rooms_not_empty`), a room hangs
outside `projects` (`projects.out_of_reach`), the kernel refuses a lock (`lock.held`) or a frozen
item (`object.frozen`), or the project was reopened (`projects.removal_interrupted`) or changed
(`version.changed`) since the previous call.

### Recognising one

The module keeps no record of what a removal deleted. A partly removed project shows:

- status `archived`, with its project room below `projects/archive`, and a value in the
  project's attribute `removal`, which the module writes when a removal begins (also on a project
  that was archived before); an archived project without it has no removal under way;
- fewer steps than it had. Which steps are missing shows only against your own records of the
  plan, or as missing dependencies of the steps that are left. The steps that are gone are those
  with the lowest IDs. Each went completely: its dependencies (also those to steps that are left),
  its group `lead`, its step room and its read room. Items that also lay elsewhere lost only their
  placement in those rooms. The steps that are left are complete, except that the next one in the
  order may already have lost some of its dependencies, and, where so many items lie in its rooms
  and elsewhere as well that they cannot all lose their placement with the rooms in one call, some
  of those placements;
- once no step is left: the group `members` with fewer memberships than the project names at
  `projectMembers`, or none. The members it no longer holds no longer read the project. The
  project, its rooms, and the groups `members`, `manager` and `participants` are still there, and
  so is the manager's membership. Items in the project's own rooms that also lie elsewhere may
  have lost their placement there in the same way as in the steps' rooms.

To see what the module would restore, count without writing: `{"project": "<project id>",
"count": true}` to `repairAccess`. It counts in sections as well: while `done` is `false`, call
again with its `cursor` and add up the counts. A `created` above 0 for a project with no steps
left points to ended memberships of `members`, though it also counts other drift.

### Finishing or undoing it

Only a member of the project's group `manager` or a holder of `projects:admin` at the project
calls `removeProject` and `reopenProject`, also while the project is archived (the tenant
administrator needs one of these too).

To finish the removal, call `removeProject` again with the `cursor` of the last answer:

```sh
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' -X POST \
  "$SERVER/v1/modules/projects/ops/removeProject" \
  -d '{"id": "<project id>", "cursor": "<cursor of the last answer>"}'
```

When a call was refused, remove the cause and call again with the same cursor: move the item that
lies only in one of the rooms (`params.items`, `params.room`) to a room of its own, hang a room
back below `projects`, or wait until the lock is released. A frozen item linked to the project or
a step through `concerns` cannot be unlinked: keep the project archived, or reopen it. If the call
is refused with `version.changed` or `projects.removal_interrupted`, or the cursor is lost, start
again without `cursor`: the checks run again over what is left (writing nothing). A project that
is still archived is then deleted further without being archived again; a reopened one is
archived again first. The steps already deleted do not come back.

To keep the project instead, reopen it with the status it had before (the `previousStatus` of the
answer that archived it, `active` if unknown):

```sh
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' -X POST \
  "$SERVER/v1/modules/projects/ops/reopenProject" \
  -d '{"project": "<project id>", "status": "<previousStatus>"}'
```

Reopening lifts the archive's write block and ends the removal for good: its cursors are refused
from then on, also if the project is archived again, and only a new `removeProject` without
`cursor` removes it. The project's attribute `removal`, which the module keeps while a removal is
under way, is cleared; do not set it by hand. Reopening does not give back memberships that the
removal ended. After reopening a partly removed project, always run `repairAccess` for it; it
writes nothing where nothing is missing. Only a holder of `projects:admin` (without a mask) at
`projects` or above, or at the project's room or above, runs it:

```sh
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' -X POST \
  "$SERVER/v1/modules/projects/ops/repairAccess" \
  -d '{"project": "<project id>"}'
```

While the answer has `done: false`, call again with its `cursor` (when that is `null`, call again
without one). The repair adds a membership in `members` for everyone at `projectMembers`
(`created` counts them). Members read the project again once it has run. A second run answers
`created: 0, ended: 0, moved: 0`. The deleted steps stay deleted; add them again with `addStep`
if they are needed.

## Known limits

- Items that lie only in a deleted step's read room end up directly in `projects/attached`, where
  no profile of this module except its account reaches them; a tenant administrator can fetch them
  from there ([decision 0011](../decisions/0011-strays-from-a-deleted-steps-read-room-go-to-projects-attached.md)).
- A project cannot be removed while an item that is not part of the plan lies in its rooms and
  nowhere else, such as a document created there; it is kept. Items that also lie elsewhere, such
  as documents placed there by `fileItem`, do not stop the removal.
- Nobody but a tenant administrator takes an item out of a project room again once `fileItem` has
  placed it there.
- Room names follow the name of the project or step at its creation, not later renamings.
- A tenant administrator who moves a step room or read room elsewhere in the room tree triggers no
  check of the module; the room is checked again at the next change of the step.
- An attached item with types beyond the five readable types (document, rendition, image, task, deadline), such as a mail, is readable in a read room only
  with the parts of these types.
- Drift does not heal by itself; it shows only when an administrator runs `repairAccess`
  ([above](#repairing-access)). Do not rename, move or delete the module's groups by hand: the
  module finds them by name in the project's or step's room, and deleting a project's
  `participants` or a step's `lead` lets a plain delete of the project or step through, which
  leaves its rooms behind.
- A group named like one of the module's groups but lying elsewhere, made by someone who may grant
  there, is ignored by the module but stops it from creating its own group, because group names
  are unique in a tenant; the order is then refused. `repairAccess` reports such groups as
  `decoyGroups`.
- A project with frozen items attached through `concerns` cannot be removed, only archived; a step
  with such items cannot be removed, only cancelled. Removing a project first checks over several
  calls, writing nothing, then archives it and deletes over further calls; if it stops between two
  of these, the project stays archived with the steps that are left
  ([Partly removed projects](#partly-removed-projects)). Something put into one of
  its rooms meanwhile, lying only there, stops the removal (`projects.rooms_not_empty`) instead of
  being deleted. A room you hung outside `projects` stops it as well (`projects.out_of_reach`);
  hang it back first.
- While the module is upgraded, the whole tenant answers `503 tenant.syncing`; plan upgrades
  outside working hours.
