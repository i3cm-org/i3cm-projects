# 0024 — Live references protect what the module deletes; projects are not cloned yet

(Title kept; from 0.7.0 on projects are copied through `cloneProject`, see point 4.)

- Status: accepted, partly built (copies without folders)
- Date: 2026-12-26
- Updates the consequences on deleting of [0021](0021-projects-are-frozen-only-when-closed.md)

## Context

From kernel 0.13.0-beta.1 on, deleting an object keeps its links. At the end of an order, after the
`delete` hooks, the kernel refuses the order with `409 object.referenced` while a reference held by
a live object outside what the order deletes points at something it deletes (`params.blockers`).
References held by deleted or frozen objects, placements, the room tree and the kernel's records of
rights (assignments, memberships, settings, delegations) do not count. Module code asks beforehand
with the host function `blockers` (WIT `i3cm:module` 0.13.0), which never aborts the order.

Up to 0.6.x the module relied on the opposite: a delete ended every link, so a step that live items
concerned was removed and the items lost the link; only frozen items, which could not be unlinked,
were refused (`projects.has_frozen_items`). And a closed project kept whatever it pointed to from
being deleted (`object.frozen`).

The same kernel brings `clone` as an order operation: types, values, held links and parts are taken
over, links of the source's own rooms included, and the create hooks run per object with
`clonedFrom`; links and content taken over run no link hooks.

## Decision

1. **The module releases its own references before it deletes**, in the same order, as it did:
   a party's `who` before the party, the parties of a folder before the folder, the dependencies of
   other steps before a removed step. The memberships and assignments it deletes are records of
   rights and never protected.
