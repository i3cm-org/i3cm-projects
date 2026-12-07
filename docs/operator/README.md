# Operating the module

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
> are built the module refuses every order that triggers them, such as creating or changing a
> project, creating a step or changing who leads it. Keep instances that run this module on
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
comes with the kernel's upgrade to the 0.12 line and is planned as follows; it waits for the kernel:

- The module's hook `upgradeAccess` reconciles every project in sections: it creates the read
  rooms, the missing step rooms, the groups, memberships and assignments, and puts steps and step
  rooms that 0.4.0 left below a former project where they belong. The kernel's placement rules then
  place every step in its step room and every attached item in its read room.
- The assignments of `member`, `manager` and `lead` from 0.4.0 carried conditions and are not taken
  over; the module's own assignments replace them. **`planner` is lost as well:** after the upgrade
  the tenant administrator assigns `planner` and `directory` again
  ([tenant-admin/README.md](../tenant-admin/README.md#who-gets-which-profile)). `admin` is taken
  over.
- Documents and tasks that 0.4.0 moved into a project room with `fileItem` stay there; they count
  as content of the project's own, so their project can no longer be removed, only kept.
- The reference `stepRooms` and the operation `linkStepRooms` are gone.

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
