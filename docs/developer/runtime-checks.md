# Runtime checks on a real kernel

This is the test plan for running `projects` on a real kernel. From 0.8.0-alpha.2 the seats of
room kinds replace the module's groups
([decision 0026](../decisions/0026-seats-of-room-kinds-replace-the-modules-groups.md)): the checks
below expect seats where they concern a build of 0.8.0-alpha.2 or later (C1, C5, C7, C17, C84,
C130 and [Seats](#seats-080-alpha2) are written for seats). A check that names one of the
module's groups other than `archived`, a decoy or a duplicate group (C53, C55 and the like)
applies to builds up to 0.8.0-alpha.1 only; on a later build, read "group `x`" as "seat `x`" of the
room named, or skip it where it is about decoys and duplicates. The unit tests in
`ops/logic/src/tests.rs` already cover the logic against an in-memory stand-in for the kernel (see
[building.md](building.md#testing)). This plan names what only a real kernel can show: what its
cascades cost, how its placements, locks and lifecycle sections behave, and whether the rights
come out as planned.

From 0.9.0 a completed project is protected by the kernel's room protection instead of the group
`archived` and its block, the operations are named for what they do (`closeProject` completes,
`archiveProject` archives for good, in two calls), and the error ids `projects.archived` and
`projects.closed` became `projects.completed` and `projects.frozen`
([decision 0027](../decisions/0027-completed-projects-are-protected-rooms.md)). The checks above
[Completed and archived projects](#completed-and-archived-projects-090) that complete, archive or
reopen a project (C105 to C108, C153, C154 and the like, among them the group `archived`,
`projects.too_large` for `closeProject` and answers in one call of `archiveProject`) describe builds
up to 0.8.0; on 0.9.0, the section below replaces them.

## Setup

- A kernel build of the 0.13 line (transaction hooks) with its embedded PostgreSQL.
- The bundled modules `tasks` 0.6.0 and `dms` 0.5.4.
- `projects` 0.5.0: a package built and packed from the branch `build-0.5.0` as described in
  [building.md](building.md). It is unsigned; the kernel must accept unsigned packages.

Accounts and assignments. All persons hold `projects:directory` unless stated.

| Account | Kind | Assignments and role in the fixture |
|---|---|---|
| `owner` | person | `projects:planner`; manager of project P |
| `second` | person | `projects:planner`; manager of project Q, member of P |
| `mem` | person | member of P |
| `lead1` | person | lead of step S1 |
| `lead2` | person | lead of step S2 |
| `outsider` | person | no relation to any project |
| `padmin` | person | `projects:admin` at the module room `projects`; takes part in no project |
| `tadmin` | person | the kernel's tenant administrator |
| `nodir` | person | `projects:planner` without `projects:directory` |
| `agent` | agent account | `projects:planner`; for the person-only checks |
| `drone` | drone | `projects:planner`; for the person-only checks |

Fixture: project P created by `owner` (manager `owner`, members `mem` and `second`), with steps S1
(lead `lead1`) and S2 (lead `lead2`) and the dependency S1 → S2. Project Q created by `second`. Each
check starts from this fixture unless it says otherwise.

Operations are called with `POST /v1/modules/projects/ops/<name>`. A "plain order" is an order sent
to the kernel directly, not through an operation of the module.

When a check fails, report the order (or the operation call with its parameters), the full answer
and the kernel log for that order.

## Priority checks

These feed open questions about the kernel. Run them first, C89 (below) before all of them.

### R1. Write budget, weights and the kernel's section cap

The budgets are the module's own; the kernel counts no writes. Its limits are 10 s per order and
per lifecycle section, 1 000 000 filter events, a call depth of 16, and 10 000 sections per
lifecycle hook and run. The module stops each call or section before a budget of 50 writes, and the
removal of a step starts no further unit once 150 reads are spent. It estimates the cost of its
writes with fixed weights: deleting a step counts 10 plus 3 for its lead, a dependency 1, a moved
placement or room 1. The repair
and the upgrade count each operation 1, each read 0.1 and each piece of work looked at 0.2. These
are estimates. The kernel allows at most 10 000 sections per lifecycle hook and run
(`module.too_many_sections`).

Steps:

1. Create a project with 500 steps, each with a lead, and 499 dependencies (a chain).
2. Measure `closeProject` and `reopenProject`, `addStep` and one change of
   `projectMembers`, each on this project.
3. Call `removeStep` on ten of its steps, each again with the `cursor` of each answer until
   `done: true`.
4. Build a second tenant with 60 projects, one of them with 500 steps, and make the project
   access need work (for example delete the group `lead` of many steps by hand). Upgrade the module
   so that the lifecycle hook `upgradeAccess` runs (install a repack of the same build with a higher
   version, or use the harness's own way to trigger the upgrade hook).
5. While the upgrade runs, call any operation of the module, and an operation of `tasks`.

Record for each call or section: the number of calls or sections, `removedDependencies`, the writes the kernel counted for the order (including cascades), and the
time.

Expected:

- Archive and `reopenProject` each make one assignment change in the module and take less than
  2 s, including the move of the room subtree. `addStep` and the member change take less than 2 s,
  and `addStep` takes as long on the 500th step as on the 10th.
- No call of `removeStep` takes more than 5 s. Every state between two calls is readable and
  valid (a step with fewer dependencies).
- The upgrade runs in sections, none longer than 10 s; the large project spreads over several
  sections; the number of sections stays well below 10 000.
- During the upgrade the whole tenant is unavailable: every route answers `503 tenant.syncing`,
  those of `tasks` too. A module held after a failed run answers `409 module.upgrade_pending`; the
  next sync (operator `POST /v1/operator/modules/sync`) resumes from its mark.

Report the measured numbers even when everything passes: they fix the budget and the weights.

### R2. The module's own placement in a read room

An item comes into a read room only by a placement of the module's own (origin `own`), made by the
hook `settleAttachments` when the item is linked at `attachments`, or by `fileItem`. A link at
`concerns` places nothing in a read room. Unlinking at `attachments` ends only the module's
placement in the read room; other placements of the item stay.

Steps:

1. `mem` creates document D in the room `dms` and sets its `concerns` to P. Check with `get` that
   D lies only in `dms`.
2. `owner` links D at `P.attachments`. Check with `get` that D has one placement in P's read room,
   origin `own`; `mem` and `second` read D through it.
3. `owner` calls `fileItem` with a second document D2 (write from `dms`) to P, then links D2 at
   `P.attachments`, then unlinks it again.
4. `owner` unlinks D from `attachments`.

Expected: after step 3, D2 lies in `dms` and the project room, no longer in the read room. After
step 4, D lies only in `dms`; `second` no longer reads it. Each unlink ends exactly one placement.

### R3. A queue run whose order is refused

Since 0.6.0 the upgrade hook only attaches `NeedsRepair`, and the work runs in the schedule
`repairQueue`, one project per run. A refused order takes back the whole run, the count of the
attempt included; the next run finds the old mark and counts the failure (C111, C112). Record what
the kernel keeps of a failed run of a schedule (its record of runs, the error, whether the schedule
rests after repeated failures as generators do after three), and whether a failed run delays the
next one. This feeds the wish to the kernel for `fail` from module code, so that a failed attempt
reaches the kernel's failure list.

### R4. More than 500 child rooms below `projects`

Steps: as `tadmin`, create 600 rooms directly below the module room `projects` that are no
project's room. As `padmin`, call `repairAccess` without `project`, repeating with `cursor` until
`done: true`. Add up the counts.

Expected: nothing is written. `orphanRooms` counts at most 500 of these rooms, because the module
looks at the first 500 child rooms the kernel lists. Record the number reported. This feeds a wish
to the kernel for paging through child rooms.

## Acceptance cases

Each case is: action → expected. "Plain order" means not through an operation. Cases marked
"unit tests, skip" are covered by the unit tests and cannot be seen from outside.

### Create and roles

- C1. `owner` calls `createProject` naming `owner` as manager → project room (kind
  `projects:project`) with the seats `manager` (`owner`), `members`, `participants`, the read room
  (`projects:attached`, seat `informed`) and "General" (`projects:general`, seat `editors`); the
  kernel shows `projectManager` `owner`, derived from the seat; the project lies only in its
  project room; `owner` writes P, `mem` reads it, `outsider` gets 404.
- C2. `owner` creates a project (a) with `mem` as manager, (b) with a group `owner` is not in,
  (c) with a group `owner` is in; (a) and (b) also as plain orders → (a), (b)
  `projects.not_permitted` and nothing is left; (c) works. `padmin` may do all three.
- C3. `second` creates a project by plain order inside P's project room → `projects.foreign_room`,
  nothing is left.
- C4. Person only (0.5.0): `agent` and `drone` call `createProject`; an agent with write on P calls
  `addStep`, `moveStep`, `removeStep`, `reopenProject` → `operation.human_only`
  each time. An agent invited by `owner` links `outsider` at `P.projectMembers` in a plain order →
  refused by the hook with `grant.reserved`; `outsider` is no member. `addDependency` and
  `fileItem` work for an agent with enough rights. From 0.6.0 no operation answers
  `operation.human_only` (decision 0023); the operations ask for rights of profiles instead, see C99
  to C108 and C116.
- C5. `owner` calls `addStep` with lead `lead1` → step room (kind `projects:step`) with `lead1` on
  its seat `lead`, `stepLead` derived as `lead1`; the step read room (`projects:stepAttached`) with
  `lead1` on `informed`; `lead1` on `participants` of the project room; the step lies of its own in
  the project room only. A member whose role only reads the plan calls `addStep` or `setStepLead`
  → `projects.not_permitted`.
- C6. Structure at the first link of a step (order of `stepProject` and `stepLead`, group names
  per project) → unit tests, skip.
- C7. `owner` leaves the seat `participants` of P's project room by a plain order (`unseat`, which
  the kernel allows any holder) and `tadmin` takes `lead1` off it → `owner` still manages P (the
  seat `manager` stays); `lead1` no longer reads the plan. `owner` calls `addStep` on P → works,
  and seats the new lead on `participants`; `lead1` stays off until `padmin` runs `repairAccess`
  for P, which seats `lead1` again (`created`, `ended` and `moved` do not count seats). Up to
  0.8.0-alpha.1: deleting P's group `participants` gave `projects.group_missing`.
- C8. `lead1` loads P in the Gantt → reads the project, both steps and S1 → S2; moves S1; moving
  S2 gives `rights.denied`; cannot change P.
- C9. `lead1` changes `lag` of S1 → S2, changes a dependency whose successor is S1, and deletes
  one → all refused (`projects.not_permitted` or `rights.denied`). `owner` may.
- C10. In S2's step room lie a task, a document with an image and a sub-room → `lead1` reads and
  writes in S1's step room; in S2's they read none of it (404) and create nothing; they still read
  S1 → S2.
- C11. A document without `concerns` in P's project room, a `dms:Image` in a step room → `mem`
  reads both, writes neither.
- C12. `owner` writes a document and a task with a deadline in a step room → works; the rendition
  is refused (`rights.denied`); the document's image works.
- C13. `mem` and `owner` try `move`, `place`, `remove` on a document in P's project room →
  `rights.denied`.
- C14. `tadmin` takes a document out of P's project room (it still lies elsewhere) → `mem` no
  longer reads it.

### Assigning roles

- C15. `owner` unlinks `mem` from `projectMembers` → `mem` reads neither P, its step rooms nor
  anything attached.
- C16. `owner` hands `projectManager` to `second` (unlink `owner` and link `second` in one order)
  → `second` writes P, `owner` does not and cannot take it back.
- C17. `tadmin` assigns the profile `manager` to `outsider` at P's project room, without
  a seat `manager` (up to 0.8.0-alpha.1: without membership in the group `manager`). From
  0.8.0-alpha.2 `projectManager` and `projectMembers` are derived from the seats (a link there
  answers `attribute.derived`); the way in is the parties. `outsider` in plain orders: creates a
  party of the member role naming himself; links himself at `who` of the manager party with
  `"replace": true`; unlinks
  `who` `owner` of the manager party and links himself in the same order; unlinks `who` of
  `mem`'s party alone; unlinks the role of `mem`'s party and links the contributor role; sets the
  lead of S1 with `setStepLead` → each time `projects.not_permitted` with `params.art: "assignRoles"`
  (from 0.8.0-alpha.3 also for the unlinks, which 0.8.0-alpha.2 let through); no seat changes,
  `owner` stays on `manager`, `mem` on `members`. A plain link of `who` beside the filled one
  (without `replace`) is refused by the kernel first, on kernels that check the maximum at the
  link: `integrity.violated` with `cardinality.violated`; the module's check is reached with
  `replace` (as in C179). `mem` may set a step's lead only where they write the step. `padmin`
  may do all of it; an account with `projects:admin` only as a masked copy, or at a room beside
  P, may not. Project R whose seat `manager` is empty because `owner` took itself off it, while
  its manager party still names `owner`: `outsider` with write on R links itself at `who` of the
  manager party with `replace` → `projects.not_permitted` (`params.art: "assignRoles"`; a plain link
  beside `owner`: the kernel's `cardinality.violated`): neither an empty seat nor a
  missing room opens a project while a manager party names someone (see
  [hooks.md](hooks.md#who-may-assign-roles) and C168); with write on a step of R but not on R itself,
  `outsider` names no lead of that step (`projects.not_permitted`).
- C18. `owner` hands `stepLead` of S1 to `lead2` → `lead2` writes S1 and reads its step room;
  `lead1` reads neither the step room nor the plan.
- C19. Hand-over by the lead: (a) P without `leadMayHandOver`: `lead1` hands S1 to `lead2` →
  `projects.not_permitted` with `art: "assignRoles"`, `lead1` stays in `lead`. (b) `owner` sets
  `P.leadMayHandOver = true`; `lead1` cannot set it (`rights.denied`). `lead1` hands S1 to `lead2`
  in one plain order: first the link of `lead2`, then the unlink of himself → works; `lead2` is in
  `lead`, `lead1` is not, reads neither step room nor plan, and cannot take S1 back. On a fresh
  fixture `lead1` tries the other sequence (the unlink of himself first) → `projects.not_permitted`,
  nothing written. (c) With the flag set, `lead1` hands over S2 → refused.
  (d) `createProject` with `leadMayHandOver: true` sets it; a non-boolean value gives
  `projects.bad_params`.
- C20. A group G with `outsider` linked at `projectMembers` → `outsider` reads P; removed from G,
  they no longer read it, and nothing is written on P.
- C21. `nodir`, manager of their own project, tries to add `mem` as member and to name a lead; a lead
  without `projects:directory` in a project with `leadMayHandOver = true` tries to hand over →
  all refused (404 at the carrier); with `projects:directory` they work.

### Foreign rooms

- C22. `second` links `Q.room` or `Q.attachedRoom` to a room of P, also together with an `update`
  and with a room created in the same order; `tadmin` tries the same → refused by the kernel with
  `placement.end_reserved`.
- C23. The module's own rule against a carrier's order doing the same → unit tests, skip.
- C24. `owner` creates a step by plain order directly in S1's step room → `projects.foreign_room`.
- C25. A new dependency lies in the successor's project room only → unit tests, skip.

### Moving steps

- C26. `second` is manager of P and Q (through a group with `owner`); S1 has no dependency.
  `moveStep` S1 to Q → step room and read room hang below Q; S1 no longer lies in P's project
  room; members of Q read the step room's content, members of P no longer do; `lead1` reads Q's
  plan, not P's. With a dependency: `projects.schedule_violated`.
- C27. As C26, then `owner` alone becomes P's manager again → `owner` neither reads nor writes S1.
- C28. `owner` (only P) calls `moveStep` to Q; `lead1` and `second` relink `stepProject` in plain
  orders → `projects.not_permitted`; `rights.denied` for both plain orders.
- C29. Order of the operations inside `moveStep`, a step placed only through its project,
  `lead` leaving and joining `participants` → unit tests, skip.

### Attaching and placing

- C30. `mem` sets `concerns` of their document D in `dms` to S1 → D lies only in `dms`, nobody of P
  but `mem` reads it. `owner` links D at `S1.attachments` → D also lies in S1's read room; `lead1`,
  `owner` and `second` read D, `lead2` does not; nobody of P except `mem` writes D. The same with a
  task with a deadline.
- C31. `tadmin` tries `remove` on the module's placement in the read room → refused. Then `owner`
  unlinks D from `attachments` → the placement is gone, `lead1` no longer reads D.
- C32. `outsider` sets `concerns` of their document to P → 404.
- C33. `fileItem`: (a) `owner` with D (write from `dms`) to P → D lies in the project room, the
  read room and still in `dms`; every manager of P writes D; `placed: true`. (b) `lead1` with their
  own document to S1 → placed in the step room. (c) `owner` without write on the item →
  `projects.not_permitted`. (d) `owner` with a document in Q's room attached to P → they read it,
  does not write it.
- C34. A mail (a document that also carries the mail type), document part writable by `owner`;
  `fileItem` to P → `placed: false, reason: "subtype"`; the mail is not in the project room; `mem`
  reads the mail part by no path. The same mail where `owner` cannot read the mail part and that
  lies outside `projects` → also `reason: "subtype"`.
- C35. Frozen items: mail M frozen and not linked; document D3 with `concerns` to P, then frozen.
  `fileItem` M to P → linked at `P.attachments`, M lies in the read room, `mem` reads the document
  part, `reason: "frozen"`; read on M is enough for `owner`. `fileItem` D3 →
  `{linked: true, placed: false, reason: "frozen"}`, D3 is linked at `P.attachments` and lies in
  P's read room (its `concerns` alone places nothing). `mem` cannot set `attachments`. `owner` links at `attachments` an object of which
  they cannot read one of the five readable types → `projects.not_permitted`.
- C36. Attachments on a step before and after `stepProject` is linked → unit tests, skip. The
  module's own placement and `fileItem` on one item → priority check R2.

### Removal

- C37. A task lying only in S2's step room; `owner` calls `removeStep` S2 → the task lies in the
  project room; step, dependency, step room, read room and group `lead` are gone; `moved` is 1. A
  document lying only in S2's read room → afterwards it lies directly in `projects/attached`, not
  in the project room; nobody taking part reads it; `repairAccess` counts it in `strandedItems`.
- C38. `owner` calls `removeStep` S1 → S1 → S2 is gone, S2 is unchanged. A step with 120
  dependencies (60 on each side) → several calls until `done`; the step disappears only in the
  last; each earlier answer has `done: false` and a cursor (here `<mark>:continue`, the same mark
  in each); the `removedDependencies` add up to 120. A first call with an outdated version in
  `expectVersions` → `version.changed`, nothing written. A follow-up call with `cursor` and the
  same `expectVersions` works. `cursor: "x"` and `cursor: "continue"` (no mark) →
  `projects.bad_params`. A step S3 with 70 dependencies: the first call answers `done: false` and
  `<mark>:continue` (50 dependencies deleted); then `tadmin` places a document into S3's step
  room, lying only there; the next call with that cursor reaches the rooms and answers
  `projects.rooms_not_empty` naming it, nothing written (the remaining 20 dependencies still
  exist).
- C38c. Up to 0.6.x (kernel before 0.13.0-beta.1), not yet run: a step S4 with 70 dependencies;
  the first `removeStep` call answers `<mark>:continue`; then `tadmin` links a frozen document to
  S4 through `concerns`; the next call with that cursor → refused (`object.frozen`), nothing
  written by that call. From 0.7.0 see C129: a live document linked meanwhile is refused with
  `projects.referenced`, a frozen one no longer hinders.
- C38d. A step room holding 600 documents filed there that also lie in their own rooms:
  `removeStep` takes several calls; the documents lose only their placement in the step room;
  the step goes in the last call. Then `upgradeAccess` run again from 0.5.0 (or `repairAccess`)
  for a project with a document linked only through `concerns` → it is not linked at
  `attachments`.
- C39. Up to 0.6.x: a frozen document attached to S1 through `concerns`. `removeStep` S1 →
  `projects.has_frozen_items` with the list; nothing written. A frozen
  item attached only through `attachments` does not hinder. From 0.7.0 see C127 and C128.
- C40. `mem` holds a delete lock on S1, then a write lock on S1 → S2. `owner` calls `removeStep` →
  the kernel's `lock.held`. (There is no pre-check for locks and no
  `breakLocks`; skip that part.)
- C42. `owner`, `padmin` and `tadmin` delete S1 by plain order → `owner` and `padmin`
  `rights.denied`; `tadmin` `projects.use_operation` naming `removeStep`; nothing written, all
  rights as before (deleting a project: C63). `owner` deletes a dependency by plain order → allowed.
- C59. A step changed between two calls of its removal. Four steps S5 to S8, each with 120
  dependencies; `owner` calls `removeStep` on each → `done: false`, `<mark>:continue`. Then
  `owner` (a) renames S5, (b) moves the finish date of S6 one day earlier, (c) sets S7 to
  `active`, (d) names another lead for S8. The next call with the cursor of that step →
  `version.changed` (409, `params.id` the step, `expected` and `current` two different marks,
  `params.objects` with the step) and writes nothing: the step, its rooms, its group `lead` and
  the remaining dependencies are still there. A call without `cursor` starts again and runs to
  `done`. Without a change between the calls, every answer of a removal carries the same mark (for
  the move of many items see C38d). A first call with a cursor of the caller's own making on a
  fresh step S9 (`cursor: "0123456789abcdef:continue"`) → `version.changed`, nothing written.
  A step with 150 documents at `attachments` (more than a view lists), attached, so they lie in
  its read room as well; the removal takes several calls, and every answer carries the same mark;
  unlinking one of them between two calls → `version.changed`.
- C61. Placements that end with deleted rooms. A step whose step room and read room hold 300
  documents each that also lie in their own rooms: `removeStep` takes several calls; each
  answer's `moved` is at most 50; afterwards the documents lie only in their own rooms.
- C62. What the version guard relies on (answered by the kernel team from the v0.12.8 code; to
  be seen once on a kernel). (a) `get` in module code returns `_version` for a step and a
  project. (b) An `expectVersions` entry for an object the order does not write is accepted but
  not checked; the removals send none (the move orders of `removeStep` expect nothing). (c) A
  change to the step between a call's checks and the order that deletes it → `version.changed`,
  nothing written.

### Archive

- C44. `owner` calls `closeProject` for P (with D3 attached) → `Archived` is attached with
  `archivedAt` and `archivedBy` = `owner`; the project room hangs below `projects/archive`; exactly
  one new assignment; `owner`, `mem`, `lead1` read everything as before; the view `activeProjects`
  no longer lists P, `archivedProjects` does. The same by a plain order of `owner` that attaches
  `projects:Archived` to P gives the same result.
- C45. On archived P: `owner` calls `addStep`, `addDependency`, `removeStep`, `fileItem`,
  `moveStep` of S1 to Q and of a step from Q to P; `lead1` changes S1 and creates a task in its step
  room; `owner` writes a document in the project room that also lies in `dms`, where they could write
  it; `mem` sets `concerns` of their own document to P → all refused except `mem`'s `concerns` (which
  places nothing). `padmin` may call `addStep`. `owner` calls `reopenProject` → room back below `projects`, block gone, rights as before;
  `mem` gets `projects.not_permitted`.
- C46. A second account with `projects:admin` that is also a member of archived P → `addStep` and a
  plain `update` fail; `reopenProject` works, and afterwards everything as for `padmin`.
- C47. Sample, not proof: 50 times in parallel, `owner` archives P while `second` (second manager
  through a group) calls `addStep` with lead `lead1` → in no outcome is a step room of P writable
  for `lead1` while P is archived; no order leaves a half state. Also two concurrent changes of
  `projectMembers` → afterwards the memberships match the data.

### Upgrade and repair

- C48. Large project and large upgrade → priority check R1.
- C49. A step that ends before it starts cannot be made as stock: on 0.5.0, `addStep` and a direct
  `PATCH` answer `422 projects.schedule_violated` (its `checkPlan` already refuses it), so the
  upgrade never meets one. The check is therefore: on 0.6.0, `addStep` and `PATCH` of such a step →
  `422 projects.schedule_violated`, nothing written. How the queue handles a project whose repair
  keeps failing is C112. A refused order in a queue run → priority check R3.
- C49b. `tadmin` hangs P's project room, or S1's step room, below a room outside `projects`; then
  the upgrade runs, and `padmin` calls `repairAccess` for P → neither fails with `rights.denied`;
  `failedItems` names P (or P and S1) with `projects.out_of_reach`, nothing of it is written, the
  other projects are reconciled; a document at S1's `attachments` is not placed. `owner` calls
  `removeStep` S1 → `projects.out_of_reach` (409), nothing written. After `tadmin` hangs the room back, `repairAccess` for P ends with `done: true`.
- C50. Upgrade from 0.4.0: a stock from `projects` 0.4.0 on a kernel of the 0.11 line (a step moved
  in 0.4.0, a leftover step room, a project from 0.3 without step rooms, attached documents in
  `dms`, a document moved by `fileItem`, a project with status `done`), upgraded once with an abort
  in the hook and a restart → afterwards the stock passes C8 to C12 and C30; the old manager does
  not write the moved step; the moved document is counted in `legacyFiled`; the planner assignments lost are in the
  kernel's report. A document whose `concerns` named P in 0.4.0, which `mem` read, is linked at
  `P.attachments` after the upgrade, lies in P's read room, and `mem` still reads it. Runs only if the harness can bring a stock from a 0.11 kernel; otherwise skip.
- C51. `repairAccess` after C50 on each project → `created: 0, ended: 0`; with `count: true` the
  same numbers and no new version. `tadmin` deletes S1's group `lead` and tries to create a second
  group with the name of P's group `members` → the kernel refuses the second group (group names
  are unique per tenant); `repairAccess` creates `lead` with its assignments again,
  `duplicateGroups: 0`; `lead1` writes S1 again. `owner` gets `projects.not_permitted`. Numbers
  are added over all calls until `done`; a full second run also gives `moved: 0`.
- C52. Who may repair: `padmin` repairs every project, also one without a project room; an account
  with `projects:admin` only at P's project room repairs P, not Q, and cannot count across the
  tenant; a masked copy does not count.
- C53. Decoy: `tadmin` deletes S1's `lead` and creates a group of the same name in another room →
  `decoyGroups: 1`, no group `lead` created, the call does not fail at the kernel; after the decoy
  is removed, `repairAccess` creates `lead`.
- C54. Across the tenant (no `project`) → nothing written; `withoutParticipants` names the
  project from C7 (before its repair), `orphanRooms` the leftover step room from C50,
  `strandedItems` the document from C37.
- C55. Duplicate groups, sections over 120 steps with a cursor from another project, a step with a
  broken schedule rule, an attachment without its own placement → unit tests, skip.
- C56. A step without read room, the module's account as a superset of what it assigns → unit
  tests, skip.

### Plan checks and deletion

These need a kernel with transaction hooks.

- C63. Projects are never deleted. `owner`, `padmin` and `tadmin` delete P by plain order, P open
  and P archived → refused each time (`tadmin`, who holds the right to delete, and `padmin` get
  `projects.not_deletable`, 409; `owner` `rights.denied` or `projects.not_deletable`); P, its
  steps, rooms, groups and assignments are unchanged. `POST …/ops/removeProject` →
  `module.unknown_operation` (or the kernel's answer for an operation that does not exist).
- C64. `checkPlan` runs once per order. `owner` moves S1 and S2 and eight further steps of a chain
  in one order (a drag in the chart) → the kernel log shows one call of `checkPlan` for
  `projects:Step` with all ten in `changed`; the order goes through. The same order with one step
  starting before its predecessor ends → the whole order is refused with
  `projects.schedule_violated` (`rule: "dependency"`), nothing written.
- C65. A change of a part reaches the whole. `owner` raises the lag of S1 → S2 by plain order so
  that S2 starts too early → refused with `projects.schedule_violated`; the kernel log shows
  `checkPlan` for `projects:Step` with S2 and the kind `part`.
- C66. The manager rule at the end of the order. `owner` (a planner) creates a project naming `mem`
  as manager, (a) with `createProject`, (b) by plain order → `projects.not_permitted` each time,
  nothing left. `padmin` may do both. The kernel log shows `by` of the new project with `owner`'s
  account UUID (and in (a) also the module's account).
- C67. Attaching the project type to an existing object, if the kernel allows it for
  `projects:Project`: `owner` attaches it to an object of their own naming `mem` as manager →
  `projects.not_permitted`; naming themselves → works. A dependency type attached to an object in a
  room outside P's project room → `projects.foreign_room`.
- C68. `guardPlan` asks the writer. `lead1` (writes S1, not P) relinks S1's `stepProject` to Q by
  plain order → `projects.not_permitted`; changes the lag of S1 → S2 → `projects.not_permitted`.
  `owner` does both → the relink fails on the room rules (use `moveStep`), the lag change works
  when the dates allow it. `second` (writes P and Q) calls `moveStep` S1 to Q → works; the kernel
  log shows `guardPlan` running as the module's account for the relink inside `moveStep` (from
  0.6.0: as `second`, and the plain relink by `owner` fails with `rights.denied` for `place` in Q's
  project room, also with `replace`: no profile of people holds `place` on steps).
- C69. `guardPlan` on links made with a create. `lead1` creates a dependency S1 → S2 by plain
  order with its ends set in the create itself (as `sameWholeAs` or as required links, as far as
  the kernel takes them in a create) → refused with `projects.not_permitted`. If the order goes
  through, the kernel does not run the link hooks for ends set by a create: report it as a
  finding, and note whether `checkPlan` still saw the dependency.
- C70. Operations check the caller before they act as the module's account (from 0.6.0 they write
  as the caller, and the hooks refuse; the answers stay `projects.not_permitted`). `lead1` calls
  `addStep` for P, `addDependency` S1 → S2, `moveStep` S1 to Q, `removeStep` S1 and `fileItem` of
  a document of their own to P → `projects.not_permitted` each time; the kernel log shows no order
  of the module's account for these calls.

### Project state

- C71. The catalog accepts the named filters on `projects:Project` that read attributes of the
  state types (`cancelledAt.empty()`, `archivedAt.exists()`); a query `@projects:activeProjects`
  lists a project with none attached, leaves out one with `Cancelled` or `Archived` and one whose
  steps are all done or cancelled (one done), and lists one on hold.
- C72. `owner` calls `holdProject` for P with a reason → `OnHold` attached, `heldSince` within a
  minute of the server's clock (the component reads the runtime's wall clock), `heldBy` = `owner`;
  `resumeProject` takes it off; P's versions show both changes.
- C73. `cancelProject` on a project on hold → `Cancelled` attached and `OnHold` gone; two orders
  of the one call (the clerk ends the hold with `heldBy`, then the caller attaches `Cancelled`),
  both in the call's open order, so one transaction: record whether P shows one version or two.
  With `Cancelled` refused (a caller who may end the hold but lacks `create` on `Cancelled`, if
  the tenant has such a profile) → the hold is still there afterwards. Taking `Cancelled` off by plain order as `owner`, as `padmin` and as the tenant
  administrator → `projects.cancel_final` each time. `holdProject` → `projects.state_conflict`.
- C74. `guardState` asks the writer: `mem` attaches `projects:OnHold` to P by plain order →
  refused (the kernel's `rights.denied` if `member` lacks `create` there, else
  `projects.not_permitted`); `owner` attaches it with `heldSince` only → works, and `settleAccess`
  links `heldBy` to `owner`; with `heldBy` in the same order → `rights.denied` (the link needs
  `write` on `OnHold`, which no profile of people holds); `owner` detaches it by plain order →
  `integrity.violated` with `reference.type_lost` at `heldBy` (unlinking it in the same order needs
  `write` on `OnHold`, which `owner` lacks: `rights.denied`); `resumeProject` → works. `owner` attaches
  `projects:NeedsRepair` → `projects.not_permitted`; `padmin` → works, and P cannot be frozen
  while it hangs.
- C75. Creating a project with `projects:Archived` in the same create → `projects.state_on_create`.
- C76. On archived P, `owner` detaches `projects:Archived` by plain order → refused by the block;
  `reopenProject` by `owner` → works, the room hangs below `projects` again and the block is gone.
  `resumeProject` on archived P that is also on hold → works for `owner` despite the block.
- C77. A project of 0.5.0 with `status = archived` (stock of the upgrade case) → counts as archived
  in `projectState`, `archivedProjects` and the block; `reopenProject` clears `status` and the
  room hangs below `projects`. One with `status = on_hold` → `holdProject` answers `changed: false`;
  `resumeProject` clears `status`.
- C78. `projectState` for P with steps planned, then one active, then all done → `planned`,
  `active`, `done`; with `OnHold` and `Archived` attached → `state` `archived`; a reader of P
  without rights on its steps: report whether the progress differs.
- C79. `owner` writes `status = archived` on P by plain order → `projects.status_deprecated`; on a
  0.5.0 project with `status = cancelled`, clearing it → `projects.cancel_final`; with
  `status = on_hold`, `mem` clearing it → refused, `owner` → works.
- C80. The Gantt chart of P shows the state in its toolbar (for example "On hold" after
  `holdProject`); the browser's network log shows one `projectState` request per load.
- C81. After activating the module, `projects/roles` holds `projects:manager`, `projects:member` and
  `projects:contributor` once; activating or upgrading again adds none. The catalog accepts
  `@unique` on `RoleKind.key` (a second role with the same key → `value.not_unique`).
- C82. `planner` creates a project by plain order in `projects`, naming no manager → in the same
  order a party in `projects:manager` with `who = planner` and `byDefault = true`; `planner` is
  in the group `manager`. `createProject` with `projectManager = second` by `admin` → one manager
  party (`second`), no default party left.
- C83. `owner` adds a party in `projects:member` for `outsider` (create in the project room, link
  `partyProject`, `role`, `who` in one order) → `outsider` reads P. `mem` (a member) tries the same
  for another account → `projects.not_permitted`; `mem` adds an unfilled party → works, nobody
  gains access. A party in `projects:member` naming a `base:Person` → `projects.party_needs_account`.
- C84. `owner` adds a party in `projects:contributor` for `mem` → `mem` on the seat `members` of the
  project room (profile `member`), on `editors` of "General" (`contributor`) and `informed` of the
  read room (`attachedReader`), and on `participants`; `projectMembers` shows `mem`; `mem` creates
  a document in "General"; once P is archived, `mem` no longer writes there.
- C85. Two manager parties at the end of an order → `projects.manager_count`; `admin` changes the
  manager as one order (unlink `who` of the old party, delete it, add the new one) → works, and
  the old manager loses the group `manager` when the order ends. Deleting a filled party directly,
  or unlinking it from P → `projects.party_filled`.
- C86. A change of a party gives P a new version (kind `part`), and `checkParties` runs once per
  order with P in `changed`; a party of P is read by everyone who reads P and written only by whom
  writes P or holds `projects:Party` rights at its room.
- C87. The kernel fixes the rights of a call when it starts: rights an after hook grants count
  from the caller's next call. `planner` creates P and then, in the same order, a party in P's
  project room (`sameRoomsAs: P`) → `rights.denied` (`create` on `projects:Party`), nothing
  written; the same party in a later order → works. `createProject` naming members therefore
  writes the parties as `system` (C99).
- C88. `admin` changes the access of a tenant role a party has → `projects.role_in_use`; changes
  the label of `projects:member` → works, its access → `projects.module_role`; deletes a tenant role
  a party has → `projects.role_in_use`.
- C89. (Run first.) The module tells accounts and groups from other objects by the types `get`
  shows: a party in `projects:member` naming a person account, an agent account, a group and a
  `base:Person` → the first three pass `checkParties`, the person is refused with
  `projects.party_needs_account`. If an account is refused, note the types `get` shows for it.
- C90. `owner` hands P over to `second` with `handOverProject` → the same manager party now names
  `second`, `second` is in `manager` and `owner` is not once the order ends; `owner` calls it
  again → `projects.not_permitted`. On archived P the same works. `mem` calls it →
  `projects.not_permitted`.
- C91. A new P gets a room "General" below its project room; `fileItem` on P places the document
  there. `contributor` (C84) holds `member` at the project room and `contributor` at "General":
  `mem` creates a document in "General" → works, in the project room → refused.
- C92. (From 0.8.0 folders carry no rooms; areas carry the access the folders of 0.5 to 0.7
  had. Checks C92 to C96 and C98 follow that model; the folders themselves at
  [Folders at depth](#folders-at-depth-080).) `owner` creates an area "Costs" in P (create in the
  project room, link `areaProject`, one order) → a room "Costs" below `projects/folders`, the
  area placed there; `owner` and `mem` read the area, the manager group holds `manager` there.
- C93. `owner` adds an entry for `projects:member` with access `none` on "Costs" → `mem` does not
  read a document in "Costs" and still reads "General". A tenant role without access with an
  entry `read`, filled with `outsider` by a party named for "Costs" → `outsider` reads the
  document in "Costs", not P.
- C94. A party in a read role named for "Costs" only, naming `outsider` → `outsider` reads
  "Costs", not P and not "General". The same party in `projects:manager` →
  `projects.area_manager`.
- C95. Archive P → nobody writes in "Costs", the area's party included; reopen → they write again.
- C96. `removeArea` on "Costs" with a document in it → `projects.area_not_empty`; with
  `moveContent: true` → the document lies in "General", the area, its groups and its room are
  gone in one order (the kernel ends assignments, groups and memberships with the room; they do
  not count for `room.not_empty`); a folder that named "Costs" as its default area stays, without
  the link.
- C97. Upgrade a tenant with a document lying of its own in a project room → it lies in "General"
  afterwards; `moved` counts it.
- C98. A project with many areas (100 and more, each with entries and parties named for it) in
  `repairAccess` → each section stays within the kernel's time limit for hooks; report the
  duration of the longest section and the number of writes the area rooms added.

### Rights from profiles and rooms (0.6.0)

Two more accounts: `bot`, an agent account the tenant administrator made, without assignments; and
`helper`, an agent that `owner` invited in mode `own`.

The unit tests model rights only coarsely (the rights the five operations of decision 0023 ask
for follow the profiles there, the rest does not), so these checks are what confirms the design
(decisions 0020 and 0023). Where a refusal comes from the kernel's rights before a hook runs, the kernel
answers `rights.denied` (or `object.not_found` for what the caller cannot read) instead of the
module's `projects.not_permitted`: for plain orders of `mem` in C99, for the manager's writes in
an archived project, and for anyone who does not read the project. Report which one came; both
count as refused.

- C99. Comfort as the caller. `owner` calls `createProject` naming `mem` as member, `addStep`,
  `addDependency`, `holdProject`, `resumeProject`, `closeProject`, `reopenProject`,
  `handOverProject` to `second` and back (as `second`) → the kernel log shows each order in the
  caller's identity, and only hooks (and the clerk in `reopenProject`) acting as module accounts.
  `createProject`'s second order (the parties) is written by `system`, after the operation read
  that `owner` manages the new project (C87). `mem` calls each → refused, nothing written.
- C100. Agents by assignment. `second` hands P over to `bot` → `bot` adds a step, names `outsider`
  as member by a plain order and by `createProject` (with `projects:planner`), puts P on hold
  (`heldBy` is `bot`), takes it off with `resumeProject` (a plain order is refused as in C74),
  archives it, and hands it back to
  `owner`. Before handing it back: `bot` puts P on hold and archives it, calls `resumeProject` and
  `reopenProject` → both work through the clerk (`bot` manages P; nothing asks whether it is a
  person); `bot` calls `removeStep` on a step of P → works (`delete` on the step from the manager's
  profile). After handing P back, `bot` calling `removeStep`, `reopenProject` or `archiveProject`
  → `projects.not_permitted` (or `object.not_found` if it no longer reads P); never
  `operation.human_only`.
- C101. Invited agents. `helper` (with the copy of `owner`'s rights: `planner`, no manager groups)
  calls `createProject` → refused with `grant.reserved` (the hook creates groups and assignments
  for it); `holdProject` on P → most likely `object.not_found` (the module's assignments are not
  copied, so `helper` does not read P), else `projects.not_permitted`. Compare the `id` of an
  `object.not_found` with P and with the agent's own account: an agent's account lies in the park
  room of `base`, which the module's accounts do not read. Up to 0.6.0-alpha the module looked up
  the writer's groups there and answered `object.not_found` with the agent's account as `id`
  (from `guardState`, `reopenProject`, `resumeProject`), for every invited agent; now it asks
  the kernel's `may` for such a writer instead (its copied assignments give the rights of the same
  profiles), so `pagent` gets no `object.not_found` for P it reads. An invited agent of
  `padmin` calls `closeProject` on P → refused with `grant.reserved` (the block: an assignment
  module code makes for an order of the agent; the kernel's `check_delegated`), `holdProject` →
  works, with `heldBy` left empty (up to 0.6.0-alpha `rights.denied`, `art: read`, `type:
  base:Carrier`: the module linked `heldBy` to the agent's account, which its account does not
  read; linking a lookup end needs read on the target), `addStep` → `grant.reserved` (the step's group). With P archived (by
  `padmin`) it calls `reopenProject` → `grant.reserved` (`reason: delegated`, `type:
  base:Assignment`: ending the block is ending an assignment for it), and P stays archived; it
  takes `Archived` off by a plain order → `grant.reserved` as well. `repairAccess` on P by it →
  counts (`count: true`); a call that would create or end an assignment or membership →
  `grant.reserved`, nothing of that call written. `helper` (no copy of `projects:admin`)
  calling `repairAccess` → `projects.not_permitted`. Report what came.
- C102. The clerk. `owner` files a document of their own to P (`fileItem`) → the placement in
  "General" is the clerk's; `owner` placing it there by a plain order → `rights.denied`. `owner`
  archives P, then `resumeProject` on P on hold and `reopenProject` → work through the clerk; `mem`
  calling them → `projects.not_permitted`; `owner` taking `Archived` off by a plain order →
  `rights.denied` (the block) or `integrity.violated` (`reference.type_lost` at `archivedBy`).
  The clerk unlinks `heldBy` or `archivedBy` in the order that takes the type off (the kernel's
  log shows both). `padmin` reopens P through `reopenProject` → the clerk takes the
  type off as well (the operation does not ask whether the caller could do it directly). The
  clerk's account cannot get a token (`token.carrier_account`).
- C103. Moving with archived projects. `padmin` calls `moveStep` S1 to Q with Q archived, and
  relinks S1's `stepProject` by plain order with P archived → `projects.not_permitted` both times.
  `padmin` adds a new step to an archived P → works.
- C104. Handing over in one order. `owner` unlinks itself at `who` of P's manager party and links
  `second` there, in one plain order → `second` manages P, `owner` no longer: the kernel fixes
  `owner`'s rights when the call starts, so `owner` keeps write on the party until the order ends
  (C87), and the module reads who may assign roles from the manager party as it was before the unlink
  (from 0.8.0-alpha.3). The same with one link of `second` at `who` with `"replace": true` →
  works, the same seats; `handOverProject` writes that link. Linking `second` first, beside
  `owner`, without `replace` → `cardinality.violated` at the link (kernels after 0.13.0-beta.4.1);
  on earlier kernels it works, and `settleAccess` unlinks `owner`. `owner` handing over
  an archived P → `projects.not_permitted` from the operation (no write, the block); by plain order
  `rights.denied`; `padmin` → works.

### Closing projects (0.6.0)

The unit tests freeze in a stand-in of the kernel; these checks confirm closing
([decision 0021](../decisions/0021-projects-are-frozen-only-when-closed.md)). P2 as P, with two
steps, a dependency, a folder with an entry, and `ann` as a member, archived.

- C105. `owner` calls `archiveProject` on P2 → `{changed: true, closed: true}`; `projectState` →
  `closed`. `GET /v1/objects/{P2}` → `frozen: true`; each party, step, dependency, folder and entry
  → `frozen: true`; the project room, groups and memberships are not frozen.
  `GET /v1/objects/{P2}/ends/parties` lists the parties with `at` (pinned). Calling again →
  `changed: false`. `archiveProject` on an open project → `projects.state_conflict`; by `mem` (a
  person without `freeze`) → `projects.not_permitted`; by `bot` (an agent account without a role
  in P2) → `projects.not_permitted`, never `operation.human_only`. That `owner` closes P2 at all
  shows that the block of the archive, which stops `owner`'s writes there, names no `freeze`.
- C106. After C105: `padmin` calls `reopenProject` → `projects.frozen`; `fileItem` to P2 or its
  step → `projects.frozen`; `addStep` → refused (`object.frozen`, or a module error before it);
  `handOverProject` → `projects.frozen`; taking `Archived` off by a plain order (`tadmin`) →
  `projects.frozen` (from `guardState`); attaching `NeedsRepair` → `projects.frozen`. The module
  says "closed" before it asks for the right, which the freeze takes away from everyone (else the
  answer would be `projects.not_permitted`); it says so only to a caller who reads the project, and
  frozen is part of what that caller reads anyway (`frozen: true`). A caller who does not read
  it gets `object.not_found` from the operations; `outsider` detaching `Archived` from P2 by plain
  order → `projects.not_permitted` or `rights.denied`, never `projects.frozen` (`guardState` reads
  the project with the writer's handle before it says why). Moving P2's room or placing P2 in
  another room of `projects` → works (placements stay free). `tadmin` deletes the account of
  `gone`, a member only P2 names → 200: frozen references no longer protect their targets (a
  kernel change on purpose), so the closed P2 then names a deleted account; record what its
  party shows. Use an account no other check needs. `padmin` calls `removeStep` on a step of P2,
  without and with a `cursor` → `projects.frozen` each time, whatever the cursor says: for a
  caller who reads the step the closed project is refused before the cursor is read, so a made-up
  cursor (`0123456789abcdef:continue`, `…:move:x:0`) gets `projects.frozen` as well, not
  `projects.bad_params`; nothing is moved out of the step's rooms and the project's versions stay as they were.
  `tadmin` deletes a role of the tenant that P2 uses only at a folder entry (`accessRole`, no party
  has it; add the entry before C105) → 200, and the entry then names a deleted role; deleting a role a party of P2 has →
  refused (`projects.role_in_use`, or `object.frozen` if the kernel checks that first).
- C107. A freeze by plain order: `tadmin` (holding `*` through `base:admin`) freezes P (archived, not
  closed) → `projects.use_operation`; a step of P → `projects.freeze_with_project`; the role
  `projects:member` → `projects.role_frozen`. `owner` (manager of P) and `padmin`, who hold
  `freeze` on projects, freeze P by plain order → `projects.use_operation` as well; `mem` →
  `rights.denied`. Nothing is frozen afterwards.
- C108. Work still to do: P3 archived with `NeedsRepair` attached; `archiveProject` by its manager →
  `object.no_freeze` (`params.type` `projects:NeedsRepair`); by `mem` → `projects.not_permitted`;
  after detaching it → works. A 0.5.0 project with a deprecated `status`, archived →
  `projects.not_converted`: only with stock of the upgrade case (run A); on 0.6.0 that form cannot
  be made past the module (`settleAccess` refuses the deprecated ends, `guardState` the status),
  so run B leaves it out. `repairAccess` on P2 →
  works and changes no link of P2 (report what it counts). After `tadmin` ended `ann`'s membership
  in P2's group `members` by hand, `repairAccess` on P2 → `created: 0`, and the membership stays
  ended.

- C116. An agent with the right of a profile closes. P4 as P2, archived by `padmin`. An agent that
  `padmin` invited in mode `own` (with the copy of `projects:admin`, unmasked) calls `archiveProject`
  on P4 → `{changed: true, closed: true}`; the kernel log shows the freeze written by the clerk, and
  the order on behalf of `padmin`. The same agent invited in mode `read` (masked copy) →
  `rights.denied` (`readOnlyAgent`: it runs only data sources) or `projects.not_permitted`. An agent
  that `owner` invited (no copy of the manager's profile, which comes from a group) → refused
  (`object.not_found` or `projects.not_permitted`). With a further archived project P10 the
  `padmin` agent calls `removeStep` on a step and `removeFolder` on an empty folder of a project
  that is not archived → both `grant.reserved` (`reason: delegated`; for `removeStep`
  `type: base:Group`; up to kernel 0.13.0-beta.2 that one came as `rights.denied` with the same
  `reason`): the step's group `lead`,
  its memberships and the assignments at its rooms would end, and every folder room holds an
  assignment of the project's group `manager`. The step stays; record what the earlier sections
  of `removeStep` left behind (its dependencies gone, its content moved to "General"),
  which a person's fresh `removeStep` finishes. Creating a folder as that agent →
  `grant.reserved` as well; `mem` calling them → `projects.not_permitted`; `owner` calling
  them on an archived project → `projects.not_permitted` (the block names `delete`), `padmin`, who
  takes no part, → works for `removeStep`, `projects.not_permitted` for `removeFolder` (not in an
  archived project). `owner` deletes a step of P10 and a folder of P10 by plain order (also after
  `tadmin` deleted the step's group `lead` or unlinked the folder's room by hand) →
  `projects.use_operation`. Fixed rooms: report `may` for `create@projects:RoleKind` in
  `projects/roles` (through `repairAccess` without a project) for the `padmin` agent's copy of
  `projects:admin` and for a person holding `projects:admin` only at P10's project room; the latter
  repairs P10 (`repairAccess` with `project`) and gets `projects.not_permitted` without a project.
  The `padmin` agent calls `retryRepair` on a project the queue gave up on (as in C112) →
  `queued: true`, and `settleFinding` on a project with a finding → `removed: true`; the agent that `owner` invited and `ann16` (a member of P4, an account of this
  check alone) → `projects.not_permitted`.
  `tadmin` (`base:admin`) closes an archived project through `archiveProject` → works (deliberate).
- C117. Taking a state type off with its link, and the clerk declared. `owner` puts P on hold and
  calls `cancelProject` → works (the operation declares the clerk; before, the kernel answered
  `module.impersonate_denied`); the kernel log shows the clerk's unlink of `heldBy` and its
  detach of `OnHold`, then the caller's attach of `Cancelled`. `padmin` invites an agent in mode
  `own`, archives P (as `padmin`), and the agent calls `reopenProject` → `grant.reserved`
  (`reason: delegated`; the block would end for it), and P stays archived. The same with an agent of `padmin` in mode
  `read` → `rights.denied` or `projects.not_permitted`.
- C118. A finding with an editor. Take a project with a finding that is not archived: the
  finding of C112 (P5, given up) does; on an archived project (P3, P6) the block denies people
  every write, `owner` and `padmin` included (`rights.denied`, as the fourth probe saw), so there
  link as `tadmin` (`base:admin`). Link `tasks:Task.editor` of the project to `ann18` (an
  account of this check alone) and
  `assignees` to `mem`, by plain order, as `owner` (the manager writes `tasks:Task` in the project
  room); if that is refused too, record the error's `params` (the end and the art) and link as
  `tadmin`, and record what tasks allows; `settleFinding` by `padmin` → `removed: true`; the
  project no longer carries `tasks:Task`,
  and `ann18` no longer lists it at `taskEdits`. Without the unlinks the kernel would refuse with
  `reference.type_lost`.
- C119. The plan of a project on hold stays open, of a cancelled one it is kept. `owner` holds P,
  then `addStep` and `addDependency` → work, and a step moved into P by `moveStep` → works.
  `owner` cancels P; `addStep`, `addDependency` and `moveStep` into or out of P →
  `projects.state_conflict` (also for a step with dependencies: the state answers first); relinking a step's `stepProject` by plain order → the same. Changing a
  step's dates by plain order is not refused by the module (the kernel's rights on the step decide:
  report what came).

- C120. A finding with a deadline. Give P3 a finding (as in C108); as `owner` attach
  `tasks:Deadline` to P3 (record what tasks allows), and with tasks from 0.8 also let it carry
  `tasks:Open` (tasks attaches it to an open task with a role); `settleFinding` by `padmin` →
  `removed: true`, and P3 carries neither `tasks:Task` nor `tasks:Deadline` nor `tasks:Open`
  (tasks takes `Open` and `Escalation` off itself after `tasks:Task` goes; the module takes
  `Deadline` off first). Without that the kernel answers `type.precondition`.
- C121. A cancelled project keeps its plan also at removal: `removeStep` on a step of a cancelled
  P → `projects.state_conflict`; changing the step's dates by plain order → as the kernel's rights
  on the step allow.

### Parties and state (0.6.1)

- C125. The only manager party leaves P. `owner` unlinks it from P (`partyProject`) while it names
  `owner` → `projects.party_filled`. Unlinking `who` first and then `partyProject`, in one order →
  `projects.end_set` from 0.8.0-alpha.3 (a party's project is set once; before:
  `projects.manager_count`); nothing written. Linking the manager party's `partyProject` to Q with
  `"replace": true` → `projects.party_filled` (the unlink the link makes is guarded first, as an
  explicit one); for an unfilled party → `projects.end_set`; nothing written.
- C126. The only filled party of a role with minimum 1 (`tadmin` adds such a role to the catalog,
  `owner` fills one party of it in P): `owner` unlinks its `who` → `projects.role_minimum`; naming
  the successor in the same order → works. A party does not move to another project: placing it
  elsewhere is refused (record the error); a new party goes there instead.
- C122. Nothing to take off. P is not on hold and not archived: `resumeProject` and
  `reopenProject` by `owner` (its manager), by `padmin` and by an agent `padmin` invited answer
  `changed: false`; by `mem` and by an agent `owner` invited → `projects.not_permitted`; by
  `outsider` → `object.not_found`. (0.6.0 answered `projects.not_permitted` to `padmin`'s agent;
  from 0.6.1 it answers `changed: false`, nothing being written for it.) The invited agent is asked through `may` with `write` on the
  project, as the module does not read its account; so an administrator's agent answers as its
  person does, and a manager's agent, which holds no copy of the manager's group, does not.
- C123. NeedsRepair by hand. `padmin` attaches `NeedsRepair` to P with only `repairReason` →
  `projects.needs_repair_incomplete` (`missing` lists the other attributes); with every attribute
  (the others `null`) → works. `tadmin` (holding `*` through `base:admin`, no `projects:admin`)
  takes it off → works; `tadmin` attaching it → `projects.not_permitted`.

- C124. Tasks on what the module deletes (with `tasks` 0.8, which marks open tasks with
  `tasks:Open`): `owner` attaches an open task with an assignee to step S2, to a dependency of S2
  and to a folder of P. `removeStep` S2 → `done: true`, step and dependency gone; `removeFolder`
  → works; the finding of P3 with `tasks:Open` → `settleFinding` `removed: true`. With `tasks`
  0.7 the same works (no marker).

### Live references and cloning (0.7.0, kernel 0.13.0-beta.3)

Setup: the 0.7.0 package on a kernel with `object.referenced`, `blockers`, `clone` and
`weak-references` (0.13.0-beta.3 or later), with `tasks` 0.8.0-alpha.8 (bundled) and `dms`
0.7.0-alpha.22 installed (the image bundles `dms` 0.5.4: install 0.7.0-alpha.22 explicitly). With
those, an item's `concerns` and a task's assignees are weak and keep nothing from being removed;
the protecting reference in these checks is a clone's `clonedFrom` (and, for groups, a party's
`who`). With `dms` 0.5.4 a document's `concerns` still protects: record it where a check is run
on such a tenant. The kernel gives `clonedFrom` only to the object a clone names: a copy made by
`cloneProject` holds it at the copied project (Q → P), its copied steps hold none, so it never
protects the steps of the original. The holder here is a direct clone of the step: `padmin`
orders `{op: "clone", id: S, ref: "c"}` without `room` (with `room` the kernel refuses a part
with `clone.room_at_part`); the clone lies with the step's project and holds `clonedFrom` → S.
P as above with steps S1 to S7 and a folder F; another project R with a party whose `who` can
name a group; `owner` the manager, `tadmin` the tenant administrator, `second` the manager of a
further project P2.

- C127. `padmin` clones S1 directly (as above) → S1c holds `clonedFrom` → S1. `removeStep` S1 →
  409 `projects.referenced`, `params.blockers` `[{object: S1c, type: "projects:Step", field:
  "clonedFrom", target: S1}]`, `total` 1, `more_hidden` false; nothing written (S1's rooms keep
  what lay there). Remove S1c with `removeStep` → `removeStep` S1 works. A live document D1 and a live
  task that concern S1 (`concerns`) do not stop it: after the removal their `concerns` no longer
  name S1.
- C128. A frozen document D2 concerns S2 → `removeStep` S2 works (frozen references do not count).
  Afterwards `GET` of D2 shows no S2 at `concerns`: the link stays, but a reference end lists no
  deleted target.
- C129. A step S3 with 70 dependencies: the first call answers `<mark>:continue`; then `tadmin`
  makes a protecting reference to S3 (a direct clone of S3 by `padmin`, as in C127, holding
  `clonedFrom`); the next call → `projects.referenced`, its order goes back (the dependencies it
  would have deleted still exist). A document linked to S3 through `concerns` instead does not
  stop it: the removal finishes and the link ends. Known limitation on kernel 0.13.0-beta.3: the
  first call for a step with 70 dependencies can exceed the kernel's time limit for module code and
  answer `module.timeout`; nothing is written. Until a later kernel, remove some dependencies first
  (fewer than 70) and check the rest of C129 with them.
- C130. R's party names the group of the seat `lead` of S4's step room at `who` → `removeStep` S4
  → the first call answers `projects.referenced` naming the party (`field` `who`, `target` the
  seat's group) and `params.ids` `[S4]` only; nothing written. With a caller who does not read the
  group, the call that deletes the step answers it instead, and its order goes back. Then unlink
  that `who`, and `tadmin` assigns a task to the seat's group (`assignees`) → `removeStep` S4
  works, its last call answers `unassignedTasks` 1, and the task no longer names the group (the
  seat ends with the step room).
- C131. R's party names a group of F at `who` → `removeFolder` F → `projects.referenced`; nothing
  written (F, its room, groups and parties still exist; content with `moveContent` stays where it
  was). With only a document that concerns F and a task assigned to a group of F → `removeFolder`
  works, answers `unassignedTasks` 1, and both links end.
- C132. Hidden blockers: `padmin` clones S5 directly (as in C127) and moves the clone with
  `moveStep` into P2, which `owner` does not read; it still holds `clonedFrom` → S5. `owner` calls
  `removeStep` S5 → `projects.referenced` with `blockers` `[]` and `more_hidden` true.
- C133. The kernel's own refusal: `tadmin` deletes an account that a live party of P names at `who`
  → 409 `object.referenced`, the party named (`field` `who`); an account that only a closed project
  names → deleted (frozen references do not count); a role a party of the closed project has →
  `projects.role_in_use`.
- C134. Reads after deletes: after C127, `GET` of P and `ends` of P's `steps`, and of a step's
  `predecessorLinks`, list no deleted objects (as the kernel documents it; the module relies on it).
- C135. Clone marks: `GET /v1/types/projects:OnHold` (and `Cancelled`, `Archived`, `NeedsRepair`)
  shows `noClone`, `projects:Folder` and `projects:FolderAccess` `notClonable`; an order `{op:
  "clone", id: F, ref: "c"}` → 409 `object.no_clone`; a clone of a role of the catalog with a new
  `key` → works.
- C136. Deleting a project through a part type: `owner` (who holds `delete` on `OnHold` and
  `Archived`) puts P on hold and deletes P with a plain delete → `projects.not_deletable`; the same
  for `tadmin` and for a project with `NeedsRepair` (the kernel runs the delete hooks of every type
  the object carries, whichever type gave the right).
- C137. Install: the 0.7.0 package on a kernel 0.13.0-beta.2 → refused with
  `module.kernel_too_old` (`minKernel` 0.13.0-beta.3); on 0.13.0-beta.3 → installs, `GET
  /v1/version` lists `blockers`, `clone` and `weak-references`.
- C139. `cloneProject` of P (archived, with steps S1 to S3, a dependency S1 → S2, a manager, a
  member and a contributor party, a folder F with a party for F, an attachment) by `owner`, with
  `name` "P copy" → `project` Q, `room`: Q is active (no state type), lies in its own project room
  below `projects` (not the archive), has a read room and "General", and the groups `manager`,
  `members`, `participants` with the same accounts as P's; the copies of S1 to S3 have rooms below
  Q's rooms and groups `lead` with their leads; the dependency links the copies of S1 and S2; Q
  has no folder, no party for F and no attachment. Every copied step, party and dependency lies
  of its own in Q's project room only, none in `projects` (`GET /v1/objects/<id>` placements; a
  step also in its step room through the rule). `mem` reads each of them. P is unchanged. Record
  the clone's answer (`cloned.omitted`) and the time.
- C140. The members of Q work in it: `mem` (a member of P) reads Q and its steps; `owner` adds a
  step to Q, moves a step's dates in the Gantt and removes a step of Q; the copies keep working
  after P is closed.
- C141. `cloneProject` of a closed project → an open, active copy. Of a project with its finding →
  `projects.open_finding`. By `mem` (a member only) → `projects.not_permitted`. With an old
  `expectVersions` → `version.changed`. By an agent `owner` invited, holding copies of its
  assignments → refused (`grant.reserved`), nothing written. By a manager without `planner` →
  `projects.not_permitted`. A task at a step: with `tasks` before 0.8.0-alpha.4 →
  `projects.clone_refused` (`type: tasks:Task`), nothing written. Subtasks of a step's task and a
  finding made by hand cannot be set up through `tasks` (`tasks.subtask_not_allowed`,
  `tasks.role_reserved`): not reachable, recorded as such.
- C142. A direct clone of P by `tadmin` (not through the operation), in `projects` → 404
  `projects.not_permitted` (`art: assignRoles`, `end: who`, from `settleAccess`): a cloned party that
  gives access names someone, and only the copy's manager or an administrator of projects may
  assign roles; nothing written. Copies go through `cloneProject`. The same clone by `padmin` (who
  holds `create` on the module's types in `projects` and may assign roles) → works: record where each
  part lies (the copy's project room only).
- C143. `cloneProject` of a project with a step carrying an open task with a deadline (and an
  escalation, where `tasks` attached one): with `tasks` 0.8.0-alpha.4 or later → the copy, whose
  steps carry no task, deadline or escalation, and the original task, its deadline and its links
  unchanged; with an older `tasks` (0.8.0-alpha.3) → `projects.clone_refused` naming
  `tasks:Task`, nothing written. With a `tasks` that marks `tasks:Task` but not `tasks:Deadline`
  `@noClone` (0.8.0-alpha.5) → `projects.clone_refused` naming `tasks:Deadline` (the kernel's
  `type.precondition`) on kernels before 0.13.0-beta.3. From 0.13.0-beta.3 on, with any `tasks`
  that marks `tasks:Task` `@noClone`, the copy succeeds and its steps carry no type of `tasks`;
  the operation answers `{project, from, room}` only (the kernel's `omitted.prerequisite` is not
  passed on). Record the versions.
- C144. Weak records (`@weak`, kernel 0.13.0-beta.2 on; the module needs 0.13.0-beta.3): an account `acc` that `owner` lets hold P (through a
  profile with `create` on `OnHold`, or as P's manager) puts P on hold → `heldBy` = `acc`.
  `tadmin` deletes `acc` → works, no `object.referenced`; P still carries `OnHold`, `heldBy` is
  empty, and P's history shows a version of kind `reference` by `tadmin`'s order. `resumeProject`
  on P then works. The same for `archivedBy` (P archived by `acc`, then `reopenProject`) and
  `cancelledBy`. An account named at a live party's `who` or as a step's lead is still refused
  (`object.referenced`, as C133).
- C145. Deleted in the same order: `removeFolder` of a folder with parties, and `removeStep` of a
  step with dependencies, nothing pointing at them that protects → both work (the hooks that run after the deletes read the
  deleted parties, entries and dependencies as `"deleted": true` and pass them over); the kernel log
  shows no `object.not_found` from the module.
- C146. Moving with the right on one original type: a document that a task was attached to later
  (`tasks:Task` and a deadline on a `dms:Document`) is filed into a step with `fileItem` → placed;
  a step that carries a task moves to another project with `moveStep` → placed, its rule
  placement in its step room follows. An agent `padmin` invited calls `removeStep` → `grant.reserved`
  (`reason: delegated`), not `rights.denied` (as C116).
- C138. A task attached to a folder F2 has an occurrence of a series by `tadmin` (`series`) →
  `removeFolder` F2 → `projects.task_linked` (`ends` `["occurrences"]`); nothing written. The same
  for a dependency of S7 whose task has an occurrence (`removeStep` S7).

### Folders at depth (0.8.0)

Setup: the 0.8.0 package on a kernel with the feature `folders` and the route for sub-folders
(`POST /v1/folders/{id}/children`), the kernel the CI pins or later. In P: `mem` a party of P in
`projects:contributor` (as in C84, so `mem` holds `member` in the project room), and an area
"Costs" with a second party in `projects:contributor` named for it, naming `mem` (a party named for
an area acts in that area only, as in C94: it gives `mem` `contributor` in the area room); a folder F1 below P's project folder, made by `owner`
with the route and `"type": "projects:Folder"`, with `defaultArea` "Costs"; a folder G1 below the
project folder without a default area. The kernel lets a right on `projects:Folder` reach the
`base:Folder` part one level through `parent` only; the module keeps every folder of a project a
`projects:Folder`, so these checks confirm the rights at every level.

- C147. `owner` (the manager) makes F2 below F1 and F3 below F2 with the route, without `type` →
  each is a `projects:Folder` and passes `guardFolder`. Record which room the route created each
  in (from level 2 down the parent lies in no room of its own; the route may take the area room)
  and that afterwards neither lies in a room of its own: F2 to F5 and G2 to G4 have `placements`
  of origin `whole` only; `rule` appears on F1 only, the folder that names "Costs". Go on to F5
  below F4, and G2 to G4 below G1 the same way.
- C148. `mem` reads F1 to F5 and G1 to G4 (`member` in the project room, and in "Costs" for the
  F chain). `mem` files a document it reads into F3, then F5, by plain order (link
  `base:Folder.items`) → works (`contributor` in the area room covers the folders' `base:Folder`
  part at level 3 and deeper); into G3 → `rights.denied` (the project room gives `mem` read only).
  `owner` files into G3 and G4 → works. `outsider` reads none of them.
- C149. `tadmin` builds the folders (the tenant administrator: making a plain `base:Folder` needs
  `create` on `base:Folder` in the project room, which no profile of the module grants, so `owner`
  would get `rights.denied` before any hook runs); hanging them below the project's folders is
  done by `padmin` (or `owner`): `guardFolder` keeps hanging and renaming folders to the project's
  manager and administrators of projects, so `tadmin` gets `projects.not_permitted` there. With the
  route, `"type": "base:Folder"` below F3 →
  `projects.folder_plain`. A `projects:Folder` X created in the project room and linked nowhere,
  then a plain folder linked below X → `projects.folder_plain`. A plain folder B with a plain
  sub-folder C, both created in the project room, then `projects:Folder` attached to B, then B
  linked below G1 → `projects.folder_plain` naming C (B lies in the project room, a room G1 lies
  in, so the room check passes and the check of the folders below comes first); without C →
  works. As `owner`, a `projects:Folder` created in another area's room and linked below F3 →
  `projects.folder_room`.
- C150. Moving a large tree of folders: `owner` builds a folder T below G1 and, through the
  kernel's route for sub-folders (`projects:Folder`, orders of 20), exactly 200 folders below T
  over four levels. (A tree of plain folders typed afterwards cannot be built any more: attaching
  `projects:Folder` to a folder below another answers `projects.foreign_part`.) `padmin` moves T
  from G1 to G2 (one link of `parent` to G2 with `"replace": true`) → works; time that order (the
  hook counts the folders below T, the kernel moves the placements of each) and record it next to
  the kernel's time limit. With a 201st folder below T, the same move →
  `projects.too_many_folders` (`params.max: 200`), T stays below G1; `removeFolder` T with 151
  or more folders below → `projects.too_large` (`params.max: 150`), nothing deleted. Then, with
  exactly 150 folders below T, `padmin` deletes T (`removeFolder`) → works: the kernel runs
  `guardFolder` for every sub-folder (`deletedWith` T, the kernel's `parent` is foreign to the
  module), which passes after reading T alone. Time it and record the statements next to the
  kernel's time limit, also with 50 and 100 sub-folders and on a loaded server (measured on the
  kernel image of 0.13.0-beta.5 at moderate load: about 69 statements and 0.04 s per sub-folder,
  200 in 8.0 to 8.3 s, 100 in 4.0 s; expected for 150 about 6 s, under 10 s on a loaded server).
  A move of 200 took about 4 s, which is why a move keeps the bound of 200. Creating folders below a
  folder of the project in one order: record the statements and the time of orders of 50 and 100
  (documented: create at most about 50 in one order; 100 ran past the kernel's limit in an earlier build).
- C151. An area "Offers" and a folder F6 below the project folder with `defaultArea` "Offers". A
  `projects:Folder` H created by `owner` in the room of "Offers" in an order of its own, then
  linked below F6 in a later order → refused for `owner` and `padmin` with the kernel's
  `rights.denied` (`params.art: "place"`): hanging an existing folder below one that lies in rooms
  it does not lie in (here P's project room) places it there, for which the kernel asks `place` on
  `projects:Folder`, and no profile of people holds it (0.8.0-alpha.3 as finally built; an
  earlier build of it gave `manager` and `admin` the right). `tadmin` → refused as well with
  `projects.not_permitted` (`params.art: "create"`) from `guardFolder`, whose check comes before
  the kernel's `place` check. `moveFolder` H below F6 → `projects.folder_moves`: H is in no project yet, so
  the operation does not hang it in. A folder for the area is created below F6 instead (the
  kernel's route for sub-folders) → works, it lies in the area room through F6. H stays where it
  was made, of its own in the area room: `removeArea` "Offers" without `moveContent` →
  `projects.area_not_empty` (H is content); with `moveContent` → works, H lies in "General".

### Repair queue (0.6.0)

Setup: a tenant with the 0.5.0 package and stock: P5 with `status` `on_hold`, `projectManager`
`me` and three `projectMembers`, a document lying of its own in its project room; P6 `archived`
with a removal begun (`removal` set, as 0.5.0 left it); P7 `cancelled`; P8 closed (archived and
frozen; a 0.5.0 tenant cannot make it: the kernel refuses the freeze with `object.no_freeze`,
so P8 is left out where the stock cannot be built, and the checks on P8 are skipped and recorded
as such). Pdrift: a project whose room `tadmin` hung outside `projects`. Then the operator syncs to 0.6.0. Time each step; a schedule can be run at once in a
development tenant with `POST /v1/modules/projects/schedules/repairQueue/run`.

- C109. The upgrade: the sync answers within seconds for a handful of projects (record how long
  the tenant answered `503 tenant.syncing`, and for how many projects). The hook's answer:
  `queued` 3, `closed` 1 (0 without P8), `closedUnconverted` empty, `failed` 1 with
  `failedItems` `[{project: Pdrift, errorId: projects.out_of_reach}]`; the sync succeeds and the
  module is not held (`module.upgrade_pending` never answers). P5 to P7 carry `NeedsRepair` with
  `repairReason` `upgrade`, P8 none, and the kernel reports no `frozenSkipped` for the module (the
  hook leaves P8 out before writing; if the kernel reports some, record it). Then query each filter of the queue
  and record its hits: `@projects:repairQueue` lists P5 to P7 (by ID), `@projects:repairInProgress`
  none, `@projects:repairFindings` none; after the first run `repairInProgress` lists P5 only. A
  filter that lists more, fewer or P8 fails the check.
- C110. The schedule: `GET` the module's schedules lists `repairQueue` (`FREQ=MINUTELY`). The
  kernel makes the generator on its next scheduler pass after the module is synced and active
  (passes come every 20 s), not in the sync itself: right after the upgrade `GET /v1/generators`
  may still be empty; wait 30 s and ask again. Two runs
  in a row (in two following minutes): the first answers `phase: marked` and writes `attemptAt` on P5; the second
  `phase: done` (or `section`): P5 carries `OnHold` and no `status`, a manager party for `me` and
  three member parties, no `projectManager` or `projectMembers` links, its groups unchanged, the
  document in "General", no `NeedsRepair`. Then P6: `Archived`, no `removal`, and a `tasks:Task`
  part with `role` `projects:admin`, status `open`, origin `projects` and the line `- [removal] …`;
  check that a holder of the role sees it in the views of `tasks`. P7: `Cancelled`. After all,
  the next run answers `{project: null}`. Record the kernel's record of each run.
- C111. Abort and restart: queue P5 again (attach `NeedsRepair` as `padmin`, naming every
  attribute: `repairReason` and `attemptAt`, `failures`, `lastError`, `position`, `findingState`
  as `null`, since the kernel brings back the values of an earlier `NeedsRepair`) with enough work
  for several sections. On 0.6.0 the deprecated `projectMembers` cannot be linked past the module
  (`settleAccess` refuses it, `art: assignRoles`), so take the work from one of two places: stock of
  0.5.0 (run A: a project of the stock with 30 `projectMembers`, linked before the upgrade), or a
  project made through the module (`createProject` by `owner` with 30 accounts in
  `projectMembers`), whose groups `tadmin` then empties by hand (ending the memberships) so that
  the repair has 30 memberships to make again. Make one write of its work fail (for
  example a lock held on one of its steps). Which lock stops a write: the kernel checks a write
  lock on the objects an operation writes (the holder of a link, the object updated), not on the
  target of a lookup end, which it only holds (no lease check: someone else's write lock does not
  stop linking to the object). A new membership is the holder of its links to the group and the
  member, so a lock on the group `members` or on an account does not stop it (the fifth probe:
  the run ended `done`, 30 memberships, none twice; the module is right, the expectation was
  not), and the repair does not write the steps of P5 either. Locks that stop the work run: with
  run A a write lock on P5 itself (the conversion unlinks `projectMembers` there, P5 is the
  holder); with the other set-up, `tadmin` adds a membership of `eve` to `members` and puts a
  delete lock on it (the repair ends that membership; `lock.held` with `mode: delete`). Run
  twice: the work run fails and the kernel takes it
  back (P5 unchanged, `attemptAt` still the first mark). A held lock passes uncounted by the
  generator (the kernel leaves the occurrence open), so prefer a refusal by another means if one
  is at hand. Release the lock, run again two or more minutes after the mark → `phase: failed`, `failures: 1`, `lastError` names the mark; then two runs →
  `section` or `done`; repeat until done. Expected: the same parties, groups and memberships as a
  run without the lock, no party twice.
- C112. A project out of reach, and the failure limit. First: P5 queued and marked
  (`phase: marked`), then `tadmin` hangs P5's room outside `projects`. The following runs pass P5
  over: they answer another project or `{project: null, outOfReach: [{project: P5, errorId:
  projects.out_of_reach}]}`, write nothing to P5 (the module's account no longer writes its
  `NeedsRepair`, so no failure can be counted there), and every run succeeds:
  `GET /v1/generators` shows the generator `active` with `failures: 0` throughout (the kernel lets
  a generator rest after three failed runs in a row, for every project). `retryRepair` on P5 by
  `tadmin`, or by anyone who still reads P5 → `projects.out_of_reach`; by `padmin`, whose rights
  come from `projects` and who no longer reads P5 → `object.not_found` (nothing is said about a
  project the caller does not read). Hang the room back: the run after it goes by the
  minutes of the mark. Two or more minutes after the mark it counts the old mark (`failed`,
  `failures: 1`) and the queue goes on; within the minute after the mark it does the work
  (`section` or `done`), since the attempt belongs to that minute (the fifth probe, with runs on
  demand, saw `section` at `c:0` and then `done`: right). After a `section` the next attempt is
  marked anew; a run two or more minutes later counts it as `failed` ("did not finish") and then
  works. If `retryRepair` went through first (for
  example by `tadmin` before the room was hung out), it cleared the mark and the count: then the
  queue marks anew and the run after that answers `section` or `done`, with no failure counted. Second, the limit: hang the room of one step of P5
  outside `projects` (the project stays in reach). Run the schedule until it answers `given_up`:
  `failures` 5, `lastError` `projects.out_of_reach`, `findingState` `pending`; the next two runs
  answer `marked` and `finding`, and the finding names `- [repair] …`; further runs leave P5 alone;
  the generator stays `active` (a refused run, if any, is followed by one that counts it). Hang the
  step room back; `retryRepair` on P5 as `padmin` → `queued: true`; two runs → `done`,
  `NeedsRepair` and the finding gone. Repeat with `repairAccess` instead of `retryRepair` → same
  end. A settled finding, then closing: give P3 (archived, as in C108) a finding through a
  conversion with a removal begun; `archiveProject` → `projects.open_finding` naming
  `settleFinding`; setting the task to `done` as `padmin` → `tasks.status_reserved`;
  `settleFinding` on P3 as `padmin` → `removed: true`, `points: ["removal"]`, and the hooks of
  `tasks` let the module's account take the part off the archived project (record any refusal,
  in particular `tasks.part_reserved`); then `archiveProject` → closed. As `ann`, `settleFinding` →
  `projects.not_permitted`.
- C113. As `ann` (no `projects:admin`): `retryRepair` → `projects.not_permitted`;
  `POST /v1/modules/projects/ops/repairQueue` → `projects.not_permitted`, nothing written.
- C114. Measure a large project: P9 with 160 or 300 `projectMembers` (as 0.5.0 left it) queued.
  Record the time of each work run and the number of runs until `done`. Expected: no run near the
  kernel's 10 s, none above some 5 s (a work run starts no unit after 3 s or 250 reads; the
  stand-in counts at most some 280 calls of the kernel per run for 160 members, the hooks
  included), no `module.timeout` in the generator's runs and no `module.trap` in `checkParties`,
  the generator `active` throughout, and P9 `done` in some forty to sixty work runs, one each minute (one run counted 58: allow
  some 90 minutes);
  `position` is `core` while the conversion runs, and the last runs page through the memberships
  (`f:…` and `g:…`; never `null` with `section`). If a run still hits the 10 s, it is taken back and the next
  attempts work in smaller pieces (one party per unit, a fifth of the budget): record it with the
  timings, so that the budget and the chunk can be set from them.
  And a pure reading run: `repairAccess` for a large project that fits
  already (P9 after `done`, or a project with 100 steps); record the time of each call and
  whether it answers `done` in one call or stops with a `cursor` (a call that only counts starts
  no unit after 3 s or 250 reads; expected: every call under some 5 s).
- C114b. An account in many projects: `owner` creates projects with `createProject` naming the
  same account in `projectMembers` (and `owner` as manager) until there are 300, timing each
  call. Expected: the time stays flat (the stand-in counts some 65 calls of the kernel for each
  `createProject`, the first as the 300th), no `module.trap`. Then that account becomes a party of
  one more project by plain order (a `projects:Party` created and linked at `partyProject`, `role`
  and `who` as `owner`); expected about as fast as for an account in one project. Memberships and
  parties are found through the IDs both sides name, and whether `owner` manages a project is
  read from that project's manager group, not from `owner`'s groups.
- C115. A project whose room `tadmin` hung outside `projects` (Pdrift) is not queued: the module's
  account holds its rights on `NeedsRepair` in `projects` only, and the upgrade asks before it
  writes, so it lists Pdrift in `failedItems` (`projects.out_of_reach`) and the sync goes through
  (C109). After `tadmin` hangs the room back, `padmin` runs `repairAccess` for Pdrift → `done: true`. Also: a tenant administrator (`base:admin`)
  starts `repairQueue` by request (`POST /v1/modules/projects/ops/repairQueue`); record whether the module
  refuses it (`projects.not_permitted`) or runs it in the administrator's identity, with every
  write checked, as 0022 expects for an account that may create rooms in `projects`.

### Seats (0.8.0-alpha.2)

The timed checks record the kernel's time for the call (from its log), the number of orders and,
where the module answers one, `done`. Each is run twice: once cold, once again unchanged.

- C152. Who names a lead (`setStepLead`, and `stepLead` of `addStep`): (a) No role writes the
  plan: `contributor` writes in "General" only, steps are written by the manager, the step's lead
  and `projects:admin`. A member who leads S2 (and so writes it) names `lead2` for S2 → works; the
  same member for S1, which it does not write → `projects.not_permitted` (`art:
  "write@projects:Step"`). A caller who writes S1 through a direct `lead` at its step room but does
  not read P → `projects.not_permitted` (0.8.0-alpha.2 answered `module.error`, "step has no
  project"), with the seat `manager` of P filled and empty. (b) A member whose role only reads the plan
  (a party of a role with access `read`) → `projects.not_permitted`, also through the kernel's
  seat route (`seat` with `room` the step room, `seat` `lead`). (c) Project R whose seat `manager`
  is empty while its manager party names `owner` (as in C17): `outsider` with read on R's plan
  only, with write on the step but not on R, and with write on both → each
  `projects.not_permitted` (`params.art: "assignRoles"`): the empty seat opens nothing while a manager
  party names someone. (d) An `unseat` of
  someone who does not lead the step changes nothing. (e) Another order holds a lock on S1 →
  the seat change is refused with `lock.held`.
- C153. Archiving at size, timed: a project with M member parties and S steps, each step led by
  an account of its own → `closeProject`; record the time and the statements. Expected: the
  group `archived` holds every seat holder, `archived` is assigned at the project room and every
  area room; nobody taking part writes. Then `reopenProject`, timed → the group is gone. A project
  whose block would take longer than one call (the estimate of [hooks.md](hooks.md), at most
  12 000) → `closeProject` answers `projects.too_large` with `params.cost` and `params.max` at
  once, nothing archived. Expected: accepted for 60 × 0, 60 × 20, 30 × 25, 10 × 50, 30 × 50,
  120 × 0, 139 × 0, 149 × 0, 147 × 1, 60 × 35, 60 × 40, 60 × 49, 30 × 66, 10 × 60, 10 × 65 and
  10 × 77; refused for 150 × 0, 148 × 1, 60 × 50, 60 × 100, 30 × 67 and 10 × 78 (10 of the 60 in a
  contributor role). Record
  `params.cost` (or the estimate, for an accepted size, with 75 per holder, 25 per room and 5 per
  assignment found at the rooms) beside the statements measured. Expected estimates of the
  accepted sizes (an accepted block finds one assignment more than it looks at rooms): 149 × 0
  11 995, 147 × 1 11 980, 60 × 49 11 935, 30 × 66 11 980, 10 × 77 11 965. Refused before the
  assignments are read, with `params.found` 0: 150 × 0 `params.cost` 12 050, 148 × 1 12 025;
  refused while reading them: 60 × 50, 30 × 67 and 10 × 78 `params.cost` 12 005 each. Record
  also the statements of the queries by room alone per room (`query` of `base:Assignment` with `room` at every room looked
  at, and `query` of `base:Room` with `room` at the project room and the read room). The weights
  were measured on the kernel image of 0.13.0-beta.5 (about 71 statements per holder, about 27 per
  room with its assignment, the query one SQL statement per room); the estimate should lie 5 to
  8 % above the statements measured, and no accepted archive should go past about 11 500
  statements, nor take more than about 4.5 s at low load, up to about 7 s at moderate load. For
  every size that was accepted, `reopenProject` works, by the manager and by `padmin`, within the time
  limit; record its statements against the archive's (expected about half).
- C154. No bound on what lies in the rooms (kernel feature `query-room`): a project with 6 000
  documents in its project room and in a step room, and `tadmin` assigning `projects:lead`
  directly to an account at that step room → `closeProject` works, the direct holder is a
  member of the group `archived`; record the time and the statements against the same project
  without the documents (expected nearly the same). `tadmin` creates a room by hand directly in
  the project room of another project and assigns `projects:lead` directly to an account there →
  `closeProject` makes that account a member of the group `archived`: the archive blocks it. A
  room made below that room is not looked at (one level only). A project with 150 accounts holding
  `projects:member` directly at its project room → `closeProject` answers `projects.too_large`
  (`params.found`, `params.cost`, `params.max` 12 000; the hint names ending direct assignments at
  the project's rooms) and nothing is archived.
- C155. Areas at size, timed: a project with N parties (N = 20, 40, 60) creates an area and an
  entry that gives the member role access write → the seats of the area room follow in the same
  call; record the time for each N, and for `removeArea`. From 0.8.0 a seat is a role: a writer
  in an area sits on `editors` only, a reader on `informed` only, and the entry moves each member
  from `informed` to `editors` (an unseat and a seat each, unseats first; seats past the budget or
  past 3 s of the call go to the repair queue). Record the area and the entry as orders of their
  own as well (the diagnosis of 0.8.0-alpha.2: N = 40 met the limit with the entry), and the area
  with its entry linked to it before the area is linked to the project (one seat per person, on
  `editors`, no unseat). A project with 132 member parties creates an area → accepted, 132 seats
  at most at once (fewer by the time of the call), the rest left to the queue (`NeedsRepair`), no
  `projects.too_large` (in earlier 0.8.0 pre-release builds: refused with `params.seats` 133); with 131 → works, timed: expected about 4 s with little
  load (measured on the kernel image of 0.13.0-beta.5: 107 parties in 2.9 s and 9 614 statements,
  about 0.30 ms per statement). An entry linked to its area before its role seats once, at the link
  of the role. An area plus a write entry in one order at 100 and 131 parties: each change is
  checked on its own, the kernel's limit holds for the order; record the time and the statements
  (measured on the kernel image of 0.13.0-beta.5 at little load: 100 parties 16 116 statements in
  5.1 s, 131 parties 20 381 in 6.7 s, both accepted; a moderately loaded server could take 8 to
  12 s for 131, so the documented advice stays at most about 60 people in one such order). Now a
  change that unseats weighs 160 per person (unseating took about 78 ms, seating 26 ms):
  removing the write entry at N = 20 and 60 works (measured 1.81 s and 4.92 s in earlier 0.8.0 pre-release builds, when
  it only unseated; now it moves each member back to `informed`), at N = 99 or 131 it is refused
  before any seat (`params.unseats` 99 / 131, `params.cost` 16 590 / 21 710); at 70 it works,
  timed (the unseats as far as 3.5 s of the call go, the rest and the seats on `informed` with the
  queue). The same bound holds from read to write now: an entry turning the member role from read
  to write at N = 99 or 131 → `projects.too_large` (`params.unseats` 99 / 131). `removeArea` at
  N = 20, 40, 60 with the entry goes in one call (one seat per person: estimates 1 664, 2 344,
  3 024).
- C156. Repair of a drifted project, timed: a project of 60 member parties and 100 steps, each
  with a lead (as in C153), not archived; `tadmin` unseats 30 holders
  across the project room, "General", the read room and 20 step rooms → `repairAccess` for the
  project until `done: true`; record the time of each call and the number of calls. `tadmin`
  cannot seat accounts the parties do not name: every seat is filled by the module's operations
  (`seat.operation_only`). Expected: the holders the parties name sit again; a lead unseated from
  a step room's `lead` stays unseated, since the lead lives only in that seat (an emptied lead is a
  changed lead, no deviation), and the step's read room and `participants` follow it; a second
  run changes nothing.
- C157. Direct seat profiles after archiving: `tadmin` assigns `projects:member` to `outsider`
  directly at the project room of an archived project → `outsider` is not blocked until
  `repairAccess` runs for the project; afterwards `outsider` is a member of the group `archived`.
  The same for an agent invited by `owner`: it is left out of the group (the module cannot read
  it), with no error.
- C158. Taking over through the default party (0.8.0-alpha.3): `outsider` holds `projects:manager`
  directly at the project room of a project whose manager party is the creator's default party,
  and holds no seat. In one order: create a party in the project room, link `partyProject` to the
  project, link `role` to `projects:manager`, link `who` to `outsider` → `projects.not_permitted`
  (`params.art: "assignRoles"`), the default party and the seat `manager` unchanged. The same after a
  hand-over, with `update byDefault: true` on the manager party first in the order → refused at
  that update. The manager adding a manager party of its own, and `createProject` with another
  `projectManager`, still replace the default party.
- C159. A role without access that reaches an area (0.8.0-alpha.3): a tenant role with access
  `none` and an entry giving it `read` in an area. `outsider` (as in C158) names someone in such a
  party → `projects.not_permitted`; the manager names `ann` → `ann` on `informed` of the area room.
  `outsider` unlinking `who` → `projects.not_permitted`; deleting the filled party, or unlinking it
  from the project → `projects.party_filled`; the seat unchanged each time.
- C160. `setStepLead` by a caller who writes the step but cannot read the project (the profile
  `projects:lead` assigned directly at the step room): refused with `projects.not_permitted` and
  `params.id` the step, also once the project is closed; the project's ID appears nowhere in the
  answer.
- C161. A direct copy of a project with the kernel's `clone` (room `projects`) by `padmin` →
  works: the copy has its project folder, rooms and seats. By `owner` (a planner, from
  0.8.0-alpha.3 without `create` on `projects:ProjectFolder`) → refused, nothing created; the
  kernel answers `404 room.unknown` (`params.room` the room `projects`), a rights error it masks,
  not `rights.denied`; `owner` copies with `cloneProject` instead. Direct creates of a project
  folder (0.8.0-alpha.3): `padmin` creates a `projects:ProjectFolder` in the project room of a
  project it administers → `projects.folder_fixed` (`params.op: "create"`). `tadmin` creates a
  document in "General"; `owner` and `tadmin` attach `projects:ProjectFolder` to it →
  `projects.foreign_type` (`guardTypes`: no type of the module on another module's object), the
  document stays deletable (`padmin` does not read documents in "General" and gets
  `object.not_found`). `padmin` clones the project folder of a project alone → refused, nothing
  created: the copy hangs at the same project, whose end `projectFolder` takes one folder, so the
  kernel refuses the copy's link at `project` before any hook of the module judges it
  (`integrity.violated` with `unnamed: 1` and an empty `violations`: the object that would break
  the maximum is the copy, which the answer does not name as it was never made). Where a kernel
  lets the copy be made, `settleAccess` refuses it (`projects.folder_fixed` with `params.op:
  "clone"`).
- C162. The block's budget after archiving (0.8.0-alpha.3): a project of 55 members and no
  steps, archived → `repairAccess` with nobody new → works, whatever the number of rooms.
  `padmin` names 10 further parties there → each works, its holder joins the group `archived`
  (the group would need about 350 members before reopening it passed the budget). `padmin` adds
  areas to the archived project one by one: each seats the project's people (66 with the manager)
  at the new area room and brings an assignment of the block → accepted up to the 12th area; the
  13th → `projects.too_large` (`params.seats` 66, `params.cost` 12 220, past 12 000), no seat
  written. Record the statements and the time of each area, on a loaded server and on one with
  little load (measured on the kernel image of 0.13.0-beta.5 with a budget of 10 000: the 1st to
  6th area 7 391 to 8 409 statements in 2.4 to 2.9 s, about 204 statements per further area room):
  no accepted area should take more than about 6 s with little load. `reopenProject` works after the last accepted
  one. On an archived project with more than 5000 objects in its rooms and nothing to repair,
  `repairAccess` works (no bound on the objects since the query by room).
- C163. A party has one role (0.8.0-alpha.3): `outsider` (as in C158) creates a party in the
  project room with `partyProject` the project, `role` a tenant role with access `none` and no area
  entry, `who` itself → works, no seat. Then, in one order, link `role` `projects:manager`, unlink
  the old role, unlink `who` of the real manager party, delete it → `projects.one_role` at the
  first link, nothing changed, the seat `manager` unchanged. The same with
  `projects:member`, `projects:contributor` and a tenant role with access `none` that an entry
  opens an area to. The same orders with the old role unlinked first → `projects.not_permitted`
  (`params.art: "assignRoles"`, `params.end: "role"`). The manager changes the role of a filled
  party (unlink, then link) → works, the seats follow; the same with one link of the new role with
  `"replace": true` → works. `outsider` changes the role of the real manager party with `replace`
  → `projects.not_permitted` (`params.art: "assignRoles"`), nothing changed. Record whether the kernel's own answer to a second role (`cardinality.violated`) is
  ever reached (it should not be: `guardParty` answers before the kernel links).
  From 0.8.0-alpha.3 on, the same for every end of one target in the table of
  [reference policies](hooks.md#reference-policies): as `owner` (manager of P) and, where the
  kernel lets the module's account write directly, as `system`, link a second target while one is
  linked, each in an order of its own → refused at that link, whatever the object names:
  `partyProject` (`projects.end_set`), a party's `role` (`projects.one_role`) and `area`, an
  entry's `accessRole`, a step's `stepProject`, a dependency's `successor` and `predecessor`, a
  folder's `defaultArea` (`projects.end_taken`), an area's `areaProject` and an entry's
  `accessArea` (`projects.area_moves`); unlinking `partyProject` of an unfilled party →
  `projects.end_set`. A party's `who`, which no `before` guard holds, answers the kernel's
  `cardinality.violated`. With `"replace": true` the ends of policy `replace` take the link and
  each part is checked as an unlink and a link; `partyProject`, `areaProject` and `accessArea`
  stay refused. As `owner`: an entry's `accessRole` with `replace` → works (from 0.8.0-alpha.3
  the profile `manager` holds write on entries; before, the kernel's
  `rights.denied`, `art: "write"`); a dependency's `successor` with `replace` to another step of
  P → the kernel's `rights.denied` (`art: "place"`, the new successor's step room: a dependency
  is a part of its successor, and no profile of people holds `place`); deleting the dependency and
  `addDependency` with the new successor → works; a dependency's `predecessor` with `replace` →
  works (no part end); a step's `stepProject` with `replace` → the
  kernel's `rights.denied` (`art: "place"`): steps move with `moveStep`. No seat changes in any of the refused orders.
- C164. `setStepLead` without reading (0.8.0-alpha.3): a caller who cannot read the project names
  a lead it cannot read → `projects.bad_params` (`param: "lead"`), the same answer before and
  after the project is closed. A caller who cannot read a step calls `setStepLead` with the step
  room (`room`, `seat: "lead"`, `holder` someone who does not lead it, `change: "unseat"`) →
  `projects.bad_params` (`param: "room"`), neither the step nor its lead in the answer. With the
  seat `manager` empty and a caller who cannot read the project, every refusal is
  `projects.not_permitted` naming the step only.
- C165. `removeArea` and the right to assign roles (0.8.0-alpha.3): `outsider` (as in C158) removes an
  area with a filled party named for it → `projects.not_permitted` (`params.art: "assignRoles"`), the
  area and its seats unchanged; the same for an area whose entry opens it to a filled party of a
  role without access. An area whose entries only concern roles with access in the project (its
  content moves to "General", where they keep their access) → `outsider` removes it. The manager
  and `padmin` remove each.
- C166. A manager carried into another project by a second `partyProject` (0.8.0-alpha.3):
  `owner` manages P and only reads Q (`second` manages Q). In one order: create a party in
  P's room, link `partyProject` to P, `role` to `projects:manager`, `partyProject` to Q → refused at
  that link (`projects.end_set`); the order goes no further (the rest of the scenario: `who` to
  `owner`, a second party linked to Q and unlinked again, `who` unlinked, both parties deleted,
  `handOverProject` for Q). The seat `manager` of Q holds `second` only, before and after.
  Separately: `owner` links a new party to Q → `projects.not_permitted` (`params.end:
  "partyProject"`); `owner` unlinks `partyProject` of an unfilled party of P →
  `projects.end_set`.
- C167. The project room unlinked to open the check of who may assign roles (0.8.0-alpha.3):
  `outsider` (as in C158, writing the project) unlinks `room` of the project →
  `projects.end_fixed`; the same for `generalRoom` and a step's `room`, and for linking a second
  room to each of these and to `attachedRoom` and an area's `room`. Unlinking the project's or a
  step's `attachedRoom`, or an area's `room`, which `outsider` does not read → the kernel's
  `unlink.refused` (409; a hook refused over a room the caller cannot read, so the answer does
  not name it); the same unlink naming the room as `target` → 404 `reference.not_found` (kernel
  0.13.0-beta.5: an unreadable target answers as one not linked), nothing changed. Then, in one order, `outsider` links `who` of the manager party to itself with
  `replace` → `projects.not_permitted` (`params.art: "assignRoles"`; a plain link beside the filled
  one: the kernel's `cardinality.violated`).
- C168. An empty seat `manager` (0.8.0-alpha.3): `owner` takes itself off the seat
  `manager` of P (the kernel lets every holder do so). `outsider` (writing the project) links
  `who` of the manager party to itself with `replace` → `projects.not_permitted` (a plain link
  beside the filled one: the kernel's `cardinality.violated`); `outsider` names a step's lead
  with `setStepLead` → `projects.not_permitted`. `owner` still manages through its party, so
  nobody else claims P, but its write on P came from the seat: `owner` names a lead with
  `setStepLead` → `projects.not_permitted` (`params.art: "write@projects:Step"`), and hands over
  with `handOverProject` → `projects.not_permitted` (`params.art: "handOver"`), as in C176.
  `repairAccess` for P (by `tadmin` or `padmin`) seats `owner` on `manager` again; then `owner`
  names leads and hands over as before.
- C169. A party attached to a project one only reads (0.8.0-alpha.3): `mem` (a member of P,
  reading P) holds `create` on `projects:Party` nowhere, so the kernel refuses each try before the
  hook: a party created in P's project room, or in a room of `mem`'s own, with `partyProject` P →
  `rights.denied` (`params.art: "create"`), nothing written. The module's check (`guardParty`,
  `projects.not_permitted` with `params.end: "partyProject"`) is reached by an account that may
  create parties but does not write P: `owner`, in a project Q of its own, creates a party in Q's
  project room and links `partyProject` to P (which it reads as a member, as in C170's setup, but
  does not write) → `projects.not_permitted` or the kernel's `rights.denied` (`params.art:
  "write"`); record which. `owner` and `padmin` add parties to P as before.
- C170. Parts created into their whole or copied alone (0.8.0-alpha.3; the kernel links
  `sameWholeAs` and a copy's links inside the create, and from kernels after 0.13.0-beta.4.1 runs
  their link hooks, `new` naming the object not made yet): `owner`
  (reading Q only) creates a party in P's room with `sameWholeAs` a party of Q → refused, nothing
  created; with `sameWholeAs` a party of P → works, the party in
  P. `mem` copies an unfilled party of P alone (`clone`) → refused by the kernel
  (`rights.denied`: `mem` creates no parties); `owner` copies an unfilled party of P → works. A
  `base:Folder` with `sameWholeAs` a folder of P: `owner` and `padmin` → `rights.denied`
  (`params.art: "create"`: they create no plain folders), `tadmin` → `projects.folder_plain`
  (`checkFolders`, the module's check). `mem` creates a `projects:Folder` so, or a step with
  `sameWholeAs` a step of P → `rights.denied` (the kernel, before any hook); `owner` creates a
  step of P so → the step gets its rooms as one linked to P. The refusal of the first case
  (`owner`, a party of Q): on a kernel that runs the link hooks, `guardParty` at the link
  (`projects.not_permitted`, `params.end: "partyProject"`: the hooks run before the link's own
  rights); before, the kernel's `rights.denied` with `params.art: "write"` on Q. `tadmin`'s plain
  folder answers `projects.folder_plain` from `guardFolder` at the link, before `checkFolders`.
  Record which answer comes, and that the step and the party created into P are settled once (one
  step room, one seat each).
- C171. A party with two projects past the hooks (0.8.0-alpha.3): only where the
  kernel allows a test fixture to write past the module's hooks (a database fixture); otherwise
  skip. A party of P that also names Q → `repairAccess` for Q seats nobody for it, and
  `handOverProject` for Q by the party's `who` → `projects.not_permitted`.
- C172. A manager party deleted with a whole (0.8.0-alpha.3; as C17, `tadmin` assigns the profile
  `manager` to `outsider` at P's project room, no party, no seat). In one order `outsider`
  attaches `tasks:Task` to the manager party of P (works on its own), creates a task W in P's
  project room and links `tasks:Task.parent` from the party to W → `projects.foreign_part`,
  nothing written. The same with a `dms:Document` attached to the party (→ `projects.foreign_type`
  at the attach; it would bring `dms:Document.container`), with `projects:AreaAccess` attached to
  the party (→ `projects.foreign_type`), and with a party created with `sameWholeAs` a subtask and
  the types `projects:Party` and `tasks:Task` (→ `projects.foreign_part`, from `guardTypes` at the
  link the create makes on a kernel that runs it, else at the create). Then, only where a
  database fixture can delete the manager party past the hooks (on a kernel that runs delete hooks
  for parts, a task W made the manager party's whole by such a fixture and deleted by `outsider` →
  `projects.party_filled`, `deletedWith` W, nothing deleted; see C181): `outsider` creates a manager party
  of P naming itself → `projects.not_permitted` (`params.art: "assignRoles"`), the seat `manager`
  still holds `owner`. Before `owner` names a new one: `owner` names `outsider` in a party of a
  tenant role without access (`tenant:visitor`, access `none`) and unlinks its `who`, so the party
  names nobody; `outsider` links that party's `area` to an area of P → works, and the seat
  `manager` still holds `owner` (a full settle keeps it while no manager party names anyone);
  `outsider` creates a manager party naming itself again → `projects.not_permitted`. Then `owner`
  names a new manager party → works. Record whether the kernel ran
  the hooks on `attach` of the party for each foreign type (it should: they run for every type of
  the object).
- C173. An area with an entry made outside the project (0.8.0-alpha.3): `outsider` (holding
  write in P's project room as in C172) is named by `owner` in a party of a tenant role without
  access (`tenant:visitor`, access `none`) → works, it seats nobody. An area cannot end an order
  without its project (`areaProject` and `room` are required: `integrity.violated`), so the
  entry is made before the area joins its project, in one order: `outsider` creates an area A3,
  an entry (A3, `tenant:visitor`, `write`), and then links `areaProject` of A3 to P →
  `projects.not_permitted` (`params.art: "assignRoles"`, `params.end: "areaProject"`) at that link,
  nothing written, `outsider` sits on no seat. The same with A3 created with `sameWholeAs` an area
  of P (refused at the create). `owner` sends the same order → A3 gets its room, `outsider` sits
  on its seat `editors`.
- C174. Areas removed in an explicit transaction (0.8.0-alpha.3): in one transaction (`POST
  /v1/transactions`, then the orders, then `POST /v1/transactions/{id}/end`) `outsider` attaches
  `projects:AreaAccess` to the manager party of P → `projects.foreign_type` at that order. `owner` runs
  `removeArea` for an area with entries in an explicit transaction → works; the entries go with
  the area after being unlinked, every seat of P's rooms as before.
- C175. A folder moved within its project (0.8.0-alpha.3; `replace` from kernels after
  0.13.0-beta.4.1): `owner` links `parent` of a folder F2 of P to another folder of P with
  `"replace": true` → works, F2 below the new parent, its items and sub-folders along. The plain
  link of the new parent before the unlink → `cardinality.violated` at the link (the kernel). The
  unlink alone → `object.last_room` (the kernel), or for a folder with a default area
  `projects.folder_moves` at the end of the order; nothing written. `mem` unlinks `parent` of F2,
  or links it with `replace` → `projects.not_permitted`. Moves into another project: C180.
- C176. A manager who left the seat, then an outsider (0.8.0-alpha.3): `owner` takes itself off
  the seat `manager` of P (one order). In the next order `outsider` creates a manager party of P
  naming itself, and in another links `who` of the manager party to itself with `replace` → both
  `projects.not_permitted` (a plain link beside the filled one: the kernel's
  `cardinality.violated`); `outsider` creates an area of P and links it → `projects.not_permitted`
  (`params.end: "areaProject"`). `owner` hands over to `mem` with `handOverProject` →
  `projects.not_permitted` (its write on P came from the seat). `tadmin` runs `repairAccess` for P
  → `owner` sits on the seat `manager` again; now `owner` hands over to `mem` → works.
- C177. Folders and types of other modules at the module's objects (0.8.0-alpha.3): `outsider`
  and `owner` create no plain `base:Folder` (the kernel: `rights.denied`, `params.art:
  "create"`), so `tadmin`, who may, tests the hook: a plain `base:Folder` linked `of` P or a step
  of P → `projects.end_fixed` (`guardTypes`); linked `of` a document → works. `owner` attaches
  `base:Folder` to a step → `projects.foreign_type`; a task with a deadline to a step → works.
  `outsider` creates a party marked `byDefault` → `projects.not_permitted` (`params.end:
  "byDefault"`).

- C178. A step moved into a project by someone who only writes it (0.8.0-alpha.3): `outsider`
  (holding the profile `manager` at P's project room as in C172, no party, no seat) creates a
  project Q of its own, a step S in Q and names `mem2` (any account outside P) its lead. `outsider`
  runs `moveStep` of S to P → `projects.not_permitted` (`params.art: "assignRoles"`), nothing
  written: S stays in Q, `mem2` sits on no seat of P. The same relinking `stepProject` directly
  is refused by the kernel before the module's check: place in P's project room, unlink, link →
  `rights.denied` (`params.art: "place"`); link the new project before unlinking the old one →
  `projects.end_taken`; nothing written either way. The module's refusal by the right to assign roles
  is seen through `moveStep` only. With
  `leadMayHandOver` set at P and `outsider` itself the lead of S → still `projects.not_permitted`.
  `outsider` takes the lead off S, then moves it → works. `owner`, manager of P and of a project
  Q2, moves a step of Q2 with a lead to P → works, the lead sits on P's `participants`.
  Besides: `outsider` deletes a dependency of P, and a folder of P, by plain order (or
  `removeFolder`) → `projects.not_permitted`; `owner` does → works.
- C179. Handing over with `replace` (kernels after 0.13.0-beta.4.1): `owner` runs
  `handOverProject` to `second` → works, `owner` leaves the seat `manager`, `second` sits on it,
  the manager party keeps its ID and names `second` alone at `who` (the kernel's log names neither
  hooks nor `replace`: that the link replaced the old one shows in the party, which never named
  two, and in the manager party's ID kept). `outsider` (holding the profile `manager` at P's project room as in
  C172, no party, no seat) sends the same link with `replace` naming itself → `projects.not_permitted`
  (`params.art: "assignRoles"`), nothing changed. The plain link of `second` beside `owner` →
  `cardinality.violated`. `owner` relinks
  `stepProject` of a step without lead to Q (which it manages) directly with `replace`, with or
  without placing the step in Q's project room first → the kernel's `rights.denied`
  (`params.art: "place"`, `type: "projects:Step"`): a step follows its project into its rooms,
  and no profile of people holds `place` on steps. `moveStep` → works; it writes that link.
- C180. A folder moved into another project with `moveFolder` (0.8.0-alpha.3, kernels after
  0.13.0-beta.4.1): `owner` manages P and Q. A folder F7 of P without default area, with two
  sub-folders, lying only through its parent: `owner` links `parent` of F7 to Q's project folder
  directly with `"replace": true` → the kernel's `rights.denied` (`params.art: "place"`): the
  folders would follow their new parent into Q's project room, and no profile of people holds
  `place`. `moveFolder` with `folder` F7 and `parent` Q's project folder → works (`moved: true`,
  `project` Q; the link is written by `projects:system`); F7 and its sub-folders lie in Q's project
  room and no longer in P's, their filings stay. Record the statements and the time. Within P,
  below a folder of P with a default area: the direct link → `rights.denied` (`art: "place"`,
  the area's room); `moveFolder` → works, F7 then lies in the area's room as well. The same
  operation by `second` (manages Q, only reads P) or by someone who manages P only →
  `projects.not_permitted` (`params.art: "move"`), nothing written. The plain link of Q's project
  folder beside the old parent → `projects.folder_moves` (`guardFolder`, before the kernel's
  `cardinality.violated`). `moveFolder` of a folder of P with a default area of P, or with a
  sub-folder that names one → `projects.area_foreign`; below itself or one of its sub-folders →
  `projects.folder_cycle`; with 201 sub-folders → `projects.too_many_folders` (`params.max` 200,
  as `guardFolder` bounds a move; only `removeFolder` answers `projects.too_large`, from 151); out
  of or into an archived project → `projects.not_permitted` (`params.art: "write"`). Out of, into
  and within a closed project → `projects.frozen`, also where the folder hangs below that parent
  already: archive the project first and then close it (`archiveProject` takes an archived project
  only; on a running one it answers `projects.state_conflict`). Nothing written in the refused
  calls. (A folder
  that lies of its own in P's project room as well, for `projects.folder_room`, cannot be made
  through the kernel: a `projects:Folder` created with `room` and `parent` lies through its whole
  only. Covered by the unit tests.)
- C181. Parts deleted with a whole of another module (kernels after 0.13.0-beta.4.1): every path
  the module knows to make one of its objects a part of another module's object is refused
  (C172, C177), so this needs a database fixture that links a manager party of P (naming `owner`)
  as a subtask of a task W (`tasks:Task.parent`) past the hooks; skip it where none exists. Then
  `outsider`, who may delete W, deletes W → `projects.party_filled` from `guardDelete` (the hook
  runs with `deletedWith` W), nothing deleted; where `outsider` cannot read the party, the kernel
  answers the generic `delete.part_refused`. The same with a step of P as the subtask →
  `projects.use_operation`. `owner` deletes a folder of P with 5 sub-folders → works; the kernel's
  log names no hooks, so record the statements instead: the sub-folders' `guardFolder` pass after
  one read each (an earlier build: about 140 statements per sub-folder, 1 019 for 5; expected now well
  below); `outsider` → `projects.not_permitted` (the folder's own hook first). A group made a part of P over a reference of the module: as
  `tadmin`, attach `projects:Party` to a group → `projects.foreign_type` (`guardTypes`), so the
  link at `partyProject` that the kernel would refuse with `partOf.kernel_object` is not reached;
  record which answer comes.
- C182. `removeArea` at size (0.8.0-alpha.3): estimate and parts. Weights (refitted to
  the removals measured on the kernel image of 0.13.0-beta.5): 950, 2 per party, 32 per seat, 90 per item, 400 per named party, budget 4 800 (the final delete at most about 4.5 s at about 0.95 ms a
  statement, as on a host of two cores; 6 000 before, whose last delete took 5.64 s for 5 465
  statements there).
  1. Without entries: 112 members (113 parties and seats: 4 792) → `done: true` at once; 113
     members (4 826) → `done: false` (`unseated` 1), then `done: true`. Time the removal at 112:
     expected at most about 4.5 s at little load, also on a host of two cores. The same with an
     entry giving the member role write (from 0.8.0 one seat per person, on `editors`, so the same
     numbers; before, 58 members with the entry made 117 seats, 4 812, and needed a part). Each part and each refusal: nothing deleted that the answer does not name.
  2. Without entries, 131 members (132 seats, estimate 5 438; measured 4 889 and 4 936 statements
     in 3.8 to 4.2 s) → `done: false` (`unseated` 20), then `done: true` (112 seats, 4 798).
  3. Weights: in a project of 10 members, an area with 38 documents and `moveContent` (estimate
     4 744; with 50 measured before 5 495 against 5 824) and one with 8 parties named for it
     (estimate 4 796; with 10 measured before 5 323 against 5 664): record the statements;
     expected 5 to 15 % below the estimate. 38 documents → `done: true` at once; 42 →
     `done: false` first (10 informed unseated), then `done: true`; 43 → `projects.too_large`
     (`params.items` 43, `params.cost` 5 194, `params.max` 4 800), nothing moved or unseated; 8
     parties named for the area → `done: true` at once; 9 → `done: false` first, then `done:
     true`; 10 → `projects.too_large` (`params.cost` 5 664).
  Expected: no accepted call takes more than about 4.5 s at little load, also on a host of two
  cores; record the time and the statements of each call.
- C183. `removeArea` in parts (0.8.0-alpha.3; numbers of 0.8.0, a seat per person): a project with
  131 member parties and an area for all of them with an entry giving the member role write, the
  entry linked to the area before the area is linked to the project, in one order → accepted,
  the area seats each member once, on `editors` (132 seats with the manager's: estimate 5 438), as
  many at once as end within 3 s of the hook's start, the rest with the queue (`NeedsRepair`). Made
  the other way round (the area first, then the entry in an order of its own) the entry moves the
  members the area seated already from `informed` to `editors`, a move up each (an unseat and a
  seat together, never refused for their number: some 20 to 25 at once, bounded by time (about 45
  by weight), the rest whole with the queue, about 10 a run on a host of two cores (measured with
  0.8.0-alpha.4: 22 at once, then 92 of the 111 changes left (54 moves, 57 seats) in 8 runs
  shared with three other projects, about 11 a run; so allow some 12 to 15 runs before the area is seated); before 0.8.0-alpha.4 an unseat each, refused past 70), or the other
  way above (in earlier 0.8.0 pre-release builds the entry only added 131
  seats, and the area held 263). Wait until the queue has seated the area (no `NeedsRepair`, 131
  on `editors`, nobody on `informed`) before the first `removeArea`. 20 seats must end before the
  delete fits (to 112 seats: 4 798). First `removeArea` by `owner` → `done: false`, `unseated` 20
  (as many as end within 3.5 s of the call, at most 60), `seats` 112; the area carries
  `removing: true`, the unseated taken off `editors`, nothing deleted; record its time (expected
  at most about 3 s). Between the calls: `owner` creates a second area in the project → accepted,
  and the first area's room seats nobody new (`editors` unchanged); `tadmin` updates the first
  area with `removing: false` → `projects.use_operation`. The next call → `done: true`, the area,
  its entry and its room gone (4 798 estimated, expected at most about 4.5 s also on a host of
  two cores; measured with 0.8.0-alpha.3 for such a last call, 4 404 statements: 3.92 s and
  4.52 s, the parts before it 2.7 to 4.15 s). Then a project with 200 members whose area seats them all on
  `editors` (the entry made while ten take part, the other members added after it, as parties one
  order of ten at a time): `removeArea` until `done: true` → 94 seats must end (201 seats: 7 784,
  to 107: 4 776); a part takes at most 60 and as many as end within 3.5 s of its start (some 30
  to 40, depending on the host), so two to four parts, each at most about 4.5 s at little load,
  then the delete (at most about 4.5 s), no seat left (`GET /v1/rooms/{id}/seats` of the room
  answers `object.not_found`). Record each call's time and statements.
  Obstacles first and the way back (same build): in a fresh project of 131 members with the
  write entry, the area made the template of a series: `owner` attaches `tasks:Task` to the area
  with an assignee and a `recurrence` (`FREQ=DAILY`), then completes it (`tasks:complete`, or
  `status` done), so that `tasks` creates the next occurrence, which points at the area with
  `series` → the first `removeArea` → `projects.task_linked` (`params.ends` `occurrences`), nothing
  written: no `removing`, 131 editors; record the time of the refusal (expected well under 1 s).
  The bundled `tasks` 0.8.0-alpha.8 refuses the series at an area for `owner`
  (`tasks.series_needs_create`, hook `tasks:onSeriesStart`: setting the rule needs the right to
  create tasks in the area's room), so `projects.task_linked` is not reached at runtime and stays
  with the unit tests; record the error and go on. A subtask is no way to it: `tasks` 0.8.0-alpha.8 refuses a
  subtask under the task of another module's object (`tasks.subtask_not_allowed`). A protecting
  reference (`projects.referenced`) cannot be made with the bundled modules: from `tasks`
  0.8.0-alpha.8 and `dms` 0.7.0-alpha.22 on, `concerns` and a task's assignees are weak; the
  unit tests check it with a protecting reference of a made-up type. Without it, the rights of a
  part are those of the removal in one call (C165, from 0.8.0): `tadmin`, holding `delete` on the
  area but no right to assign roles at the project, starts a part of this area (the members keep
  "General") → accepted (`done: false`) and takes it back with `cancel: true` → accepted; with a
  filled party named for the area (someone's only access) its part → `projects.not_permitted`
  (`params.art` `assignRoles`), nothing written, and so is its `cancel` of a part `owner` began.
  A small area (one call) by `tadmin` behaves the same. After the first part (20 unseated): a new entry for another role, a party named for
  the area, a folder's `defaultArea` to it, `fileItem` with `area` → each `projects.area_removing`
  (409). `removeArea` with `cancel: true` by `owner` → `cancelled: true`, `seated` 20, `pending`
  0; the mark gone, 131 editors again; the entry for another role → accepted. In the 200-member
  project after two parts (some 60 to 94 unseated): `cancel: true` → `seated` as many as end
  within 3.5 s of the call at 30 ms each (at most 132), `pending` the rest where any, the project
  then carrying `NeedsRepair` (reason "seats left for the queue", `position` `core>.`); within
  two minutes the repair queue gives back the rest (201 seats) and takes `NeedsRepair` off in the
  same run (the run that marks, then one work run). Record the time of the cancel call (expected
  about 3 to 3.6 s).
- C185. One person out of many areas (0.8.0-alpha.3; from 0.8.0 a contributor holds one seat per
  area room, `editors`): a project with a contributor and 80 areas (84 seats of that person; 40
  areas, 44 seats, now fit into one change but for the time) → unlink `who` of the contributor's party → accepted in about 4 to
  4.5 s at little load, under 5 s (measured with the 4 s bound: 1.39 s on a fast host, 4.89 s on a
  host of two cores; with the earlier 6 s: 6.03 s, 24 seats left);
  the project room, "General" and the read room no longer seat that person at once, about 50 to
  60 area seats remain (the time bound takes those that end within 3.5 s of the hook's start at
  106 ms each at 80 areas, the reads included, and the writes stop where they take longer; record
  the number; at 40 areas with one seat each, 0.8.0-alpha.4 on a host of two cores: 29 of 40
  area seats taken at once in 3.89 s, 11 left, so expect some 5 to 15 left there, not the 43 to 46
  of 0.8.0-alpha.3 with two seats per area) and the project carries `NeedsRepair`
  (`position` `core>.`); the repair queue takes them off in two or three work runs of about 20 to 28 seats
  (about three minutes after the unlink), and the run that takes the last one off takes
  `NeedsRepair` off as well. The same at 50 areas inside an explicit transaction (an update of
  the project, then the unlink, then the end) → accepted, the unlink under 5.5 s also on a host
  of two cores (measured with the 4 s bound: 1.65 s on a fast host, 6.65 s on a host of two cores
  at avg60 3.2, 70 seats left; with the earlier 6 s: 7.22 s, 46 seats left). Record the seats left
  and the load. A project of 80 areas → `handOverProject` → `pending:
  true` (the earlier manager's 83 unseats pass 70; each settle bounds its own seats, so the next
  manager's seats no longer count toward the earlier manager's: from 68 areas on, fewer where the
  3.5 s are short; between about 40 and 68 areas `pending` depends on the host and its load: a
  host of two cores gave `pending: true` already at 50 areas, 21 area seats left), the earlier
  manager's last area `manager` seats go with the queue's next runs; the next manager holds the
  project's rooms at once and, where the queue was opened by the earlier manager's settle, no area
  seat yet: watch the queue until `NeedsRepair` is gone, then the next manager sits on `manager` in
  every area room and the earlier one in none; one of 10 areas → no `pending`. Record each time
  and the seats left.
- C186. Seats left over always finish (0.8.0-alpha.3): a contributor in 110 areas (114 seats from
  0.8.0, one per area room; 224 before) →
  unlink `who` → accepted at once (record the time; expected about 4 to 4.5 s, under 5 s;
  measured with the 4 s bound: 1.58 s on a fast host, 4.56 s on a host of two cores; with the
  earlier 6 s: 6.0 to 6.2 s, 181 seats left), about 90 to 95 area seats remain (about 200 before
  0.8.0)
  (the time bound takes some 15 to 20 at 116 ms each; record the number), `NeedsRepair`
  reason "seats left for the queue", `position` `core>.`. Watch the queue's runs (`GET
  /v1/generators`, the project's `NeedsRepair`): one run marks, then one work run a minute, each
  with `phase: section` and `position: core>.` while seats remain, each taking the seats that end
  within 2.3 s of its hold (about 20 to 28 a run; the unseats go in a sweep that reads on from
  where the last run stopped, `unseatsFrom` and `unseatsLeft` in `NeedsRepair`; the number depends
  on the host: measured 20 to 22 a run on a host of two cores
  with holds of 2.5 to 2.8 s, 25 to 26 on a faster one with holds of 0.9 to 1.0 s; with the
  earlier 6 s from the run's start: 55 to 57 a run in 6.0 to 6.3 s); record each run's seats
  taken and its time (expected about 2.5 to 3.5 s on a host of two cores, less on a faster one;
  under load up to about 4 s), until `phase: done` and no seat of that person left (expected
  about `ceil(S / 22)` work runs for S seats left on a host of two cores, `ceil(S / 25)` on a
  faster one, about four to five for 95, about five minutes; nine to ten for 200 in earlier 0.8.0 pre-release builds);
  `phase: done`
  comes with the run that takes the last seat off, not later. While seats
  remain, `owner` creates an area in the project → accepted (the person's leftovers are the
  queue's). Then the same with the project carrying `NeedsRepair` from before: (a) `position`
  set past the core (`s:`) and `failures` 2 by `tadmin` → after the unlink, reason "seats left for
  the queue", `position` `core>s:`, `failures` still 2; each seat section keeps `core>s:` and
  halves `failures`; once the seats are off the run goes on at `s:`; (b) `failures` 5 and
  `findingState` `raised` (given up), `position` `a:` → after the unlink `position` `core>a:`,
  `failures`, `lastError`, `attemptAt` and `findingState` empty, and the queue finishes as above.
  Priority and sharing: five projects with `NeedsRepair` (reason `upgrade`, lower IDs), one of them
  in progress (a section written), then the unlink in the 110-area project → at most one more run
  of the project in progress (`yielded: true`), then the seats project, which after 3 sections in
  a row (`turns` 3) gives way (`yielded: true`, `yieldedAt` set) for one project of the rest (a
  mark, then one section), and so on until its seats are off; the `@projects:repairSeats` filter
  lists it while its seats are open. Two projects with seats open (the second unlink while the
  first project's runs are under way, also after its third section) → they take turns: never
  more than 3 sections of one in a row while the other waits (measured before the rounds: the
  older one ran four sections and its last run in a row while the second waited), and one run for
  the rest of the queue after each round. A race: while a work run of the seats project is under way (watch for the
  minute's run), a second client unlinks another person of the project who holds seats in many
  areas → the unlink waits for the run's hold (at most about 3 s, record its time), then unseats
  only what ends within 3.5 s of its hook's start and leaves the rest to the queue (expected
  accepted in about 6 to 7.5 s on a host of two cores, below 10 s, never `module.timeout`;
  measured with the 4 s bound: 2.10 to 2.14 s on a fast host, 6.73 to 8.51 s on a host of two
  cores at avg60 below 2 (waiting 2.2 to 2.5 s, its own work 4.5 to 6.0 s), only 1.5 to 3.3 s
  below the limit; with the earlier budgets (6 s for both sides): `module.timeout` after 10.1 s
  in three tries of three, as the wait of about 4.5 s for the run came on top of the hook's 6 s;
  record the margin to 10 s and the load, also at avg60 3 to 5), or after 5 s of waiting is refused
  with `order.retry` (409); no `version.changed`; repeat a refused unlink until accepted (record how
  often); the run is not refused and counts no failure (`failures` stays empty); the run after
  takes both people's seats off, none is left behind. Record the share of refused unlinks. While
  a seat section runs, a second client moves a step of the project in the Gantt (its dates):
  record whether it waits (and how long) or gets `order.retry` after 5 s; repeated, it goes
  through. The same unlink inside an explicit transaction (`POST /v1/transactions`, an update of
  the project first, then the unlink, then the end) → accepted, no `version.changed` at the end.
  During a `repairAccess` call on the project (no `NeedsRepair`), the unlink waits or gets
  `order.retry`; `NeedsRepair` stays on the project afterwards when the unlink left seats over. A `removeArea` part while the area's version changed
  (`cancel` between the read and the part, by a second client) → `projects.seats_changed`, no
  seat taken. Record each time with the server's load.
- C184. Taking access away at size (0.8.0-alpha.3): a project with 131 member parties,
  an area for all of them and an entry giving the member role write (in an order of its own) →
  `owner` updates the entry's access from write to read → `projects.too_large` (`params.unseats`
  131, `params.cost` 21 710, `params.max` 12 000), every seat as before, the refusal under 1 s;
  the same for removing the entry (unlink `accessArea`, delete). Unlinking only `accessRole` of
  the entry → `integrity.violated` (`accessRole` min 1) at once, no seat work (measured before:
  9.68 s). The same project with 70 members: write → read → works, the members moved from
  `editors` to `informed` (70 unseats as far as 3.5 s of the call go, the rest and the 70 seats on
  `informed` with the queue's next runs); record the time (in earlier 0.8.0 pre-release builds, when it only unseated:
  5.59 s; 60 members 4.92 s for the removal). Replacing the entry's role in one order (unlink `accessRole`, link another role) at 40
  members → works, settled once.
  Record each time with the server's load.
- C187. Adding people to a large project (0.8.0-alpha.3): a project with 110 areas (no entries)
  and a few members. A member or contributor sits in every area room (a member: `members`,
  `participants`, the read room's `informed` and `informed` in each area room, 3 + 110 seats; a
  contributor 4 + 110, on `editors` in each area room; 4 + 220 in earlier 0.8.0 pre-release builds). Before, one member took 5.23 s (14 953 statements) on a host of two cores
  and three members in one order ran into `module.timeout` after 10.08 s (`projects:checkParties`).
  1. One member added (a party with role, project and `who` in one order) → accepted, under
     about 4.5 s also on a host of two cores; the project room, "General" (for a contributor) and
     the read room seat the person at once, the area rooms only as many as end within 3 s of the
     hook's start at 30 ms each (record the number: some 60 on a host of two cores, where 3.5 s
     gave 77 and 4.93 s in all, more on a faster one); where seats are left, the project carries
     `NeedsRepair` (reason "seats left for the queue", `position` `core>.`), and the queue seats
     the rest within the next one or two work runs (up to about 60 to 70 seats a run: a run reads
     on from the first area with seats open, `seatsFrom`, instead of from the first area, which
     gave 26 to 27 a run on a host of two cores), then takes `NeedsRepair` off. Record the
     statements and the seats of each run.
  2. Three members in one order (three parties) → accepted, well below 10 s (expected about 2 to
     5 s on a host of two cores); where the queue has no seats of the project open yet, the first
     seated in as many area rooms as fit, the other two at the project's rooms only; where it has
     (after 1. while the queue is still at work), none of the three gets an area seat in that
     order. The queue seats all three in the area rooms within a few minutes (about 3 × 110 seats,
     some five to six work runs at 60 to 70). Ten members in one order → the same, accepted
     (1 100 seats, some 16 to 18 work runs).
  2a. Unseats ahead of seats: right after 2., while the queue seats them, remove the contributor
     (unlink `who`) → accepted in about 2.2 s on a host of two cores (measured with 0.8.0-alpha.3
     and two seats per area: 2.23 s; the removal reads only the rooms the person sits in), the
     project's rooms and about 4 area seats at once, `NeedsRepair` with `unseatsLeft` 1000 (a full
     round, not a number of areas; the round's first run sets it to the areas still to read); from
     the next work run on the queue sweeps the areas for that person's seats ahead of the new
     members' seats: record after each run where the removed person still sits
     (`GET /v1/carriers/{id}/seats`); expected: out of every area room within about `ceil(S / 22)`
     work runs for S seats left (some five for 106; some ten for 216 in earlier 0.8.0 pre-release builds), never sitting
     in the last areas while runs only give seats. Meanwhile the queue gives the new members no
     area seats as long as the unseats fill its runs (21 to 28 a run): they follow once the sweep
     is through (in earlier 0.8.0 pre-release builds, 216 unseats held them about 10 minutes); record when the first
     member seat comes. Seven removals of members holding few area seats in one order → accepted
     below 10 s (about 0.8 s each: measured 4.25 s for five, 5.45 s for seven; before the bounded
     reads `module.timeout` after 10.09 s, each alone 2.7 to 3.1 s).
  3. While the project's seats are still open in the queue (after 2.), one more member → accepted
     in about 1.6 s on a host of two cores (measured 1.61 s), project rooms only, the queue seats
     the areas.
  4. A contributor's role changed to member (unlink the role, link the other one, one order) in
     the same project → accepted below 10 s: in every area room the person moves from `editors` to
     `informed` (an unseat and a seat per area, unseats first); what does not fit goes with the
     queue, an area seat whose unseat waits waiting with it, and once the queue is through the
     person holds exactly a member's seats (no `editors` seat left, never both seats in one
     room).
  5. The race of C186 with an addition: while a work run of the project is under way, a second
     client adds a member → waits for the run's hold, then accepted below 10 s, never
     `module.timeout`.
  Record each time with the server's load (avg60), on a host of two cores as well.
- C188. Seats are roles (0.8.0): one seat per person and room.
  1. In an area room, nobody holds `informed` and `editors` at once (`GET /v1/rooms/{id}/seats`
     after each step of C155, C183, C184, C187): a writer sits on `editors` only, a reader on
     `informed` only, a person in a read role and a write role there on `editors`, the manager on
     `manager` only (also with a second party of a role with access naming the manager). The rule
     is per holder: a person named directly by a read party and through a group by a write party
     shows on `informed` and, through the group, on `editors`. "General" has `editors`, the read
     rooms `informed`. Note: `GET /rooms/{id}/seats` lists only the seats the room's kind declares
     now; groups of seats of earlier 0.8.0 pre-release builds (`readers`, `writers`) do not show
     there, and their holders would keep their rights. Run these checks on a fresh tenant (an
     upgrade from a pre-release with projects is refused, `projects.upgrade_unsupported`), and
     check with the kernel's group listing of the room that no `readers` or `writers` group exists.
  2. A role change from read to write for 40 people in one area (an entry of the member role
     changed from read to write, 40 member parties, one area, otherwise little in the project) →
     accepted, no `projects.too_large`: 40 moves up, each an unseat from `informed` and a seat on
     `editors` written in the same order or left to the queue together (estimate 750 + 40 x 245
     = 10 550 within 12 000). Expected by the estimates (unseat about 80 ms, seat 30 ms): some 25
     to 27 moves within the 3 s the module keeps to for seats, written in orders of ten changes,
     the rest whole with the queue (`NeedsRepair`), whose next work run finishes it (a run holds
     the project about 2.2 s; measured with 0.8.0-alpha.4 on a host of two cores: 25 at once in
     2.9 s, 15 in the next run): then all 40 on `editors`, none on `informed`. At no
     time is one of the 40 on neither seat (`GET /v1/rooms/{id}/seats` after the order and after
     each run). Record the order's time and statements, the moves written at once, and each run.
     On a faster host more of it may go in the order. At 100 people → accepted as well (the
     time, not the weight of about 45, bounds it: measured 22 at once in 3.1 s, then 9 to 10 a run,
     the run's reads of a project of 100 people taking about half of its 2.3 s; allow 9 to 10 work
     runs). One person across 110 areas (a party contributor added to a member) → 13 at once in
     3.9 s, then 12 to 17 a run (each move in its own area room, read first): seven work runs. Back from write to read for 40 → accepted:
     the unseats from `editors` first, as far as 3.5 s of the call, the seats on `informed` with the
     queue (people unseated are on neither seat until the queue seats them). At 71 people from
     write to read → `projects.too_large` (`params.unseats` 71).
  3. A cloned step (`cloneProject`, and a direct `clone` of a step by `padmin`) has its rooms and
     seats as a new step and no lead (`stepLead` empty, the step room's `lead` empty), also where
     the source step has one; `setStepLead` sets it.
  4. Refusals for assigning roles name `params.art` `assignRoles` (formerly `appoint`).
  5. The upgrade from a pre-release: a tenant with a project on 0.8.0-alpha.3, then the package
     0.8.0-alpha.4 installed → the upgrade hook refuses (`projects.upgrade_unsupported`), the
     kernel holds the module there (`module.upgrade_pending`), nobody gains or loses rights;
     the earlier package installed again releases it. The same package installed again on a
     tenant with projects → no refusal. A tenant without projects upgrades.
- C189. Deactivated accounts (0.8.0-alpha.5; kernel 0.13.0-beta.6, and 0.13.0-beta.5 for the
  comparison): a project with 40 areas and members m1, m2 and p, a second project with the same
  people as comparison; p deactivated (`update` with `"deactivated": true`; the kernel keeps it in
  `base:Account`).
  1. p's seats right after → unchanged (project rooms and 40 of 40 area rooms).
  2. A new area in p's project → accepted: everyone seated there but p, no `NeedsRepair` left for
     p; a second party for p (contributor) → accepted, no seat for it; another member added →
     accepted.
  3. Up: an area of 60 people (p among them) with an entry member `read`, then `write` → accepted;
     the 59 move to `editors` (at once and with the queue), p stays on `informed`; no run of the
     queue fails (`failures` stays empty, the schedule's runs end without error).
  4. Down, seats only through the queue: an area of 60 people with an entry `write`, then `read` →
     the unseats at once, then the queue seats the 59 on `informed` within a few runs, p on no seat,
     `NeedsRepair` gone; no failed run, no finding.
  5. p switched on again (`"deactivated": false`, through `base:PersonAccount` and once more
     through `base:Account`) → every project of p carries `NeedsRepair` right after (the hook
     `settleAccount`; also the projects that carried none before), and within a few runs p sits
     wherever its parties say, on the same seats as a member with the same parties (in 3: on
     `editors`; in 4: on `informed`; the new area of 2 and the contributor's seats there too);
     `NeedsRepair` gone. The hook's call shows in the server log only when it takes about 1 s or
     more, or with `i3cm_wasm=debug`.
  6. On 0.13.0-beta.5 → the same answers: p gets no new seat, nothing is refused.
  7. `setStepLead` naming p while deactivated → refused by the kernel on 0.13.0-beta.6
     (`seat.holder_invalid`, `reason: deactivated`); nothing written.
- C190. A protected project room (0.8.0-alpha.5; kernel 0.13.0-beta.6): a project with an area of
  60 people and an entry `read`, its entry changed to `write` and the project room protected
  right after (`POST /v1/rooms/{id}/protect`), so that the queue has moves left; a second project
  with work for the queue as comparison.
  1. Runs of the queue meanwhile → the comparison is finished as usual; every run that finds no
     other work answers `project: null` with the project in `protected` (`errorId`
     `room.protected`, `room` the project room) and `protectedCount` 1, `outOfReach` empty; no run
     fails, `failures` and `lastError` of `NeedsRepair` stay as they were (nothing can be written
     there), no finding.
  2. `retryRepair` for the project → 400 `room.protected` (`params.room` the project room; the
     kernel lets a module answer 400, 404, 409 or 422 only). `settleFinding` for it while it has
     no finding → 200, `removed: false`, nothing written.
  3. A project hung outside `projects` at the same time → still in `outOfReach`
     (`projects.out_of_reach`), not in `protected`.
  4. `unprotect` → within three to four runs the moves are written, `NeedsRepair` gone.
  5. Only an area room protected (the project room not) → the work run is taken back
     (`room.protected` in the kernel's record of the run), the run after counts the failure;
     at 5 the finding (point `repair`); after `unprotect` `retryRepair` finishes the project.
- C191. Switching an account on again, 0.8.0 (kernel 0.13.0-beta.6): p a member of 55 closed
  projects and 5 running ones (made last), and the lead of a step in a sixth running project
  without a party there; p deactivated, its seat `informed` at that step's read room taken off by
  hand.
  1. p switched on → `queued` names the 5 running projects and the sixth (none of the closed),
     `more: false`; the sixth carries `NeedsRepair` with a position past the core (`core>a:`).
     Within a few runs p sits on the step's read room (`informed`) and on the project room's
     `participants` again; `NeedsRepair` gone everywhere.
  2. p a member of 52 running projects → `queued` names 50, in the order of their IDs,
     `more: true`; `repairAccess` for the other two seats p there.
  3. `handOverProject` to a deactivated account → 400 `seat.holder_invalid`
     (`params.reason` `deactivated`); a direct relink of `who` of the manager party with
     `replace: true` to it → the same, nothing written. A manager deactivated after the hand-over:
     a further `handOverProject` to someone else → accepted.

### Package and user interface

- C57. `typecat check` against the kernel with `tasks` and `dms` → no errors; no
  `placement.no_carrier_right`, `placement.into_block`. `profile.user_moves` is expected for
  `projects:manager` and `projects:admin`: they hold `freeze` on projects, which only
  `archiveProject` uses as its check (the hook `guardFreeze` lets only the clerk freeze; see
  [decision 0021](../decisions/0021-projects-are-frozen-only-when-closed.md)), and no carrier
  holds those profiles. No profile of people holds `place` (an earlier build of 0.8.0-alpha.3
  gave `manager` and `admin` `place` on folders and dependencies; no longer). The right `freeze` of
  the clerk on the `@noFreeze` type `projects:NeedsRepair` brings no warning (checked with
  0.13.0-alpha.1; record whether the kernel's own check at sync warns), nor does the schedule
  `repairQueue`. The warning
  `operation.grants_without_human` is expected for the operations that act as `system`; from
  0.8.0-alpha.3 these are ten: `createProject`, `cloneProject`, `addStep`, `setStepLead`,
  `removeStep`, `moveFolder`, `removeArea`, `repairAccess`, `retryRepair` and `settleFinding` (see
  [building.md](building.md)). `removeFolder` runs as the caller and brings no such warning (it
  did in earlier versions). The 0.4.0
  package is refused by the kernel with `module.conditions_unsupported`. No right in
  `i3cm/module.ts` carries `when`.
- C58. Pages per level, zoom as a personal setting, type icons and colours from the kernel's
  colour roles → not in 0.5.0 (planned, see [ui.md](ui.md#planned-changes)); skip.

## Completed and archived projects (0.9.0)

Kernel 0.13.0-beta.7 or later, fresh and upgraded from 0.8.0. P is a project with two areas, a
document and a task in the project room and in an area room.

- C192. Completing. `owner` calls `closeProject` on P → the project room and both area rooms
  `protected: true`, each `protectedBy` itself; the rooms below them `protectedBy` the project
  room; the read room under `projects/attached` not protected; `Archived` carries `archivedAt` and
  `protectedAt`. Module operations that change P answer `projects.completed` (409); direct writes of
  documents, tasks and P itself `room.protected` (403) for everyone, also `tadmin`; reading goes on
  as before.
- C193. Reopening. `reopenProject`, and `resumeProject` on a project on hold and completed, lift the
  protection of every room at once, take `Archived` (and `OnHold`) off and queue `NeedsRepair`
  "after reopening"; writes are accepted again.
- C194. Parties under the protection. `removeParty` and `handOverProject` on a completed P by its
  manager or `padmin` → 200 each, the rooms protected again afterwards; a member → 404
  `projects.not_permitted`; inside a transaction → `tx.unsupported`.
- C195. An administrator lifts the protection. `tadmin` unprotects P's project room →
  `projectState` `protectionLifted: true`; the queue takes `Archived` off and lifts the area rooms
  within two runs. Lifting one area room alone → protected again by the next run. A protection set
  by someone else on an open project stays in every run (`protected` in the answer).
- C196. Archiving in two calls. The first `archiveProject` → `closed: false, pending: true`, rooms
  not protected, `freezingSince` set, `NeedsRepair` "archiving", `projectState` `archiving: true`;
  the second → `closed: true`, P and its parts frozen, rooms protected, `NeedsRepair` gone. Without a
  second call the queue finishes within about two minutes. Then `reopenProject`, `resumeProject`,
  `fileItem` and `removeStep` → `projects.frozen` (409).
- C197. Taking archiving back. In the window, `tadmin` protects the project room, or an open task
  is attached to a step → the second call answers `projects.not_freezable` (409); the queue's next
  run fails (a failed schedule run in the server log) and the run after it takes the archiving back:
  P completed and protected, not frozen, `freezingSince` cleared. `closeProject` in the window takes
  it back at once.
- C198. Upgrade from 0.8.0. Projects archived under 0.8.0 are converted by the queue: the group
  `archived` ends, the rooms are protected, the project room stays below `projects/archive`; the
  upgrade hook's report counts them (`queued`). A project closed under 0.8.0 stays frozen and
  answers `projects.frozen` to `reopenProject`.
- C199. Tasks stay in reach. On objects of P with an open task, `tasks:Open` is set by
  `tasks:system`; after completing and archiving, the tasks schedules list overdue tasks there as
  not writable, never as not readable, and the queue's runs report nothing out of reach.

## Kernel answers already known

The testers can confirm these on the way.

- A link on an end with at most one target does not replace the old target. The old one must be
  unlinked first in the same order, or the link made with `"replace": true` (kernels after
  0.13.0-beta.4.1, feature `link-replace`), which ends it in the same step and runs its unlink
  hooks first; otherwise the order fails with `cardinality.violated`, at the link on those kernels
  and at the end of the order before. This holds for `projectManager`, `stepLead` and
  `stepProject` (C16 to C19, C28).
- Up to kernel 0.13.0-alpha.4, deleting an object ends its references silently. Only the delete
  hooks run, no unlink hooks (C37, C38, C41). From 0.13.0-beta.1 on a delete keeps the links, and
  a live reference refuses the order (C127 to C134).
- `assignment.alone` concerns only an object that carries another type beside `base:Assignment`.
  A plain assignment may share an order with other operations (C1, C5).
