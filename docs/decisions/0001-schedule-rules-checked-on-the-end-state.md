# 0001 — Schedule rules are checked by the server on the end state of every order

- Status: accepted
- Date: 2026-11-29

## Context

Steps and dependencies can be changed in many ways: through the module's operations, the Gantt
chart, a plain `PATCH`, an agent writing files, another module. A rule that only one of these paths
checks is a rule that does not hold. Several changes often belong together (moving a step and its
successors), so a rule checked after each single write would refuse valid plans halfway through.

## Decision

1. The schedule rules (date order, milestones, progress, same project, dependency dates, no
   duplicates, no cycles) are checked in hooks of phase `commit`, on the end state of the order.
2. The hooks run for every order that creates or updates a step, links a step to a project or
   unlinks it, updates a dependency or links one of its ends, whatever sent it.
3. One broken rule refuses the whole order, with an error that names the step, the rule and, for a
   dependency, the earliest allowed start.
4. The hooks read as the module's account, so a rule holds even where the caller cannot read every
   step concerned.

## Alternatives considered

- **Checks only in the operations:** a plain `PATCH` or the chart would bypass them.
- **Checks only in the chart:** the server would accept any plan from any other caller.
- **Checks after each write:** valid changes of several steps would be refused halfway.

## Consequences

The rules hold everywhere, and the chart can send a whole draft as one order. Every change of a
step reads its dependencies, which costs time on very large projects; the module limits how many
dependencies and steps a check reads and refuses beyond that.

**Update of 2026-12-24.** The decision stands. The rules now run once per order and type in the
transaction hook `checkPlan` instead of per object in phase `commit`; a change of a dependency
reaches its successor step as a change of a part. The rules about the writer's rights run before
each write in `guardPlan` ([0016](0016-projects-are-never-deleted-plan-checks-run-as-a-transaction-hook.md)).
