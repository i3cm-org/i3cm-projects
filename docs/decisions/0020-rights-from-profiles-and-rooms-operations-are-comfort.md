# 0020 — Rights come from profiles and rooms; operations are comfort

- Status: accepted, partly built
- Date: 2026-12-24
- Supersedes: [0013](0013-granting-operations-only-on-a-persons-request.md); narrows
  [0009](0009-check-the-caller-first-then-act-as-the-module.md)

## Context

Up to 0.5.0 most operations checked the caller and then wrote as the module's account
`projects:system` ([0009](0009-check-the-caller-first-then-act-as-the-module.md)). That account
holds `grant`, so every operation that set off a grant through it ran only on a person's own
request ([0013](0013-granting-operations-only-on-a-persons-request.md)). Three things followed:

- The rules lived in two places. An operation checked its caller; a plain order with the same
  effect was checked by a hook. Writes of the module's account passed the hooks unchecked, so the
  hooks never saw the caller of an operation.
- An agent that a tenant administrator named as a project's manager could not use the operations
  that a person in the same role uses, although it could write most of the same changes directly.
- The mark `humanOnly` closed only the operations; a plain order still set off the granting hooks.

Kernel 0.13 gives what the module needs to let the rights decide: transaction hooks, hooks on
attached types and on parts, rights that a hook grants counting within the same order, `create`
with `sameRoomsAs`. And the kernel itself keeps invited agents from granting: it never puts a
delegated account into a group, never copies assignments that module code made, and refuses module
code acting for a delegated account to create an assignment or membership (`grant.reserved`);
an agent account of another module gets nothing from a profile that places, removes or grants
(`grant.agent_reserved`). Whether an account may grant is therefore the kernel's question, not each
operation's.

## Decision

1. **Rights come from profiles and rooms.** Whoever holds the right writes directly, a person or an
   agent alike. The hooks hold the module's rules for every writer: `before` and `transaction`
   hooks check, `after` hooks build rooms, groups, memberships and assignments as `system`.
2. **Operations are comfort.** They write in the caller's identity what the caller may write
   directly, bundled in one call: `createProject` (the project, then, as its new manager, the
   parties it names), `addStep`, `addDependency`, `holdProject`, `cancelProject`,
   `archiveProject`, `resumeProject` on an open project and `handOverProject`. Every check such an
   operation made before is held by a hook as well, so nothing is open by a plain order that the
   operation refused.
3. **`projects:system` writes only in hooks**, and in the three operations that keep `humanOnly`:
   - `removeStep`: it deletes the step's rooms with their groups and assignments through `system`,
     in sections under a cursor, and moves what lies only in the step's rooms to "General", where
     more roles write it than in the step room;
   - `removeFolder`: with `moveContent` it moves a folder's content to "General", where more roles
     read it, and deletes the folder's groups and room through `system`;
   - `repairAccess`: it creates assignments and memberships through `system`, which the kernel
     allows only in operations for people or hooks.
   They stay so until the kernel's deletion concept lets a plain `delete` with a hook do the same.
4. **A second account, `projects:clerk`, never grants.** It holds no `grant` and no `create`, places
   only documents, renditions, tasks, deadlines and steps, takes `OnHold` and `Archived` off and
   clears the deprecated `status`. Operations use it, after checking the caller, only where the
   kernel offers the caller no right yet:
   - placing a filed item into "General" or a step room (`fileItem`): the kernel has no check on
     placing into a module's rooms yet, and placing runs no hooks; a `place` right in "General"
     would let anyone who writes there turn an item they only read into one every contributor
     writes;
   - placing a step into the project room it moves to (`moveStep`): linking a part to a whole it
     does not lie with yet needs `place` there; a manager with `place` on steps could put a step of
     one project into another project's room;
   - taking `Archived` or `OnHold` off an archived project (`reopenProject`, `resumeProject`): the
     block of the archive stops the manager from writing, creating and deleting anything there,
     the state types included.
   `guardState` lets the clerk pass for that reason; no other hook does. `reopenProject` and
   `resumeProject` are `humanOnly`: through the clerk they end the block of an archived project,
   and the kernel keeps an invited agent only from creating rights, not from ending a block. An
   invited agent of an administrator of projects would otherwise reopen an archived project with
   the copied rights.
