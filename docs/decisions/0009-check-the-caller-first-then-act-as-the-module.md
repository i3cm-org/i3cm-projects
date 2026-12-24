# 0009 — Operations check the caller's rights first, then act as the module, and refuse with 404

- Status: accepted
- Date: 2026-11-29

## Context

Some changes need rights the caller does not have: creating and deleting rooms, moving attached
items into a project's room. The module's own account holds these rights. Running an operation as
that account without asking would let anyone bypass the rights; probing by writing as the caller
would leave versions and trigger hooks.

## Decision

1. Every operation except `createProject` first asks the kernel whether the caller may do what the
   operation does on the objects concerned (write on the project, write on the
   item and the target).
2. Only after that does the module's account write what the caller could not.
3. `createProject` creates the project in the caller's identity; the kernel decides by the caller's
   right to create it.
4. A refusal is `projects.not_permitted` with status 404, the answer the kernel gives for objects
   the caller may not read, so it does not reveal whether the object exists.

## Alternatives considered

- **Run everything as the module's account:** bypasses the rights of the caller.
- **Probe by writing in the caller's identity:** leaves new versions and runs hooks.
- **Refuse with 403:** reveals that the object exists.

## Consequences

The module's account is used only behind a check. Callers see the same answer for an object they
may not change and one that does not exist, which is safer and sometimes less helpful; the hint
names what to check.

**Update of 2026-12-24.** From 0.6.0 the operations write in the caller's identity wherever the
caller may write directly ([0020](0020-rights-from-profiles-and-rooms-operations-are-comfort.md)).
Checking the caller first still holds where an operation acts through a module account: through
`projects:clerk` (placing in `fileItem` and `moveStep`, taking a state type off an archived
project) and through `projects:system` in `removeStep`, `removeFolder` and `repairAccess`.
