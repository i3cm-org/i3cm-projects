# i3cm-projects

Due to limitations in my Claude plan, work on the next milestone is paused: this repo contains the current implementation plus the spec and decisions for the next milestone; its implementation will be delivered soon.

> **Status:** 0.9.0-alpha.2, in progress, for kernel 0.13.0-beta.7 or later: completed projects
> are protected by the kernel's room protection (see [Changes in 0.9.0](#changes-in-090)); it is
> unit-tested, its runtime checks are still to come. 0.8.0, released, for kernel 0.13.0-beta.5 or
> later (`minKernel`; features
> `folders`, `room-kinds`, `seats`, `blockers`, `clone`, `weak-references`, `link-replace`,
> `get-with` and `query-room`). It is unit-tested and has passed its runtime checks on kernel
> 0.13.0-beta.5 and 0.13.0-beta.6 test tenants. 0.8.0 replaces the folders of 0.6.0 and 0.7.0 by
> the kernel's folders and access areas, and the module's groups by the seats of room kinds; it
> covers new data only and does not take over projects of earlier versions (see
> [Changes in 0.8.0](#changes-in-080)). Before it: 0.7.1 for kernel 0.13.0-beta.3 (cheaper hooks
> and `removeStep`), 0.7.0 (live references, weak records, copies of projects), 0.6.1 (kernel
> 0.13.0, 0.13.0-alpha.1 or later, which brings transaction hooks), 0.6.0 (folders) and 0.5.0.
> Its access hooks, the removal of steps in sections, the repair of drifted access
> (`repairAccess`) and the upgrade from 0.4.0 (`upgradeAccess`) are built: on such a kernel it
> creates, changes and moves projects, puts them on hold, cancels, archives and reopens them (a
> project's state is types attached to it, its progress is computed from its steps), names who takes part as parties in roles of a
> catalog (manager, member, contributor and roles of the tenant), and creates,
> changes, moves and removes steps, keeping their groups and assignments. Projects are archived,
> never deleted. 0.6.0 adds folders with access rules of their own and a room "General" for the
> rest of a project's content. For production use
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

**i3cm brings agentic work to systems of record.** AI agents are fast, flexible and productive. Business software has to be traceable, true to its data and reliable. i3cm joins the two. Every change is a transaction and creates a new version, nothing is overwritten, and every state can be traced and restored. That makes it safe to let agents work directly on the data a business depends on. The same base scales from one person's knowledge store to replacing an ERP.

**Agents work the way they already do.** Today's agents are at home with Unix tools and file systems: `ls`, `cat`, `grep`, `find`, editors and pipes. i3cm meets them there instead of inventing a protocol of their own. The data appears as a file system, and Unix tools read and write it, with the same rights and the same versioning as the API. Agents need no adapter and no training on a new interface, so they work at full speed; our current tests confirm this.

**From notes to an application — if you want one.** Agents like to work in plain Markdown files: notes, decisions, task lists. In i3cm such a working folder is data from the first line — every file is an object with a type and a history — and it can stay that way: flexible, changed by agents and people as the work requires. When a way of working has proven itself, it can be turned into an application with rights, checks and a user interface, while the files remain the same objects. An existing wiki is brought in with one tool, and a mere pile of documents is first turned into such a wiki the way agents already do well.

**Quickstart.** One command starts i3cm on your machine: `podman run --rm -it -v $XDG_RUNTIME_DIR/podman/podman.sock:/run/podman.sock ghcr.io/i3cm-org/i3cm-start:<version> up single`. Details, Docker, macOS and Windows, and the start prompts for agents are in [i3cm-start](https://github.com/i3cm-org/i3cm-start) ([start prompts](https://github.com/i3cm-org/i3cm-start/tree/main/prompts)).

**Under heavy development.** i3cm is young and moves fast. Interfaces, data formats and module contracts are not stable yet, and by design they will change until 1.0. Pin exact versions and expect breaking changes.

**Built with agentic software engineering.** Agents write most of the code, tests and documentation. People set the direction, make the decisions and are responsible for the result. Agents built on other models than the one that wrote a change review it, and every design decision is recorded.

**Free as a base, open for business.** We believe that base software like this should be free: it opens up many possibilities and leaves users in control of their own systems. That is why i3cm is open source under Apache-2.0. We invite everyone to contribute general-purpose modules as open source too, and we also want specialised software on top of i3cm to be offered under commercial licenses. Apache-2.0 allows both, and its explicit patent grant protects everyone who uses or contributes to i3cm.

**Contributions welcome.** Ideas, questions, bug reports and code are all welcome. Topics where help is especially wanted are collected in the [Discussions](https://github.com/i3cm-org/i3cm-base/discussions). The [documentation](https://github.com/i3cm-org/i3cm-base/tree/main/docs) explains the concepts.

**This repository** is the `projects` module of [i3cm](https://github.com/i3cm-org/i3cm-base). Modules bring the business functions, such as tasks, documents and mail. The kernel provides objects, versions, rights and the interfaces for people and agents.

## What this repository contains

The projects module of i3cm, namespace `projects:`: project management with
graphical planning.

It provides projects and project steps, each with its own room; dates, durations,
dependencies between steps and milestones; rights that follow project membership,
the project's manager and step responsibility, kept by the module in the seats of the
project's rooms, so that nobody has to set up a group per project;
and a Gantt chart in which steps can be moved and resized by drag and drop. Every
change made in the chart is an ordinary request to the server, which validates it,
for example against a violated dependency. Tasks and documents attach to a project
or a step and are shared for reading with the project's members and manager, and for a
step also with its lead; mails and other frozen items
can be attached as well.

Version 0.9.0-alpha.2, in progress, for kernel 0.13.0-beta.7 or later (completed projects
protected by the kernel's room protection); 0.8.0 for kernel 0.13.0-beta.5 or later (the kernel's
folders, access areas and seats; new data only); the release before, 0.7.1 for kernel 0.13.0-beta.3 (cheaper hooks and
`removeStep`), and 0.7.0 (live references protect their target, weak records, cloning) run on
kernel 0.13.0-beta.3; 0.6.1 before them runs on a kernel with transaction hooks: 0.13.0 (0.13.0-alpha.1 or later);
[docs/](docs/README.md) says per feature what is built. The last release for the kernel 0.11 line, 0.4.0, runs
on the kernel 0.11 line. The module requires the modules `base`, `tasks` and `dms`. Its texts come in
German and English (`de`, `en`).

### Changes in 0.9.0

Version 0.9.0-alpha.2, in progress, built against the kernel's tag v0.13.0-beta.7 (`minKernel`;
new kernel features `room-protect`, `host-room-protection`, `object-protected-by`, `hook-report`
and `room-kind-later`)
([decision 0027](docs/decisions/0027-completed-projects-are-protected-rooms.md)).

- **Breaking: operations and error ids renamed** (0.9.0-alpha.2), so that each name says what it
  does, as the surface does ("Complete", "Abschließen"; "Archive", "Archivieren"):
  - `closeProject` is now the reversible completion ("Complete"): it protects the project. Up to
    0.8.0 this was `archiveProject`.
  - `archiveProject` is now archiving for good ("Archive"): it freezes the project. Up to 0.8.0
    this was `closeProject`.
  - The error `projects.archived` (a completed project refuses the change) is now
    `projects.completed`; `projects.closed` (a frozen project refuses it) is now
    `projects.frozen`. Neither old id is used with another meaning.
  - The type names stay (`Archived`, `archivedBy`, `archivedAt`, `archiveReason`): projects frozen
    under 0.8.0 carry them and cannot change. `Archived` marks a completed project.
  - New: `projects.not_freezable` (409) from `archiveProject` while the project cannot be frozen.

- **Completing protects the project's rooms.** `closeProject` attaches `Archived` and, in the same
  order, protects the project room and every area room against writing with the kernel's room
  protection. Nobody writes there any more, administrators and the module's accounts included;
  seats stay as they are. The read room stays open, the project room stays below `projects`. The
  group `archived` with its block, the move below `projects/archive` and the size bound of
  archiving (`projects.too_large`) are gone.
- **Reopening lifts the protection** (`reopenProject`, and `resumeProject` on a completed project,
  which also ends a hold) and puts the project into the repair queue (reason "after reopening").
- **Archiving for good** (`archiveProject`) freezes the project with its parts and protects it
  again; documents and tasks are not frozen. It takes two calls (0.9.0-alpha.2): the kernel
  freezes at the end of a call and checks the parts against the protection as the call began, so
  the first call lifts the protection (after asking whether the project freezes now), marks
  `freezingSince` at `Archived` and queues the freeze, answering `pending: true`; the second call
  freezes and protects again. Where nobody calls again, the repair queue finishes it within a few
  minutes, and takes the archiving back (protected again) if the freeze fails; `closeProject`
  takes it back as well. Meanwhile `projectState` answers `archiving: true`.
- **Seat changes on a completed project**: `handOverProject` and the new operation `removeParty`,
  for the project's manager or an administrator of projects, write the change as the module's
  account in one order that lifts the protection first and sets it again last (the kernel lifts a
  protection only for the account that lifted it). Every other operation refuses a completed project with
  `projects.completed` (409) before the kernel; `room.protected` answers 403 again, as the kernel
  does from 0.13.0-beta.7 on.
- **A protection lifted by hand counts as reopening**: `projectState` answers
  `protectionLifted: true`, the repair queue takes `Archived` off, `closeProject` protects the
  project again and `archiveProject` refuses it. Only the project room counts; an area room lifted
  alone is protected again. `Archived` carries `protectedAt`, set when the module protects: an
  archived project without it is protected, never reopened. A protection someone else set is passed over and
  named, as in 0.8.0.
- **The upgrade** (`upgradeAccess`) passes over completed projects, counts them (`completed`,
  `completedItems`) and answers its counts as the hook's `report`. The repair queue converts
  projects archived by 0.8.0 (the group ends, the rooms are protected, a room below
  `projects/archive` stays there until the project is reopened), gives rooms the module made
  without a kind their kind (`kindsGiven`), and, when idle, queues archived projects that nothing
  protects.

### Changes in 0.8.0

Version 0.8.0, released; checked on kernel 0.13.0-beta.5 and 0.13.0-beta.6. It follows the kernel's
new model of structures, rooms, folders and seats and is built against the kernel's tag
v0.13.0-beta.5, which brings folders (`base:Folder`, kernel feature `folders`), room kinds and seats
(`room-kinds`, `seats`), `link` with `replace` (`link-replace`), reads with a choice of
reference ends (`get-with`) and `query` by room (`query-room`); the package needs kernel
0.13.0-beta.5 or later (`minKernel`), the first to list `query-room`. Only new data is covered:
there is no upgrade from 0.7.0 or from an earlier 0.8.0 pre-release yet.

**Do not install 0.8.0 on an instance whose tenants have project data from 0.7.0 or earlier, or
from any 0.8.0 pre-release build.** 0.8.0 replaces the folders of 0.6.0 and 0.7.0 by the kernel's
folders and access areas, and the module's groups by the seats of room kinds; the seats
themselves changed during the 0.8.0 pre-releases (earlier pre-release builds seated `readers`
and `writers`). The kernel does not bring the kind of an existing room up to date on an update,
`GET /rooms/{id}/seats` lists only the seats its kind declares, and the module cannot empty a
seat that is no longer declared: whoever held an old seat would keep its rights unseen. 0.8.0
cannot take over existing projects yet. Its upgrade hook (`upgradeAccess`) therefore fails for an
upgrade from any version before 0.8.0, every 0.8.0 pre-release included (also from one
pre-release to the next, and from the last pre-release to 0.8.0), while the tenant has any project
(`projects.upgrade_unsupported`); the same version installed again is no upgrade and is not
refused. The kernel does not take the new package back: the module's sync
of that tenant stays undone, retried at every start, and until it succeeds the module is held
there. Its operations and schedules answer `module.upgrade_pending` (409), and so do other
modules' orders that would run its hooks: in that tenant projects cannot be used, and hanging any
folder below another is refused as well, since the module's hook on `base:Folder` runs for it. The
data stays as it was and nobody gains rights. **How to see the lock:** `GET /v1/modules` already
names the new version (active and loaded) while the tenant is held; only the module's calls
(`module.upgrade_pending`), `/health` (`failed` above 0) and the server log (`module sync failed
… projects.upgrade_unsupported`) show it. The way out: restore the backup taken before the
install, or install the earlier package again (the kernel installs a package with another
version name again; the upgrade hook of 0.8.0 then no longer runs, and the held module is
released in its next sync). **Installing the earlier package again applies to the whole kernel,
not to the held tenant alone:** every tenant then runs on the earlier version, also one whose
projects already carry the seats of the new one, and neither the kernel nor the module refuses
that; such a tenant then runs on data the earlier version does not know (its seats unseen, its
people keeping rights the earlier version would not give). So install the earlier package again
only while no tenant has used the new version with projects, that is, right after a failed
install; once any tenant has, restore the backup instead. Install 0.8.0 only on instances without
project data, or wait for the release that converts existing projects.

- Every project gets a project folder (`projects:ProjectFolder`, a `base:Folder`) when it is
  created, a part of the project. It is the module's folder type (`folderTypes`). Below it, folders
  (`projects:Folder`) form a free tree through the kernel's `base:Folder.parent`; they lie where
  the project lies and have no room of their own. A folder stays below the project folder of a
  project; the manager or an administrator of projects moves it (with a link of its new parent
  within the rooms it lies in, with `moveFolder` below a folder in an area or into another project
  it manages as well), renames it and removes it
  (`removeFolder`, which deletes it with its sub-folders as the caller; filed items stay). The
  manager creates folders where their parent lies (the project room, or an area's room the parent
  lies in through its default area); the type `projects:Folder` is not taken off a folder. A plain
  `base:Folder` does not hang below the module's folders (`projects.folder_plain`), and a folder
  hung into a project brings only `projects:Folder`s along. The kernel's route for sub-folders
  (`POST /v1/folders/{id}/children`) creates a `projects:Folder` below the project folder and
  below every `projects:Folder` by default (the project folder's type names it as `children`), at
  any depth, and the module accepts it.
- The profiles name the module's folder types only: a right on them covers their `base:Folder`
  part (kernel feature `folders`), so no profile names the folders of other modules. Through
  `parent` the kernel lets them reach one level down, and only below folders of the module's own
  types; every folder of a project carries `projects:Folder` itself, so the rights reach the whole
  tree, and nothing of another module's folders. The manager
  and administrators create, write and delete folders; a role with write access files into the
  folders that lie in its areas; only the manager and administrators rename, move or set and
  unset a folder's default area.
- The access areas of 0.6.0 are now `projects:Area` and `projects:AreaAccess` (a party names an
  area at `area`): each area has a room of its own below `projects/folders` with access rules per
  role, plus rights only. Areas do not nest and inherit nothing. `removeArea` removes one (content
  to "General" with `moveContent`). A folder may name a default area (`defaultArea`); the rule
  `folderInArea` then places the folder, with its sub-folders, in the area's room as well.
- `fileItem` takes an optional `folder`, into which the item is filed (`base:Folder.items`, as
  the caller, who needs write on the folder), and an optional `area` (manager or administrator
  only). The item is placed in the area's room, else in the default area of the folder, else as
  before in "General" or the step's room.
- `cloneProject` copies the project folder with its folders, without their items and default
  areas; areas and the parties named for them stay with the source.
- Every room of the module has a kind with seats (`roomKinds`): the project room (`manager`,
  `members`, `participants`), "General" (`editors`), a step room (`lead`), the read rooms
  (`informed`) and an area room (`manager`, `informed`, `editors`). A seat is a role at a room, not
  a right: each seat carries every profile its role needs, and a person sits on the one seat of
  their role there. The module fills every seat from the parties and their roles; it keeps no groups of its own for access, except the group
  `archived` of an archived project, which carries the block. `projectManager`, `projectMembers`
  and `stepLead` derive from the seats and are read only (`attribute.derived`).
- `setStepLead` sets or clears a step's lead (the manager, a member, an administrator of
  projects, or the current lead where `leadMayHandOver` allows it); `addStep` takes `stepLead` as
  before. The seat profiles are ordinary profiles: a tenant administrator may assign one at a room
  by hand, which gives its rights but no seat.
- `repairAccess` and the queue seat as the parties say and report `withoutSeats` (a project
  room without its kind); the counts of duplicate and decoy groups are gone, and so is the
  conversion of the ends `projectManager` and `projectMembers` of earlier builds.
- 0.8.0-alpha.3: taking someone out of a role with access (unlinking `who`, or the role of a
  filled party) needs the right to assign roles, checked on the seats before the change, so a holder of
  the manager profile without the seat no longer empties the seat `manager` and takes the project
  over in the same order. `setStepLead`, `addDependency`, `moveStep` and `removeStep` answer
  `projects.not_permitted` to a caller who reads the step but not its project. A writer in an area
  sat among its readers as well (replaced in 0.8.0-alpha.4, below).
  Reopening deletes the group `archived` in one operation; archiving refuses with
  `projects.too_large` a project whose block would not fit into one order. Archiving finds the
  direct holders of seat profiles with the kernel's `query` by room (`query-room`) at the project's
  rooms, its step rooms (read from the steps) and every room lying directly in the project room or
  its read room (made there by hand, or a step room whose step is gone), so the objects in those
  rooms are not bounded any more. Rooms further down and the rooms above the project room (seat
  profiles assigned directly at `projects/archive`, `projects` or the root) are not covered by the
  block. Hooks read a project,
  role or account through a query without its references where they need no reference, which
  makes `createProject`, `cloneProject` and the hooks on parties cheaper for people and roles
  with many references.
- 0.8.0-alpha.3: an object of the module carries no type of another module but a task (with its
  deadline, marker and escalation record), and no second type of the module
  (`projects.foreign_type`); it never becomes a part of another object, through a task's `parent`
  or a folder's `of` (`projects.foreign_part`): parts deleted with their whole run no delete hooks
  of their own, so a manager party, a step or an area deleted that way would go past the module's
  guards. A project whose manager party names nobody lets anyone assign roles only while its seat
  `manager` is empty as well. An area coming to its project, and a party created marked
  `byDefault`, need the right to assign roles.
- 0.8.0-alpha.4, for a kernel that checks the maximum of an end at the link, runs link hooks
  for the links of `sameWholeAs` and copies and delete hooks for parts deleted with a whole of
  another module: `handOverProject` and `moveStep` relink with `link` and `replace: true`; a
  folder moves with a link of its new parent with `replace: true` within the rooms it lies in, and
  with `moveFolder` (written by the module's account, for whoever manages both projects) into rooms
  it does not lie in yet, since no profile of people holds `place`. The guards take a link with `replace` as its unlink and link, judge the new object
  of a create or copy (hook parameter `new`) from the other end, refuse a link at an object the
  module's account does not read, and judge a part deleted with a whole of another module
  (`deletedWith`) as a direct delete; a sub-folder deleted with its folder of projects passes
  after one read, since that folder's delete was judged already.
- Bounds measured on the kernel image of 0.13.0-beta.5 (no seat changed in more than 850 attempts
  of four accounts to gain or take access past the module): archiving estimates 75 statements per
  member of the block, 25 per room looked at and 5 per assignment found there, 5 to 8 % above the
  statements measured, within a budget of 12 000: 150 people in a project without steps or areas
  (about one fewer per step), 60 people with 49 steps, 30 with 66, 10 with 77 (the slowest archive
  measured, 9 329 statements, took 5.7 s; the largest, 10 696 statements, 4.3 to 4.5 s). A change
  of an area seats at most 132 people at once (budget 12 000, an area for 107 parties took 2.9 s;
  the seats past the budget go to the repair queue) and unseats at most 70 (unseating takes about
  78 ms a person, three times as long as seating; `projects.too_large` past that);
  any other change that unseats many people is bounded the same way, while one person's access
  always goes (the seats of the project's rooms at once, the area seats as far as 3.5 s from the
  start of the change go, the rest with the repair queue, which takes such projects first, unseats
  before seats in a sweep over every area within a few runs, one run a minute of up to about 28
  unseats or 60 to 70 seats; in a large project, remove one person per order: the queue then takes
  the area seats off fastest); an area and its entries for more than
  about 60 people go in orders of their own. `moveFolder`, and a folder hung in or moved, take at most 200 sub-folders
  along (`projects.too_many_folders`; 200 in about 4 s); `removeFolder` deletes at most 150
  (`projects.too_large`; 200 took about 8 s). `removeArea` removes an area in one call
  within an estimate of 4 800 statements, about 4.5 s at most (the last call of a removal in parts
  measured 3.9 to 4.5 s on a host of two cores, its parts up to 4.15 s; up to 113 parties, with or
  without a write entry); a larger area goes in parts: each call unseats at most 60 holders of its
  room and answers `done: false`, until the call that fits deletes it (131 people: two calls;
  `cancel: true` takes a removal begun back). A part and `cancel` ask the same rights as the removal
  in one call: the right to assign roles only where the area is someone's only access (earlier
  pre-release builds asked it of every part). Content and parties named for the area beyond what fits are refused
  (`projects.too_large`): move them out first. The kernel's query by room gets slower with many
  objects in a room (about 23 ms a call at 5 000), which adds time to archiving, not statements.
- 0.8.0-alpha.4: **a seat is a role, not a right.** Each seat carries every profile its
  role needs, and a person sits on exactly the seat of their role: in an area room `informed`
  ("Informed", profile `member`) for access read and `editors` ("Editors", profile `contributor`,
  which reads everything there as well) for access write, never both; "General" has `editors`
  (formerly `writers`), the read rooms `informed` (formerly `readers`). The rule holds per holder:
  a person who sits directly on a read seat and through a group on a write seat holds both. The
  manager sits on `manager` of an area room only, also where another party names the manager
  (earlier pre-release builds seated the manager on `informed` or `editors` there as well). A
  role whose access in an area goes from write to read moves its people down: the unseat from
  `editors` first, and the seat on `informed` may follow with the repair queue; where an area
  unseat of one person is left to the queue, that person's seat in that room waits with it. Such a
  change is refused with `projects.too_large` where more than about 70 people lose a seat at once
  (as is any change that takes access away), and its seats past the budget go to the queue. From
  read to write a role moves its people up: each person's unseat from `informed` and seat on
  `editors` go in the same order, or both with the repair queue, never the unseat alone, so that
  nobody is without a seat of the room meanwhile. A move up takes nobody's access and is never
  refused for its size: it counts against the weight of one change as a seat and an unseat (245,
  about 45 moves in one change) and against the call's time as both (about 110 ms), and the time
  is the bound: on a host of two cores 22 to 25 moves went at once in one area (13 for one person
  across 110 areas), and the rest goes with the queue, 9 to 17 moves a run, a minute apart (the
  run's reads take a share of its 2.3 s that grows with the project): a role of 100 people from
  read to write took about 9 minutes, one person across 110 areas about 8. People whose move waits
  keep `informed` meanwhile; people moved down from write to read sit on no seat of the area from
  the change until the queue's next work run seats them on `informed` (about one to two minutes). An editor now holds 4 seats and one per area, and
  an area of up to 113 parties is removed in one call with or without a write entry. A removal
  while the queue has seats open took 2.2 s on a host of two cores for a person in 110 areas,
  about 0.8 s per person with few seats; adding a member then 1.6 s. While the queue sweeps a
  project for unseats it seats nobody as long as the unseats fill its runs: people added meanwhile
  get their area seats after the sweep; `NeedsRepair.unseatsLeft` 1000 means a full round.
- 0.8.0-alpha.4: the permission to assign, change and remove roles is "assign roles"
  (`params.art: "assignRoles"` in `projects.not_permitted`, formerly `appoint`). A cloned step is
  a create like any other: it gets its rooms and seats as a new step and no lead (it no longer
  takes over the first lead of the source step); set it with `setStepLead`.
- 0.8.0-alpha.4: the upgrade hook refuses an upgrade from every version before 0.8.0, every 0.8.0
  pre-release included, while the tenant has a project (`projects.upgrade_unsupported`; see the
  warning above): the seats `readers` and `writers` of earlier pre-release builds are no longer
  declared, and their holders would keep their rights unseen.
- 0.8.0-alpha.5: **a deactivated account holds up nobody.** From kernel 0.13.0-beta.6 on `seat`
  refuses a deactivated account that does not hold the seat yet, and that refusal took back the
  whole change: one deactivated member stopped a new area, a role's move from read to write in an
  area and every run of the repair queue for the project, so everyone else waited for their seats.
  The module now gives a deactivated account no new seat, on every kernel, and writes all others;
  a seat it holds stays until a change takes it away (removing its party, a move down), and a move
  up leaves it on its old seat. Switched on again (`"deactivated": false`), every project in which
  it fills a party goes into the repair queue for its seats (new hook `settleAccount` on
  `base:Account`, at most 50 projects). `setStepLead` naming a deactivated account is still
  refused by the kernel.
- 0.8.0-alpha.5: **a protected project room shows in the repair queue.** A project whose room (or a
  room above it) is protected against writing (kernel 0.13.0-beta.6, `protect`) was passed over
  as out of reach, without a count or a finding. The kernel refuses every write there, the
  module's `NeedsRepair` and finding included, so the run still passes it over, but names it
  apart: `protected` (`{project, room, errorId: "room.protected"}`) and `protectedCount` in the
  answer of a run that finds no other work, and `retryRepair` and `settleFinding` refuse with
  `room.protected` instead of `projects.out_of_reach` (400 from 0.8.0-alpha.6; see there). After `unprotect` the next runs take
  the project up again. Runtime checks C189 and C190 cover both.
- 0.8.0-alpha.6: **switching an account on again gives it its seats.** In 0.8.0-alpha.5 the hook
  `settleAccount` ran but queued no project: it asked the kernel whether the module may write
  `NeedsRepair` of each project, and the kernel answers `write` with a type only for a type the
  object carries, so every project not queued yet was passed over without a trace. The hook now
  asks for the attach (`create`) where the project carries no `NeedsRepair`, and for write and
  detach where it does. A project the module's account writes but may not queue refuses the
  update with `projects.queue_refused` (409) instead of passing silently; a project in a
  protected room or one hung outside `projects` is still passed over, as before.
- 0.8.0-alpha.6: `room.protected` from `retryRepair` and `settleFinding` answers 400, as the
  kernel lets a module answer (400, 404, 409 or 422; 403 becomes 400); the documentation said 403.
  `retryRepair` refuses only a project that carries `NeedsRepair` and `settleFinding` only one
  with a finding: with nothing to write, they answer `queued: false` and `removed: false`, also in
  a protected room.
- 0.8.0: **switching an account on again reaches all its projects.** The hook `settleAccount`
  counts only the projects it actually queues against its limit of 50: closed projects and those
  it passes over no longer use it up, and it reads the account's parties page by page (at most
  500). Where it stops at a limit it answers `more: true`; for the rest run `repairAccess`. A
  project with a step the account leads is queued for the whole repair, so a reactivated lead gets
  the seats that follow the step again (the step's read room, the project's `participants`), also
  without a party in the project. Before it refuses with `projects.queue_refused` the hook holds
  the project and reads it again, and it holds the projects in the order of their IDs. The kernel
  passes the hook no earlier state: an update that writes `deactivated: false` to an account that
  was active already queues its projects too (the queue finds nothing to do there).
- 0.8.0: **a deactivated account does not become a project's manager.** `handOverProject` to such
  an account, and a relink of `who` of the manager party to it, are refused with
  `seat.holder_invalid` (400, `reason: deactivated`), as the kernel refuses its seat; before, the
  hand-over was accepted and left the project without a holder of `manager`. A manager deactivated
  later keeps the project and its seat.
- Not yet: an upload operation for folders (the kernel carries the declaration but has no upload
  route yet); a conversion of projects of earlier builds to seats.

### Changes in 0.7.1

Performance: fewer host reads in hooks; `removeStep` removes fewer dependencies per call. Error
IDs, answers, hooks and the kernel needed (0.13.0-beta.3) are as in 0.7.0.

- `checkPlan`, `checkParties`, `guardPlan` and `settleAccess` read each object about once per call:
  they remember what they read until they write. Where they need one reference of an object (a
  step's project, a project's room), they read that end, not the whole object with all its
  references.
- `checkPlan` checks a new or changed dependency's successor in its call on steps, where the
  kernel names that step anyway (`part`), instead of a second time in its call on dependencies;
  for a dependency type attached to an object that existed already it still checks it there. Two
  dependencies between the same steps are found from the two lists of IDs, without reading each
  dependency.
- What a hook moves into a project's rooms (a cloned step or dependency, a party, a new
  project) moves there in one order per object.
- `removeStep` counts each dependency it deletes as 3 writes of its budget of 50, so a call
  deletes at most 16 of them; a step with many dependencies takes more calls, each much smaller than
  a call before 0.7.1. The `cursor` works as before. For a step with many dependencies the first
  call can still exceed the kernel's time limit (see the known limitation).

### Changes in 0.7.0

Built against kernel 0.13.0-beta.3; the package needs kernel 0.13.0-beta.3 or later, which lists
the features `blockers`, `clone` and `weak-references`, and the component imports `i3cm:module`
0.13.0. CI checks the catalog with `tasks` 0.8.0-alpha.8, the version that kernel bundles, and
`dms` 0.7.0-alpha.22; the kernel's image bundles `dms` 0.5.4, whose document `concerns` still
protect their target.

- From that kernel on a delete keeps the links of what it deletes, and a live reference protects
  its target (`object.referenced` at the end of the order). `removeStep` asks the kernel's
  `blockers` before it writes and right after its deletes, as does `removeFolder`, and refuses with
  `projects.referenced`, naming what is in the way: a live reference that protects its target,
  such as a clone's `clonedFrom`, or a document's `concerns` with `dms` before 0.7.0-alpha.22.
  Weak references (an item's `concerns` and a task's assignees with `tasks` 0.8.0-alpha.8 and
  `dms` 0.7.0-alpha.22) do not stop the removal; the kernel ends those links (see below). A task attached to what the module deletes is taken
  off with the links it holds itself; while other tasks hold links to it (subtasks, occurrences),
  the removal refuses with `projects.task_linked`.
- Frozen items no longer hinder removing a step (`projects.has_frozen_items` is gone), and a closed
  project no longer keeps what it names from being deleted, but for the roles its parties have.
- `cloneProject` copies a project, also an archived or closed one, as a new active project: its
  values, steps, dependencies and parties, with rooms, groups and access of its own, built by the
  create hooks of the copy and of each cloned step and party. Not copied: state types,
  `NeedsRepair`, attachments, the finding, folders and the parties named for a folder
  (folders stay `@notClonable`). The kernel creates every object of a clone in `projects`; the
  hooks move each part into the copy's project room. Tasks at the steps are not copied; copies need
  `tasks` 0.8.0-alpha.4 or later (and one that marks `tasks:Deadline` too, for steps with a
  deadline). With an older `tasks` a task at the project or one of its parts refuses the copy
  (`projects.clone_refused`, `tasks:Task`), as does any type of another module the module may not
  create; refused also while a task at a part has subtasks from an earlier `tasks`
  (`projects.clone_has_subtasks`). A direct clone is refused for anyone who may not assign roles in the
  copy; copies go through `cloneProject`.
- The records of who put a project on hold, cancelled or archived it (`heldBy`, `cancelledBy`,
  `archivedBy`) are weak references: they no longer keep the account from being deleted. Deleting
  the account ends the link, and the state type stays without it. A party's `who` and a step's
  lead still protect their target.
- Module code reads an object its order deleted as the kernel now answers it (`"deleted": true`);
  the module treats that as gone, as it treats `object.not_found`.
- An invited agent's order that would end a group (as `removeStep` does with the step's group
  `lead`) is refused with `grant.reserved` (`reason: delegated`), as every other write of access.
- Moving and placing need the right on one type the object was created with; types attached later
  go along. The module's accounts hold `place` on documents, tasks and steps, the types such
  objects are created with. `fileItem` places a document or task also when it carries a task, a
  deadline or what `tasks` attaches later (`tasks:Open`, `tasks:Escalation`); an item created as
  another type (a mail) is linked but not placed (`subtype`).
- `tasks` 0.8.0-alpha.8 marks a task's `concerns` and assignees weak, `dms` 0.7.0-alpha.22 a
  document's `concerns`: such items that concern a step or folder, or tasks assigned to one of its
  groups, no longer keep `removeStep` or `removeFolder` from deleting it; the kernel ends those
  links. Both operations answer `unassignedTasks`, the number of tasks that lost a group of the
  step or folder as assignee (the module's account counts those it reads, at most 200 per group,
  `unassignedTasksCapped` beyond; `null` when that read fails, which never stops the removal).
  `removeFolder` deletes the groups it made for the folder's parties, whatever other modules
  attached to them, and refuses a group someone else made in the folder's room
  (`projects.folder_not_empty`, `params.groups`). With `dms` 0.5.4, as
  the kernel's image bundles it, a document that concerns a step or folder still stops the
  removal. A clone that leaves a task out also leaves out its deadline, so a step with a
  deadline is copied without it, with any `tasks` that marks `tasks:Task` `@noClone`.

### Changes in 0.6.1

- Before deleting a step, dependency, folder or party, the module takes a task attached to it off
  in the same order, so that the marker `tasks:Open` of `tasks` 0.8 does not stop the delete.
- `guardState` lets the tenant administrator only take `NeedsRepair` off, and `NeedsRepair`
  attached by hand must name every attribute (`projects.needs_repair_incomplete`).
- `resumeProject` and `reopenProject` with nothing to take off refuse whoever may not take the
  state off; an administrator's agent answers as its person does.
- Documented: an agent a person invited changes no access. Where module code would create or end
  an assignment, membership or block for it (archiving, reopening, steps, parties with access,
  handing over, repairs), the kernel refuses with `grant.reserved` and the whole order goes back.

### Changes in 0.6.0

- `createProject` writes the parties it names (another manager, members) as the module's account:
  the kernel fixes a call's rights when it starts, so the caller's new manager rights act only
  from its next call. The upgrade asks before every write and leaves out, and lists, a project
  whose room hangs outside `projects`, so that it never holds the module.
- Folders divide a project, each with a room of its own and access rules per role (plus rights
  only); content without a folder lies in the project's room "General". `removeFolder` removes
  an empty folder or moves its content to "General". The upgrade moves what lies of its own in a
  project room into "General".
- Rights come from profiles and rooms alone. The operations write in the caller's identity what
  the caller may write directly, and the hooks check those writes as they check plain orders; the
  module's granting account acts only in hooks and in `removeStep`, `removeFolder` and
  `repairAccess`. No operation asks whether the caller is a person: each asks for a right of the
  caller's profiles (the manager and administrators hold `freeze` on projects and `delete` on
  steps and folders for that), and an agent with such a right uses it like a person. A second
  module account,
  `clerk`, which never grants, places filed items and moved steps and takes a state type off an
  archived project for the operations. Agents in a project's roles use the other operations like
  people; who attached a state type is linked by the module.
- Closing: `closeProject` freezes an archived project for good, with its parties, steps,
  dependencies and folders; its links show the state of that moment, and work goes on in a copy.
  Whoever holds `freeze` on the project (its manager, an administrator of projects) closes it;
  only the module's clerk freezes. Nothing else freezes the module's objects: project, step and dependency no longer carry
  `@noFreeze`, only `NeedsRepair` does, and a project is not closed while it needs repair.
- The upgrade only queues: it attaches `NeedsRepair` to every project that is not closed, so the
  tenant is unavailable only briefly. The schedule `repairQueue` then converts projects of earlier
  builds (state types for `status`, parties for `projectManager` and `projectMembers`, a removal
  begun turned into an archived project) and reconciles them, one project a minute. A project it
  cannot repair after five attempts gets a finding for administrators of projects (a task with
  the role `projects:admin`); `retryRepair` or `repairAccess` settles it, and `settleFinding`
  takes it off once an administrator has looked at a point the module cannot settle itself.
  Administrators of projects hold no right on tasks any more.

### Changes in 0.5.0

- Needs kernel 0.13.0 (0.13.0-alpha.1 or later). Rights come from groups and assignments at a room per
  project and step, kept in step by the module's hooks; a read room per project and step holds
  what is attached for reading.
- Plan checks (dates, dependencies, rooms, the manager rule) run once per order on its end state,
  as a transaction hook.
- A project's state is a set of types attached to it (`OnHold`, `Cancelled`, `Archived`); its
  progress is computed from its steps. New operations: `holdProject`, `resumeProject`,
  `cancelProject`, `archiveProject`, `reopenProject`, `projectState`.
- Who takes part is a set of parties in roles from a catalog (manager, member, contributor and
  roles of the tenant); `handOverProject` names the next manager. `projectManager` and
  `projectMembers` are deprecated and still count.
- Projects are archived, never deleted; steps are removed in sections within a write budget.
- `repairAccess` reconciles drifted access; `upgradeAccess` brings projects of 0.4.0 over.

## Documentation

The reference documentation is in [docs/](docs/README.md):

| You want to | Read |
|---|---|
| Understand how the module is built, and why | [docs/architecture.md](docs/architecture.md), [docs/decisions/](docs/decisions/README.md) |
| Install it on an instance | [docs/operator/README.md](docs/operator/README.md) |
| Activate it in a tenant and give people rights | [docs/tenant-admin/README.md](docs/tenant-admin/README.md) |
| Use the types, operations and hooks | [docs/developer/types.md](docs/developer/types.md), [docs/developer/operations.md](docs/developer/operations.md), [docs/developer/hooks.md](docs/developer/hooks.md) |
| Understand the views and the Gantt chart | [docs/developer/ui.md](docs/developer/ui.md) |

## Layout

- `i3cm/module.ts` — module manifest: rooms, profiles, the module's account, operations, hooks, filters
- `i3cm/types/` — types; `i3cm/index.ts` re-exports them for other modules
- `i3cm/aspects/` — aspects (views)
- `i3cm/i18n/{de,en}.ftl` — texts
- `i3cm/ui/projects.html` — UI templates and the tool page
- `i3cm/ui/projects.ts`, `i3cm/ui/gantt.ts` — UI components (the Gantt chart)
- `i3cm/ui/lib/` — loading a schedule and the scheduling logic of the chart, without DOM
- `ops/logic/` — operations and hooks (Rust), free of host bindings, with unit tests
- `ops/component/` — the WebAssembly component that connects them to the kernel
- `ops/wit/` — copy of the kernel's WIT world
- `ui-tests/` — tests of the browser code
- `docs/` — reference documentation

## Building and testing

Rust 1.88 or later with the target `wasm32-wasip2`, Node 22.18 or later, and checkouts of the base
and of the modules `tasks` and `dms`. In short:

```sh
cd ops && cargo test -p projects-logic                                   # unit tests
I3CM_BASE=<base> node --import ./ui-tests/setup.mjs --test ui-tests/*.test.mjs   # browser code
```

Building the component, checking with the kernel's type compiler and packing are described in
[docs/developer/building.md](docs/developer/building.md).

## License

Apache-2.0, see [LICENSE](LICENSE).
