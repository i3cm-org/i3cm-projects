# 0027 — Completed projects are protected rooms, not a block of the module

- Status: accepted (0.9.0-alpha.1, amended in 0.9.0-alpha.2, for kernel 0.13.0-beta.7)
- Date: 2027-01-02
- Updates [0017](0017-project-state-is-attached-types-progress-is-computed.md),
  [0021](0021-projects-are-frozen-only-when-closed.md),
  [0026](0026-seats-of-room-kinds-replace-the-modules-groups.md)

## Context

Up to 0.8.0 an archived project was kept read only by the module itself: a group of its own,
`projects:<project id>:archived`, held the profile `archived` (a block on writing, creating and
deleting) at the project room and every area room, with everyone taking part as a member, and the
project room hung below `projects/archive`. Archiving had to find every seat holder and every
direct holder of a seat profile in the project's rooms, so it was bounded (`projects.too_large`,
about 150 people), reopening deleted the group, and every change of seats while the project was
archived had to keep the group in step. The block bound only those it named: a direct assignment
made after archiving, or one at a room above, was not covered until the next repair.

The kernel 0.13.0-beta.7 protects rooms against writing (`protect`, `unprotect`; features
`room-protect`, `host-room-protection`, `object-protected-by`): under a protection nobody writes,
creates, deletes, places, moves or freezes an object that lies only in protected rooms, the
module's accounts and hooks included, seats and assignments there stay as they are, and `may`
answers `false`. A module's accounts hold `protect` on the module's own rooms. The rest of an
order acts on the new state at once.

## Decision

1. Completing a project (`closeProject`, shown as "Complete"; the type `Archived`) protects its
   project room and the room of each of its areas in the same order (hook `settleAccess`). The read
   room below `projects/attached` stays open. The project room stays below `projects`. The group
   `archived` and the move below `projects/archive` are dropped; so is the size bound of
   archiving.
2. Reopening (`reopenProject`, and `resumeProject` on a completed project) lifts the protection and
   takes `Archived` off as the clerk in one order, after checking the caller's role from the
   assignments; the hook queues the project for the whole repair (reason "after reopening").
3. Archiving for good (`archiveProject`, shown as "Archive") freezes the project with its parts and
   protects it again (in two calls from 0.9.0-alpha.2, see 10); documents and tasks are not frozen.
4. Where the module has to write under its own protection (the repair queue, `repairAccess`,
   `retryRepair`, `settleFinding`, `handOverProject`, the new `removeParty`), it lifts the
   protection and sets it again in the same transaction, as one of its accounts. The kernel lifts a
   protection only for the handle that lifted it, so the change goes in the very order that lifts
   and sets it: `handOverProject` and `removeParty` write the caller's change as the clerk after
   checking the caller. Its own protection is that of a project carrying `Archived` whose project
   room itself is protected with nothing protected above it. Any other protection is left alone
   and named.
5. The order that first protects a project's rooms marks it at `Archived` (`protectedAt`). A
   marked project whose project room someone lifted counts as reopened: `projectState` says
   `protectionLifted`, the repair queue takes `Archived` off, `closeProject` protects it again,
   `archiveProject` refuses it. Only the project room counts: an area room lifted alone is protected
   again. An archived project without the mark was never protected by the module and is
   protected, never reopened. Whenever `Archived` goes, the protection of every room of the
   completion goes with it.
6. Every other operation refuses a change to a completed project with `projects.completed` (409)
   before the kernel would; `room.protected` passes through as 403.
7. The repair queue converts a project archived by 0.8: the group ends with its memberships and
   assignments, the rooms are protected; a room below `projects/archive` stays there while the
   project stays completed, and moves below `projects` when it is reopened. The room and the
   profile `archived` stay in the manifest for that, assigned by nobody. A project closed before
   0.9.0 keeps its group and stays as it is.
8. `upgradeAccess` passes over completed projects (it cannot write there), counts and lists them,
   and answers its counts as the hook's `report` (feature `hook-report`).
9. (0.9.0-alpha.2) The operations are named for what they do, as the surface names them:
   `closeProject` completes ("Complete", reversible, protects; `archiveProject` up to 0.8.0),
   `archiveProject` archives for good ("Archive", freezes; `closeProject` up to 0.8.0). The error
   `projects.archived` becomes `projects.completed`, `projects.closed` becomes `projects.frozen`;
   no old id comes back with another meaning. A swapped pair of names in an API stays a trap for
   every later caller, and nothing deployed depends on the old ones yet. The type names stay
   (`Archived`, `archivedBy`, …): projects frozen under 0.8.0 carry them and cannot change.
10. (0.9.0-alpha.2) Archiving for good takes two calls. The kernel freezes what an order marked at
    the end of the whole call and checks each part against the protection as the call's caller
    read it when the call began; lifting the protection within the call does not count for the
    parts, so `[unprotect, freeze, protect]` is refused for every project with parts
    (`room.protected`, art `freeze`). The first call lifts the protection, asks `may` whether the
    project freezes now, marks `freezingSince` at `Archived` and queues the freeze (`NeedsRepair`,
    reason `archiving`); the second call, or the repair queue in a later run, takes that off,
    freezes and protects again. The queue takes the archiving back (protected again) where its
    freeze was refused, so the protection is never left lifted for long.

## Alternatives considered

- **Protecting only the project room:** the area rooms lie below `projects/folders`, beside the
  project room, so the content filed into areas would stay writable in a completed project.
- **Keeping the module's block beside the protection:** two mechanisms for one state, with the size
  bound and the gaps of the block kept.
- **Moving the project room below `projects/archive` and protecting that room once:** the area
  rooms would still need their own protection, and a move of every room is a cost that buys
  nothing the protection does not give.

## Consequences

- Between the two calls of `archiveProject` the project's rooms are not protected: people who
  write there may write for that time (at most a few minutes where nobody calls again), through
  the module's operations as well; what they write is frozen with the project or stays read only
  under the protection set again. A kernel that checked the parts against the protection as the
  freezing handle sees it would let one call do it.

- Completing and reopening cost the same whatever the project's size; nobody taking part, and no
  assignment made later or elsewhere, writes in a completed project.
- The module's own writes under the protection are bracketed by `unprotect`/`protect` in one
  transaction; a failed call leaves the protection as it was.
- The hooks pass a completed project by; the repair after reopening catches up. Seats cannot be
  added to a completed project, only taken away or handed over.
- A tenant administrator's own protection of a project room stops the module there as before,
  and lifting the protection of a completed project by hand reopens it.
