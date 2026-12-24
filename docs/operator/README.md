# Operating the module

> **Status:** 0.5.0 is in development and not released. It needs a kernel with transaction
> hooks, which come with 0.13.0. Until that kernel is tagged, the manifest declares `minKernel`
> 0.12.9, so that the module installs on development builds of the 0.13 line; it then moves to
> 0.13.0. The released kernel 0.12.9 is not enough: without transaction hooks the plan
> checks do not run. Before any use, check that `checkPlan` appears in the kernel log (runtime check C64). Its access hooks, the removal of steps in sections, the repair of drifted access
> (`repairAccess`) and the upgrade from 0.4.0 (`upgradeAccess`) are built: on such a kernel it
> creates, changes, moves, archives and reopens projects, and creates, changes, moves and removes
> steps, keeping their groups and assignments. Projects are archived, never deleted. It is
> unit-tested; a first run on a kernel showed findings, and the fixes have not run on a kernel yet. For production use
> 0.4.0 ([tag v0.4.0](https://github.com/i3cm-org/i3cm-projects/tree/v0.4.0)) on the kernel 0.11
> line.

The module needs nothing of its own to run: no service, no container, no configuration file, no
database table outside the kernel's. It is a package that the kernel loads. Running the kernel
itself is described in the kernel's
[operator guide](https://github.com/i3cm-org/i3cm-base/blob/main/docs/operator/README.md).

## Requirements

| Requirement | Value |
|---|---|
| Kernel | a kernel with transaction hooks (0.13.0; until it is tagged, a development build of the 0.13 line, `minKernel` 0.12.9) for 0.5.0; the 0.11 line for 0.4.0 |
| Required modules | `base`, `tasks`, `dms` (the kernel brings all three) |
| Languages | German and English texts (`de`, `en`) |
| Configuration | none |
| Storage | only objects in the kernel's database; the Gantt chart's zoom is kept in the viewer's browser |

The two lines do not mix: 0.5.0 does not load on the kernel 0.11 line, and 0.4.0 does not load on
the kernel 0.12 line, which refuses profiles with conditions, as 0.4.0 uses them.

> **Not released.** Version 0.5.0 is under development. The hooks that keep a project's rooms,
> groups and assignments are built, and so are the placement rules, archiving and reopening,
> removing in sections within a budget, repairing drifted groups and assignments
> (`repairAccess`) and the upgrade from 0.4.0 (`upgradeAccess`). A first run on a kernel of the
> 0.12 line showed findings; the fixes have not run on a kernel yet. Kernel 0.12.9 is to fix two
> things the module meets (local names across one order, and unique names after a deletion); see
> [developer/building.md](../developer/building.md#prerequisites). Keep instances that run this module on the kernel 0.11 line with 0.4.0
> until 0.5.0 is released.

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

Upgrading the package follows the kernel's procedure for modules. The upgrade from 0.4.0 to 0.5.0
comes with the kernel's upgrade to the 0.12 line, which runs per tenant the module's `upgrade` hook
first and then the placement rules for the stock. The hook is **built** and unit-tested against
0.4.0-shaped data; try it on a copy of an instance first.

- The module's hook `upgradeAccess` reconciles every project, by ID, and each project's steps, by
  ID: it creates the read rooms, the missing project and step rooms, the groups, memberships and
  assignments; it hangs step rooms that 0.4.0 left below a former project below the step's project
  room now, and makes every project, step and dependency lie of its own in its project room only,
  so that the manager of the former project no longer writes a moved step. The module's placement
  rules then place every step in its step room. Items at `attachments` get the module's own
  placement in the read room from the hook.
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
- The hook works in sections within a budget of its own, as the kernel provides for lifecycle hooks
  (`more` and `state`). The kernel gives each section at most 10 s and a run at most 10 000
  sections. **While the module syncs, the whole tenant is unavailable:** every route of the tenant
  answers `503 tenant.syncing`, not only those of `projects`. If the hook fails, the kernel holds the
  module: its routes answer `409 module.upgrade_pending`, the rest of the tenant works again. The
  next sync (the operator's `POST /v1/operator/modules/sync`) resumes from the mark of the last
  committed section. A section run twice, or a run that starts over after a newer version
  arrives, ends in the same state. Frozen
  items are only placed; the kernel leaves out what would change a frozen object.
- When it is done, the hook answers `{projects, steps, created, ended, moved, legacyFiled,
  orphanRooms, strandedItems, duplicateGroups, decoyGroups, failed, failedItems,
  duplicateGroupIds, keptGroupIds}`. `legacyFiled` counts documents and tasks that lie only in a project's room
  or step rooms: those 0.4.0 moved there with `fileItem`, and those created there (the module cannot
  tell them apart). They stay there and lie nowhere else, so their project can no longer be removed,
  only archived. `orphanRooms` counts rooms that belong
  to no project or step, such as step rooms of steps deleted in 0.4.0 and rooms of deleted projects;
  they stay, readable as before, and an administrator can remove them by hand. `decoyGroups` counts
  groups that carry the name of one of the module's groups but lie elsewhere; they block the
  module's group of that name; the tenant administrator removes them, and an administrator of
  projects (`projects:admin`) runs `repairAccess` for the project concerned.
- **Failed projects.** One broken project does not stop the upgrade: a project whose reconciliation
  fails with an error of the module or of a read, and a step that breaks a schedule rule (for
  example it ends before it starts), are left out and the hook goes on. So is a project or step
  whose room, read room or own placement lies outside the module room `projects`, where the
  module's account cannot move or remove (`projects.out_of_reach`); it is left out before anything
  of it is written, its attachments included. The tenant administrator hangs the room back below
  `projects` first. `failed` counts them, `failedItems` lists the first 50 as
  `{project, step, errorId}`. For each, mend the cause (correct the step's dates, remove a decoy
  group), then have an administrator of projects (`projects:admin`) run `repairAccess` with that
  `project` until it answers `done: true`. A refused order, or an error after a piece of work
  has written, cannot be caught this way: the hook ends with `projects.upgrade_failed`, and the
  module is held (`409 module.upgrade_pending`); see the kernel's operator guide for a pending
  upgrade. To find the project,
  read the error's `params`: `project` is its ID, `step` the step in progress (if any), `position`
  where the hook stood, `errorId` and `cause` the original error. Mend that project (for example
  its dates or a decoy group), then sync again (`POST /v1/operator/modules/sync`); the hook resumes
  from its mark and finds what is done.
- **Kernels up to 0.12.8.** A repair or upgrade that recreates a group deleted earlier (for example
  after a removal) fails there with `value.not_unique`, because the kernel keeps the unique name
  of the deleted group. In the upgrade this shows as `projects.upgrade_failed`, and the module is
  held. Kernel 0.12.9 is to fix this.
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
`repairAccess` and the upgrade hook work in sections within a budget of the module's own (50 writes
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
