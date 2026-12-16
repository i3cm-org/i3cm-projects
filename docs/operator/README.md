# Operating the module

> **Status:** 0.5.0 is in development and not released. It needs kernel 0.12.4 or later. Its
> access hooks are built: on such a kernel it creates, changes, moves, archives, reopens and
> removes projects and steps, keeping their groups and assignments. It is unit-tested but has not
> run on a kernel yet. The upgrade from 0.4.0 (`upgradeAccess`) is not built yet, so an instance
> with 0.4.0 data cannot move to 0.5.0. For production use 0.4.0
> ([tag v0.4.0](https://github.com/i3cm-org/i3cm-projects/tree/v0.4.0)) on the kernel 0.11 line.

The module needs nothing of its own to run: no service, no container, no configuration file, no
database table outside the kernel's. It is a package that the kernel loads. Running the kernel
itself is described in the kernel's
[operator guide](https://github.com/i3cm-org/i3cm-base/blob/main/docs/operator/README.md).

## Requirements

| Requirement | Value |
|---|---|
| Kernel | the 0.12 line, 0.12.4 or later, for 0.5.0; the 0.11 line for 0.4.0 |
| Required modules | `base`, `tasks`, `dms` (the kernel brings all three) |
| Languages | German and English texts (`de`, `en`) |
| Configuration | none |
| Storage | only objects in the kernel's database; the Gantt chart's zoom is kept in the viewer's browser |

The two lines do not mix: 0.5.0 does not load on the kernel 0.11 line, and 0.4.0 does not load on
the kernel 0.12 line, which refuses profiles with conditions, as 0.4.0 uses them.

> **Not released.** Version 0.5.0 is under development. The hooks that keep a project's rooms,
> groups and assignments are built, and so are the placement rules, archiving and reopening. Not
> built yet: the upgrade from 0.4.0 (`upgradeAccess`; the module refuses the upgrade hook),
> repairing drifted groups and assignments (`repairAccess`), and removing in sections within a
> write budget. Keep instances that run this module on the kernel 0.11 line with 0.4.0 until
> 0.5.0 is released.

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
comes with the kernel's upgrade to the 0.12 line. It is **not built yet**: the module refuses the
upgrade hook, so an instance with 0.4.0 data cannot move to 0.5.0. It is planned as follows; the
details will be described with the release:

- The module's hook `upgradeAccess` will reconcile every project in sections: it will create the
  read rooms, the missing step rooms, the groups, memberships and assignments, and put steps and
  step rooms that 0.4.0 left below a former project where they belong. The module's placement rules
  will then place every step in its step room and every attached item in its read room.
- The profiles change shape. In 0.4.0 `member`, `manager`, `lead` and `planner` carry conditions,
  which the 0.12 line refuses; reading accounts moves from `planner` into the new profile
  `directory`. The module's own assignments will replace those of `member`, `manager` and `lead`.
  Which assignments of 0.4.0 the kernel's upgrade carries over will be described with the release;
  plan to assign `planner` and `directory` again afterwards
  ([tenant-admin/README.md](../tenant-admin/README.md#who-gets-which-profile)).
- Documents and tasks that 0.4.0 moved into a project room with `fileItem` will stay there and lie
  nowhere else, so their project can no longer be removed, only kept.
- The reference `stepRooms` and the operation `linkStepRooms` are gone in 0.5.0.

## Load and limits

The module's work happens inside orders. Every check reads only the steps and dependencies
concerned; limits for reading are listed in
[developer/operations.md](../developer/operations.md#limits). Very large projects (hundreds of steps
with many dependencies each) can reach the kernel's time limit for module code in `removeProject`,
`removeStep` and the schedule check; the order is then refused as a whole and nothing changes.
Working in sections within a write budget, which avoids this, is not built yet. Moving a step to
another project, and archiving and reopening a project, make the kernel recompute the rooms of the
moved subtree, which grows with the number of step rooms.

## Errors

Orders the module refuses carry error ids starting with `projects.`, each with a hint; the list is
in [developer/operations.md](../developer/operations.md#errors).
