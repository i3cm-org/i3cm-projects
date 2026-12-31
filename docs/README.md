# Documentation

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

The `projects` module of i3cm: projects and project steps with their own rooms, dependencies and
milestones, rights derived from who manages, takes part in or leads something, and a Gantt chart
in which steps are moved by drag and drop. This documentation describes version 0.8.0 of the
module, released (the kernel's folders, access areas and seats, for kernel 0.13.0-beta.5 or later;
no upgrade from 0.7.0), and the release before it, 0.7.1 for kernel 0.13.0-beta.3 (folders are new in 0.6.0; 0.5.0 to 0.6.1 run on a kernel with
transaction hooks: 0.13.0, 0.13.0-alpha.1 or later). Each page
says per feature whether it is **built** or **not built yet**. **Built** means implemented and
unit-tested against a stand-in for the kernel; the runtime checks show what has run on a kernel.
Version 0.4.0 runs on the kernel 0.11 line only.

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
project's manager, the caller then writes the project through the groups the module keeps. From
0.6.0 the operations write in the caller's identity, so an agent account in the same roles calls
them as well
([decision 0020](decisions/0020-rights-from-profiles-and-rooms-operations-are-comfort.md)):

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
