# 0018 — Parties and a catalog of roles replace the member links

- Status: accepted, partly built
- Date: 2026-12-24

## Context

Who takes part in a project was two references on the project, `projectManager` and
`projectMembers`. They know two roles only, carry nothing about the role (since when, a note), and
cannot name a person or company without an account, such as a client or a surveyor. Other modules
need roles of their own in a project (a client, an opposing party, a court), and a tenant wants to
add its own. Durable assignments of this kind are objects with references, not a view.

## Decision

1. Who takes part is a part of the project: `projects:Party`, with a role (`role`), who fills it
   (`who`, any object; empty is a role not filled yet) and descriptive `from`, `until` and `note`,
   which change no rights.
2. The roles are a catalog, `projects:RoleKind`, in the module room `projects/roles`: a key with a
   namespace, a label, an access (`none`, `read`, `write`), optionally a cardinality (`one`) and a
   minimum. The module brings `projects:manager` (write, exactly one), `projects:member` (read) and
   `projects:contributor` (write); other modules and the tenant add their own.
3. Access follows the parties through groups in the project room, one per role with access; their
   memberships are exactly who fills the role. The two old roles keep their groups (`manager`,
   `members`). A role with access `write` other than the manager's gets the profile `contributor`
   (read everything, create and write documents and tasks); the project, its plan, its parties and
   its state stay with the manager and administrators. A person in two roles is in two groups: the
   widest access wins. An unfilled party, and a role without access, give no access.
4. A role with access needs an account or a group at `who`; naming someone in such a role needs
   the right to grant at the project. The access of a role is fixed once a party has it.
5. `checkParties`, a transaction hook, checks the end state of every order: exactly one manager,
   filled; the cardinality and minimum of every role; an account or group where access is given.
   A change of the manager is one order, and the state between does not count.
6. Whoever creates a project without naming a manager becomes its manager, as a party marked
   `byDefault`; a manager party added later replaces it. An after hook cannot see the rest of its
   order, so the party is made at once and taken back when the order names another manager. A
   transaction hook sees the whole order, but it only reads (`module.read_only`) and so cannot add
   the party; the after hook stays until module code can answer the end state with a write in the
   same order.
7. `projectManager` and `projectMembers` stay as deprecated references until every project is
   converted; until then they count as parties of the manager and member roles when the module
   reads who takes part.
8. A filled party of a role with access is emptied (`who` unlinked) before it is deleted or moved
   to another project, in the same order: unlinking ends the membership at once, while a delete
   runs no hook that still sees the party's references. Once the kernel hands the old references
   to the delete hook, this rule can go.
9. The manager hands the project over through the operation `handOverProject`, which checks the
   caller and relinks `who` of the manager party as the module's account. By a plain order the
   manager would lose the right to name the next one the moment it unlinks itself; an operation
   that checks first and then writes keeps the party, its history and one clear way.

## Alternatives considered

- **A group per access level instead of per role:** fewer groups, but rights per folder of a
  project are to be granted per role, which needs a group per role.
- **The creator as manager only at the end of the order:** the transaction hook that sees the end
  state may not write.
- **Handing over by a link that replaces `who`:** the kernel does not replace the single target of
  an end on a link, and linking the next manager before unlinking oneself leaves two names on the
  party between, which the module reads as one.
- **Refusing new links at the deprecated references:** stricter, but it breaks clients of earlier
  builds for no gain while the references still count.

## Consequences

- Roles of other modules and of the tenant fit in without changes to the module.
- A tenant role with a minimum applies to every project of the tenant.
- Replacing a person in every project at once (a successor per role) is a later operation; the
  parties make it possible.
- Not built yet: converting the deprecated links of existing projects into parties, views of the
  parties in the aspect, and `repairAccess` for the groups of roles other than manager and member
  (it keeps `manager` and `members` in step with the parties already).

**Update of 2026-12-24.** From 0.6.0 `handOverProject` writes in the caller's identity: it links
the next manager at `who`, and `settleAccess` unlinks the earlier one after checking the caller
([0020](0020-rights-from-profiles-and-rooms-operations-are-comfort.md)). A manager may write the same
order directly.
