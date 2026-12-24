# 0017 — A project's state is types attached to it; its progress is computed

- Status: accepted
- Date: 2026-12-24

## Context

A project kept its state in one stored attribute `status` (`planned`, `active`, `on_hold`, `done`,
`cancelled`, `archived`). Two kinds of value were mixed in it. `planned`, `active` and `done` follow
from the steps, and hooks kept them in step ([0006](0006-project-status-follows-steps-only-to-done.md)):
a redundant copy that must be written on every change of a step. `on_hold`, `cancelled` and
`archived` are decisions of people, and the one attribute could not hold two of them at once (an
archived project that had been on hold lost that). Who decided, when and why was left to the
version history.

The kernel lets an object carry further types: a type with `@requires` is attached to an existing
object and taken off again, attaching runs the type's `create` hooks and taking off its `delete`
hooks, and named filters on the host type read the attached type's attributes by name.

## Decision

1. The decisions are types attached to the project: `projects:OnHold`, `projects:Cancelled`,
   `projects:Archived`, each with when, by whom and why. While attached, a type is the record; once
   taken off, the project's versions keep it. `projects:NeedsRepair` (`@noFreeze`) marks repair
   work still to do; for now it is only declared.
2. The progress is computed and stored nowhere: `none` without steps, `planned` while no step is
   active or done, `active` once one is and another one is still open, `done` when none is open
   any more. A project whose steps are all cancelled counts as `planned`: no step was begun or
   done, and cancelling the project is a decision of its own. `state()` is the progress overlaid
   by on hold, cancelled and archived, in this rank.
   Until the kernel computes such values inside views, the data source `projectState` computes
   both per project; the hooks that wrote a done step's progress and the project status are gone,
   and the chart shows a done step as complete.
3. On hold only on a project that is neither cancelled nor archived; cancelled never taken off
   (work goes on in a copy) and not on an archived project nor on one on hold (`cancelProject`
   ends the hold first); archiving sets the block and hangs the
   project room below `projects/archive`, as before. The hook `guardState` (phase `before`) checks
   these rules and who may change a state (the manager or an administrator of projects, for
   `NeedsRepair` only an administrator) for every way of writing. The operations `holdProject`,
   `resumeProject`, `cancelProject`, `archiveProject` and `reopenProject` check the caller first and
   act as the module's account, so that state changes also work while the block of the archive
   stops the manager.
4. The room of an archived project is moved by the hook `settleAccess`, not by a placement rule: a
   rule triggers only on an attribute or a data end of its own type, and a rule on the attached type
   cannot reach the project's room end.
5. The attribute `status` stays, deprecated and optional, until the projects of earlier builds are
   converted. New projects leave it empty. Until then `on_hold`, `cancelled` and `archived` in it
   count as the type of that name, next to the types attached; the operations that end such a state
   clear the value. `guardState` keeps it from bypassing the rules: only the module's account
   writes a value, `cancelled` is never cleared, `archived` and `on_hold` only by the manager or an
   administrator of projects.

## Alternatives considered

- **Keep the stored status:** one value cannot hold two decisions, and the derived part needs hooks
  on every change of a step.
- **Compute the progress in the view:** a view groups and filters only by stored attributes of the
  entry type; it cannot count the steps of a project by their status.
- **A placement rule for the archive room on the attached type:** not possible, see point 4.

## Consequences

The view **Projects** is no longer grouped by status: a grouping rule needs an attribute of the
entry type. Clients ask `projectState` per project; the Gantt chart shows the state in its toolbar. The named filters `activeProjects` and
`archivedProjects` read the attached types and, for old projects, the deprecated value; whether a
project is done they compute from its steps. A tenant's projects of earlier builds keep working
unconverted.

**Update of 2026-12-24.** From 0.6.0 the state operations attach and take off the types in the
caller's identity; only `reopenProject`, and `resumeProject` on an archived project, act through
the clerk, which never grants. `settleAccess` links who attached a type
([0020](0020-rights-from-profiles-and-rooms-operations-are-comfort.md)).

**Update of 2026-12-24.** From 0.6.0 an archived project can be closed for good with
`closeProject`: frozen with its parts, its state is `closed`. `NeedsRepair` keeps `@noFreeze` and
holds such a project open ([0021](0021-projects-are-frozen-only-when-closed.md)).
