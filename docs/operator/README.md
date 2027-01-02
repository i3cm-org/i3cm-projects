# Operating the module

> **Status:** 0.9.0 for kernel 0.13.0-beta.7 or later: completed projects are protected by the
> kernel's room protection, archiving freezes them (see the
> [tenant administration guide](../tenant-admin/README.md#completed-and-archived-projects)); 0.8.0
> for kernel 0.13.0-beta.5 brought folders, access areas and seats. The rest of this box describes
> 0.7.1 for kernel 0.13.0-beta.3 (features
> `blockers`, `clone` and `weak-references`), after 0.6.1 (kernel 0.13.0, 0.13.0-alpha.1 or later,
> which brings transaction hooks), 0.6.0 (folders) and 0.5.0. 0.7.0 adds live references that
> protect their target, weak records of who changed a project's state, and copies of projects
> (`cloneProject`); 0.7.1 makes its hooks and `removeStep` cheaper. 0.7.0 is unit-tested and has
> passed its runtime checks, except those under the known limitation below, on a kernel
> 0.13.0-beta.3 test tenant, fresh and upgraded from 0.5.0; 0.7.1 is unit-tested and has passed its runtime checks on a kernel
> 0.13.0-beta.4 test tenant, fresh and upgraded from 0.5.0, without a timeout.
> Before any use, check that `checkPlan` appears in the kernel log (runtime check C64). Its access hooks, the removal of steps in sections, the repair of drifted access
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

The module needs nothing of its own to run: no service, no container, no configuration file, no
database table outside the kernel's. It is a package that the kernel loads. Running the kernel
itself is described in the kernel's
[operator guide](https://github.com/i3cm-org/i3cm-base/blob/main/docs/operator/README.md).

## Requirements

| Requirement | Value |
|---|---|
| Kernel | 0.13.0 (0.13.0-alpha.1 or later) for 0.5.0 to 0.6.1; 0.13.0-beta.3 or later, with the features `blockers`, `clone` and `weak-references`, for 0.7.0 and 0.7.1; for 0.8.0 0.13.0-beta.5 or later, additionally with the features `folders`, `room-kinds`, `seats`, `link-replace`, `get-with` and `query-room`; the 0.11 line for 0.4.0 |
| Required modules | `base`, `tasks`, `dms` (the kernel brings all three) |
| Languages | German and English texts (`de`, `en`) |
| Configuration | none |
| Storage | only objects in the kernel's database; the Gantt chart's zoom is kept in the viewer's browser |

The two lines do not mix: 0.5.0 does not load on the kernel 0.11 line, and 0.4.0 does not load on
the kernel 0.12 line, which refuses profiles with conditions, as 0.4.0 uses them.

> **Older releases.** 0.5.0 to 0.6.1 never ran on a kernel with data; use 0.7.0 or 0.7.1 on kernel
> 0.13.0-beta.3 or later. The upgrade of 0.4.0 data is built, but it was tested only from 0.5.0:
> keep instances with data on the kernel 0.11 line with 0.4.0 until you have tried the upgrade on a
> copy of the instance.

## Installing

Installing a package is the operator's task; activating the module in a tenant is the tenant
administrator's ([tenant-admin/README.md](../tenant-admin/README.md)). Both, and signing, are
described in the kernel's
[modules.md](https://github.com/i3cm-org/i3cm-base/blob/main/docs/developer/modules.md)
("Packaging and signing", "Installing", "Activation") and
[tenants-and-modules.md](https://github.com/i3cm-org/i3cm-base/blob/main/docs/operator/tenants-and-modules.md).

Released packages are signed by the release workflow. An unsigned package, for example one packed
locally ([developer/building.md](../developer/building.md#packing)), is installed only by an
instance started for development.

## Upgrades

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

Upgrading the package follows the kernel's procedure for modules. The upgrade from 0.4.0 to 0.5.0
comes with the kernel's upgrade to the 0.12 line, which runs per tenant the module's `upgrade` hook
first and then the placement rules for the stock. The hook is **built** and unit-tested against
0.4.0-shaped data; try it on a copy of an instance first.

From 0.6.0 the upgrade hook only queues the work, and a schedule of the module
does it afterwards ([decision 0022](../decisions/0022-the-repair-runs-as-a-schedule-in-the-module.md)):

- The module's hook `upgradeAccess` puts the module's roles into the catalog, then attaches
  `projects:NeedsRepair` (`repairReason` `upgrade`, or `upgrade from before 0.5.0`) to every
  project that is not closed, by ID, in sections of at most 50 attachments. That is one write per
  project, so the upgrade, and the time the tenant answers `503 tenant.syncing`, stays short.
- The module's schedule `repairQueue` runs every minute in every tenant as the module's account
  `projects:system`, one project carrying `NeedsRepair` per run, in one order. A run marks an
  attempt (`attemptAt`); the next run does the work: it converts a project of an earlier build
  (a removal begun, the deprecated `status`; up to 0.8.0-alpha.1 also `projectManager` and
  `projectMembers`), then
  reconciles it in full as `repairAccess` does, as far as the write budget goes. A project that
  does not fit goes on in later attempts from the position kept in `position`, one each minute
  (a section marks the next attempt). A work run stops starting new work after 3 s, well below
  the kernel's 10 s per call (`module.timeout`). Done, it takes
  `NeedsRepair` off. Each project therefore takes two minutes or more; a tenant with many projects
  is converted over hours, and the hooks of the new version handle both forms meanwhile. A project
  carries `NeedsRepair` until then and cannot be closed.
- A failed attempt counts in `failures` and `lastError`. A refused order takes back everything its
  run wrote, the count included, so the count is written by the run after it: an attempt whose
  mark lies two or more minutes back did not finish (the run in the minute after the mark is the
  one that works). The error of such a run is in the kernel's record of the
  schedule's runs, not in `lastError`. The same `lastError` ("did not finish") appears when no run
  came in the minute after the mark at all, for example while the scheduler was down: the attempt
  is counted all the same, and the next one goes on. A project or step left out (`projects.out_of_reach`, a step
  that breaks a schedule rule) counts as a failure with its error in `lastError`. A project whose
  room is protected against writing (kernel 0.13.0-beta.6 on) is passed over without a count, since
  nothing can be written there: the run's answer lists it in `protected` (`room.protected`, the
  room), and it waits until the protection is lifted. A deactivated account holds up no run: it
  gets no new seat until it is switched on again. After 5 failures
  in a row the queue leaves the project: it keeps `NeedsRepair` (`findingState` `pending`), and
  the next two runs write its finding (a `tasks:Task` part of the project with the role
  `projects:admin`, see below) with the point `repair` (`findingState` `raised`). If that cannot be
  written, `findingState` is `failed` and `lastError` says why; the count stands either way. After
  a failure the queue works on the project in smaller pieces, so that a large project is not given
  up for its size. Mend
  the cause, then have an administrator of projects run `retryRepair` (back into the queue) or
  `repairAccess` with that `project` until `done: true`; either ends with `NeedsRepair` taken off
  and the point gone.
- **Findings.** What the conversion cannot settle becomes a finding for people, not a list of its
  own: the project gets the part `tasks:Task` with the role `projects:admin`, status `open`,
  origin `projects` and one line per point in its description (`- [repair] …`, `- [removal] …`);
  a project carries at most one. Whoever holds the role in `tasks` sees it in the role's views.
  The module takes a point out when it is settled, and the task off when no point is left. A
  project that carries a task part of someone else gets no finding; the point goes to
  `NeedsRepair.lastError` instead. The module tells its finding by origin, role and subject, which
  does not guard against someone writing the same values on purpose.
  Projects the queue gave up on are **not** entered into the kernel's failure list (`GET
  /v1/failures`): module code cannot write there (see the decision).
- **Closed projects** are frozen and take no type: the upgrade leaves them out before it writes
  (`closed` counts them), and the kernel would leave out such a write anyway (`frozenSkipped`). A
  closed project still in the form of an earlier build is listed in `closedUnconverted`; neither
  the conversion nor a finding reaches it. `archiveProject` refuses such projects, so only data
  frozen by other means can show up there.
- The hook answers `{projects, queued, alreadyQueued, requeued, closed, closedUnconverted,
  closedUnconvertedCount, failed, failedItems}`; `failedItems` lists projects it could not read.
  The kernel keeps what the sync reported per module; read the answer of the upgrade hook there
  (the operator's module sync report, see the kernel's operator guide), in particular
  `closedUnconvertedCount` (all of them) and `closedUnconverted` (the first 50 IDs), and
  `failedItems`: a project whose room hangs outside `projects` is listed there with
  `projects.out_of_reach` and left out, so that the upgrade never holds the module; hang its room
  back below `projects` and have an administrator of projects run `repairAccess` for it. `roles`
  names module roles the upgrade could not create (`missing`) or found outside `projects/roles`
  (`outside`).
- **When the repair schedule rests.** The kernel lets a schedule's generator rest after three
  failed runs in a row, and then the repair queue stops for every project. The module passes over
  projects out of reach and counts a failed attempt in the run after it, so its own causes do not
  bring that about; a `before` hook of another module that refuses every write to one project
  does. To recognise it: `GET /v1/generators` shows the generator `schedule:repairQueue` of
  `projects` with `state: resting`, a `notice` with the last error and `failures` 3; the generator's
  own view (`GET /v1/generators/{id}`, with its last runs) names the error and, in its `params`, the
  project. Mend the cause if you can, or take that project out of the queue by hand: run
  `repairAccess` for it as an administrator of projects (with `project`, repeated while it answers
  a `cursor`), or detach its `projects:NeedsRepair` as the tenant administrator or an
  administrator of projects. To queue a project again by hand, attach `projects:NeedsRepair`
  naming every attribute (`repairReason`, and `attemptAt`, `failures`, `lastError`, `position`,
  `findingState` as `null`): the kernel brings back the values a type had when it was attached to
  the object before, an old mark or count included. Then resume the
  generator with `POST /v1/generators/{id}/resume`.
- **When the module answers `module.upgrade_pending` after an upgrade.** The kernel holds a module
  whose sync failed, for that tenant, until a later sync succeeds (the kernel's operator guide,
  "When a sync fails"). Read the server log for `module sync failed`: it names the tenant, the
  error and its `params` (for example `rights.denied` with the `op` and `type`; an
  `integrity.violated` with `cardinality.violated` at `projects:Project.generalRoom` came from
  0.6.0-alpha builds, which required that room of projects made before it; update to a later
  build). Mend the cause
  (for an object out of reach: hang its room back below `projects`), then repeat the sync with
  `POST /v1/operator/modules/sync`, or restart the server; the upgrade runs again from the start
  and ends in the same state. Reads go on meanwhile.

What the conversion and the reconciliation do, project by project (each step finds what is done,
so a run taken back or cut short and run again ends in the same state):

1. a removal begun by an earlier build: `removal` cleared, `Archived` attached, the point
   `removal` in the finding; the removal is not continued;
2. `status` `on_hold`, `cancelled` or `archived`: the state type attached (`at` the time of the
   conversion; `by` stays empty, since the module's account wrote it), then `status` cleared. A
   type the project carries already stays, so an archived project that carries `OnHold` keeps
   both. Which state an archived project had before is not stored by earlier builds and cannot be
   recovered;
3. up to 0.8.0-alpha.1: `projectManager` and `projectMembers` became parties in the roles
   `projects:manager` and `projects:member`, and the groups followed the parties. From
   0.8.0-alpha.2 these ends derive from the seats, and an upgrade from an earlier build with
   projects is refused ([Upgrades](#upgrades));
4. the room "General" is created and what lies of its own in the project room and is not of the
   plan (documents, mails, tasks) moves there; steps, dependencies and the project stay.

The reconciliation as in 0.5.0:

- **Items linked through `concerns`.** In 0.4.0 the members of a project read the documents and
  tasks whose `concerns` names the project or one of its steps (conditions of the profiles). 0.5.0
  shares for reading only through `attachments`
  ([decision 0015](../decisions/0015-attachments-placed-only-by-the-module.md)). So that members
  keep reading them, the upgrade from a version before 0.5.0 links each such item, once, at `attachments` of that project or step and
  places it in its read room (the module's own placement); `created` counts these links. After the
  upgrade a new link at `concerns` shares nothing: link the item at `attachments`, or use
  `fileItem`.
- The type `projects:Project` gains the optional attribute `removal`, which the module sets while
  a removal is under way. The sync adds it; existing projects have none, and nothing needs to be
  migrated.
- The hook works in sections, as the kernel provides for lifecycle hooks (`more` and `state`). The
  kernel gives each section at most 10 s. **While the module syncs, the whole tenant is
  unavailable:** every route of the tenant answers `503 tenant.syncing`, not only those of
  `projects`. Since 0.6.0 this window holds only the queuing, one write per project. If the hook
  fails, the kernel holds the module: its routes answer `409 module.upgrade_pending`, the rest of
  the tenant works again; the next sync (`POST /v1/operator/modules/sync`) resumes from the mark of
  the last committed section. A run that starts over ends in the same state.
- `repairAccess` without `project` counts what the module rooms hold: `orphanRooms` (rooms that
  belong to no project or step, such as step rooms of steps deleted in 0.4.0; they stay, and an
  administrator can remove them by hand), `strandedItems`, and (from 0.8.0-alpha.2) `withoutSeats`, the projects whose
  project room is missing or has no kind; up to 0.8.0-alpha.1 it counted `decoyGroups` instead.
- **Kernels up to 0.12.8.** A repair or upgrade that recreates a group deleted earlier (for example
  after a removal) fails there with `value.not_unique`, because the kernel keeps the unique name
  of the deleted group. Kernel 0.13.0, which 0.5.0 needs, has this fixed.
- The profiles change shape. In 0.4.0 `member`, `manager`, `lead` and `planner` carry conditions,
  which the 0.12 line refuses; reading accounts moves from `planner` into the new profile
  `directory`. The module's own assignments replace those of `member`, `manager` and `lead`. The
  kernel's upgrade does not carry over assignments of profiles whose conditions were dropped and
  lists them; assign `planner` and `directory` again afterwards
  ([tenant-admin/README.md](../tenant-admin/README.md#who-gets-which-profile)). `admin` had no
  condition and is carried over.
- The reference `stepRooms` and the operation `linkStepRooms` are gone in 0.5.0.

## Load and limits

The module's work happens inside orders. Every check reads only the steps and dependencies
concerned; limits for reading are listed in
[developer/operations.md](../developer/operations.md#limits). The kernel gives each order, and
each section of a lifecycle hook, at most 10 s; it counts no writes. `removeStep`,
`repairAccess`, the schedule `repairQueue` and the upgrade hook work in sections within a budget of the module's own (50 writes
per call, and for the removals no further unit once 150 reads are spent; starting values until
measured on a kernel), so that
neither the checks before a removal nor the deletion grow with the project in one call. Adding a
step costs the same in a large project as in a small one. What still grows is listed in
[developer/operations.md](../developer/operations.md#sections-and-the-write-budget). Moving a step to
another project, and archiving and reopening a project, make the kernel recompute the rooms of the
moved subtree, which grows with the number of step rooms.

## Errors

Orders the module refuses carry error ids starting with `projects.`, each with a hint; the list is
in [developer/operations.md](../developer/operations.md#errors).