2. **It asks `blockers` by the caller's rights** before `removeStep` writes anything (a trial
   delete of the step and its group `lead`) and right after the deletes of `removeStep` and
   `removeFolder`, about the whole order (every delete in it, with the parts and records of rights
   that went along). It refuses with `projects.referenced` (409), naming the blockers as the kernel
   does and, of its own objects, only the step or folder. It does not unlink references of other
   modules (`concerns` of a document or task, the assignees of a task, the parent, series or current
   occurrence of another task): they are data of their holders, and some are required. A task
   attached to what the module deletes is taken off with the links it holds itself; while other
   tasks hold links to it (subtasks, occurrences, a series' current occurrence), the module refuses
   with `projects.task_linked`. Only the finding, the module's own task, is taken off with every
   link.
3. **Frozen items no longer hinder** removing a step: `projects.has_frozen_items` is no longer given.
4. **Projects are copied with `cloneProject`, without folders.** The kernel creates every object of
   a clone in the rooms of the operation (`projects`), fixed before any hook runs; it clones the
   whole before its parts and runs per object its `before` hooks, its `create` and its `after`
   hooks (with `clonedFrom`), then the checks of the end state. The module's create hooks build
   what a clone does not take over and move each object where one of its type lies: the copy's
   three rooms and groups, the copy into its project room (on the project); each step, party and
   dependency into the copy's project room, out of `projects`; each step's rooms and group `lead`
   (on the step), each party's membership (on the party). What would point at the
   source's rooms or must be built anew is `@noClone`: the room references of project and step,
   the attachments, the deprecated `projectManager` and `projectMembers`, `Project.removal`. The
   state types and `NeedsRepair` are `@noClone`: a copy is active. The operation clones as the
   module's account `system` after checking that the caller manages the project or administers
   projects and may create a project: creating each type of the clone in `projects` and moving
   the parts out of it are rights the caller's profiles do not hold. Accepted with it: the clone
   also takes over values the caller could not read (of tasks at the steps); the caller reads the
   copy no further than its roles reach. A step whose task has subtasks refuses the copy
   (`projects.clone_has_subtasks`). Folders and folder entries stay `@notClonable`;
   a cloned party named for a folder is deleted again in its create hook.

## Consequences

- A step that a live reference protecting its target points at (a clone's `clonedFrom`, a
  reference of another module not marked `@weak`) is removed only after those links are released
  or their holders deleted; otherwise it is set to cancelled. Weak references (an item's
  `concerns` and a task's assignees from `tasks` 0.8.0-alpha.8 and `dms` 0.7.0-alpha.22 on) end
  with the step instead; `removeStep` and `removeFolder` count the tasks that lose a group as
  assignee (`unassignedTasks`), without refusing.
- What a closed project points to can be deleted again (frozen references do not count); only roles
  a party has stay, through `guardRole` (`projects.role_in_use`).
- An account or group that a live project names (a party's `who`, `stepLead`, the deprecated
  `projectManager` and `projectMembers`) cannot be deleted while the project names it: those
  references are module data, not records of rights. The records `heldBy`, `cancelledBy` and
  `archivedBy` are `@weak` (kernel 0.13.0-beta.2 on; see the open points).
- The module relies on two answers of the kernel: a delete runs the `delete` hooks of every type
  the object carries, and of their supertypes, whichever type gave the right (so `guardDelete`
  refuses a project deleted through the right on a state type); and `ends` and `get` list no
  deleted objects, though their links stay (from kernel 0.13.0-beta.2 on, `get` answers an object
  the order deleted as `"deleted": true`, which the module takes as gone).
- A copy is one order: a large project is a long one, within the kernel's limits of a clone
  (10 000 parts and links).

## Open points

- Settled with weak references (kernel 0.13.0-beta.2 on; the module needs 0.13.0-beta.3):
  `heldBy`, `cancelledBy` and `archivedBy` are `@weak`
  (kernel feature `weak-references`). Deleting the account ends the link; the state type stays.
  (Before, such an account could not be deleted while the project was not closed.)
- An item attached to a live project or step (`attachments`) cannot be deleted by its owner until
  the project's manager takes it off.
- Folders are not copied. Copying them needs a create hook on a cloned folder (its room below
  `projects/folders` and its groups) and one on a cloned entry, and the sibling order of the
  clone: a party named for a folder may be created before that folder's copy, and its link to the
  copy would come only with the folder; its create hook would then see no folder. Either the
  kernel names the order of siblings, or the folder's hook settles the parties that name it.
- Documents, mails and tasks that lie in the source's rooms are not copied (they are not parts).
- The copy's manager is the source's; the caller who copies does not become it.
- Tasks are not copied (agreed with `tasks`): copies need `tasks` 0.8.0-alpha.4 or later, which
  marks `tasks:Task`, `Open`, `Escalation` and `Tray` `@noClone`; a task at a step stays with the
  original. With an older `tasks` (0.8.0-alpha.3 in the kernel 0.13.0-beta.1 image) the clone
  takes the task over; `cloneProject` finds it on the copy and refuses as `projects.clone_refused`
  (`tasks:Task`). A deadline needs `tasks:Deadline` marked as well; with only `tasks:Task` marked
  (0.8.0-alpha.5) the kernel 0.13.0-beta.1 refuses the deadline without its task
  (`type.precondition`), answered as `projects.clone_refused` (`tasks:Deadline`); from kernel
  0.13.0-beta.3 on the clone leaves the deadline out with its task (`omitted.prerequisite`).
- The manager rule of `checkPlan` leaves out a project the module's own account created in the
  same order (a copy; attaching `projects:Project` to an object the module created stays checked):
  the operation checked the caller, and the other accounts in `by` wrote parts of it in their
  hooks (the account of `tasks`). Without this, a copy whose parts another module's hook wrote was
  refused by the module's own rule.
- A direct `clone` of a project, outside `cloneProject`, is refused on purpose for anyone who may
  not assign roles in the copy (`projects.not_permitted`, `art: assignRoles`): cloning the parties names
  people into roles with access, which is assigning roles; an administrator of projects may. Copies go
  through `cloneProject`.
- Subtasks: `tasks` refuses a subtask under the task of an object that carries another module's
  type from 0.8.0-alpha.1 on (`tasks.subtask_not_allowed`), and the kernel 0.13.0-beta.1 replaces
  an older `tasks` with its bundled 0.8.0-alpha.3. So `projects.clone_has_subtasks` is reached
  only by subtasks made under an earlier `tasks` and kept through the upgrade. The check stays for
  them: the clone would take them along at every level, a subtask that carries a type of another
  module too even with `tasks` 0.8.0-alpha.4.
- Other types of other modules at a step are taken over unless their module marks them
  `@noClone`; one the module's account may not create in `projects` refuses the copy as
  `projects.clone_refused`.
- Status and progress of the steps are copied as they are; a copy of a finished plan starts
  finished.