5. **Agents get rights by assignment.** No operation but the five marked `humanOnly` (the three
   above, `reopenProject` and `resumeProject`) asks whether the caller is a person. As a rule,
   an invited agent fails at every order whose hook creates an assignment or a membership: creating
   a project, adding or moving a step, naming a step's lead, creating a folder or a folder entry,
   naming someone in a role with access, handing a project over, archiving (the block). Who attached a state type (`heldBy`, `cancelledBy`, `archivedBy`) is linked by
   `settleAccess` to the account that attached it, for operations and direct attaches alike.
6. **Rules that only operations held move to hooks:** a step that has its rooms is never linked
   into or out of an archived project (`guardPlan`, for everyone); a party names one `who`, and a
   link at `who` replaces the earlier one after the check, so a manager hands over in its own
   order.

## Alternatives considered

- **Keep [0013](0013-granting-operations-only-on-a-persons-request.md):** agents in a project's
  roles stay shut out of the operations, and the rules stay in two places.
- **Give the manager and contributors `place`:** opens the two holes named under point 4; wait for
  the kernel's check on placing into module rooms instead.
- **Narrow the block of the archive to named types, leaving the state types out:** a type of
  another module placed in the project would escape the block.
- **Let the clerk do all the operations' writes:** the hooks would again not see the caller, and the
  clerk would set off grants on someone's behalf.

## Consequences

- An agent account named as a project's manager creates steps, names parties, hands the project
  over and changes its state like a person; an agent account holding `planner` creates projects.
  Tenant administrators assign `planner` and `admin` to agent accounts as deliberately as to people.
- Invited agents fail at every order whose hook creates an assignment or a membership (point 5):
  the kernel refuses the grants the hooks would make for them. They can hold a project, file items
  and change dates within the rights copied to them.
- Not closed by the module: an invited agent holding a copy of `projects:admin` can take
  `Archived` off directly, and the hook `settleAccess` then ends the block, because ending an
  assignment is no grant the kernel refuses. The same holds for an administrator's own direct
  order, so it is no wider than the copied rights; whether the kernel should refuse ending a block
  for a delegated account is a question to the kernel.
- The hooks now see the caller of every comfort operation: `createProject`'s parties, for example,
  are checked by `settleAccess` in the caller's identity.
- The manager no longer hands over an archived project; an administrator of projects does, whom the
  block does not stop. A call of `resumeProject` or `reopenProject` with nothing to change answers
  `changed: false` before any check.
- `operation.grants_without_human` no longer appeared for the module then; from 0.6.0 it appears
  again for the operations that act as `system` ([0023](0023-profile-rights-instead-of-human-only-operations.md)),
  `createProject` among them (see the addendum).
- Open: a kernel check on placing into module rooms would turn `fileItem` and `moveStep` into rules;
  the kernel's deletion concept would let `removeStep` and `removeFolder` go.
- **Confirmed only after C99 to C104.** The unit tests run against a stand-in of the kernel that
  models rights coarsely (objects a caller may not write, the clerk's rights), not the profiles
  and rooms. This decision counts as confirmed only once the runtime checks C99 to C104
  ([runtime checks](../developer/runtime-checks.md)) have passed on a kernel.

**Update of 2026-12-24.** `closeProject` (0.6.0) runs only on a person's own request as well: it
freezes an archived project for good, through the clerk
([0021](0021-projects-are-frozen-only-when-closed.md)).

**Update of 2026-12-24 (0.6.0).** [0023](0023-profile-rights-instead-of-human-only-operations.md)
replaces `humanOnly` (points 3, 4 and 5 and the update above): no operation asks whether the caller
is a person any more. `removeStep` and `removeFolder` ask for `delete` on the step or folder,
`repairAccess` for `create` on `projects:RoleKind` in `projects/roles` (only `projects:admin`),
`reopenProject` and `resumeProject` for `delete` on `Archived` and `OnHold` (the manager or
`projects:admin`, read past the block), `closeProject` for `freeze` on the project. The open
question on ending a block directly stays open.

## Addendum: rights granted within a call

This decision assumed that rights a hook grants count within the same order, so that
`createProject` could write the parties it names as the caller, once the hook had made the caller
the manager. The kernel does not do that: it fixes the rights of a call when it starts, and a party
the caller writes in the same call is refused (`rights.denied`, `create` on `projects:Party`).
`createProject` therefore reads, as the module's account, that the caller manages the new project
and writes the parties as `system`; the kernel refuses the memberships this makes for an invited
agent (`grant.reserved`), as it does for the hooks. The same snapshot means a caller keeps its
rights until the call ends after it unlinks itself (runtime checks C87, C99, C104).
