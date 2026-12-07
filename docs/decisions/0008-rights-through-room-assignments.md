# 0008 — On the kernel 0.12 line, rights come from groups and assignments at the project's rooms

- Status: accepted, partly built
- Date: 2026-12-07

## Context

The kernel 0.12 line drops conditions on profiles. Rights come only from profiles assigned to
groups at rooms and flow down the room tree. Version 0.4.0 derives every right from conditions on
the project's references, so it cannot load on that line.

## Decision

1. Each project room gets groups for its members, its managers and everyone taking part, and each
   step room a group for the step's lead. The module creates them and keeps their memberships in
   line with `projectManager`, `projectMembers` and `stepLead`, in hooks that change only what
   changed. The roles stay plain references on the project and step; the module finds its groups by
   room and name and keeps the names unique within a room.
2. The module assigns its profiles to these groups at the project room and at each step room, so a
   step's lead reaches the step's room but not the rooms of other steps.
3. Rights on a whole apply to its parts, so whoever reads or writes a project reads or writes its
   steps and dependencies.
4. Tasks and documents attached to a project or step through `concerns` are filed by a rule of the
   kernel into a read room of that project or step, below a separate branch of the module room.
   Frozen items, which can no longer change their own references, are attached from the project's
   side through a reference `attachments`; whoever writes the project or step and reads the item
   may attach it, and so passes on only the read access they have; managers and leads can share
   any item they can read with everyone taking part.
5. `stepRooms` goes away. The module's room-link checks of
   [0004](0004-room-links-checked-by-the-module.md) stay as a second line next to the kernel's
   protection of room references.
6. Removing a project archives it first: its room moves below an archive branch and a lock makes
   it read-only for everyone taking part, wherever its objects also lie. A manager or administrator
   can reopen it; a further removal deletes it. A plain delete of a project or step is refused and
   points to the operations.
7. New operations move a step to another project and let an administrator repair a project's
   groups and assignments. `fileItem` files an item in the project's room in addition to where it
   lies, instead of moving it.
8. Where an operation or hook acts as the module's account on behalf of a person, it checks that
   person's standing itself, by reading the groups, memberships and assignments, because rights
   count from the start of an order.

## Alternatives considered

- **One group per project assigned by hand:** every project would need an administrator.
- **References from the project to its groups:** further reference ends the module would have to
  guard against foreign writes; room and name are enough.
- **No archive room, archiving as a status and a lock only:** simpler and cheaper for large
  projects, but the platform models the state of a process as a room.
- **Keep conditions in module code:** the kernel would no longer see who may read what, and
  queries could not use the rights.

## Consequences

The kernel sees every right directly, and the rights flow down the room tree without conditions.
The module has to keep groups and assignments in line with the data and repair them when they
drift. Archiving moves rooms, which grows with the number of steps; the cost is to be measured
before release. The design
depends on kernel features of the 0.12 line that are specified but still being built: creating
rooms, groups, memberships and assignments from module code within an order, filing rules, the
origin of each filing, and locks.

**State in version 0.5.0.** Built: the types (read rooms, `attachments`, the status `archived`,
`stepRooms` gone), the profiles without conditions, the rooms `projects/archive` and
`projects/attached`, the creation of the project's and steps' rooms, `moveStep`, `fileItem` placing
instead of moving, attaching frozen items through `attachments`
([0010](0010-attaching-shares-only-what-the-caller-reads.md)), and the room checks. Waiting for kernel
support for groups, memberships and assignments in orders: the groups and assignments of points 1
and 2, the block and reopening of point 6, the removal through the archive, the repair of point 7
and the checks of point 8. Waiting for placement rules: filing attached items into the read rooms
(point 4) and moving an archived project's room.
