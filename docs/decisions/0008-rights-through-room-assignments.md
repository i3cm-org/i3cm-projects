# 0008 — On the kernel 0.12 line, rights come from groups and assignments at the project's rooms

- Status: proposed
- Date: 2026-12-05

## Context

The kernel 0.12 line drops conditions on profiles. Rights come only from profiles assigned to
groups at rooms and flow down the room tree. Version 0.4.0 derives every right from conditions on
the project's references, so it cannot load on that line.

## Decision

1. Each project room gets groups for its members, its managers and everyone taking part, and each
   step room a group for the step's lead; the module
   creates them and keeps their memberships in line with `projectManager`, `projectMembers` and
   `stepLead`, in hooks that change only what changed.
2. The module assigns its profiles to these groups at the project room and at each step room, so a
   step's lead reaches the step's room but not the rooms of other steps.
3. Tasks and documents attached to a project or step become readable through the kernel's filing
   rules.
4. `stepRooms` goes away.
5. An administrator can repair a project's groups and assignments with one operation.

## Alternatives considered

- **One group per project assigned by hand:** every project would need an administrator.
- **No archive room, archiving as a status and a lock only:** under discussion, see the open
  questions.
- **Find a project's groups through a reference on the project instead of by room and name:**
  under discussion, see the open questions.
- **Keep conditions in module code:** the kernel would no longer see who may read what, and
  queries could not use the rights.

## Consequences

The kernel sees every right directly, and the rights flow down the room tree without conditions.
The module has to keep groups and assignments in line with the data and repair them when they
drift. The decision depends on kernel features that are still being built; it stays proposed until
they exist.

## Open questions

This record is a proposal; the detailed design is a draft that has not been approved.

1. How the module finds its groups: by room and name, or through a reference on the project.
2. Whether attached items are made readable through the kernel's filing rules or a separate read
   room, and how rights on a whole apply to its parts.
3. Whether frozen mails and documents can still be attached.
4. Whether the module's room-link checks of [0004](0004-room-links-checked-by-the-module.md) stay
   as a second line next to the kernel's rules.
5. Whether removing a project archives it first, and whether archiving is a status and a lock only
   or also moves the project's room.
6. The kernel's support for creating rooms, groups, memberships, assignments and locks from module
   code within an order, and for rights evaluated on the end state of an order.
