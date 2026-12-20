# 0011 — Strays from a deleted step's read room go to projects/attached

- Status: accepted
- Date: 2026-12-07

## Context

When a step is removed, its step room and its read room are deleted. An item that lies only in one
of them would lose its last room. What lies only in the step room is work of the project and goes
to the project room. An item that lies only in the step's read room was attached to the step for
reading, and someone has since taken it out of the room it came from. The step it was shared for is
gone.

The step's read room is read by the project's members and its manager (through the project's read
room above it) and by the step's lead, and only with the five readable types: document, rendition,
image, task and deadline.

## Decision

1. An item that lies only in the step's read room is placed directly in the module room
   `projects/attached`. No profile of this module except its account reaches it there. Rooms below
   the read room move there as well.
2. It is placed neither in the project room nor in the project's read room.
3. Items that also lie elsewhere only lose their placement in the deleted room.

## Alternatives considered

- **Into the project room:** the manager would write it if it is a document or task, and members
  would read all of its parts, also those of types beyond the five readable ones, because `member`
  reads every type in the project room. That would give people more than the step's read room did.
- **Into the project's read room:** this gives nobody more; its readers, the members and the
  manager, are a subset of the step read room's readers, and the step's lead drops out. It was not
  chosen because nobody decided to attach the item to the project. As a further consequence the
  item would lie only in the project's rooms, so the emptiness check of `removeProject` would
  refuse to remove the project because of it.
- **Refuse to remove the step:** a step could not be removed because of an item that nobody
  attached to anything still existing.

## Consequences

Nobody gains access by removing a step. The chosen place takes read away from the project's
members, its manager and the step's lead. The item is not lost: a tenant administrator finds such
items by listing the objects that lie directly in the room `projects/attached` (the kernel's
`GET /v1/rooms/{id}/objects`) and can place them where they belong. The same room is the place
where the kernel's placement rules put attached items whose last link ends, once they are in use,
so a later repair can find and count all such items in one room.

**Update of 2026-12-16.** The repair is built: `repairAccess` without a project counts the items
that lie directly in `projects/attached` as `strandedItems`, and so does the upgrade hook
`upgradeAccess`. `removeStep` now works in sections; what lies only in the step's read room still
goes to `projects/attached`, in the first calls, before the step is deleted.

**Update of 2026-12-20.** No placement rule of the module puts items into `projects/attached` any
more ([0015](0015-attachments-placed-only-by-the-module.md)); the room still takes what a removed
step leaves behind, and the repair still counts what lies directly in it.
