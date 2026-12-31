# 0013 — Operations that grant through the module's account run only on a person's own request

- Status: superseded by [0020](0020-rights-from-profiles-and-rooms-operations-are-comfort.md)
- Date: 2026-12-16

## Context

Several operations make or end memberships, assignments or the block of the archive through the
module's account, directly or through the hooks their orders set off: creating a project or step
creates its groups and assigns profiles to them, moving a step moves its group between projects,
removing deletes groups, reopening ends the block. On the kernel 0.12 line granting rights is
meant for people: a module operation that grants through its account is to say that it runs only
for people, and the kernel refuses such a grant in the order of an invited agent. An agent that could create projects would create groups and assignments, and so hand
out rights, on its own.

## Decision

1. The operations that grant through the module's account carry `humanOnly`: `createProject`,
   `addStep`, `moveStep`, `removeStep`, `removeProject`, `reopenProject` and `repairAccess`.
2. The kernel runs them only on a person's own request. Agents and drones cannot call them
   (`operation.human_only`), so they cannot create, move or remove projects or steps through these
   operations.
3. `addDependency` and `fileItem` grant nothing and stay open to agents, within the agent's own
   rights. Plain writes of the plan, such as moving a step's dates in the Gantt chart, stay open
   as well.
4. The hooks are not marked; they run in whatever order sets them off.
5. A test of the manifest checks that exactly these operations carry `humanOnly`.

## Alternatives considered

- **Leave the operations open to agents:** an agent could hand out rights through the module's
  account without a person deciding it.
- **Build rooms and groups lazily, outside the order that creates a project:** a project would
  exist for a while without its rights, and something would have to finish the work later.

## Consequences

Through these operations, only a person starts a project or step. Agents keep working inside
existing projects: they change dates, add dependencies and attach documents and tasks as far as
their rights reach.

The mark closes only the operations, not every way in. A plain order that creates a project, links
a step to its project or links a member still sets off the hook `settleAccess`, which grants as the
module's account. The kernel refuses that grant with `grant.reserved` only in the order of an
invited agent. A drone or a module's agent account that holds `planner` can still create a project
by a plain order, and the module then builds its groups and assignments. Who may name members, the
manager and leads is checked by the module whoever writes
([developer/hooks.md](../developer/hooks.md#who-may-assign-roles)); keeping `planner` away from such
accounts is the tenant administrator's part.

**Update of 2026-12-24.** `removeProject` is gone ([0016](0016-projects-are-never-deleted-plan-checks-run-as-a-transaction-hook.md)); the person-only operations
are `createProject`, `addStep`, `moveStep`, `removeStep`, `reopenProject` and `repairAccess`.

**Update of 2026-12-24 (state types).** `archiveProject` sets off the block of the archive and runs
only on a person's own request as well; `holdProject`, `resumeProject` and `cancelProject` grant
nothing and are open to agents
([0017](0017-project-state-is-attached-types-progress-is-computed.md)).

**Update of 2026-12-24 (superseded).** From 0.6.0 rights come from profiles and rooms, and the
operations write in the caller's identity
([0020](0020-rights-from-profiles-and-rooms-operations-are-comfort.md)). Only `removeStep`,
`removeFolder` and `repairAccess` still run only on a person's own request; the kernel itself keeps
invited agents from granting.
