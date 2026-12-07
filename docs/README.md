# Documentation

The `projects` module of i3cm: projects and project steps with their own rooms, dependencies and
milestones, rights derived from who manages, takes part in or leads something, and a Gantt chart
in which steps are moved by drag and drop. This documentation describes version 0.5.0 for the
kernel 0.12 line, which is under development and not released yet. Each page says per feature
whether it is **built** or still **waits for the kernel**: some parts need kernel support for
groups, memberships and assignments in orders, others need placement rules. Version 0.4.0, the last
release, runs on the kernel 0.11 line only.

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

With a token of an account that holds the profiles `planner` and `admin` (see
[tenant-admin/README.md](tenant-admin/README.md)) and `H="Authorization: Bearer $TOKEN"`. Once the
module keeps the project's groups and assignments, which waits for the kernel, the manager named in
the project needs no profile of its own:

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
