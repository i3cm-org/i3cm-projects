# 0022 — The repair runs as a schedule in the module

- Status: proposed (to be confirmed)
- Date: 2026-12-24

## Context

Projects of earlier builds carry their state in `status`, their manager and members in
`projectManager` and `projectMembers`, and sometimes a removal begun in `removal`. 0.6.0 converts
them to state types, parties and the room "General" (decisions 0017, 0018, 0019). Up to 0.5.x the
upgrade hook reconciled every project in full inside the upgrade. While a module syncs, the kernel
answers every route of the tenant with `503 tenant.syncing`, so that window grew with the tenant.

Three ways were open:

- **A, a drone with explicit transactions.** A separate process (a drone form the operator
  deploys) takes queued projects by filter lock, works on each in an explicit transaction of the
  kernel and reports a failed attempt with `fail`, so that `@retries` counts it and a final
  failure lands in the kernel's failure list. In the kernel 0.13.0-alpha.1 module code has no
  entry to explicit transactions, `lock` or `fail`, and a transaction refuses rooms, memberships
  and assignments (`tx.unsupported`), which the repair writes.
- **B, a schedule in the module.** The module's own WebAssembly code, run by the kernel every
  minute, one project per run, each run one order.
- **C, all in the upgrade hook,** as up to 0.5.x, with the long 503 window.

## Decision

1. The upgrade hook only attaches `NeedsRepair` to every project that is not closed (one write
   per project). The schedule `repairQueue` (`FREQ=MINUTELY`, as the module's account) does the
   conversion and the reconciliation afterwards, one project per run, as far as the write budget
   goes; a project that does not fit goes on from the position kept on `NeedsRepair`. The hook
   never sends an order the kernel could refuse for rights: a refused order takes back the whole
   upgrade, and the kernel then holds the module (`module.upgrade_pending`) until a later sync
   succeeds. It asks `may` first, and a project the module's account does not reach (its room
   hangs outside `projects`) is left out and listed (`failedItems`, `projects.out_of_reach`);
   the module's roles are created only where `may` allows it, else listed (`roles.missing`).
   `may` answers for rights only: an order refused for another reason (a lock held, a hook of
   another module) still takes back the upgrade; the operator's way out is in the operator guide.
2. Every step of the conversion first looks whether it is done, so a run taken back or cut short
   and run again ends in the same state. `repairAccess` stays the way by hand and runs the same
   steps.
3. A refused order takes back the whole run, so a failure is counted over two orders: one run
   marks the attempt (`attemptAt`), the run in the next minute of the schedule does the work; a run
   two or more minutes after the mark counts the attempt as failed (`failures`, `lastError`) and marks the next one. A project
   or step left out counts the same way, with its error. The count is an order of its own that
   writes only `NeedsRepair`; the finding at the limit follows in runs of its own, so a finding
   that cannot be written does not take the count back. The module's own writes to a project under
   repair (`NeedsRepair` attached, taken off or carried) are not stopped by the room check of
   `checkPlan`: the repair must not fail on what it repairs. Its other writes stay checked.
4. After 5 failures in a row the queue leaves the project to people: it keeps `NeedsRepair`, and
   its finding names the point. A finding is the project's part `tasks:Task` with the role
   `projects:admin`, one line per point, at most one per project; the module takes its points
   out when settled. It is not a failure list of its own. `retryRepair` puts the project back into
   the queue; a complete `repairAccess` settles it. The `tasks` module lets nobody set a task
   with a role to `done` or `cancelled` (`tasks.status_reserved`, the module's carrier included):
   the module that attached it ends it by detaching it. A point the module cannot settle itself
   (an earlier build had begun to remove the project, which is archived instead) is therefore
   settled by the operation `settleFinding`: with the right of `retryRepair`, it takes the finding
   off as the module's account, with all its points, also from an archived project (the block of
   an archived project binds its people, not the module's account). `closeProject` refuses a
   project that still carries a finding (`projects.open_finding`) and names `settleFinding`:
   frozen with the project, a finding could never be settled. The project's versions keep the
   finding. What makes a task part a finding is its role `projects:admin`, which only the module
   sets. A manager, who writes tasks in the project's room, can change its text (subject, origin,
   description) but not that it is a finding: `closeProject` still refuses, and `settleFinding`
   takes it off whatever the text says, answering the points the description still names. A
   point a changed description no longer names is not cleared by the repair; the finding stays
   until `settleFinding`. A manager can neither close a finding (the status is reserved, and the
   manager holds no `delete` on tasks) nor pass a task part of their project off as one. For a
   repair still open (`NeedsRepair` given up), `settleFinding` clears `findingState` as well and
   answers `needsRepair: true`; `retryRepair` or `repairAccess` then finishes it.
