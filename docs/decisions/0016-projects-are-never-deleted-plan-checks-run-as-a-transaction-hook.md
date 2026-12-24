# 0016 — Projects are never deleted; plan checks run as a transaction hook

- Status: accepted
- Date: 2026-12-24

## Context

Until now a project could be removed with `removeProject`, over many calls with a cursor, a mark
and a write budget ([0014](0014-long-work-runs-in-sections-within-a-write-budget.md)). A delete
function that exists for the rare mistake ends up being used to clean out finished projects, and
with them their history. Finished, cancelled and mistaken projects can be archived instead.

The schedule and room rules ran as hooks of phase `commit`: once per object and hook, with a list
of the events. The kernel's 0.13 line brings hooks of phase `transaction` instead: once per order
and type, with the list of every changed object of that type, the kinds of change (also `part`
when a part of the object changed, and `attach`), and the accounts that wrote each one (`by`).
Such a hook reads the end state as the module's first carrier and only reads. It cannot ask the
rights of the account that wrote.

## Decision

1. Projects are never deleted. The hook `guardDelete` refuses deleting a `projects:Project` for
   everyone, an administrator of projects and the module's own account included
   (`projects.not_deletable`). The operation `removeProject` is gone, and the module's account has
   no right to delete projects. Documents, mails and tasks in a project are deleted on their own,
   by the rules of their modules. Steps are removed as before (`removeStep`).
2. The end-state checks of the plan (dates, dependencies, cycles, same project, rooms and
   placements, the manager rule) run in one transaction hook, `checkPlan`, on
   `projects:Project`, `projects:Step` and `projects:Dependency`. A drag in the chart that moves
   many steps is one order and one check. A changed dependency reaches its successor step as
   `part`. Attaching one of these types to an existing object counts as creating it.
3. The manager rule asks each account the kernel names in `by` for a new project, except the
   module's own; a new project for which the kernel names no account is refused.
4. Rules about the writer's rights (relinking a step needs write on both projects, changing a
   dependency needs write on its successor's project) run in a `before` hook, `guardPlan`, in the
   identity of the frame that writes. Where an operation writes through the module's account, that
   is the module's account; every such operation checks the caller's rights itself before it acts
   as the module's account ([0009](0009-check-the-caller-first-then-act-as-the-module.md)).

## Alternatives considered

- **Keep `removeProject`, for administrators only:** an administrator's clean-out is the very use
  the decision rules out, and the function kept a large amount of code (cursor, mark, budget for
  project rooms) for a rare case.
- **Keep the checks in phase `commit`:** the phase is deprecated, runs once per object, and does
  not see a change of a part as a change of the whole.
- **Check the writer's rights in the transaction hook from `by`:** the module can read groups and
  assignments but cannot evaluate the kernel's rights for another account; the kernel offers no
  `may` on behalf of an account.

## Consequences

A project's data stays, also its name and its parties: a duty to delete a project as a whole
cannot be met, only its contents can be deleted. A project that is done or was created by mistake
is archived. Projects left partly removed by earlier development builds are reopened and repaired
with `repairAccess`.

The plan checks need a kernel with transaction hooks: kernel 0.13.0 (0.13.0-alpha.1 or later). They read each step once per call, and they
check a step's rooms on any link or unlink, since the kernel names the kind of change but not the
end: a step whose rooms drifted out of place blocks such links until it is repaired.
