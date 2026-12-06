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
4. `stepRooms` and the room checks of [0004](0004-room-links-checked-by-the-module.md) go away.
5. Removing a project archives it first; an administrator can repair a project's groups and
   assignments with one operation.

## Alternatives considered

- **One group per project assigned by hand:** every project would need an administrator.
- **Keep conditions in module code:** the kernel would no longer see who may read what, and
  queries could not use the rights.

## Consequences

The kernel sees every right directly, and the rights flow down the room tree without conditions.
The module has to keep groups and assignments in line with the data and repair them when they
drift. The decision depends on kernel features that are still being built; it stays proposed until
they exist.
