# 0004 — Links between projects, steps and rooms are checked by the module

- Status: accepted
- Date: 2026-12-03 (update for version 0.5.0 2026-12-07)

## Context

The references `room` and `stepRooms` decide who reaches what lies in a room. Whoever can link an
arbitrary room there can open a foreign room to a project's people. The kernel refuses linking a
room through a reference that decides rights unless the caller may write both ends, but callers who
may write everything, such as a tenant administrator, pass that check.

## Decision

1. At the end of every order, a hook checks the room links: a room linked to `stepRooms` is the
   room of one of the project's steps; a project's room lies directly below the module room and is
   no step room; a step's room belongs to its project.
2. A broken link refuses the order with `projects.foreign_room`.
3. The check stays beside the kernel's own rule, as a rule of the module.

## Alternatives considered

- **Rely on the kernel's rule only:** it does not stop callers who may write everything from
  linking a foreign room by mistake.
- **No links, rights over the step:** the kernel's rights paths would need one step too many.

## Consequences

The module's rooms stay the only rooms its rights reach, whoever writes. The check runs on every
room link. The part that guards `stepRooms` goes away with that reference on the kernel 0.12 line;
the remaining checks stay as a second line next to the kernel's protection of room references
([0008](0008-rights-through-room-assignments.md)).

**Update for version 0.5.0.** With `stepRooms` gone, the check guards the four room references
`room` and `attachedRoom` of projects and steps: a project's room lies directly below `projects`
(below `projects/archive` exactly while the project is archived), its read room directly below
`projects/attached`, a step's room and read room directly below those of its project, and each
room is the room of one project or step only. The rules are listed in
[developer/hooks.md](../developer/hooks.md#room-rules).
