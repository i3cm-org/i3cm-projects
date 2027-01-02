# Architecture decisions

Decisions that shape the module, in the format of MADR (Markdown Architectural Decision Records).
Each record states its context, the decision, the alternatives considered and the consequences.
Records are not rewritten; dated updates are appended, the body shows the original decision. A
later decision that replaces one supersedes it, and the old record points to its successor.

New records start from [the template](0000-template.md). Decisions of the platform itself are in
the kernel's [decisions](https://github.com/i3cm-org/i3cm-base/tree/main/docs/decisions).

| Record | Decision | Status |
|---|---|---|
| [0001](0001-schedule-rules-checked-on-the-end-state.md) | Schedule rules are checked by the server on the end state of every order | accepted |
| [0002](0002-attached-items-writable-only-in-the-module-room.md) | Attached tasks and documents are readable everywhere but writable only in the module room | accepted |
| [0003](0003-a-room-per-project-and-per-step.md) | Every project and every step has a room of its own | accepted |
| [0004](0004-room-links-checked-by-the-module.md) | Links between projects, steps and rooms are checked by the module | accepted |
| [0005](0005-chart-saves-one-order-and-never-retries.md) | The Gantt chart saves a draft as one order and never retries by itself | accepted |
| [0006](0006-project-status-follows-steps-only-to-done.md) | The project status follows its steps only towards done and back to active | superseded by 0017 |
| [0007](0007-calendar-days-and-finish-to-start.md) | Dates are calendar days, dependencies are finish to start | accepted |
| [0008](0008-rights-through-room-assignments.md) | On the kernel 0.12 line, rights come from groups and assignments at the project's rooms | accepted |
| [0009](0009-check-the-caller-first-then-act-as-the-module.md) | Operations check the caller's rights first, then act as the module, and refuse with 404 | accepted |
| [0010](0010-attaching-shares-only-what-the-caller-reads.md) | Attaching shares only what the caller reads | accepted |
| [0011](0011-strays-from-a-deleted-steps-read-room-go-to-projects-attached.md) | Strays from a deleted step's read room go to projects/attached | accepted |
| [0012](0012-group-names-carry-the-project-or-step-id.md) | Group names carry the ID of their project or step | accepted |
| [0013](0013-granting-operations-only-on-a-persons-request.md) | Operations that grant through the module's account run only on a person's own request | superseded by 0020 |
| [0014](0014-long-work-runs-in-sections-within-a-write-budget.md) | Long work runs in sections within a write budget | accepted |
| [0015](0015-attachments-placed-only-by-the-module.md) | Attached items are placed in read rooms only by the module itself | accepted |
| [0016](0016-projects-are-never-deleted-plan-checks-run-as-a-transaction-hook.md) | Projects are never deleted; plan checks run as a transaction hook | accepted |
| [0017](0017-project-state-is-attached-types-progress-is-computed.md) | A project's state is types attached to it; its progress is computed | accepted |
| [0018](0018-parties-and-a-catalog-of-roles-replace-the-member-links.md) | Parties and a catalog of roles replace the member links | accepted, partly built |
| [0019](0019-folders-have-rooms-beside-the-project-room.md) | Folders have rooms beside the project room, with plus rights only | accepted, partly built |
| [0020](0020-rights-from-profiles-and-rooms-operations-are-comfort.md) | Rights come from profiles and rooms; operations are comfort | accepted, partly built |
| [0021](0021-projects-are-frozen-only-when-closed.md) | Projects are frozen only when they are closed | accepted |
| [0022](0022-the-repair-runs-as-a-schedule-in-the-module.md) | The repair runs as a schedule in the module | accepted |
| [0023](0023-profile-rights-instead-of-human-only-operations.md) | Rights of profiles instead of operations for people only | accepted |
| [0024](0024-live-references-protect-and-no-clone-yet.md) | Live references protect what the module deletes; projects are not cloned yet | accepted, partly built |
| [0025](0025-kernel-folders-file-items-areas-carry-access.md) | Kernel folders file a project's items; areas carry the access | accepted, partly built |
| [0026](0026-seats-of-room-kinds-replace-the-modules-groups.md) | Seats of room kinds replace the module's groups | accepted, partly built |
| [0027](0027-completed-projects-are-protected-rooms.md) | Completed projects are protected rooms, not a block of the module | accepted |
