# 0023 — Rights of profiles instead of operations for people only

- Status: accepted
- Date: 2026-12-24
- Supersedes the parts on `humanOnly` of
  [0020](0020-rights-from-profiles-and-rooms-operations-are-comfort.md) and
  [0021](0021-projects-are-frozen-only-when-closed.md)

## Context

Up to this decision five operations carried `humanOnly`: `removeStep`, `removeFolder`,
`repairAccess` (they act through the granting account `system`), `reopenProject` and
`resumeProject` (through the clerk they end the block of an archived project) and `closeProject`
(through the clerk it freezes for good). The mark asks whether the caller is a person. That is a
rule beside the rights: an agent that holds exactly the rights of a person in the same role was
refused, and a person was let through on the strength of being a person, not of a right.

The kernel already bounds what an agent can hold. An agent a person invited holds only copies of
that person's assignments; never an assignment that module code made (so never the manager's
profile, which the module assigns to the group `manager`), never a membership in a group, never a
profile that grants. Module code acting for such an agent creates no assignment, membership or
token (`grant.reserved`). So whether an agent may do something follows from the profiles once each
operation asks for a right.

## Decision

1. **No operation asks whether the caller is a person.** The five operations lose `humanOnly`;
   each asks the caller for a right of its profiles and answers `projects.not_permitted` (404)
   without it, before anything is written. Whoever holds the right runs the operation, a person
   or an agent; an invited agent holds it only through a copy of its person's assignment.
2. **`closeProject`: `freeze` on the project.** `projects:manager` and `projects:admin` hold
   `freeze` on the project and its state types (`Project`, `OnHold`, `Cancelled`, `Archived`; the
   kernel wants the right on every explicit type, the parts go with the whole). The operation asks
   `may(project, "freeze")`. The block of an archived project names `write`, `create` and `delete`,
   not `freeze`, so it does not stop the manager here. The former check (the project's manager or an
   administrator) is no longer the gate; it is used only where `may` answers `false` because the
   project cannot be frozen now (`NeedsRepair` or another type of work still to do, which `may`
   counts as well): if the clerk may not freeze it either and the caller manages it or
   administers projects, the clerk tries and the kernel names the reason (`object.no_freeze`);
   nothing is frozen then. `system` holds the same `freeze`, since it assigns the manager's
   profile and the kernel grants no right the granter lacks.
3. **Freezing stays one way.** Only the clerk freezes a project, in `closeProject`. The hook
   `guardFreeze` refuses every other freeze of a project, also by its manager, an administrator or
   `system`, a part on its own and a role of the catalog.
4. **`reopenProject` and `resumeProject`: `delete` on `Archived` and `OnHold`.** The profiles that
   hold it are `projects:manager` and `projects:admin` (unchanged; the clerk holds it too and needs
   nothing new). `may` cannot ask it in an archived project: the block names `delete` and stops
   everyone taking part, the manager included, and ending that block is what the operation is for.
   The check stays as it was, read as the clerk from the assignments (membership in the group
   `manager`, or `projects:admin` without a mask); it is that right, read past the block.
5. **`removeStep` and `removeFolder`: `delete` on the step or the folder.** `projects:manager` and
   `projects:admin` now hold it (before, only `system` deleted steps, and the manager no folders).
   The hooks `guardDelete` and `guardFolder` still refuse deleting a step with its group or a
   folder with its room directly, so the operations stay the way. `removeStep` no longer asks for
   `write` on the project. The block of an archived project stops both for everyone taking part;
   an administrator who takes no part still removes a step there.
6. **`repairAccess`: `create` on `projects:RoleKind` in `projects/roles`.** Of the profiles of
   people only `projects:admin` holds it. It is the right to keep the tenant's roles, from which
   the groups and assignments of every project follow; it lies outside every project room, so no
   block reaches it, and it is asked the same way with a project and without one (counting across
   the tenant). The former check of the assignment `projects:admin` at or above the project room
   is gone.

## Alternatives considered

- **Keep `humanOnly`:** a rule beside the rights; agents with the same rights as a person in the
  same role stay shut out, and nothing about the person is a right.
- **Let the caller freeze directly in `closeProject`:** `guardFreeze` would have to tell the
  operation's freeze from a direct one, which a hook cannot; two ways to close.
- **Ask `may(project, "delete@projects:Archived")` in `reopenProject`:** false for the manager in
  every archived project because of the block.
- **Prove `projects:admin` for `repairAccess` through `create` or `delete` on `NeedsRepair`:** `may`
  answers `false` for `create` while the type is attached and for `delete` while it is not, so the
  answer would depend on the project's state.

## Consequences

- An agent holding a copy of `projects:admin` closes, reopens and resumes archived projects,
  removes steps and folders and repairs access. An agent of a manager holds none of these rights:
  the manager's profile comes from a group, which is never copied.
- `repairAccess` by an invited agent counts and ends what is too much, but a call that would create
  an assignment or a membership stops with the kernel's `grant.reserved`. The kernel's catalog
  check warns `operation.grants_without_human` for `removeStep`, `removeFolder` and
  `repairAccess`, which act as `system` without `humanOnly`; the kernel refuses the grants such an
  operation would make for an invited agent itself.
- The kernel's catalog check may warn `profile.user_moves` for `projects:manager` and
  `projects:admin`, profiles that no carrier holds and that freeze. That is meant: the right is the
  check of `closeProject`, and `guardFreeze` refuses every direct freeze.
- Still open, as in 0020: an invited agent holding a copy of `projects:admin` can take `Archived`
  off directly, and `settleAccess` then ends the block; the kernel checks `grant.reserved` only when
  something is created, not when a block ends. Whether it should is a question to the kernel.
- The unit tests model the rights the operations ask for after the profiles (manager through the
  group, admin by assignment, masks, the block); the decision counts as confirmed once the runtime
  checks C100, C101, C105 to C108 and C109 ([runtime checks](../developer/runtime-checks.md)) have
  passed on a kernel.
