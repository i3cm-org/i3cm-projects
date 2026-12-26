# 0021 — Projects are frozen only when they are closed

- Status: accepted
- Date: 2026-12-24

## Context

Up to 0.5.x the project, its steps and its dependencies carried `@noFreeze`: a plan is a living
record, and a finished project is archived and kept, not frozen. People still want a final state:
a project that is done and will not change again, showing what it looked like when it was
finished, with further work in a copy.

The kernel 0.13 gives freezing that meaning. Freezing an object freezes its parts; its links at its
own data ends are pinned to the version that froze it; nothing attaches a type to it any more;
placing, removing and moving it stay free. `@noFreeze` on a facet marks work still to do, which
holds the object open until it is detached. Modules hook the freeze (`on: "freeze"`, phases
`before` and `commit`); the hook runs for the object named, not for its parts, and only for a
writer who may freeze it.

## Decision

1. Project, step and dependency lose `@noFreeze`. Nothing freezes the project or its parts while
   it lives.
2. `closeProject` closes an archived project for good: the project's manager or an administrator
   of projects, checked by the operation; the module's account `clerk` freezes the project, and
   the kernel freezes its parties, steps, dependencies, folders and entries with it. It runs only on
   a person's own request (`humanOnly`): it cannot be undone.
3. The clerk holds `freeze` on the project, its state types and `NeedsRepair` (the kernel wants the
   right on every explicit type of the object before it looks for work still to do); no profile of
   people holds it. The
   hook `guardFreeze` refuses a freeze of a project by anyone but the clerk, of a part on its own,
   and of a role of the catalog.
4. `NeedsRepair` keeps `@noFreeze`: a project is not closed while it needs repair, and a closed
   project takes no `NeedsRepair`.
5. A project an earlier build left in its old form (deprecated `status`, manager or members, a
   removal begun) is not closed: frozen, it would keep that form for good.
6. A closed project refuses `reopenProject`, `resumeProject`, `fileItem` and `removeStep` with
   `projects.closed`, before anything is written; every other change the kernel refuses.
   `removeStep` checks in every call, with or without cursor, because placing and moving stay open
   at frozen objects: unchecked, it would move content out of the step's rooms before its deletion
   met `object.frozen`.
7. Access to a closed project ends only through the groups an administrator keeps. `repairAccess`
   and the upgrade hook create nothing there that gives access (no group, membership or assignment,
   except the block `archived`); they still end what is too much. Access ended by hand stays ended.

## Alternatives considered

- **Keep `@noFreeze`, archive only:** no final state; an administrator can always reopen.
- **Freeze when archiving:** archiving is undone by reopening; freezing is not.
- **Give the manager `freeze`:** the block of an archived project stops the manager anyway, a
  profile of people that freezes is a warning of the kernel's catalog check, and the manager could
  then freeze a single step or party.

## Consequences

- A closed project shows its parties, roles and attachments as they were when it was closed.
- On this kernel nothing a closed project or one of its parts points to at a data end can be
  deleted any more: the targets of the parties' `who`, the roles of the catalog at `Party.role`
  and `FolderAccess.accessRole` (a role a closed project uses is never deletable again),
  `stepLead`, the accounts at `heldBy`, `cancelledBy` and `archivedBy`, the items at `attachments`
  of the project and its steps, and the rooms of the project, its steps and its folders. That a
  closed project should not protect its targets needs the kernel. (From kernel 0.13.0-beta.1 on
  references held by frozen objects no longer protect their targets; only roles a party has stay,
  through `guardRole`: see [0024](0024-live-references-protect-and-no-clone-yet.md).)
- `fileItem` refuses, but a link at an item's own `concerns` to a closed project or step stays
  open: that end is a datum of the item. Made directly, it places nothing.
- `removeStep` at an archived project that is not closed stays open to an administrator of
  projects who takes no part in it; the block of the archive stops only those taking part.
- `repairAccess` ends memberships and assignments of a closed project that are too much and sets
  placements right, but creates no access there again (decision 7), and cannot rebuild the
  project's own links: a missing room cannot be rebuilt once it is closed. The upgrade hook leaves
  out what would change a frozen object, as the kernel does in lifecycle hooks.
- A type of another module attached to the project, which the clerk holds no `freeze` on, keeps the
  project from being closed.
- Copying a project (cloning) is not built yet; until then a closed project is read, not continued.
- Agents do not close projects.
- The unit tests run against a stand-in of the kernel; this decision counts as confirmed once the
  [runtime checks](../developer/runtime-checks.md) C105 to C108 have passed on a kernel.

**Update of 2026-12-24 (0.6.0).** [0023](0023-profile-rights-instead-of-human-only-operations.md)
replaces `humanOnly` (point 2) and the profile rule of point 3: `projects:manager` and
`projects:admin` hold `freeze` on the project and its state types, and `closeProject` asks the
caller for it; the clerk still freezes, and `guardFreeze` still refuses every other freeze of a
project, also by them. An agent holding a copy of `projects:admin` closes projects; the
consequence "Agents do not close projects" no longer holds.