5. Administrators of projects hold no right on `tasks:Task` (the agent's decision, to be
   confirmed). They see a finding at the project through this module (the task part of the
   project, `lastError` and `findingState` of `NeedsRepair`, the answers of `repairAccess`,
   `retryRepair` and `settleFinding`) and settle it with `settleFinding`. Whoever holds a profile
   of `tasks` at the root room sees the finding in their task list anyway. A right on every task
   in `projects` would have been wider than the finding needs: the `tasks` module gives the holders
   of a task's role no rights of its own, and profiles take no conditions on attributes.
6. A new version of the module puts the projects the queue gave up on back into it: the upgrade
   clears `failures`, `findingState` and `attemptAt` (answer `requeued`), as the new version may
   mend the cause.
7. A closed project is frozen and takes no type and no finding: the upgrade leaves it out and lists
   it when it is still in an earlier form.

This is the agent's decision, to be confirmed by the project's coordinator. The decision counts
as confirmed once the runtime checks C109 to C115 ([runtime checks](../developer/runtime-checks.md))
have passed on a kernel; until then it rests on unit tests against a model of the kernel.

## Later: way A

The module moves to way A once the kernel lets module code use explicit transactions, and a
transaction may create and end rooms, memberships and assignments. Then each project is converted
in one transaction, and a failed attempt is reported with `fail` and reaches the kernel's failure
list.

## What the kernel does not offer yet

- **Writing to the failure list.** The failure types (`<Type>Failure`) and `base:FailureLog` are
  written by the kernel alone (`failure.kernel_only`, `base.managed`), and the module interface
  (`i3cm:module@0.12.0`) has no `fail` and no `lock`. A project the queue gave up on therefore does
  not appear in `GET /v1/failures`; it shows as `NeedsRepair` with `failures` and as the finding.
- **The error of a failed run.** A refused order takes back the run, so the module cannot keep the
  error; `lastError` names the mark, and the error is only in the kernel's record of the run.
- **Skipping a project whose count fails.** When the order that counts a stale attempt is itself
  refused, the kernel takes back the run, so the same run cannot go on with the next project;
  that project stays first. The count writes only `NeedsRepair`, which makes this rare; a person
  then takes `NeedsRepair` off or calls `retryRepair`.
- **Closing a finding.** A task with a role cannot be closed by anybody; the module offers
  `settleFinding` instead (point 4). A right of the kernel to accept a state by role would let
  people settle findings in their task list.
- **Earlier states.** Earlier builds do not store which state an archived project had before. The
  module interface reads no earlier versions, so the conversion cannot attach both types for a
  project archived while it was on hold or cancelled, unless it carries the other type already.

## Consequences

- The 503 window of the upgrade is one write per project instead of the full reconciliation.
- Each project takes two runs or more; a tenant with many projects is converted over hours. The
  hooks handle both forms meanwhile; a queued project cannot be closed.
- An attempt counts its failure one run late, and only one project is in the queue's hands at a
  time; a project that keeps failing holds the others back until it reaches the limit (about ten
  minutes).
- `repairQueue` refuses an account that may not create rooms in `projects`, the nearest the
  module can tell the schedule's account without impersonating it (impersonating the granting
  account would make the operation one an agent could start). A tenant administrator passes that
  check and then acts in their own identity, with every write checked.
