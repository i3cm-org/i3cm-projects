# Hooks and schedule rules

The module's hooks run inside the order that triggers them. Hooks of phase `commit` check the end
state of the order and may refuse it as a whole; hooks of phase `before` may refuse a change before
it happens; hooks of phase `after` and filter hooks write derived values in the same order. They
run whatever started the order: an operation, the Gantt chart, a direct API call or a file written
through the file system.

## Hook table

| Trigger | Phase | Operation | State |
|---|---|---|---|
| `projects:Step` created or updated | commit | `checkSchedule` | built |
| `projects:Step` linked to or unlinked from a project (`stepProject`) | commit | `checkSchedule` | built |
| `projects:Step` linked to a room (`room`, `attachedRoom`) | commit | `checkSchedule` | built |
| `projects:Dependency` created or updated, or one of its ends (`successor`, `predecessor`) linked | commit | `checkSchedule` | built |
| `projects:Project` created or updated, or linked to a room (`room`, `attachedRoom`) | commit | `checkSchedule` | built |
| an item linked at or unlinked from `attachments` of a project or step | after | `settleAttachments` | built |
| `projects:Step` linked to or unlinked from a project | after | `settleProject` | built |
| a step enters `@doneSteps` | filter | `onStepDone` | built |
| a step leaves `@doneSteps`, enters or leaves `@openSteps` | filter | `settleProject` | built |
| `projects:Project` created or updated, linked to or unlinked from `projectMembers` or `projectManager` | after | `settleAccess` | built |
| `projects:Step` linked to or unlinked from `stepLead` or a project (`stepProject`) | after | `settleAccess` | built |
| `projects:Project` or `projects:Step` deleted | before | `guardDelete` | built |
| the module is upgraded | lifecycle | `upgradeAccess` | built |

`checkSchedule` reads as the module's account, so the rules hold even where the caller cannot read
every step concerned. Where a rule is about the caller's rights, it asks the kernel about the
identity of the order.

Besides the hooks, the kernel applies the module's placement rules as the module's account at the
end of every order:

| Rule | Type | Does |
|---|---|---|
| `stepInRoom` | `projects:Step` | places the step in its step room (`room`) as well; its fallback `projects` applies only when taking back the rule's placement would leave the step in no room |
| `attachedDocument` | `dms:Document` | places a document whose `concerns` names a project or step in its read room, while the link lasts; otherwise in `projects/attached` |
| `attachedTask` | `tasks:Task` | the same for a task |
| `archiveProject` | `projects:Project` | hangs the project room below `projects/archive` while the status is `archived`, otherwise below `projects` |

## Schedule rules

An order that breaks one of these rules is refused with `projects.schedule_violated` (or
`projects.dependency_cycle`, `projects.dependency_exists`):

1. A step starts on or before the day it finishes (`rule: "order"`).
2. A milestone starts and finishes on the same day (`milestone`).
3. Progress lies between 0 and 100 (`progress`).
4. A dependency links two different steps of the same project (`project`).
5. A successor starts no earlier than the day after its predecessor finishes, plus the lag
   (`dependency`; `params.earliestStart` names the first allowed day).
6. Two steps are linked by at most one dependency, and dependencies form no cycle.

Rule 5 is not checked while one of the two steps is cancelled. The other rules still hold for such
a dependency.

Two rules are about who changes the plan (`projects.not_permitted` otherwise):

- Creating, updating or relinking a dependency needs write on the project of its successor. A
  step's lead writes the step, and with it the dependencies that are parts of it, but must not
  free the step from its predecessors by changing the lag.
