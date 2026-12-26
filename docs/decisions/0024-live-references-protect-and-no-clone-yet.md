# 0024 — Live references protect what the module deletes; projects are not cloned yet

- Status: proposed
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
4. **Projects, steps, dependencies, parties, folders and folder entries are `@notClonable`** for
   now: a clone would take over the links to the source's rooms (ends that take one link only) and
   would get no rooms, groups or memberships of its own, since the link hooks that build them do not
   run for it. The state types and `NeedsRepair` are `@noClone`, and so is the attribute `removal`
   of a project, so that a later copy starts without them.

## Consequences

- A step that a live document or task concerns is removed only after those links are released or
  the items deleted; otherwise it is set to cancelled.
- What a closed project points to can be deleted again (frozen references do not count); only roles
  a party has stay, through `guardRole` (`projects.role_in_use`).
- An account or group that a live project names (a party's `who`, `stepLead`, `heldBy`,
  `cancelledBy`, `archivedBy`, the deprecated `projectManager` and `projectMembers`) cannot be
  deleted while the project names it: those references are module data, not records of rights.
- The module relies on two answers of the kernel: a delete runs the `delete` hooks of every type
  the object carries, and of their supertypes, whichever type gave the right (so `guardDelete`
  refuses a project deleted through the right on a state type); and `ends` and `get` list no
  deleted objects, though their links stay.
- Cloning a project needs an operation `cloneProject` or create hooks that, for an object with
  `clonedFrom`: create the project's three rooms and link them (the room references then
  `@noClone`), build the groups of its roles from the cloned parties, give each cloned step its two
  rooms and its group `lead`, give each cloned folder its room and groups, and leave out
  attachments and the finding. That needs the order in which the kernel runs the create hooks of
  a whole and its cloned parts, and runs only within the limits of one order.

## Open points

- An account at `heldBy`, `cancelledBy` or `archivedBy` of a project that is not closed cannot be
  deleted, and the module offers no way to let go of it; deactivate it instead. The kernel is
  expected to bring references that do not protect their target, for such records, in a later
  version; these three then become such references.
- An item attached to a live project or step (`attachments`) cannot be deleted by its owner until
  the project's manager takes it off.
- `@notClonable` stays until the kernel documents the order in which it runs the create hooks of
  a cloned whole and its parts.
