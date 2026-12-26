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
2. **It asks `blockers` by the caller's rights** before `removeStep` writes anything and right
   after the deletes of `removeStep` and `removeFolder`, and refuses with `projects.referenced`
   (409), naming the blockers as the kernel does. It does not unlink references of other modules
   (`concerns` of a document or task, the assignees of a task): they are data of their holders, and
   some are required.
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
- Cloning a project needs an operation `cloneProject` or create hooks that, for an object with
  `clonedFrom`: create the project's three rooms and link them (the room references then
  `@noClone`), build the groups of its roles from the cloned parties, give each cloned step its two
  rooms and its group `lead`, give each cloned folder its room and groups, and leave out
  attachments and the finding. That needs the order in which the kernel runs the create hooks of
  a whole and its cloned parts, and runs only within the limits of one order.