- Linking an existing step to another project, or unlinking it, needs write on both projects; use
  `moveStep` ([operations.md](operations.md#movestep)).

## Room rules

The rooms of projects and steps decide who reaches what lies in them, so `checkSchedule` also
checks them at the end of every order, whoever writes and however (`projects.foreign_room`
otherwise):

- a project's `room` lies directly below `projects`, or directly below `projects/archive` exactly
  while the project is archived;
- a project's `attachedRoom` lies directly below `projects/attached`;
- a step's `room` lies directly below the room of its project, its `attachedRoom` directly below
  the read room of its project;
- each of these rooms is the room of this one project or step and of nothing else.

Placements are checked as well:

- a project lies of its own only in its project room;
- a step lies of its own only in its project's room (in its step room it lies through the rule
  `stepInRoom`);
- a new dependency lies of its own only in the project room of its successor's project.

The project's rooms are checked when the project is created, updated or linked to a room; the
step's rooms when the step is created, moved to another project or linked to a room; a
dependency's room when it is created. Only the
module's account links these references; the checks stay beside the kernel's own protection as
rules of the module, so they also hold for callers who may write everything, such as a tenant
administrator. See [decision 0004](../decisions/0004-room-links-checked-by-the-module.md).

**Not seen by any hook:** a tenant administrator who moves a step room or read room elsewhere in
the room tree triggers no hook; the room is checked again at the next change of the step.

## Attachments

### `settleAttachments`

`settleAttachments` (phase `after`, as the module's account) keeps a placement of its own (origin
`own` in the kernel's `placements`) in the read room of the project or step for every item linked
at `attachments`. It places the item there even when the item lies there already through the
placement rule of `concerns` (origin `rule`): the kernel keeps an ordinary placement and a rule's
placement in the same room side by side, and takes each back on its own. On unlink it ends only its
own placement, and only once that project's or step's `attachments` no longer names the item. So
the item stays in the read room as long as either link lasts:

- `concerns` unlinked while `attachments` still names the item: the kernel takes back the rule's
  placement, the hook's own placement keeps the item in the read room;
- `attachments` unlinked while `concerns` still names the project or step: the hook ends its own
  placement, the rule's stays.

An own placement that is the item's last placement anywhere stays on unlink; the item is then
stranded in the read room and `repairAccess` counts it. The hook refuses items without a document
or task part (`projects.wrong_type`) and items with a part of the five readable types (document,
rendition, image, task, deadline) that the identity of the order cannot read
(`projects.not_permitted`). See
[decision 0010](../decisions/0010-attaching-shares-only-what-the-caller-reads.md).

It also refuses a link while the project or step has no read room yet (`projects.no_read_room`),
such as at a new step not yet linked to its project (hooks run after each operation, so linking
`stepProject` in an earlier operation of the same order is enough), or at a project or step whose
read room is missing (an administrator runs `repairAccess` for the project):
nothing would check that link later, and the reconciliation places what lies at `attachments`
trusting that every link passed the checks above. When a project or step is built, `settleAccess`
checks the items already linked at its `attachments` the same way, as the identity of the order,
before anything places them.

**Not tried on a kernel yet:** that the kernel's `remove` ends only the ordinary placement where a
rule's placement of the same object lies in the same room, and takes back only the rule's when
`concerns` is unlinked. The rule above rests on it.

Items attached before this rule, which lie in the read room only through `concerns`, get their own
placement from `repairAccess` or from the upgrade.

## Project status

- A step that becomes `done` gets progress 100 (`onStepDone`).
- When a step enters or leaves the open or done steps, is deleted, or is linked to or unlinked from
  a project, `settleProject` settles the project's status: it becomes `done` when every step is
  done or cancelled and at least one is done; a `done` project for which this no longer holds
  becomes `active`. A project that is `cancelled`, `on_hold` or `archived` is left alone.
- `planned`, `on_hold`, `cancelled` and `archived` are only set by hand. See
  [decision 0006](../decisions/0006-project-status-follows-steps-only-to-done.md).

## Access

**`settleAccess`** (phase `after`, as the module's account) writes, for each change, what that
change needs and leaves alone what exists already. One exception: a link at `projectManager` or
`stepLead` also ends the memberships of whoever that end no longer names, in case the kernel
replaces the single target without an unlink:

- **A project is created:** it must be created directly in `projects` (`projects.foreign_room`
  otherwise). The hook creates its project room and read room, the groups `members`, `manager` and
  `participants` in the project room (`members` and `manager` become members of `participants`),
  the memberships of what is linked at `projectMembers` and `projectManager`, and the assignments
  of `member`, `manager` and `planReader` at the project room and of `attachedReader` at the read
  room. Then it moves the project into its project room.
- **A step is linked to its first project:** if the step already names a lead, the caller's right
  to appoint the lead is checked first. Then the hook creates its step room and read room, the
  group `lead` in the step room, the memberships of what is linked at `stepLead`, the assignments
  of `lead` at the step room and of `attachedReader` at the step's read room, and makes `lead` a
  member of the project's `participants`.
- **A link or unlink at `projectMembers`, `projectManager` or `stepLead`:** first the caller's
  right to appoint is checked ([below](#who-may-appoint)). Then one membership in `members`,
  `manager` or the step's `lead` is made or ended. A link at `projectManager` or `stepLead` also
  ends the membership of anyone the end no longer names, in case the kernel replaces the single
  target without an unlink.
- **A step is linked to a later project or unlinked from one:** its group `lead` joins or leaves
  that project's `participants` (this is how `moveStep` moves it).
- **A project is updated:** the block `archived` at the project room for `participants` follows the
  status: assigned while the project is archived, ended otherwise.

A plain create of a project with the status `archived` is not refused, unlike `createProject`: the
hook builds the project as usual and assigns the block at once.

Each assignment is created in an order of its own, with its link to the holder, as the kernel
requires.

The groups are found by name, `projects:<project or step id>:<role>`, because the kernel keeps
group names unique in a tenant
([decision 0012](../decisions/0012-group-names-carry-the-project-or-step-id.md)). Only a group of
that name in the owner's own room counts: the project room for the project's groups, the step room
for `lead`. A group of the same name elsewhere is ignored; but because names are unique, it stops
the module from creating its own group, and the order is refused. The hook reads no overall
state. Drift does not heal by itself; an administrator finds and repairs it with `repairAccess`
([operations.md](operations.md#repairaccess)), which also reports such decoys.

**A step needs its project's `participants`:** when a step is linked to its first project, or moved
to another one (`moveStep`), and that project has no group `participants` (deleted by hand, or
blocked by a decoy of the same name), the hook refuses the order with `projects.group_missing`
(409) instead of leaving the step's lead without the plan. An administrator runs `repairAccess` for
the project first; if it reports a decoy, the tenant administrator removes or renames the decoy
before that, since the module cannot.

### Who may appoint

A link or unlink at `projectMembers` or `projectManager` grants or takes rights through the
module's account, so write on the project is not enough. It is allowed for:

- a member of the project's group `manager` (also through groups);
- a holder of `projects:admin` at the project;
- the module's account itself.

At `stepLead` the members of the project's group `members` may also appoint. Where the project has
`leadMayHandOver` set to `true`, the step's current lead (a member of the step's group `lead`, also
through groups) may also change that step's `stepLead`, to hand the step over; once it has left the
group, it no longer may. A hand-over is one link of the new lead at `stepLead`: the kernel replaces
the single lead, and the hook ends the former lead's membership in `lead` in the same order. A
missing value counts as `false`; `createProject` takes it as a parameter. It applies only to a step
that has its group `lead`: when a step is first linked to its project, the lead it names is checked
as before.
While the project has
an empty group `manager`, or is not built yet (no project room), anyone who may write the project
may link at these ends. A built project whose group `manager` is missing (moved or deleted by
hand) refuses instead. This
covers the order that creates a project; the manager rule then checks the creator at the end of
the order. It also means that a project left without a manager can be claimed by anyone who writes
it: when the last manager leaves, an administrator should name a new one.

Otherwise the order is refused with `projects.not_permitted` (404), `params.art: "appoint"` and
`params.end` naming the end. The check runs in the identity of the order, before the link has
changed a group.

`projects:admin` counts only as an assignment without a mask at the project's room or a room above
it. A masked copy, such as an agent's read-only copy of a person's assignments, does not count.
This holds for every check of the module that names `projects:admin`.

### The manager rule

In `checkSchedule`, when a project is created: the caller must be named at `projectManager`,
belong to a group named there (also through groups), or hold `projects:admin` at the project;
otherwise `projects.not_permitted`. The check reads the groups, memberships and assignments as
they stand within the order, because rights count from the start of an order. It looks through at
most 500 groups of the caller (`projects.too_many_groups` beyond that).

### Deletes and the upgrade

**`guardDelete`** (phase `before`) refuses a plain delete of a project or step with
`projects.use_operation` (409), naming `removeProject` or `removeStep`, as long as the project's
group `participants` or the step's group `lead` exists. The operations delete that group first.

**`upgradeAccess`** (lifecycle `upgrade`, as the module's account) reconciles every project of the
tenant in full when a new version of the module comes into it, the upgrade from 0.4.0 in
particular. It goes through the projects by ID and through each project's steps by ID and does for
each what `repairAccess` does ([operations.md](operations.md#repairaccess)): rooms created where
missing and hung where they belong (a step room still below the room of the project the step
belonged to in 0.4.0 moves below its project's room now; a project without a project room gets one
first), groups, memberships and assignments, and every project, step and dependency lying of its
own in its project room only (a step moved to another project in 0.4.0 still lay in the old
project room). Decoy groups are counted, not fought.

It works in sections, as the kernel provides for lifecycle hooks: a section stops before a piece of
work past the budget (weighted as for `repairAccess`, see
[operations.md](operations.md#sections-and-the-write-budget)) and answers `{"more": true, "state":
{...}}`; the kernel commits the section and calls again with `state` and `section`. `state` holds
the last project done (`after`), the one in progress (`project`), where it stands (`step`), where
the counting of the module rooms stands (`scan`), the counts so far (`totals`) and the failures
(`failedItems`, `duplicateGroupIds`, `keptGroupIds`). Each piece of work finds what exists by the room ends and the
group names, so a section run twice, or a run that starts over, ends in the same state.

One broken project does not stop the upgrade. A project whose reconciliation fails with an error of
the module or of a read, before the failing piece of work has written anything, is left out,
listed in `failedItems` (at most 50, each `{project, step, errorId}`) and counted in `failed`, and
the hook goes on with the next project. A step that breaks a schedule rule is left out the same way
before anything is written for it, because the schedule check would refuse the whole section. Two
errors end the hook instead: a refused order, because the kernel aborts the whole order of the
section at its end, and an error after the failing piece has written, which would leave the
project half written in a section the kernel commits. The hook then answers
`projects.upgrade_failed` with `params.project`, `params.step` (if a step was in progress),
`params.position`, the original `params.errorId` and the whole error in `params.cause`. Run
`repairAccess` on each project in `failedItems` once its cause is mended.

The last section answers `{projects, steps, created, ended, moved, legacyFiled, orphanRooms,
strandedItems, duplicateGroups, decoyGroups, failed, failedItems, duplicateGroupIds,
keptGroupIds}` over the
whole run. `legacyFiled` counts documents and tasks lying only in a project's room or step rooms:
those `fileItem` moved there in 0.4.0, and those created there. The module cannot tell the two
apart. They stay, and such a project can only be archived, not removed.
`orphanRooms` counts rooms that belong to no project or step (step rooms of steps deleted in 0.4.0,
rooms of deleted projects), `strandedItems` items only the module's account still reads. After the
hook, the kernel applies the placement rules to the stock, which puts each step into its step room
and each item attached through `concerns` into its read room.
