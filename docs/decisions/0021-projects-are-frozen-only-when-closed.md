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
3. The clerk holds `freeze` on the project and its state types; no profile of people holds it. The
   hook `guardFreeze` refuses a freeze of a project by anyone but the clerk, of a part on its own,
   and of a role of the catalog.
4. `NeedsRepair` keeps `@noFreeze`: a project is not closed while it needs repair, and a closed
   project takes no `NeedsRepair`.
5. A project an earlier build left in its old form (deprecated `status`, manager or members, a
   removal begun) is not closed: frozen, it would keep that form for good.
6. A closed project refuses `reopenProject`, `resumeProject` and `fileItem` with `projects.closed`;
   every other change the kernel refuses.

## Alternatives considered

- **Keep `@noFreeze`, archive only:** no final state; an administrator can always reopen.
- **Freeze when archiving:** archiving is undone by reopening; freezing is not.
- **Give the manager `freeze`:** the block of an archived project stops the manager anyway, a
  profile of people that freezes is a warning of the kernel's catalog check, and the manager could
  then freeze a single step or party.

## Consequences

- A closed project shows its parties, roles and attachments as they were when it was closed.
- On this kernel an account, group or item a closed project points to at a data end (a party's
  `who`, an `attachments` entry) cannot be deleted any more. That a closed project should not
  protect its targets needs the kernel.
- `repairAccess` rebuilds groups, memberships, assignments and placements of a closed project, but
  not its own links: a missing room cannot be rebuilt once it is closed. The upgrade hook leaves out
  what would change a frozen object, as the kernel does in lifecycle hooks.
- A type of another module attached to the project, which the clerk holds no `freeze` on, keeps the
  project from being closed.
- Copying a project (cloning) is not built yet; until then a closed project is read, not continued.
- Agents do not close projects.
- The unit tests run against a stand-in of the kernel; this decision counts as confirmed once the
  [runtime checks](../developer/runtime-checks.md) C105 to C108 have passed on a kernel.
