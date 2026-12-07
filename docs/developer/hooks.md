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
| `projects:Project` created or updated, linked to or unlinked from `projectMembers` or `projectManager` | after | `settleAccess` | waits for the kernel |
| `projects:Step` created, linked to or unlinked from `stepLead`, linked to a project | after | `settleAccess` | waits for the kernel |
| `projects:Project` or `projects:Step` deleted | before | `guardDelete` | waits for the kernel |
| the module is upgraded | lifecycle | `upgradeAccess` | waits for the kernel |

`checkSchedule` reads as the module's account, so the rules hold even where the caller cannot read
every step concerned. Where a rule is about the caller's rights, it asks the kernel about the
identity of the order.

The manifest already declares the hooks for `settleAccess`, `guardDelete` and `upgradeAccess`, but
their handlers are not built yet: until they are, the module answers them with
`projects.unknown_operation`, which refuses the order that triggered them. Version 0.5.0 is not
usable on an instance before that.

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

The project's rooms are checked when the project is created, updated or linked to a room; the
step's rooms when the step is created, moved to another project or linked to a room. Only the
module's account links these references; the checks stay beside the kernel's own protection as
rules of the module, so they also hold for callers who may write everything, such as a tenant
administrator. See [decision 0004](../decisions/0004-room-links-checked-by-the-module.md).

Because the room check expects an archived project's room below `projects/archive`, and moving it
there is the placement rule `archiveProject` that **waits for placement rules**, setting a project
to `archived` is refused for now.

**Waits for placement rules:** the rule that the project lies only in its project room, a step in
the project room and, by the rule `stepInRoom`, in its step room, and a dependency only in the
project room. Its check needs to know which rule made which placement.

**Not seen by any hook:** a tenant administrator who moves a step room or read room elsewhere in
the room tree triggers no hook; the room is checked again at the next change of the step.

## Attachments

`settleAttachments` (phase `after`, as the module's account) places an item linked at
`attachments` in the read room of the project or step, and on unlink ends that placement. It
refuses items without a document or task part (`projects.wrong_type`) and items with a part of
the five readable types (document, rendition, image, task, deadline) that the identity of the order cannot read (`projects.not_permitted`). On unlink the
placement stays when it is the item's last one, or when the item is still attached to the same
project or step otherwise (at `attachments` or through `concerns`). See
[decision 0010](../decisions/0010-attaching-shares-only-what-the-caller-reads.md).

## Project status

- A step that becomes `done` gets progress 100 (`onStepDone`).
- When a step enters or leaves the open or done steps, is deleted, or is linked to or unlinked from
  a project, `settleProject` settles the project's status: it becomes `done` when every step is
  done or cancelled and at least one is done; a `done` project for which this no longer holds
  becomes `active`. A project that is `cancelled`, `on_hold` or `archived` is left alone.
- `planned`, `on_hold`, `cancelled` and `archived` are only set by hand. See
  [decision 0006](../decisions/0006-project-status-follows-steps-only-to-done.md).

## Waiting for the kernel

These hooks need kernel support for groups, memberships and assignments in orders:

- **`settleAccess`** writes, for each change, only what that change needs: the groups `members`,
  `manager` and `participants` of a new project and the group `lead` of a new step, one membership
  for each linked or unlinked member, manager or lead, the assignments of the profiles, the block
  `archived` while a project is archived, and the step's groups when it moves to another project.
  It reads no overall state, so concurrent orders do not undo each other. Drift does not heal by
  itself; `repairAccess` finds and repairs it.
- **The manager rule** at the creation of a project: the caller must be named as `projectManager`,
  belong to a group named there, or hold `admin`. The check reads the groups, memberships and
  assignments as they stand within the order, because rights count from the start of an order.
- **`guardDelete`** refuses a plain delete of a project or step with `projects.use_operation`,
  pointing to `removeProject` or `removeStep`, as long as the project's or step's groups exist.
- **`upgradeAccess`** reconciles every project in full after an upgrade from 0.4.0, in sections.
