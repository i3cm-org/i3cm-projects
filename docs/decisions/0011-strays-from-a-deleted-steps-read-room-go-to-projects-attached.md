# 0011 — Strays from a deleted step's read room go to projects/attached

- Status: accepted
- Date: 2026-12-07

## Context

When a step is removed, its step room and its read room are deleted. An item that lies only in one
of them would lose its last room. What lies only in the step room is work of the project and goes
to the project room. An item that lies only in the step's read room was attached to the step for
reading, and someone has since taken it out of the room it came from. The step it was shared for is
gone.

## Decision

1. An item that lies only in the step's read room is placed directly in the module room
   `projects/attached`, where only the module's account reads it. Rooms below the read room move
   there as well.
2. It is not placed in the project's read room or the project room.
3. Items that also lie elsewhere only lose their placement in the deleted room.

## Alternatives considered

- **Into the project's read room:** the item would turn into an attachment of the project, which
  nobody decided, and it would count as content of the project's own and stop its removal.
- **Into the project room:** members and the manager would read it as work of the project, and the
  manager would write it if it is a document or task.
- **Refuse to remove the step:** a step could not be removed because of an item that nobody
  attached to anything still existing.

## Consequences

Nobody gains read access by removing a step. The project's people lose read of such an item, as
they would on unlinking it; it is not lost, and a tenant administrator can fetch it from
`projects/attached`. The same place serves as the fallback for attached items whose last link ends
once the kernel's placement rules are in use, so a later repair can find and count all of them in
one room.
