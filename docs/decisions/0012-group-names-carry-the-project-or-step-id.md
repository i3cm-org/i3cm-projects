# 0012 — Group names carry the ID of their project or step

- Status: accepted
- Date: 2026-12-16

## Context

The module keeps groups for each project (`members`, `manager`, `participants`) and for each step
(`lead`) ([0008](0008-rights-through-room-assignments.md)). Its hooks and operations have to find
these groups again: to add or end a membership, to assign the block of the archive, to check who
manages a project, and to delete the groups before the project or step. Decision 0008 meant to
find them by room and name, with names unique within a room. The kernel keeps group names unique
in the whole tenant, so two projects cannot both have a group called `members`.

## Decision

1. Each group's name is `projects:<id>:<role>`, where `<id>` is the ID of the project or step and
   `<role>` one of `members`, `manager`, `participants` or `lead`.
2. The groups lie in the project room (`members`, `manager`, `participants`) or the step room
   (`lead`). The module finds a group by querying `base:Group` for that exact name and counts only
   a group that lies in the room of its project or step. A group of that name anywhere else is
   ignored: someone else made it, and it must not receive the module's assignments.
3. No reference leads from the project or step to its groups.

## Alternatives considered

- **Names unique within a room:** not possible; the kernel refuses a second group of the same name
  in the tenant.
- **References from the project or step to its groups:** further reference ends the module would
  have to guard against foreign writes, as 0008 already noted.
- **The project's name in the group name:** project names change and need not be unique.

## Consequences

Finding a group is one query and a look at where each result lies. The name is stable: it does not
follow a renamed project or step. A group renamed, moved or deleted by hand is no longer found: the
module then keeps no memberships in it, and the hook that guards deletes no longer stops a plain
delete of its project or step.

A decoy is not used, but it still gets in the way: someone who may grant in another room can make
a group with the name the module will need. Because names are unique in the tenant, the module
then cannot create its own group, and the order that needs it is refused. Repairing drift and
reporting such groups is the job of `repairAccess`, which is not built yet.

**Update of 2026-12-16.** `repairAccess` and the upgrade hook `upgradeAccess` are built. They
count a group of the module's name that lies outside its owner's room as `decoyGroups`, apart from
`duplicateGroups` (second groups of one name in the owner's room, which unique names rule out).
They do not try to create the module's group beside a decoy, since the kernel would refuse the
order; they leave out that group's memberships and assignments and go on with the rest. The tenant
administrator removes or renames the decoy and repairs the project again. A step whose project
lacks its group `participants` is no longer built half: the hook refuses the order with
`projects.group_missing`.
