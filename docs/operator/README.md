# Operating the module

The module needs nothing of its own to run: no service, no container, no configuration file, no
database table outside the kernel's. It is a package that the kernel loads. Running the kernel
itself is described in the kernel's
[operator guide](https://github.com/i3cm-org/i3cm-base/blob/main/docs/operator/README.md).

## Requirements

| Requirement | Value |
|---|---|
| Kernel | the 0.11 line, with the module interface `i3cm:module` 0.6.6 or later; server tests ran against 0.11.1 and 0.11.2, CI checks against the 0.11.3 tools |
| Required modules | `base`, `tasks`, `dms` (the kernel brings all three) |
| Languages | German and English texts (`de`, `en`) |
| Configuration | none |
| Storage | only objects in the kernel's database; the Gantt chart's zoom is kept in the viewer's browser |

> **Planned.** Version 0.4.0 does not load on the kernel 0.12 line, which refuses profiles with
> conditions. The design for that line is decided but not built yet; until it is, keep instances
> that run this module on 0.11.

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

Upgrading the package follows the kernel's procedure for modules. One step needs attention:

- **From 0.3:** step rooms made by 0.3 are not linked to their project through `stepRooms`. The
  module accepts them as they are, but the people of the project reach what lies in such a room only
  after the link exists. A tenant administrator or project manager calls `linkStepRooms` once per
  project ([developer/operations.md](../developer/operations.md#linksteprooms)).

## Load and limits

The module's work happens inside orders. Every check reads only the steps and dependencies
concerned; limits for reading are listed in
[developer/operations.md](../developer/operations.md#limits). Very large projects (hundreds of steps
with many dependencies each) can reach the kernel's time limit for module code in `removeProject`,
`removeStep` and the schedule check; the order is then refused as a whole and nothing changes.

## Errors

Orders the module refuses carry error ids starting with `projects.`, each with a hint; the list is
in [developer/operations.md](../developer/operations.md#errors).
