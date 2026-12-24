# 0014 — Long work runs in sections within a write budget

- Status: accepted
- Date: 2026-12-16

## Context

Module code has a fixed time per order. Removing a step with many dependencies, removing a project
with many steps, repairing a project with many members, and upgrading a tenant with many projects
touch a number of objects that grows with the data, and so does what the kernel does in their wake:
a deleted room ends the groups, memberships, assignments and placements in it. An order that runs
out of time is refused as a whole. No call of the module should fail for the amount of data it has
to handle.

## Decision

1. `removeStep`, `removeProject` and `repairAccess` work in sections over several calls, the
   lifecycle hook `upgradeAccess` in the kernel's sections (`more`, `state`). Each call estimates
   the writes of each piece of work before doing it and stops before going past a budget of 50
   writes, a starting value until it is measured on a kernel. The first piece of a call is always
   done, so every call makes progress.
2. A call that leaves work answers `done: false` (with a `cursor` where the position cannot be
   read from the data); the caller calls again with the same parameters. Every state between two
   calls is a valid one: a step with fewer dependencies, an archived project with fewer steps, a
   project with part of its access repaired.
3. Every piece of work finds what exists (by the room ends, by the group names), so a piece cut
   short and run again ends in the same state, and a run started over does too.
4. `removeProject` archives the project in its first call, after its checks, so that nobody taking
   part writes while it is taken down; then it deletes steps a few at a time and the project last.
5. The checks before a removal (frozen attachments, content of its own) run in every call, before
   anything is written.
6. The removals estimate what the kernel ends with what they delete (3 per member of a deleted
   group besides a fixed cost). The reconciliation also weighs its reads (a tenth of a write) and
   every piece of work it looks at (a fifth), and splits its work into small pieces with positions
   (each attachment, each step, a page of memberships or of objects to count), so that a section
   reads a bounded amount; the first write of a call always goes through.
7. `expectVersions` is checked by the first call of a removal; later calls carry the answer's
   `cursor` and leave it out, because the first call's writes changed those versions.

## Alternatives considered

- **One order per call, as before:** simple, but a large project cannot be removed or repaired at
  all once it passes the time limit.
- **A schedule that works off a queue in the background:** no caller has to repeat, but the work
  would run apart from the person who started it, and what is still pending would need a state of
  its own.
- **Removing the project first and its steps later:** the steps and rooms would remain without a
  project between the calls, with rights nobody manages.

## Consequences

Callers, the Gantt chart among them, repeat a call until `done`. A removal that stops between two
calls (a frozen item attached meanwhile) leaves an archived project with fewer steps; the removed
steps do not come back. The estimates per kind of object are guesses until measured; a piece of work
that does not split (the last order of a removal ends a group with all its memberships) may still
go past the budget.

**Update of 2026-12-16.** Points 6 and 7 are part of the decision as built. The removals'
estimates include what the kernel ends with a deleted group; the reconciliation reads a bounded
amount per section; and `expectVersions`, which the first call's own writes change, is checked in
full by that first call against the live objects before it writes, and left out by the calls with
`cursor`. A `removeProject` call with `cursor` on a project taken out of the archive meanwhile is
refused, since reopening stops the removal.

**Update of 2026-12-20.** Points 4, 5 and 7 change.

- Point 5: the checks before a removal run in sections of their own, before anything is written,
  instead of over the whole project in every call, which took longer than an order may as projects
  grew. Each call also has a read budget: it starts no further unit once 150 reads are spent. The
  `cursor` carries the phase (after the mark, see point 7): `check:…` while the checks run,
  `move:…` while `removeStep` moves
  what lay only in its rooms, `continue` while deleting. The cursor is no proof that the checks
  ran: each room is read again just before it is deleted, and the call refuses
  (`projects.rooms_not_empty`) when something lies only there. A `check:` cursor of `removeProject`
  that names neither the project nor one of its steps is refused.
- Point 4: `removeProject` archives the project once the checks have passed, as its first write,
  no longer in its first call. Before its last call it ends the memberships of `members` a page per
  call, so that the last order stays small.
- Point 7: `expectVersions` is checked by the first call, and by `removeProject` once more in the
  call that archives, if the caller sends it there too. The other calls with `cursor` leave it
  out, in `removeStep` too.
- Point 7, further: between two calls, the cursor guards the step or the project being removed.
  It carries a mark (`<mark>:<phase>`) of the object's own attributes and own references, all but
  those the removal deletes itself (the step's dependencies, the project's steps); the call that
  archives answers the mark of the archived project. Every call with `cursor` compares it with
  the object before it writes and refuses a mismatch with `version.changed`. The object's
  `_version` cannot serve: the removal's own writes change it, and the version an order gives an
  object is its transaction number, which the kernel takes when the order commits, after the call
  has answered. Within a call, the orders that write the step or project (the one that begins
  the deletion, the one that deletes it) expect its `_version` as the call read it; the kernel
  compares only where an order writes the object, and each call sends at most one order.
  The archive alone does not cover the project: an administrator of projects still writes in it,
  and the checks before it may take several calls. The mark comes back from the caller, so it is a
  guard against changes between calls, not a check of rights: a forged mark makes the call refuse,
  or equals the mark of the object the caller reads anyway.
- Point 7, a reopen: reopening ends a removal for good. The call of `removeProject` in which the
  checks pass writes a fresh value into the project's attribute `removal`, which the mark covers;
  taking the project out of the archive in any way clears it (`reopenProject`, and the hook
  `settleAccess` for a plain order). A cursor from before the reopen is refused, also once the
  project is archived again with nothing else changed; the caller starts again without cursor.
  The alternatives were a counter of reopens or the time of the last status change: a counter
  needs the same new attribute, and the kernel offers module code no time of a change that a
  plain archive would not also renew.
- Point 6, further: each placement that ends with a deleted room, of an item that also lies
  elsewhere, counts as a write. When they cannot fit into one call with the rest of the deletion,
  the removal ends them first, over calls of their own, and deletes the rooms once the rest fits.
  Placements made by a rule or through a whole cannot be ended first; that one order may then go
  past the write budget.

The budgets are the module's own: the kernel counts no writes, but gives an order (and a lifecycle
section) 10 s, at most 1 000 000 filter events, a call depth of 16, and an upgrade at most 10 000
sections. The upgrade, the repair and the removals leave out (or refuse) a project or step out of
the module's reach before writing ([0015](0015-attachments-placed-only-by-the-module.md), update of
[0008](0008-rights-through-room-assignments.md)).

**Update of 2026-12-24.** Projects are no longer deleted ([0016](0016-projects-are-never-deleted-plan-checks-run-as-a-transaction-hook.md)). The removal in sections
applies to steps only (`removeStep`); point 4 (archiving before deleting), the project's attribute
`removal` and `projects.removal_interrupted` belong to the removal of projects and lapse with it.
The attribute stays for projects that earlier development builds left partly removed; reopening
clears it.
