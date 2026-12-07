# Documentation

> **Status:** 0.5.0 is in development and cannot be used on an instance yet: creating or changing
> projects and steps, moving and removing them, and the upgrade are refused until the module's
> access hooks are built. No released kernel of the 0.12 line exists yet. Use 0.4.0
> ([tag v0.4.0](https://github.com/i3cm-org/i3cm-projects/tree/v0.4.0)) on the kernel 0.11 line.

The `projects` module of i3cm: projects and project steps with their own rooms, dependencies and
milestones, rights derived from who manages, takes part in or leads something, and a Gantt chart
in which steps are moved by drag and drop. This documentation describes version 0.5.0 for the
kernel 0.12 line, which is under development and not released yet. Each page says per feature
whether it is **built** or still **waits for the kernel**: some parts need kernel support for
groups, memberships and assignments in orders, others need placement rules. **Built** means
implemented and unit-tested against a stand-in for the kernel; nothing of 0.5.0 has run on a kernel
yet. Version 0.4.0, the last release, runs on the kernel 0.11 line only.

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

> **Target behaviour of 0.5.0.** On an instance these calls are refused until the module's access
> hooks are built. On 0.4.0 the same calls work in its own form: there the caller also needs the
> profile `manager`, which the tenant administrator assigns by hand.

With a token of an account that holds the profile `planner` (see
[tenant-admin/README.md](tenant-admin/README.md)) and `H="Authorization: Bearer $TOKEN"`; as the
project's manager, the caller then writes the project through the groups the module keeps:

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
