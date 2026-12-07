# Operating the module

> **Status:** 0.5.0 is in development and cannot be used on an instance yet: creating or changing
> projects and steps, moving and removing them, and the upgrade are refused until the module's
> access hooks are built. No released kernel of the 0.12 line exists yet. Use 0.4.0
> ([tag v0.4.0](https://github.com/i3cm-org/i3cm-projects/tree/v0.4.0)) on the kernel 0.11 line.

The module needs nothing of its own to run: no service, no container, no configuration file, no
database table outside the kernel's. It is a package that the kernel loads. Running the kernel
itself is described in the kernel's
[operator guide](https://github.com/i3cm-org/i3cm-base/blob/main/docs/operator/README.md).

## Requirements

| Requirement | Value |
|---|---|
| Kernel | the 0.12 line for 0.5.0; the 0.11 line for 0.4.0 |
| Required modules | `base`, `tasks`, `dms` (the kernel brings all three) |
| Languages | German and English texts (`de`, `en`) |
| Configuration | none |
| Storage | only objects in the kernel's database; the Gantt chart's zoom is kept in the viewer's browser |

The two lines do not mix: 0.5.0 does not load on the kernel 0.11 line, and 0.4.0 does not load on
the kernel 0.12 line, which refuses profiles with conditions, as 0.4.0 uses them.

> **Not released.** Version 0.5.0 is under development. Parts of it wait for kernel features:
> support for groups, memberships and assignments in orders, and placement rules. The manifest
> already declares the hooks that keep a project's groups and assignments, so until their handlers
> are built the module refuses every order that triggers them: creating or changing a project,
> creating a step, changing who leads it or moving it to another project (`moveStep`), deleting or
> removing a project or step (the hook that guards deletes), and the upgrade from 0.4.0 (the
> upgrade hook). Keep instances that run this module on
> the kernel 0.11 line with 0.4.0 until 0.5.0 is released.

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
will come with the kernel's upgrade to the 0.12 line. It is planned as follows and waits for the
kernel; the details will be described with the release:

- The module's hook `upgradeAccess` will reconcile every project in sections: it will create the
  read rooms, the missing step rooms, the groups, memberships and assignments, and put steps and
  step rooms that 0.4.0 left below a former project where they belong. The kernel's placement rules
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
Working in sections within a write budget, which avoids this, waits for the kernel. Moving a step
to another project, and archiving and reopening a project once that is built, make the kernel
recompute the rooms of the moved subtree, which grows with the number of step rooms.

## Errors

Orders the module refuses carry error ids starting with `projects.`, each with a hint; the list is
in [developer/operations.md](../developer/operations.md#errors).
