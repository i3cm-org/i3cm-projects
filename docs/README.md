# Documentation

> **Status:** 0.5.0 is in development and not released. It needs a kernel with transaction
> hooks, which come with 0.13.0. Until that kernel is tagged, the manifest declares `minKernel`
> 0.12.9, so that the module installs on development builds of the 0.13 line; it then moves to
> 0.13.0. Its access hooks, the removal of steps in sections, the repair of drifted access
> (`repairAccess`) and the upgrade from 0.4.0 (`upgradeAccess`) are built: on such a kernel it
> creates, changes and moves projects, puts them on hold, cancels, archives and reopens them (a
> project's state is types attached to it, its progress is computed from its steps), names who takes part as parties in roles of a
> catalog (manager, member, contributor and roles of the tenant), divides a project into
> folders with access rules of their own and a room "General" for the rest, and creates,
> changes, moves and removes steps, keeping their groups and assignments. Projects are archived,
> never deleted. It is
> unit-tested; a first run on a kernel showed findings, and the fixes have not run on a kernel yet. For production use
> 0.4.0 ([tag v0.4.0](https://github.com/i3cm-org/i3cm-projects/tree/v0.4.0)) on the kernel 0.11
> line.

The `projects` module of i3cm: projects and project steps with their own rooms, dependencies and
milestones, rights derived from who manages, takes part in or leads something, and a Gantt chart
in which steps are moved by drag and drop. This documentation describes version 0.5.0 of the
module, for a kernel with transaction hooks (0.13.0; until it is tagged, a development build of the 0.13 line, `minKernel` 0.12.9); 0.5.0 is under development and not released
yet. Each page
says per feature whether it is **built** or **not built yet**. **Built** means implemented and
unit-tested against a stand-in for the kernel; nothing of 0.5.0 has run on a kernel yet. Version
0.4.0, the last release, runs on the kernel 0.11 line only.

Where to start, by what you want to do:

| You want to | Read |
|---|---|
| Understand how the module is built | [architecture.md](architecture.md), then [decisions/](decisions/README.md) for why |
| Install the module on an instance | [operator/README.md](operator/README.md) |
| Activate it in a tenant and give people rights | [tenant-admin/README.md](tenant-admin/README.md) |
| Use or extend the types | [developer/types.md](developer/types.md) |
| Call the operations, understand the checks | [developer/operations.md](developer/operations.md), [developer/hooks.md](developer/hooks.md) |
| Understand the views and the Gantt chart | [developer/ui.md](developer/ui.md) |
| Build, check, pack and test the module | [developer/building.md](developer/building.md) |

The kernel's own documentation explains objects, rooms, profiles, orders and the API:
[i3cm-base/docs](https://github.com/i3cm-org/i3cm-base/tree/main/docs).

## A first project with the API

> **Behaviour of 0.5.0, not yet run on a kernel.** On 0.4.0 the same calls work in its own form:
> there the caller also needs the profile `manager`, which the tenant administrator assigns by
> hand.

With a token of a person's account that holds the profile `planner` (see
[tenant-admin/README.md](tenant-admin/README.md)) and `H="Authorization: Bearer $TOKEN"`; as the
project's manager, the caller then writes the project through the groups the module keeps. Agents
and drones cannot call these operations
([decision 0013](decisions/0013-granting-operations-only-on-a-persons-request.md)):

```sh
# create a project managed by yourself; the answer names the project and its room
curl -s -H "$H" -H 'Content-Type: application/json' -X POST \
  $SERVER/v1/modules/projects/ops/createProject \
  -d '{"name": "New office", "projectManager": "<your account id>"}'

# add two steps and a dependency between them
curl -s -H "$H" -H 'Content-Type: application/json' -X POST \
  $SERVER/v1/modules/projects/ops/addStep \
  -d '{"project": "<project id>", "name": "Plan", "start": "2027-01-04", "finish": "2027-01-15"}'
curl -s -H "$H" -H 'Content-Type: application/json' -X POST \
  $SERVER/v1/modules/projects/ops/addStep \
  -d '{"project": "<project id>", "name": "Move", "start": "2027-01-18", "finish": "2027-01-22"}'
curl -s -H "$H" -H 'Content-Type: application/json' -X POST \
  $SERVER/v1/modules/projects/ops/addDependency \
  -d '{"predecessor": "<id of Plan>", "successor": "<id of Move>"}'
```

Moving `Move` to start before `Plan` finishes is now refused with `projects.schedule_violated`,
whether the change comes from an operation, the Gantt chart or a plain `PATCH` of the step.
