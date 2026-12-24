# 0008 — On the kernel 0.12 line, rights come from groups and assignments at the project's rooms

- Status: accepted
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
2. The module assigns its profiles to these groups at the project room, at each step room and at
   the read rooms, so a step's lead reaches the step's room but not the rooms of other steps.
   `planReader` at the project room gives everyone taking part the plan (projects, steps and
   dependencies) and nothing else; `attachedReader` at the read rooms gives the five readable
   types (document, rendition, image, task, deadline) of attached items.
3. Rights on a whole apply to its parts, so whoever reads or writes a project reads or writes its
   steps and dependencies.
4. Tasks and documents attached to a project or step through `concerns` are placed by a placement
   rule of the kernel into a read room of that project or step, below a separate branch of the
   module room. Frozen items, which can no longer change their own references, are attached from
   the project's side through a reference `attachments`; whoever writes the project or step and
   reads the item may attach it, and so passes on only the read access they have. What is
   attached to a project is read by its members and its manager, through the project's read room;
   what is attached to a step is read by those and by the step's lead, through the step's read
   room. A step's lead who is not a member does not read what is attached to the project.
5. `stepRooms` goes away. The module's room-link checks of
   [0004](0004-room-links-checked-by-the-module.md) stay as a second line next to the kernel's
   protection of room references.
6. Removing a project archives it first: its room moves below an archive branch and a block makes
   it read-only for everyone taking part, wherever its objects also lie. A manager or administrator
   can reopen it; a further removal deletes it. A plain delete of a project or step is refused and
   points to the operations.
7. New operations move a step to another project and let an administrator repair a project's
   groups and assignments. `fileItem` places an item in the project's room in addition to where it
   lies, instead of moving it.
8. Where an operation or hook acts as the module's account on behalf of a person, it checks that
   person's standing itself, by reading the groups, memberships and assignments, because rights
   count from the start of an order.

## Alternatives considered

- **One group per project assigned by hand:** every project would need an administrator.
- **References from the project to its groups:** further reference ends the module would have to
  guard against foreign writes; room and name are enough.
- **No archive room, archiving as a status and a block only:** simpler and cheaper for large
  projects, since nothing moves. It was not chosen because a room gives what a convention does not:
  one place for everything closed; an anchor for assignments of the tenant administrator, such as
  an audit profile assigned at `projects/archive` that reaches every archived project; and the
  state is visible from the position in the room tree. The price is moving the project room's
  subtree on archiving and reopening, which grows with the number of step rooms, and archiving
  waits for the kernel's placement rules.
- **Keep conditions in module code:** the kernel would no longer see who may read what, and
  queries could not use the rights.

## Consequences

The kernel sees every right directly, and the rights flow down the room tree without conditions.
The module has to keep groups and assignments in line with the data and repair them when they
drift. Archiving moves rooms, which grows with the number of steps; the cost is to be measured
before release. The design
depends on kernel features of the 0.12 line that are specified but still being built: creating
rooms, groups, memberships and assignments from module code within an order, placement rules, the
origin of each placement, and blocks.

**State in version 0.5.0.** Built: the types (read rooms, `attachments`, the status `archived`,
`stepRooms` gone), the profiles without conditions, the rooms `projects/archive` and
`projects/attached`, the creation of the project's and steps' rooms, `moveStep`, `fileItem` placing
instead of moving, attaching frozen items through `attachments`
([0010](0010-attaching-shares-only-what-the-caller-reads.md)), and the room checks. Waiting for kernel
support for groups, memberships and assignments in orders: the groups and assignments of points 1
and 2, the block and reopening of point 6, the removal through the archive, the repair of point 7
and the checks of point 8. Waiting for placement rules: placing items attached through `concerns`
into the read rooms (point 4) and moving an archived project's room.

**Update of 2026-12-16.** The kernel features this design depends on are released with the kernel
0.12 line; 0.5.0 needed kernel 0.12.4 or later at that time and needs kernel 0.13.0 (0.13.0-alpha.1 or later) now; see
[0016](0016-projects-are-never-deleted-plan-checks-run-as-a-transaction-hook.md) and `docs/developer/building.md`. This replaces the state above. Built: the groups,
memberships and assignments of points 1 and 2 (hook `settleAccess`); the placement rules of point 4
and moving an archived project's room (`archiveProject`); the block and reopening of point 6
(`reopenProject`); the refusal of a plain delete of a project or step (`guardDelete`); and the
checks of point 8 (the manager rule when a project is created, and who may reopen or remove a
project). Point 1 changes in one detail: the kernel keeps group names unique in the tenant, not in
a room, so each group name carries the ID of its project or step
([0012](0012-group-names-carry-the-project-or-step-id.md)). The operations that grant through the
module's account run only on a person's own request
([0013](0013-granting-operations-only-on-a-persons-request.md)). Not built yet: removing a project
through the archive (point 6; `removeProject` deletes at once, for a member of the project's group
`manager` or an administrator), the repair of point 7 (`repairAccess`), the upgrade from 0.4.0
(`upgradeAccess`), and telling, on unlink, a placement made by the module from one made by a
placement rule.

**Second update of 2026-12-16.** What the first update of this day listed as not built is built
now, unit-tested but not yet run on a kernel: removing a project through the archive (point 6;
`removeProject` archives first, then deletes in sections), the repair of point 7 (`repairAccess`,
in full or counting only), the upgrade from 0.4.0 (`upgradeAccess`, in sections), and the module's
own placement of items attached through `attachments`, beside the placement of a rule, each taken
back on its own ([0010](0010-attaching-shares-only-what-the-caller-reads.md)). Removing and
repairing work in sections within a write budget
([0014](0014-long-work-runs-in-sections-within-a-write-budget.md)). Locks are still not checked
before a removal: module code cannot read them, so the kernel's `lock.held` refuses the order.

**Update of 2026-12-20.** Point 4 is not built as written: the kernel offers no placement rule
over the polymorphic end `concerns`, so the module drops the rules `attachedDocument` and
`attachedTask` ([0015](0015-attachments-placed-only-by-the-module.md)). Items reach a read room only
by the module's own placement, when linked at `attachments` of the project or step or filed with
`fileItem`. The repair no longer tells the module's placements from a rule's, since there is none.
The upgrade and the repair leave out, before writing anything of it, a project or step whose rooms
or own placements lie outside `projects`, where the module's account cannot move or remove, and
report it (`projects.out_of_reach`).

**Update of 2026-12-24.** Projects are no longer deleted, and the module's account has no right
to delete them ([0016](0016-projects-are-never-deleted-plan-checks-run-as-a-transaction-hook.md)). The groups and assignments of a project therefore end only with
a step's removal, a repair or by hand.

**Update of 2026-12-24 (state types).** A project is archived by attaching `projects:Archived`
instead of setting the status `archived`. The placement rule `archiveProject` is gone: a rule
cannot trigger on a type attached to the project, so the hook `settleAccess` hangs the project room
below `projects/archive` and back, next to the block of point 6
([0017](0017-project-state-is-attached-types-progress-is-computed.md)).

**Update of 2026-12-24 (parties).** The groups of point 1 follow the parties of a project
(`projects:Party`, in a role of the catalog `projects:RoleKind`) instead of `projectManager` and
`projectMembers`, which stay deprecated and count as parties until a project is converted. There is
one group per role with access; a role with access `write` other than the manager's gets the new
profile `contributor`
([0018](0018-parties-and-a-catalog-of-roles-replace-the-member-links.md)).
