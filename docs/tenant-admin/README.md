# Setting up the module in a tenant

> **Status:** 0.7.1 for kernel 0.13.0-beta.3 (features
> `blockers`, `clone` and `weak-references`), after 0.6.1 (kernel 0.13.0, 0.13.0-alpha.1 or later,
> which brings transaction hooks), 0.6.0 (folders) and 0.5.0. 0.7.0 adds live references that
> protect their target, weak records of who changed a project's state, and copies of projects
> (`cloneProject`); 0.7.1 makes its hooks and `removeStep` cheaper. 0.7.0 is unit-tested and has
> passed its runtime checks, except those under the known limitation below, on a kernel
> 0.13.0-beta.3 test tenant, fresh and upgraded from 0.5.0; 0.7.1 is unit-tested and has passed its runtime checks on a kernel
> 0.13.0-beta.4 test tenant, fresh and upgraded from 0.5.0, without a timeout.
> Its access hooks, the removal of steps in sections, the repair of drifted access
> (`repairAccess`) and the upgrade from 0.4.0 (`upgradeAccess`) are built: on such a kernel it
> creates, changes, moves, archives and reopens projects, and creates, changes, moves and removes
> steps, keeping their groups and assignments. Projects are archived, never deleted. For production use
> 0.4.0 ([tag v0.4.0](https://github.com/i3cm-org/i3cm-projects/tree/v0.4.0)) on the kernel 0.11
> line.
>
> **Known limitation:** on kernel 0.13.0-beta.3 and the betas after it, operations that write or
> check many objects in one request (creating a project with many parties, copying a project with
> many steps or a step with many dependencies, adding a dependency to a step that has many, the
> first call of `removeStep` for a step with many dependencies) can exceed the kernel's time limit
> for module code and answer `module.timeout`; nothing is written then. 0.7.1 makes this rarer, not
> impossible: its hooks read each object about once instead of once per dependency, and
> `removeStep` deletes at most 16 dependencies per call. How large a case still fits depends on the
> kernel's cost per read and write, which is expected to drop with a later kernel. Create a project
> with fewer parties and add the rest afterwards, copy smaller projects, and remove dependencies
> before removing a heavily linked step.

A tenant administrator activates the module and assigns three of its profiles. The rights of the
people who work in projects follow from the data: the module keeps groups in each project's rooms
in line with who is named as manager, member or lead, and assigns its profiles to these groups. How
profiles, rooms, groups and assignments work in general is in the kernel's
[tenant administration guide](https://github.com/i3cm-org/i3cm-base/blob/main/docs/tenant-admin/README.md)
and [profiles-and-rights.md](https://github.com/i3cm-org/i3cm-base/blob/main/docs/tenant-admin/profiles-and-rights.md).

This page describes version 0.7.1 of the module, for kernel 0.13.0-beta.3 or later. Its status
and known limitation are in the box at the top of this page.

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
| `admin` | the people who look after all projects; includes `directory` | read, write and create projects, steps and dependencies in the module room, delete steps, folders, areas and dependencies, freeze projects, read the rooms there; name anyone as manager, member or lead; keep the catalog of roles, which is also the right `repairAccess` asks for; reopen and close any project with `reopenProject` and `closeProject`; steps and areas are deleted only through `removeStep` and `removeArea`, projects never, and a project is frozen only through `closeProject`; tasks and documents in the project rooms only as far as other profiles allow |

The module's account assigns the others, each to a group the module keeps in the project's rooms.
These profiles name no room and are meant for data (`assign: "data"`); nobody assigns them by
hand. The groups are named `projects:<project or step id>:<role>`, for example
`projects:<project id>:members`, because group names are unique in a tenant
([decision 0012](../decisions/0012-group-names-carry-the-project-or-step-id.md)).

| Profile | Assigned at | To the group | Grants there and below |
|---|---|---|---|
| `member` | project room | `members` (the parties in the role `projects:member`) and the group of every other role with access `read` | read everything in the project room and its step rooms |
| `contributor` | the project's room "General" and area rooms | `contributors` (the parties in the role `projects:contributor`) and the group of every other role with access `write` | read everything in the project room and its step rooms; create and write documents, tasks and deadlines; from 0.8.0 file into the project's folders that lie in its area rooms (write on `projects:Folder`; renaming, moving and the default area stay with the manager) |
| `manager` | project room | `manager` (the party in the role `projects:manager`) | read everything; write the project; create, write and delete its parties; create and write steps and dependencies; create, rename, move and delete the project's folders (`projects:Folder`; rename the project folder); delete steps, areas and dependencies (steps and areas through `removeStep` and `removeArea`); freeze the project, which counts only as the check of `closeProject`; create and write documents, tasks and deadlines |
| `lead` | step room | `lead` of the step (the carrier at `stepLead`) | read everything in the step room; write the step; create and write documents, tasks and deadlines |
| `planReader` | project room | `participants` (the groups `members`, `manager` and every step's `lead`) | read projects, steps and dependencies, nothing else; so a step's lead reads the whole plan but not the rooms of other steps |
| `attachedReader` | project's read room; step's read room | `members` and `manager` at the project's read room; the step's `lead` at the step's read room | read documents, renditions, images, tasks and deadlines attached to the project or step |
| `archived` | project room, only while the project is archived | `participants` | a block: nobody taking part writes, creates or deletes in the project's rooms |

Rights on a whole apply to its parts, so whoever reads or writes a project reads or writes its
steps and dependencies. Members also read the groups, memberships and assignments in the project
room, so they see who takes part. Who leaves a party (its `who` unlinked, or the party deleted),
or is removed from the deprecated `projectMembers` or `projectManager` or from `stepLead`, loses
the rights from the project when the order ends.

### Parties and the catalog of roles

Who takes part in a project, and in which role, are its parties (`projects:Party`). The roles are
a catalog (`projects:RoleKind`) in the module room `projects/roles`. The module brings
`projects:manager` (writes, exactly one per project), `projects:member` (reads) and
`projects:contributor` (reads, files documents and tasks); an administrator of projects adds the
tenant's own roles there, each with a key with a namespace (`tenant:surveyor`), a label, an
access (`none`, `read`, `write`), optionally a cardinality (`one`) and a minimum of filled parties
every project needs. A role with access needs an account or a group to fill it; a person or
company without an account takes a role without access. The access of a role is fixed once a
party has it, and a role parties have is not deleted; add a new role instead. The manager hands a
project over with the operation `handOverProject`. The module's own roles keep their rules; only their label
may change. Projects of earlier builds keep the deprecated links `projectManager` and
`projectMembers`; they count as parties until the project is converted.

### Areas (the folders of 0.6.0, renamed in 0.8.0)

A project can be divided into areas (`projects:Area`, "Costs", "Reports"), each with a room of
its own below `projects/folders`. Documents, mails and tasks are filed into an area by placing
them in its room; content without an area lies in the project's room "General". An area entry
(`projects:AreaAccess`) gives a role other access in an area: narrower (the
role "surveyor" reads the project but not "Costs") or wider (a role "cost auditor" without access
to the project reads "Costs"). A party can be named for one area only (`area` of the party):
that person sees the area, not the project. Areas do not nest. Rights are only added, never
taken: someone in two roles has the wider access. The manager reaches every area; `admin`
creates and changes areas and entries but does not read what lies in them. An area is removed
empty with the operation `removeArea`, which can move the content to "General" first; that makes
it visible to more roles, so it is a deliberate choice. In an archived project the block reaches
every area.

### Folders (from 0.8.0)

**Do not install 0.8.0 on an instance whose tenants have project data from 0.7.0 or earlier.**
0.8.0 replaces the folders of 0.6.0 and 0.7.0 by the kernel's folders and access areas, and it
cannot take over existing projects yet. Its upgrade hook (`upgradeAccess`) therefore fails for an
upgrade from a version before 0.8.0 while the tenant has any project
(`projects.upgrade_unsupported`). The kernel does not take the new package back: the module's sync
of that tenant stays undone, retried at every start, and until it succeeds the module is held
there. Its operations and schedules answer `module.upgrade_pending` (409), and so do other
modules' orders that would run its hooks: in that tenant projects cannot be used, and hanging any
folder below another is refused as well, since the module's hook on `base:Folder` runs for it. The
data stays as it was and nobody gains rights. The way out: install the earlier package again (the
kernel installs a package with another version name again; the upgrade hook of 0.8.0 then no
longer runs, and the held module is released in its next sync), or restore the backup taken
before the install. Install 0.8.0 only on instances without project data, or wait for the release
that converts existing projects.

Every project gets a project folder when it is created (`projects:ProjectFolder`, a folder of the
kernel, `base:Folder`); below it the manager and `admin` create folders (`projects:Folder`) as a
free tree, move them within the project, rename and delete them (directly or with `removeFolder`;
sub-folders go with a folder, filed items stay). Folders file items without owning them
(`fileItem` with `folder`) and carry no access of their own: they lie in the project room. A
folder can name an area as its default area; it then lies in that area's room as well, and items
filed into it with `fileItem` are placed there. In a copy of a project the folders come along
empty.

The profiles name only the module's folder types (`projects:ProjectFolder`, `projects:Folder`),
never `base:Folder`: the kernel lets a right on a folder type cover the `base:Folder` part of its
own folders, and, one level down, of the sub-folders of folders that carry the type; never those
of another module's folder that lies in a project's rooms. Every folder of a project, at any depth,
carries `projects:Folder` itself (a plain folder is refused below any of the module's folders, a
folder hung into a project brings only `projects:Folder`s along, and the type is not taken off),
so the profiles reach the whole tree. Create a folder of a project with the kernel's route for
sub-folders (`POST /v1/folders/{id}/children`): below a `projects:Folder` it makes a
`projects:Folder` by default, at any depth, and the module accepts it in whichever room of the
parent the route creates it (the project room, or an area's room the parent lies in); below the
project folder name the type (`{"name": "…", "type": "projects:Folder"}`), since the default
there would be a second project folder, which none of the module's profiles creates. A plain order
works as well: create the `projects:Folder` in the project room and link it at `parent` in the
same order (`POST /v1/orders`). A plain `base:Folder` or another module's folder is refused below
the module's folders (`projects.folder_plain`).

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
deletes the rooms, keeps the groups and assignments, places items in the read rooms and hangs the
room of an archived project below `projects/archive`, in the module's hooks. It reads every type
in the root room, so that it sees every part of an item before placing it. It holds every right of
the profiles it assigns, including create and write on documents, tasks and deadlines in the
project rooms, because the kernel lets an account assign only rights it holds itself; it uses them
only to place items, never to create or write tasks or documents. It is not subject to the block
of the archive.

`clerk` (from 0.6.0) belongs to the module's second account, also assigned by activation. It never
grants and creates nothing. The operations use it, after checking the caller, to place documents
and tasks into a project's room "General" or a step room (`fileItem`), a step into the project
room it moves to (`moveStep`), and to take `Archived` or `OnHold` off an archived project, whose
block stops its manager (`reopenProject`, `resumeProject`).

From 0.6.0 rights come from these profiles and rooms alone: whoever holds the right writes
directly, and the operations write in the caller's identity what the caller may write directly
([decision 0020](../decisions/0020-rights-from-profiles-and-rooms-operations-are-comfort.md)).
Agents get rights by assignment: an agent account you make and name, for example, as a project's
manager works like a person in that role, and an agent account that holds `planner` creates
projects. Assign `planner` and `admin` to agent accounts as deliberately as to people. From 0.6.0
no operation asks whether the caller is a person
([decision 0023](../decisions/0023-profile-rights-instead-of-human-only-operations.md)): each asks
for a right of a profile, and an agent a person invited holds it only through a copy of that
person's assignment. With a copy of `admin` such an agent closes and resumes archived projects,
retries repairs, takes findings off (`settleFinding`) and counts with `repairAccess`; an agent of a manager holds none of these, since
the manager's profile comes from a group. A tenant administrator whose `base:admin` holds `freeze` on every type closes
projects as well, deliberately. `closeProject` (the manager or `admin`, who hold `freeze`) closes an archived project for good: it is
frozen with its parts and shows the state of that moment; work goes on in a copy. Nothing else
freezes a project; while it needs repair it is not closed. Access to a closed project ends
through its groups, which you keep: a membership or assignment you end there stays ended, since
`repairAccess` creates no access at a closed project again. A role one of its parties has can no
longer be deleted (`projects.role_in_use`). From kernel 0.13.0-beta.1 on everything else a closed
project names (the items attached to it, accounts, a role used only at an area entry) can be
deleted: references held by frozen objects do not protect their targets; the closed project then
names a deleted target. A project that is not closed does protect what it names: from that kernel
on a delete keeps the links, and the kernel refuses to delete an account, group, room or item that
a live project, step or party points to (`409 object.referenced`, naming the
`blockers`). End the party, name another step lead, or have the project's manager take the
attachment off first. Two consequences to plan for:

- An account that put a project on hold, cancelled or archived it (`heldBy`, `cancelledBy`,
  `archivedBy`) can be deleted: these records are weak references, the link ends and the state
  type stays without it. Up to the 0.7.0 builds for kernel 0.13.0-beta.1 such an account could
  not be deleted while the project was not closed.
- An item attached to a live project or step (`attachments`), a document or a mail, cannot be
  deleted by its owner until the project's manager takes it off the project or step.
 The kernel keeps agents a person invited from changing
access: module code acting for one creates and ends no assignment, group, membership or token and
moves no room (404 `grant.reserved`, `reason` `delegated`), and that call's order goes back. So they fail at every
order that would create or end one (creating projects, adding, moving and removing steps, creating
and removing areas, naming
or unnaming someone in a role with access, handing a project over, archiving and reopening,
taking `Archived` off directly, repairs that would write access), whatever rights were copied to
them. Taking `OnHold` or `Archived`
off by a plain order works for nobody but the module: the kernel keeps no link of a type an
object no longer carries, so `heldBy` or `archivedBy` has to go in the same order, and unlinking
them needs `write` on the state type, which no profile of people holds. People use
`resumeProject`, `reopenProject` and `cancelProject`.

## Rooms

- `projects`: the module room. Each project gets a project room below it, with (from 0.6.0) a
  room "General" for its content without an area, and each step a step room below its project's
  room. The project, its steps, dependencies, parties and areas lie in the project room.
- `projects/folders` (0.6.0): the room of every area of every project lies below it, side by side.
- `projects/roles`: the catalog of roles.
- `projects/attached`: each project gets a read room below it, each step a read room below its
  project's read room. Attached items lie there for reading.
- `projects/archive`: the project room of an archived project lies below it; the module's account
  moves it there when `Archived` is attached to the project and back when it is taken off.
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
A holder of `projects:admin` (without a mask; the operation asks for its right to keep the catalog
of roles, or, for one project, for `projects:admin` assigned at the project's room or above)
finds and repairs such drift with the operation `repairAccess`:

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

Projects are not deleted. Earlier development builds of 0.5.0 removed projects over several calls;
such a removal may have stopped halfway. A project left partly removed by such a build shows the
deprecated status `archived`, a value in its attribute `removal`, and fewer steps than it had (each step that
is gone went completely, with its dependencies, its group `lead` and its two rooms); once no step
was left, the group `members` may hold fewer memberships than the project names at
`projectMembers`. It cannot be removed further. Reopen it, which clears the status `archived` and
`removal` and lifts the archive's write block:

```sh
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' -X POST \
  "$SERVER/v1/modules/projects/ops/reopenProject" \
  -d '{"project": "<project id>"}'
```

Then run `repairAccess` for it (a holder of `projects:admin` without a mask). It restores the memberships of `members` and writes nothing
where nothing is missing:

```sh
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' -X POST \
  "$SERVER/v1/modules/projects/ops/repairAccess" \
  -d '{"project": "<project id>"}'
```

While the answer has `done: false`, call again with its `cursor`. The deleted steps stay deleted;
add them again with `addStep` if they are needed. Archive the project again if it is to stay closed.

## Known limits

- Items that lie only in a deleted step's read room end up directly in `projects/attached`, where
  no profile of this module except its account reaches them; a tenant administrator can fetch them
  from there ([decision 0011](../decisions/0011-strays-from-a-deleted-steps-read-room-go-to-projects-attached.md)).
- Nobody but a tenant administrator takes an item out of a project room again once `fileItem` has
  placed it there.
- Room names follow the name of the project, step or area at its creation, not later renamings.
- A room's object list (`GET /v1/rooms/{id}/objects`) shows only what lies directly there, and a
  filter on `_room` (`_room.name = 'General'`) does the same; search and lists by type take the
  rooms below a room along (a search in the project room finds what lies in "General" and in the
  step rooms).
- 0.6.0: `repairAccess` does not count orphaned rooms below `projects/folders`.
- 0.6.0: upgrading moves what lies of its own in a project room (documents, mails and tasks filed
  there before) into "General".
- A tenant administrator who moves a step room or read room elsewhere in the room tree triggers no
  check of the module; the room is checked again at the next change of the step.
- An attached item with types beyond the five readable types (document, rendition, image, task, deadline), such as a mail, is readable in a read room only
  with the parts of these types.
- Drift does not heal by itself; it shows only when an administrator runs `repairAccess`
  ([above](#repairing-access)). Do not rename, move or delete the module's groups by hand: the
  module finds them by name in the project's or step's room, and deleting a step's
  `lead` lets a plain delete of the step through, which leaves its rooms behind. Deleting a project
  is refused in any case.
- A group named like one of the module's groups but lying elsewhere, made by someone who may grant
  there, is ignored by the module but stops it from creating its own group, because group names
  are unique in a tenant; the order is then refused. `repairAccess` reports such groups as
  `decoyGroups`.
- A step or area that a live reference protecting its target points at (a clone's
  `clonedFrom`, a document's `concerns` with `dms` before 0.7.0-alpha.22, a task's with `tasks`
  before 0.8.0-alpha.8, and with those a task assigned to its group `lead` or an area group) is
  not removed (`projects.referenced`, naming the blockers): release those links first, or cancel
  the step. Weak references (`concerns` and assignees from `tasks` 0.8.0-alpha.8 and `dms`
  0.7.0-alpha.22 on) end with the step or area instead; the answer counts the tasks that lost a
  group as assignee (`unassignedTasks`). `removeArea` deletes only the groups the module made
  for the area's parties; a group you made in an area's room stops it
  (`projects.area_not_empty`, `params.groups`): move or delete that group first.
  A task attached to the step or area that has subtasks or occurrences of other tasks stops it
  too (`projects.task_linked`): take those off in `tasks` first.
  Frozen items no longer hinder (kernel 0.13.0-beta.1 on). Something
  put into one of its rooms meanwhile, lying only there, stops the removal
  (`projects.rooms_not_empty`) instead of being deleted. A room you hung outside `projects` stops
  it as well (`projects.out_of_reach`); hang it back first.
- While the module is upgraded, the whole tenant answers `503 tenant.syncing`; plan upgrades
  outside working hours. From 0.6.0 the upgrade itself only marks every project with
  `NeedsRepair`, which keeps that time short; the module's schedule `repairQueue` then converts
  and repairs one project a minute while the tenant works. Until its turn a project cannot be
  closed.
- A project the schedule cannot repair after five attempts keeps `NeedsRepair` and gets a
  finding: a task part of the project with the role `projects:admin` (give that role in `tasks` to
  the same people who hold the profile `projects:admin`), whose description names the point.
  Mend the cause (`lastError` of `NeedsRepair` names the error, for example a room hung outside
  `projects`), then call `retryRepair` with `{"project": "<id>"}` to put it back into the queue, or
  run `repairAccess` for it until `done: true`. Either way the finding goes when nothing is left
  open. A project an earlier build had begun to remove is archived instead, with a finding that
  says so; reopen it if it is still needed. That point the module cannot settle: once you have
  looked at the project, call `settleFinding` with `{"project": "<id>"}`; it takes the finding off
  (also from an archived project) and answers the points it removed. The task itself cannot be
  set to `done`: `tasks` reserves closing a task with a role to the module that attached it. A
  project that still carries a finding is not closed (`projects.open_finding`).
- The profile `projects:admin` holds no right on tasks (a decision of the module, to be
  confirmed): it sees findings at the project and settles them with `settleFinding`. Whoever
  holds a profile of `tasks` at the root room sees the findings in their task list as well.
