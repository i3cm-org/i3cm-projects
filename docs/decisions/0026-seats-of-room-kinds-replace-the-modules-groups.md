# 0026 — Seats of room kinds replace the module's groups

- Status: accepted, partly built (new data only; no conversion of existing projects)
- Date: 2026-12-29
- Updates [0008](0008-rights-through-room-assignments.md),
  [0012](0012-group-names-carry-the-project-or-step-id.md),
  [0018](0018-parties-and-a-catalog-of-roles-replace-the-member-links.md),
  [0025](0025-kernel-folders-file-items-areas-carry-access.md)

## Context

Up to 0.8.0-alpha.1 the module kept groups of its own in its rooms (`members`, `manager`,
`participants`, a group per role, `lead` per step, a group per area and role), their memberships
and the assignments of its profiles, all found by name. Every change of parties recomputed
memberships and assignments, and the repair compared groups, duplicates and decoys of the same
name.

The kernel now brings room kinds and seats (kernel features `room-kinds` and `seats`): a module
declares kinds of rooms with seats; a seat is a group of the kernel in its room with an assignment
of each of the seat's profiles there; seating someone is a membership the kernel writes. A
reference may derive from seats (`@seat`), written by the kernel in the same order.

## Decision

1. Every room the module makes has a kind: `project` (seats `manager`, `members`,
   `participants`), `general` (`writers`), `step` (`lead`), `attached` and `stepAttached`
   (`readers`) and `area` (`manager`, `readers`, `writers`). Every seat is filled by the module
   only (`fill: "operation"`), in the hook `settleAccess`, from the parties and the access of their
   roles, as the groups were filled before. The module keeps no groups for access any more.
2. `projectManager`, `projectMembers` and `stepLead` derive from the seats (`@seat`) and are read
   only. `projectMembers` means "reads the project through a role": every filled party of a role
   with access read or write other than the manager's.
3. A step's lead is set with the operation `setStepLead` (and `stepLead` of `addStep`), with the
   checks that the hook on `stepLead` made before: the caller may assign roles at the project (its
   manager, a member, an administrator of projects or, where allowed, the current lead) and also
   writes the step, as linking `stepLead` required; while the project's seat `manager` is empty
   the caller must write the project as well. Seating as the module's account alone must not let
   a member who only reads the plan, or anyone at all while the seat `manager` is empty, take a
   step's lead.
4. The seat profiles stay ordinary profiles without `assign: "data"`: a tenant administrator who
   may grant can assign one directly at a room. That gives its rights, not a seat; the module
   neither makes nor ends such assignments.
5. The block of an archived project (profile `archived`) stays. Only the kernel writes the
   assignments of seat groups, so a group of the module's own per archived project
   (`projects:<project>:archived`, in the project room) carries it at the project room and every
   area room. Its members are the holders of every seat of the project's rooms and whoever holds a
   seat profile directly at one of them. It ends with `Archived`; a closed project keeps it.
6. Only new data is covered: an upgrade from a build before 0.8.0-alpha.2 is refused while the
   tenant has a project.

## Alternatives considered

- **Keep the module's groups beside the seats:** two ways to the same rights, and the derived
  references would not show who takes part.
- **Use the kernel's hook on a change of seating:** the module seats only itself and keeps the
  read rooms and area rooms in step in the same code; the hook would add nothing.
- **Carry the block through a seat:** a seat's group holds the seat's profiles only, and only the
  kernel writes its assignments.

## Consequences

- The kernel answers "who has which rights at a room" through the seats; "who has which role"
  stays with the parties.
- A holder may leave a seat on its own (the kernel allows it on every seat); the next change of
  the project's parties or a repair seats it again where the parties still name it.
- Seats are not cloned: a copy's seats come from its parties, and a copied step's lead is seated
  from the source step's room in the create hook.
- Deleting a room ends its seats; `removeStep` and `removeArea` delete no groups any more.
- A conversion of projects from earlier builds (groups to seats, kinds on existing rooms) is still
  to be built.

**Update of 2026-12-30.** A seat is a role at a room, not a right. Each seat carries every profile
its role needs, and a person sits on exactly the seat of their role: the area room's seats are
`manager`, `informed` (profile `member`, access read) and `editors` (profile `contributor`, which
reads everything there as well, access write); "General" has `editors`, the read rooms
`informed`. Whoever writes in an area sits on `editors` only, no longer among the readers as well
(point 1 named the seats `readers` and `writers`, and in earlier 0.8.0 pre-release builds an
area's writers sat on both). A role whose access in an area changes from write to read moves its
people down, unseat first, in one order; from read to write it moves them up, each person's unseat
and seat as one move that goes whole, now or with the repair queue. Seats and moves past the
budget of one change go to the repair queue, and a change is refused only where the unseats that
take access away pass it (about 70 people). The manager sits on `manager` of an area room only.
An upgrade from any version before 0.8.0, every 0.8.0 pre-release included, is refused while the
tenant has projects: the kernel neither updates the kinds of existing rooms nor lists or lets the
module empty seats that are no longer declared (`readers`, `writers`). A copied
step is a create like any other: it gets its rooms and seats as a new step and no lead, so the
consequence "a copied step's lead is seated from the source step's room" no longer holds.
