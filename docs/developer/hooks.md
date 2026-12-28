# Hooks and schedule rules

The module's hooks run inside the order that triggers them. The hook of phase `transaction`
(`checkPlan`) runs once per type at the end of the order, with every project, step or dependency the
order changed, checks the end state and may refuse the order as a whole; hooks of phase `before` may
refuse a change before it happens; hooks of phase `after` and filter hooks write derived values in
the same order. Transaction hooks need a kernel of the 0.13 line (see
[building.md](building.md#prerequisites)). They
run whatever started the order: an operation, the Gantt chart, a direct API call or a file written
through the file system.

Explicit transactions (`POST /v1/transactions`): the kernel refuses creating or moving rooms and
writing assignments and group memberships inside one (`tx.unsupported`, which aborts the
transaction). The access hooks write all three, so a write that changes access (a new project or
step, a party's `who`, a step's lead, a cloned project, moving a step) fails there; send such
writes outside an explicit transaction.

## Hook table

| Trigger | Phase | Operation | State |
|---|---|---|---|
| `projects:Step` created (or its type attached), updated, linked or unlinked, or one of its dependencies (a part) changed (`part`) | transaction | `checkPlan` | built |
| `projects:Dependency` created (or its type attached), updated, linked or unlinked | transaction | `checkPlan` | built |
| `projects:Project` created (or its type attached), a type attached to or detached from it, updated, linked or unlinked | transaction | `checkPlan` | built |
| `projects:Step` about to be linked to or unlinked from a project (`stepProject`) | before | `guardPlan` | built |
| `projects:Dependency` about to be updated, or one of its ends (`successor`, `predecessor`) about to be linked | before | `guardPlan` | built |
| an item linked at or unlinked from `attachments` of a project or step | after | `settleAttachments` | built |
| `projects:OnHold`, `projects:Cancelled`, `projects:Archived` or `projects:NeedsRepair` about to be attached or detached (their `create` and `delete` hooks) | before | `guardState` | built |
| `projects:Project`, `projects:Step`, `projects:Dependency`, `projects:Party`, `projects:ProjectFolder`, `projects:Folder`, `projects:Area`, `projects:AreaAccess` or `projects:RoleKind` about to be frozen (the object named, not the parts frozen with it) | before | `guardFreeze` | built |
| `projects:Project` created or updated, linked to or unlinked from `projectMembers` or `projectManager` | after | `settleAccess` | built |
| `projects:Party` linked to or unlinked from its project (`partyProject`), its role (`role`) or who fills it (`who`) | after | `settleAccess` | built |
| `projects:Project` created, linked or unlinked, or one of its parties (a part) changed (`part`) | transaction | `checkParties` | built |
| `projects:Party` about to be deleted | before | `guardDelete` | built |
| `projects:Party` about to be linked to or unlinked from a project (`partyProject`) | before | `guardParty` | built |
| `projects:Party` created, updated, linked, unlinked or deleted | transaction | `checkParties` | built |
| `projects:RoleKind` about to be updated or deleted | before | `guardRole` | built |
| `projects:Archived` attached to or detached from a project | after | `settleAccess` | built |
| `projects:OnHold` or `projects:Cancelled` attached to a project | after | `settleAccess` (links who attached it) | built (0.6.0) |
| `projects:Step` linked to or unlinked from `stepLead` or a project (`stepProject`) | after | `settleAccess` | built |
| `projects:Step`, `projects:Party` or `projects:Dependency` created as a clone (`clonedFrom`; other creates pass) | after | `settleAccess` (moves it from `projects` into the copy's project room; a step's rooms and group `lead`; a party's membership, a party named for an area deleted) | built (0.7.0) |
| `projects:Project` or `projects:Step` deleted | before | `guardDelete` | built |
| `projects:ProjectFolder` or `projects:Folder` created (a project folder also by the module when a project is created; a clone moved into the copy's project room) | after | `settleAccess` | built (0.8.0-alpha.1) |
| any `base:Folder` (the module's folder types included) about to be linked at `parent`; `projects:ProjectFolder` about to be linked or unlinked at `project`, unlinked at `parent`, updated or deleted; `projects:Folder` about to be unlinked at `parent`, updated, linked or unlinked at `defaultArea`, deleted or detached | before | `guardFolder` | built (0.8.0-alpha.1) |
| `projects:Area` about to be linked or unlinked at `areaProject` or deleted; `projects:AreaAccess` about to be linked at `accessArea` or deleted | before | `guardArea` | built |
| the module is activated in a tenant | lifecycle | `setupRoles` | built |
| the module is upgraded | lifecycle | `upgradeAccess` (puts the module's roles into the catalog first, then queues every project that is not closed with `NeedsRepair`) | built |
| every minute | schedule | `repairQueue` (converts and reconciles one queued project per run) | built |

`checkPlan` reads as the module's account (the kernel runs transaction hooks as the module's first
carrier), so the rules hold even where the caller cannot read every step concerned. It runs once
per order and type: a drag in the chart that moves ten steps is one order and one check, at the
end. Attaching one of the module's types to an object that existed already counts as creating it.
A transaction hook cannot ask the rights of the account that wrote: the rules about the writer's
rights run in `guardPlan` before each write, in the identity of the frame that writes. The
operations write in the caller's identity
([operations.md](operations.md#rights)), so these hooks see the caller for them as for a plain
order. Where an operation writes through the clerk (placing in `fileItem` and `moveStep`, taking a
state type off an archived project), the operation checks the caller itself first. The manager
rule reads the groups and assignments of each account the kernel names as a writer of the new
project (`by`); a new project for which the kernel names no account is refused.

The schedule rules of a dependency's successor run in the call on steps: the kernel gives the
successor `part` whenever a dependency of it is created, changed or linked to it, and the steps
at both ends of a new link `link`, so the call on dependencies checks only the dependency's own
rules (its room, two different steps, no second dependency between them, no cycle). Only for a
dependency type attached to an object that existed already does it check the successor itself
(0.7.1). Within one call, `checkPlan`, `checkParties`, `guardPlan` and `settleAccess` read each
object once and remember it until they write (every write forgets it all: it runs hooks that may
change anything); where they need one reference of an object, they read that end alone.

Besides the hooks, the kernel applies the module's placement rules as the module's account at the
end of every order:

| Rule | Type | Does |
|---|---|---|
| `stepInRoom` | `projects:Step` | places the step in its step room (`room`) as well; its fallback `projects` applies only when taking back the rule's placement would leave the step in no room |
| `folderInArea` | `projects:Folder` | places the folder in the room of its default area (`defaultArea.room`) as well, its sub-folders with it as parts; fallback `projects` as above |

The room of an archived project is hung below `projects/archive` by `settleAccess`, not by a rule: a
placement rule triggers only on an attribute or a data end of its own type, and `Archived` is a type
attached to the project ([below](#project-state)).

There is no placement rule for attached items: the kernel has none over the polymorphic end
`concerns`. Items come into a read room only through the module's own placement
([below](#attachments), [decision 0015](../decisions/0015-attachments-placed-only-by-the-module.md)).

## Schedule rules

An order that breaks one of these rules is refused with `projects.schedule_violated` (or
`projects.dependency_cycle`, `projects.dependency_exists`):

1. A step starts on or before the day it finishes (`rule: "order"`).
2. A milestone starts and finishes on the same day (`milestone`).
3. Progress lies between 0 and 100 (`progress`).
4. A dependency links two different steps of the same project (`project`).
5. A successor starts no earlier than the day after its predecessor finishes, plus the lag
   (`dependency`; `params.earliestStart` names the first allowed day).
6. Two steps are linked by at most one dependency, and dependencies form no cycle.

Rule 5 is not checked while one of the two steps is cancelled. The other rules still hold for such
a dependency.

Two rules are about who changes the plan (`guardPlan`, `projects.not_permitted` otherwise):

- Creating, updating or relinking a dependency needs write on the project of its successor. A
  step's lead writes the step, and with it the dependencies that are parts of it, but must not
  free the step from its predecessors by changing the lag.
- Linking an existing step to another project, or unlinking it, needs write on both projects; use
  `moveStep` ([operations.md](operations.md#movestep)). A step that has its rooms already never
  moves into or out of an archived project, also not for an administrator of projects, whom the
  block does not stop (0.6.0). A new step, without rooms, is still linked to an archived project by
  whoever writes it.

"Write on the project" is the right on `projects:Project` itself (`write@projects:Project`), not on
every type the project carries: nobody but the module's accounts writes the state types, so a plain
`write` would refuse the manager of every project on hold, cancelled or archived. In their place a
third rule (0.6.0): a cancelled project keeps its plan. No step is linked to or from it and none of
its dependencies changes (`projects.state_conflict`); the plan of a project on hold stays open (the
hold stops the work, not the planning). This is the module's assumption, to be confirmed. It covers
the links `guardPlan` sees; a step's own attributes (dates, status) follow the kernel's rights on
the step.

## Room rules

The rooms of projects and steps decide who reaches what lies in them, so `checkPlan` also
checks them at the end of every order, whoever writes and however (`projects.foreign_room`
otherwise):

- a project's `room` lies directly below `projects`, or directly below `projects/archive` exactly
  while the project is archived;
- a project's `attachedRoom` lies directly below `projects/attached`;
- a step's `room` lies directly below the room of its project, its `attachedRoom` directly below
  the read room of its project;
- each of these rooms is the room of this one project or step and of nothing else.

Placements are checked as well:

- a project lies of its own only in its project room;
- a step lies of its own only in its project's room (in its step room it lies through the rule
  `stepInRoom`);
- a new dependency lies of its own only in the project room of its successor's project.

The project's rooms are checked whenever the project is created, updated, linked or unlinked; the
step's rooms when the step is created, linked or unlinked, at any end. This is stricter than
before: a transaction hook names the kind of change, not the end, so a link at `stepLead` or
`attachments` checks the step's rooms as well, and a step whose rooms drifted out of place blocks
such a link until it is repaired (`repairAccess`). A dependency's room is checked when it is
created. Only the
module's account links these references; the checks stay beside the kernel's own protection as
rules of the module, so they also hold for callers who may write everything, such as a tenant
administrator. See [decision 0004](../decisions/0004-room-links-checked-by-the-module.md).

**Not seen by any hook:** a tenant administrator who moves a step room or read room elsewhere in
the room tree triggers no hook; the room is checked again at the next change of the step.

## Attachments

### `settleAttachments`

`settleAttachments` (phase `after`, as the module's account) places every item linked at
`attachments` in the read room of the project or step, a placement of the module's own (origin
`own` in the kernel's `placements`). On unlink it ends that placement, and only once that project's
or step's `attachments` no longer names the item; other placements of the item, such as the one
`fileItem` made in the project or step room, stay. A link at `concerns` alone places nothing in a
read room.

An own placement that is the item's last placement anywhere stays on unlink; the item is then
stranded in the read room and `repairAccess` counts it. The hook refuses items without a document
or task part (`projects.wrong_type`) and items with a part of the five readable types (document,
rendition, image, task, deadline) that the identity of the order cannot read
(`projects.not_permitted`). See
[decision 0010](../decisions/0010-attaching-shares-only-what-the-caller-reads.md).

It also refuses a link while the project or step has no read room yet (`projects.no_read_room`),
such as at a new step not yet linked to its project (hooks run after each operation, so linking
`stepProject` in an earlier operation of the same order is enough), or at a project or step whose
read room is missing (an administrator runs `repairAccess` for the project):
nothing would check that link later, and the reconciliation places what lies at `attachments`
trusting that every link passed the checks above. When a project or step is built, `settleAccess`
checks the items already linked at its `attachments` the same way, as the identity of the order,
before anything places them.

Items linked only at `concerns` are not shared for reading; to share one, link it at
`attachments` (or file it with `fileItem`, which does so for a frozen item).

## Project state

A project's state is a set of types attached to it, `projects:OnHold`, `projects:Cancelled` and
`projects:Archived`, over the progress of its steps, which is computed and stored nowhere
([decision 0017](../decisions/0017-project-state-is-attached-types-progress-is-computed.md)).
Nothing writes a step's progress or a project's status any more: the hooks `onStepDone` and
`settleProject` of earlier builds are gone.

**`guardState`** (phase `before`, on the `create` and `delete` hooks of the four types, which run when
a type is attached or detached) checks every change, also one made directly with an order, in the
identity of whoever writes it:

- a state type or `NeedsRepair` is attached only to an existing project, never given with a new
  object (`projects.state_on_create`, 409);
- `Cancelled` is never taken off, by nobody (`projects.cancel_final`, 409); work goes on in a copy;
- the state types are attached and taken off by the project's manager (a member of its group
  `manager`, also through groups) or an administrator of projects, `NeedsRepair` only by an
  administrator of projects (`projects.not_permitted`); whoever keeps the catalog of roles (the
  tenant administrator) also takes `NeedsRepair` off, but does not attach it;
- `NeedsRepair` attached by anyone but the module's account names every attribute
  (`repairReason`, and `attemptAt`, `failures`, `lastError`, `position`, `findingState`, `null`
  where unknown; `projects.needs_repair_incomplete`, 422): the kernel brings back the values of a
  type attached to the object before. The module's account passes, and so does
  the clerk: the two operations that take a state type off an archived project as the clerk
  (`reopenProject`, `resumeProject`) check their caller first, and nothing else attaches or takes
  off a state type as the clerk;
- `OnHold` is not attached to a cancelled or archived project, `Cancelled` not to an archived one
  nor to one on hold (`projects.state_conflict`, 409); `cancelProject` takes `OnHold` off first.

The kernel decides first: attaching needs `create` on the type, taking off `delete`. While a project
is archived the block stops its manager's own writes, so taking a state type off then goes through
the operations ([operations.md](operations.md#project-state)).

After a state type is attached, `settleAccess` links who attached it (`heldBy`, `cancelledBy`,
`archivedBy`) to the account that wrote the attach, as the module's account; the caller does not
link it. Attaches by the module's accounts name nobody (0.6.0).

A project of an earlier build may still hold its state in the deprecated attribute `status`. Until it
is converted, `on_hold`, `cancelled` and `archived` there count as the state type of that name,
next to the types the project carries; the hooks and the operations read both, the type first.
`guardState` also runs before every create and update of a project and guards that value: only
the module's account writes a value (`projects.status_deprecated`, 409, for anyone else, the manager
included), `cancelled` is never cleared (`projects.cancel_final`) except by the module's account
once `Cancelled` is attached (converting a project), and `archived` or `on_hold` is cleared only by
the project's manager, an administrator of projects or the clerk in `reopenProject` and
`resumeProject`. Writing the value stored again passes, so a
client may send a project back as it read it.

**`guardFreeze`** (phase `before`, on `freeze`; the kernel runs it only for a writer who may freeze
the object, and for the object named, not for the parts frozen with it): a project is frozen only
by the clerk, in `closeProject` (`projects.use_operation`, 409, for anyone else, the project's
manager, an administrator of projects or of the tenant and the module's account `system` included,
who hold `freeze`); a party, step, dependency, area or entry only with its project
(`projects.freeze_with_project`, 409); a role of the catalog never (`projects.role_frozen`, 409).
A closed project's state is `closed`.

`progress()` (`none`, `planned`, `active`, `done`) and `state()` are computed by the data source
`projectState` ([operations.md](operations.md#projectstate)), which asks the named filters
`withSteps`, `withStartedSteps` and `withOpenSteps` for the one project (one query of one object
each), so that the cost does not grow with the number of steps. Only for a project whose ID is no
UUID does it read the steps; a step without a status then counts as open. The Gantt chart shows a
done step as complete whatever its stored progress.

## Access

**`settleAccess`** (phase `after`, as the module's account) writes, for each change, what that
change needs and leaves alone what exists already. One exception: a link at `projectManager` or
`stepLead` also ends the memberships of whoever that end no longer names, in case the kernel
replaces the single target without an unlink:

- **A project is created:** it must be created directly in `projects` (`projects.foreign_room`
  otherwise). The hook creates its project room and read room, the groups `members`, `manager` and
  `participants` in the project room (`members` and `manager` become members of `participants`),
  the memberships of what is linked at `projectMembers` and `projectManager`, and the assignments
  of `member`, `manager` and `planReader` at the project room and of `attachedReader` at the read
  room. Then it moves the project into its project room.
- **A step is linked to its first project:** if the step already names a lead, the caller's right
  to appoint the lead is checked first. Then the hook creates its step room and read room, the
  group `lead` in the step room, the memberships of what is linked at `stepLead`, the assignments
  of `lead` at the step room and of `attachedReader` at the step's read room, and makes `lead` a
  member of the project's `participants`.
- **A project created by a person:** when it names no manager yet, the creator becomes its manager
  as a party in the role `projects:manager` marked `byDefault` ([Parties](#parties)).
- **A link or unlink at a party's `partyProject`, `role` or `who`:** see [Parties](#parties).
- **A link or unlink at the deprecated `projectMembers` or `projectManager`:** first the caller's
  right to appoint is checked ([below](#who-may-appoint)). Then the group `members` or `manager`
  is brought in step with the member or manager role ([Parties](#parties)); a link at
  `projectManager` replaces a default manager party.
- **A link or unlink at `stepLead`:** first the caller's right to appoint is checked. Then one
  membership in the step's `lead` is made or ended; a link also ends the membership of anyone the
  end no longer names, in case the kernel replaces the single target without an unlink.
- **A step is linked to a later project or unlinked from one:** its group `lead` joins or leaves
  that project's `participants`. On the link, the step's own placements in other project rooms
  end, and its step room and read room hang below the new project's rooms with everything in them
  (this is how `moveStep` moves it, 0.6.0).
- **A project is updated, or `Archived` is attached to it or taken off:** the block `archived` at
  the project room for `participants` and the place of the project room follow whether the project
  is archived: while it is, the block is assigned and the project room hangs directly below
  `projects/archive`; otherwise the block is ended and the room hangs directly below `projects`. A
  project room that hangs anywhere else (moved by hand) is left to `repairAccess`. A project out of
  the archive loses a `removal` an earlier build left.

Each assignment is created in an order of its own, with its link to the holder, as the kernel
requires.

The groups are found by name, `projects:<project or step id>:<role>`, because the kernel keeps
group names unique in a tenant
([decision 0012](../decisions/0012-group-names-carry-the-project-or-step-id.md)). Only a group of
that name in the owner's own room counts: the project room for the project's groups, the step room
for `lead`. A group of the same name elsewhere is ignored; but because names are unique, it stops
the module from creating its own group, and the order is refused. The hook reads no overall
state. Drift does not heal by itself; an administrator finds and repairs it with `repairAccess`
([operations.md](operations.md#repairaccess)), which also reports such decoys.

**A step needs its project's `participants`:** when a step is linked to its first project, or moved
to another one (`moveStep`), and that project has no group `participants` (deleted by hand, or
blocked by a decoy of the same name), the hook refuses the order with `projects.group_missing`
(409) instead of leaving the step's lead without the plan. An administrator runs `repairAccess` for
the project first; if it reports a decoy, the tenant administrator removes or renames the decoy
before that, since the module cannot.

### Parties

Who takes part in a project are its parties (`projects:Party`, [types.md](types.md#parties-and-roles)).
Each role with access has one group in the project room, whose members are exactly who fills the
role in the project: the `who` of its filled parties and, for the manager and member roles, what
the deprecated `projectManager` and `projectMembers` still name.

| Role | Group | Profiles at the project room | At "General" | At the read room |
|---|---|---|---|---|
| `projects:manager` | `manager` | `manager` | (from the project room) | `attachedReader` |
| `projects:member`, any role with access `read` | `members`, `role-<role id>` | `member` | (from the project room) | `attachedReader` |
| `projects:contributor`, any role with access `write` | `contributors`, `role-<role id>` | `member` | `contributor` | `attachedReader` |

Content is written in "General", not in the project room: a contributor reads the project room
and writes in "General". A group of an earlier build that held `contributor` at the project room
gets `member` there instead the next time its role is settled.

Each of these groups is a member of `participants`, so the block of an archived project reaches
it. A person in two roles is in both groups: the rights add up, the widest access wins. A role
without access has no group, unless an area entry opens an area to it; then its group holds
assignments at area rooms only and is no member of `participants`. An unfilled party (`who`
empty) gives nobody access. Parties named for an area (`area`) are not counted here: they have
groups of their own ([below](#areas)).

**`settleAccess` on a party** (a link or unlink at `partyProject`, `role` or `who`):

1. Once the party has a project and a role with access and names someone, the caller's right to
   appoint is checked ([below](#who-may-appoint)): naming someone in a role with access grants
   rights through the module's account. An unfilled party, or one in a role without access, needs
   no such right. A party names one `who`: a link at `who` while it names someone already replaces
   that one. The check runs first, in the caller's identity; then the module's account unlinks the
   earlier `who` (0.6.0).
2. A manager party that is not a default party replaces the project's default manager party: the
   hook unlinks its `who` and deletes it.
3. The group of the party's role in its project is brought in step: missing memberships are made,
   those of anyone the role no longer names end, and the group holds the profile of its role
   (another of `manager`, `member`, `contributor` at the project room ends). On an unlink at
   `partyProject` or `role`, the group of the project or role named before is brought in step as
   well. A link at `role` may replace the old role without an unlink of its own, so after it every
   role group of the project is brought in step: the groups of the manager and member roles, of
   every party's role, and every role group that is a member of `participants`. The group of a
   role other than manager and member is created when someone first fills the role in the
   project, with its assignments and its membership in `participants`.

**`guardParty`** (phase `before`, a link or unlink at `partyProject`) keeps a filled party of a role
with access in its project: unlinking it from its project or linking it to another one is refused
(`projects.party_filled`, 409). Unlink `who` first, in the same order; then the party moves and
takes no access along. Linking a new party to its first project is free.

**The creator becomes the manager.** A project created by a person (not by the module's own
account) that names no manager yet gets a manager party for its creator, marked `byDefault`, in the
same order. A manager party added to the project later, or a manager linked at the deprecated
`projectManager`, replaces it; `createProject` relies on this when it names another manager. A
hook cannot see the rest of the order, so the default party is made at once and removed again,
rather than made only where the order names no one else. A transaction hook sees the whole order,
but it only reads (`module.read_only`), so it cannot add the party.

**`checkParties`** (phase `transaction`, as the module's account) runs on `projects:Project` and on
`projects:Party` (create, update, link, unlink, delete), so a project is checked even where a link
at a party's `who` or `role` does not reach it as `part`. It checks every project the order
created, linked or changed a party of, on the end state, and only reads: where the catalog lacks
the manager role, only the deprecated `projectManager` counts, and it must name exactly one.

- exactly one manager, filled: one party in `projects:manager` (counting `projectManager` as one
  where no party names the same), and it names someone (`projects.manager_count`, 409);
- at most one party of a role with cardinality `one` (`projects.role_cardinality`, 409);
- at least `minimum` filled parties of every role with a minimum, in every project
  (`projects.role_minimum`, 409);
- an account or a group at every filled party of a role with access
  (`projects.party_needs_account`, 422); called for changed parties, it asks this of those
  parties only (the others were checked when they changed).

A project created, or an area changed, is checked in full, which reads every party of the project
once. A change of parties (the parties themselves, or the project as their whole, `part`, or
linked or unlinked: the kernel notes both ends of a link, so a party linked to the project links
the project too) is checked for what it touches: the changed parties, and every party of the project in
the manager role, in a role with a minimum and in a role of cardinality one among the changed. These
are found through the IDs both sides name (the project's `parties` and the role's `roleParties`),
so neither the project's other parties nor the role's parties in other projects are read. A
deleted party can break only the manager or a minimum rule, which this covers. The deprecated
ends `projectManager` and `projectMembers` count toward the manager role, which is always
checked, and the member role, whose rules no one changes. So an order of the conversion (three
parties created, the deprecated end unlinked) costs the check the same some 40 reads in a project
with 160 parties as in one with four.

The manager hands the project over with `handOverProject`
([operations.md](operations.md#overview)), or by the same plain order: link the next manager at
`who` of the manager party. The link is checked while the caller still manages the project, and
then the module's account unlinks the earlier `who`, which ends the caller's membership of
`manager` (0.6.0). Unlinking oneself first does not work: it ends that membership, and with it the
right to name the next one, at once. An administrator may also change the manager by any plain
order (unlink `who` of the old party, delete it, add a new one, or relink `who`). The state between,
without a manager, does not count. On an archived project the block stops the manager; an
administrator of projects hands it over.

Wherever the module deletes a step, dependency, area or party, in an operation or in a hook
(the default party of the manager, replaced), it takes a task attached to it off first, in the
same order ([operations.md](operations.md#rights)): `tasks` 0.8 marks an open task with
`tasks:Open`, on which the module's accounts hold no `delete`.

**`guardDelete` on a party** refuses deleting a party that still names someone in a role with access
(`projects.party_filled`, 409): unlink `who` first, in the same order. Unlinking ends the
membership at once; a delete runs no unlink hook the module could rely on.

**`guardRole`** (phase `before`) keeps the access of a role once a party has it
(`projects.role_in_use`, 409): a different access would change the rights in every project at
once; add a new role and move the parties to it instead. A role that parties have is not deleted
either (`projects.role_in_use`). The module's own roles keep their key,
access, cardinality and minimum and are not deleted, except by the module's account
(`projects.module_role`, 409); their label may change.

**`setupRoles`** (lifecycle `activate`) and `upgradeAccess` put the module's roles into the catalog
by key, once; a role that exists stays as it is. The module also creates them when it needs one
that is missing.

### Areas

Areas (`projects:Area`, [types.md](types.md#areas)) have rooms of their own below
`projects/folders`. At every area room of a project the module assigns, from the project's
parties, the area entries and the area parties (every role group lying in the area room is
brought in step, so one a party left ends empty):

| Holder | Profile at the area room |
|---|---|
| the project's group `manager` | `manager`, in every area |
| the group of every other role of the project | `member` where the role's access there is `read`, `contributor` where it is `write`, nothing for `none`. The access there is the area's entry for the role, else the role's own access |
| a group per area and role, `projects:<area id>:role-<role id>` in the area room, whose members are the parties named for that area in that role | the same, in that area only |
| every holder above, while the project is archived | `archived` as well: the block reaches every area room |

Only plus rights are given, never a block other than `archived`: a person in two roles has the
wider access. A party named for an area joins no group of the project, so someone named only
there sees the area, not the project. Areas do not nest: an entry or a party counts in its own
area only. Room kinds and seats of the kernel are to replace these groups and assignments in a
later step.

**`settleAccess` on areas**, after a link or unlink at `areaProject` of an
area, at `accessArea` or `accessRole` of an entry, an update of an entry, and a link or unlink
at `area` of a party: an area linked to its first project gets its room below
`projects/folders` and is placed there; then the role groups of the project are brought in step
(a role an entry opens gets its group) and every area room's assignments are made or ended as
the table above says. An entry, and naming someone for an area, needs the right to appoint
([below](#who-may-appoint)). Archiving and reopening bring the area rooms in step as well.

**`guardArea`** (phase `before`) keeps an area in its project and an entry at its area
(`projects.area_moves`, 409), refuses every plain delete of an area by anyone but the module's
account, also of one without its room (`projects.use_operation`, 409: use `removeArea`; the
manager and administrators hold `delete` on areas only for the operation's check), and a delete of an entry still linked to its
area (`projects.entry_linked`, 409: unlink `accessArea` first, in the same order, so that the
change reaches the rooms; a delete runs no unlink hook). The module's account passes the last two.

**`checkParties`** runs on areas and entries as well, and checks per project: every area party
names an area of the same project (`projects.area_foreign`, 409), no area party is in the manager role
(`projects.area_manager`, 409), and a filled area party where its role has access in the area
names an account or a group (`projects.party_needs_account`); a filled party of a role without
access in the project that an entry opens an area to needs an account or group as well. Area
parties count for no cardinality or minimum.

### Folders

The project folder (`projects:ProjectFolder`) and its folders (`projects:Folder`,
[types.md](types.md#folders)) are the kernel's folders; they carry no access of their own.

**`settleAccess` on folders**: creating a project (not a copy) creates its project folder in the
project room, named after the project, and links it at `project`, as the module's account. A
folder created as a clone (`clonedFrom`) lies afterwards only in the copy's project room.

**`guardFolder`** (phase `before`; the module's account passes). Only its hook on linking
`base:Folder.parent` runs for every folder of the tenant, so that no other folder hangs in a
project; for a new parent that is none of the module's folders it passes after one read. Every
other hook is on the module's own folder types, so a held module (`module.upgrade_pending`) stops
no other module's folders beyond hanging one below another.

- on a folder of another type, a plain `base:Folder` included: a link at `parent` to one of the
  module's folders, in a project or not yet, is refused (`projects.folder_plain`, 409). The
  kernel checks that the parent is writable, not frozen and no cycle arises, besides its own rules
  for folders (one whole only, no coincident structure), not this; this rule keeps every folder of a project a `projects:Folder`, which is
  what lets the profiles' rights on that type reach every level (the kernel carries a right on a
  folder type one level down only). The kernel's route for sub-folders creates a
  `projects:Folder` below a `projects:Folder` by default, at any depth, and it passes; below the
  project folder its default would be a project folder, so the caller names
  `"type": "projects:Folder"`;
- on a project folder: a link or unlink at `project`, a link at `parent` and a delete are refused
  (`projects.folder_fixed`, 409); an update (its name) needs the project's manager or `write` on
  projects of an administrator (`projects.not_permitted`);
- on a folder: a link at `parent` to a folder outside the project folder of its project, and every
  unlink at `parent`, are refused (`projects.folder_moves`, 409); hanging a new folder in, a move
  within the project and an update need the project's manager or an administrator of projects
  (`projects.not_permitted`); a folder hung in lies of its own only in rooms its new parent lies
  in, of any origin (`projects.folder_room`, 409): the project room, or an area's room the parent
  lies in through a default area. Below the first level a folder lies in its rooms only through
  its whole, so the kernel's route for sub-folders creates the new one in one of the parent's
  rooms, which may be an area's room, and ends that own placement once it is linked. The kernel
  does so only for a folder created in the order that links it: an existing folder hung in later
  keeps its own placements, an area's room its parent lies in included. It then lies there of its
  own after the parent's default area is unlinked or after a move within the project, and that
  area's roles reach it and its sub-folders there; the module does not end that placement at the
  hang-in. `removeArea` does: such a folder is no content of the area (see
  [operations.md](operations.md)), unless its parent lies outside the project. A folder hung in
  has only `projects:Folder`s below it (`projects.folder_plain`) and at most 200 sub-folders at
  all levels (`projects.too_many_folders`, 409), also one that got its type after its
  sub-folders; a link at `defaultArea` names an area of the same project (`projects.area_foreign`), and a link or unlink
  at `defaultArea` needs the manager or an administrator as well; detaching the type
  `projects:Folder` is refused (`projects.folder_type_fixed`, 409), a delete passes.

A folder is deleted directly or with `removeFolder`; its sub-folders go with it as parts, the
items it files stay. The placement rule `folderInArea` puts a folder with a default area in that
area's room, and its sub-folders with it.

### Who may appoint

A link or unlink at `projectMembers` or `projectManager`, and naming someone in a party of a role
with access, grants or takes rights through the module's account, so write on the project is not
enough. It is allowed for:

- a member of the project's group `manager` (also through groups);
- a holder of `projects:admin` at the project;
- the module's account itself.

At `stepLead` the members of the project's group `members` may also appoint. Where the project has
`leadMayHandOver` set to `true`, the step's current lead (a member of the step's group `lead`, also
through groups) may also change that step's `stepLead`, to hand the step over; once it has left the
group, it no longer may. The kernel does not replace the single target of `stepLead` on a link, so
the old lead must be unlinked in the same order. A hand-over by the lead works in one order, in one
sequence only:

- **link the new lead, then unlink oneself.** The kernel counts the cardinality of `stepLead` only
  at the end of the order, so both may be named in between; the lead is still in `lead` for both
  operations.

The other sequence is refused: unlinking oneself first ends the lead's membership in `lead` at once
(hooks run right after each operation), so the link that follows is no longer the lead's and fails
with `projects.not_permitted`. The manager, the members and the administrators of projects may
change `stepLead` in either sequence.

For `leadMayHandOver`, a missing value counts as `false`; `createProject` takes it as a parameter. It applies only to a step
that has its group `lead`: when a step is first linked to its project, the lead it names is checked
as before.
While the project has
an empty group `manager`, or is not built yet (no project room), anyone who may write the project
may link at these ends. A built project whose group `manager` is missing (moved or deleted by
hand) refuses instead. This
covers the order that creates a project; the manager rule then checks the creator at the end of
the order. It also means that a project left without a manager can be claimed by anyone who writes
it: when the last manager leaves, an administrator should name a new one.

Otherwise the order is refused with `projects.not_permitted` (404), `params.art: "appoint"` and
`params.end` naming the end. The check runs in the identity of the order, right after the
operation, and sees the groups as the earlier operations of the order left them.

`projects:admin` counts only as an assignment without a mask at the project's room or a room above
it. A masked copy, such as an agent's read-only copy of a person's assignments, does not count.
This holds for every check of the module that names `projects:admin`.

### The manager rule

In `checkPlan`, when a project is created: every account that wrote it in the order (`by` of the
transaction hook), other than the module's own account, must be the project's manager (named by
the manager party or at `projectManager`), belong to a group named there (also through groups), or
hold `projects:admin` at the project;
otherwise `projects.not_permitted`. The check reads the groups, memberships and assignments as
they stand within the order, because rights count from the start of an order. It looks through at
most 500 groups of the caller (`projects.too_many_groups` beyond that).

### Deletes and the upgrade

**Copies (`clone`, 0.7.0).** The kernel creates every object of a clone in the rooms of the
operation (`projects` for `cloneProject`), fixed before any hook runs; it clones the whole before
its parts and runs, per object, its `before` hooks, its `create` and its `after` hooks, with the
flat parameter `clonedFrom`; links and content taken over run no link hooks. So `settleAccess` on
the create of a project builds the copy's three rooms and its groups as for a new project and
moves it into its project room, but gives the one who copies no default manager party (the cloned
parties come next). A cloned step, party or dependency moves into the copy's project room (a
dependency into the project room of its successor, the step it is a part of) and ends its
placement in `projects`: the copy already exists when a part's hook runs. A step then gets its
rooms and group `lead` with its lead, as for a step linked to its first project; a party gives
`who` the membership of its role, as linking `who` does. A party named for an area is emptied and
deleted: areas are not cloned, so it would name the source's area. The link of a dependency to
the predecessor's copy comes with that step, and `checkPlan` judges it on the end state.

**`guardDelete`** (phase `before`) refuses deleting a project, for everyone, an administrator of
projects and the module's own account included, with `projects.not_deletable` (409): projects are
archived, not deleted. Documents, mails and tasks in a project are deleted on their own. This
holds also when the right to delete comes through a type the project carries (the manager holds
`delete` on `OnHold` and `Archived`, administrators of projects on `NeedsRepair`): a plain delete of
the object deletes it whole, and `guardState` lets such a delete pass to `guardDelete`: the kernel
runs the `delete` hooks of every type an object carries, and of their supertypes, whichever type
gave the right (a detach runs only the hooks of the detached type; parts deleted along with a
whole run none of their own). It refuses
every plain delete of a step by anyone but the module's account with `projects.use_operation`
(409), naming `removeStep`, also of a step without its group `lead` (the manager and
administrators hold `delete` on steps only for the operation's check); the module's account too
while the group exists: `removeStep` deletes that group first. It refuses deleting a filled
party of a role with access ([Parties](#parties)).

**`upgradeAccess`** (lifecycle `upgrade`, as the module's account) only queues the work when a new
version of the module comes into a tenant
([decision 0022](../decisions/0022-the-repair-runs-as-a-schedule-in-the-module.md)): it puts the
module's roles into the catalog, then attaches `projects:NeedsRepair` to every project that is not
closed, by ID, with `repairReason` `upgrade`, or `upgrade from before 0.5.0` when `from` of the
lifecycle event is older than 0.5.0. Before each write it asks `may` (`create@projects:NeedsRepair`,
or `write@` for a project put back into the queue): a refused order would take back the whole
upgrade and the kernel would hold the module (`module.upgrade_pending`), so a project the module's
account does not reach, its room hung outside `projects`, is left out and listed in `failedItems`
with `projects.out_of_reach`. The module's roles it creates only where `may` allows it; the answer
`roles` (`{created, missing, outside}`) names the keys still missing and those whose role lies
outside `projects/roles`. `may` answers for rights only: an order refused for another reason (a
lock held, a hook of another module) still takes the upgrade back. So does an end state the
kernel's integrity check refuses: attaching `NeedsRepair` changes the project's types, and the
kernel then counts every end of the project with a minimum. A reference a later build adds is
therefore never required (`!`): projects of 0.5.0 have no `generalRoom`, and a required one would
refuse every project of the stock and hold the module. The module's rooms beyond the project room
(`attachedRoom`, `generalRoom`) are optional; the repair makes them. A project that carries `NeedsRepair` already keeps it; one the
queue gave up on (`failures` at the limit, or a `findingState`) goes back into the queue, its
`failures`, `findingState` and `attemptAt` cleared and counted in `requeued`, since the new version
may mend the cause.
It works in sections, as the kernel provides for lifecycle hooks: at most `BUDGET` (50) attachments
or 200 projects looked at per section, answering `{"more": true, "state": {after, projects, queued,
alreadyQueued, requeued, closed, closedUnconverted, closedUnconvertedCount, failed, failedItems}}`; the last section answers the
same counts without `more`. A closed project is frozen and takes no type: it is left out before
anything is written and counted in `closed`; one still in the form of an earlier build (deprecated
`status`, a removal begun, `projectManager` or `projectMembers`) is listed in `closedUnconverted`
(at most 50) and counted in `closedUnconvertedCount`. A project it cannot read is listed in `failedItems` (`{project, errorId}`) and left
out. A run that starts over ends in the same state.

**`repairQueue`** (schedule, `FREQ=MINUTELY`, as the module's account `projects:system`) does the
work, one project per run, in one order. It takes, by ID, first a project with an attempt marked
(filter `repairInProgress`), so that its mark does not grow old while another project is worked
on; then a project whose finding is still to be written (`repairFindings`); then the queue
(`repairQueue`: `NeedsRepair` attached, fewer than 5 `failures`). A refused order takes back
everything a run wrote (the kernel aborts the whole order at its end, also when the code goes
on), so an attempt takes two runs. The kernel counts a run that ends in an error (also one whose
code answered success after a refused order) as a failure of the schedule's generator, and lets
the generator rest after three in a row (`state: resting`, until an administrator resumes it):
then the queue stops for every project. Only `lock.held`, `lock.expired`, `version.changed`,
`order.retry` and `tenant.busy` pass uncounted. So no run may fail for one project again and
again: a run takes the first project of the queue whose `NeedsRepair` the module's account may
write and delete (`may`), and passes over the others (at most 50 looked at per run), listing them
in `outOfReach` with `projects.out_of_reach`. Nothing can be counted at such a project, since
counting writes to it as well; it waits until its room hangs below `projects` again. A run refused
for another reason (a hook of another module, a lock) is followed by one that counts it (step 3),
so the failed runs never come three in a row.

1. A run that finds no `attemptAt` writes it (`phase: marked`). The attempt belongs to the
   minute after the mark, counted in whole minutes of the schedule (`ATTEMPT_MINUTE_SECS`): a run
   in the mark's own minute does nothing (`phase: waiting`), however late in that minute the mark
   was written.
2. A run in the minute after the mark does the work: the conversion (below) and the full
   reconciliation of `repairAccess` ([operations.md](operations.md#repairaccess)), with the room
   "General" and moving what lies of its own in the project room and is not of the plan into it,
   from `position`, within the budget. The project's core (rooms, its own placement, groups,
   their assignments and the two groups in `participants`) reads a bounded amount and has no
   position of its own; as long as the call wrote nothing, neither budget nor time stops it, so
   that every call gets past it. The memberships of `members` and `manager` follow in pages of
   10 with positions of their own: first whom the parties and the deprecated ends name gets a
   membership (`f:`), then each membership is kept only if a party of the role or the deprecated
   end still names its member, and a second one of the same member ends (`g:`); one the module's
   account cannot read stays. A party naming something that is no account or group gets no
   membership; `checkParties` refuses it in a role with access. A membership is
   found through the IDs both sides name (the group's `memberships` and the member's
   `groupMemberships`), and a party naming an account through the project's `parties` and the
   account's `partyIn`, so neither a large project nor an account in many projects is read
   object by object. Done, it takes `NeedsRepair` off and the point `repair` out
   of the finding (`phase: done`). Cut short by the budget, it writes the position to `position`
   (`core` while the conversion or the core is not done: both find from what exists where they
   stand),
   clears `failures` and `lastError` and marks the next attempt in `attemptAt` (`phase: section`),
   so that the run of the next minute goes on from there. After a failure (`failures` above 0) it
   works in smaller pieces, one party per unit and a fifth of the budget, so that a project slow
   for its size is not given up.

   The kernel gives module code 10 s per call, the reads and the hooks of its writes included,
   the same for a schedule run and an operation; past that it ends the call with `module.timeout`,
   which takes the run back and counts toward the generator's rest. So a work run has a budget of
   its own (`QUEUE_BUDGET`, 200 writes; `repairAccess` keeps `BUDGET`, 50) and, once it wrote,
   starts no further unit after 3 s (`TIME_LIMIT`, counted from the start of the run), whatever
   is left of the budget; a call that wrote nothing yet, or one that only counts, starts none
   after 4 s (`HARD_LIMIT`; counting, after 3 s): units that only read move the position on, so
   the next call goes on after them. A read is a tenth of a write in the budget but takes the
   kernel 12 to 15 ms on a test server, so a call also starts no unit after 250 reads
   (`READ_MAX`, some 3 to 4 s), with what the hooks read for each party a conversion creates
   counted as 40. A call aims at 5 s at most, half the kernel's limit. The limits are asked at
   the start of a unit: a unit that reserved its writes (a room and the placements it relies on)
   always runs to its end. A page of memberships is the exception: it is also cut between two
   memberships once the call is past a limit, and goes on from there, so it never runs on for
   long; the stand-in counts at most 250 reads per call for a project with 160 members, counting
   or writing. A party's hooks settle
   only the account or group it names, through the IDs both sides name, and the conversion asks
   the same way whether a party names an account already; so a party costs the same (some 40
   reads with its hooks) in a project with 160 members as in one with three, and in a project
   whose account takes part in 300 others as in its first. Whether the writer manages the project
   or administers projects is read from the manager group's and the `projects:admin`
   assignments' side, not from the writer's groups: the writer is the holder itself, or a
   member of it, directly (two reads of IDs) or through groups among its members at any depth
   (up to 500 groups, as before). A holder that is no group (a person's account) has no members;
   a miss reads the memberships of the groups passed through and their members, so its cost
   follows the size of those groups, not the number of projects the writer takes part in. Such a project of 0.5.0 converts in some
   forty runs, one each minute (three parties per unit). A known risk remains: in a project with areas, every change of a
   party still settles the area rooms, which reads all parties of the project; a large project
   with areas costs more per party.
3. A run two or more minutes after the mark counts the attempt as failed, since its run did not
   finish (`failures` + 1, `lastError` names the mark; the error itself is in the kernel's record
   of the run), and marks the next attempt (`phase: failed`). So each work run that was taken back
   is followed by one that ends well, and the kernel never sees three failed runs in a row from
   the module's own causes. A work run that left out the project or a
   step (`projects.out_of_reach`, a step that breaks a schedule rule) or failed with an error of
   the module or of a read counts the same way, with that error in `lastError`, but marks no new
   attempt: that run ended well, so the next run, in the same minute or later, starts the next
   attempt with a mark (`phase: marked`). Counting writes only `NeedsRepair`, in an order of its
   own.
4. At 5 failures in a row (`FAILURE_LIMIT`) the run clears `attemptAt` and sets `findingState`
   `pending` (`phase: given_up`); nothing else, so the count stands even if the finding cannot be
   written. The finding follows in two runs of its own: one marks, the next puts the point `repair`
   into the finding and sets `findingState` `raised` (`phase: finding`). A finding mark older than
   the window, or a task part of someone else on the project, sets `findingState` `failed` and
   adds why to `lastError` (`phase: finding_failed`). The project keeps `NeedsRepair` and leaves
   the queue until an administrator of projects runs `retryRepair` or a complete `repairAccess`.

The answer is `{project, phase}` (with `position`, `failures`, `lastError` where they apply), or
`{project: null, outOfReach}` when nothing it reaches waits. A call by an account that may not create rooms in
`projects`, as the module's account may, is refused with `projects.not_permitted` before
anything is written: a request of a person runs nothing here. (A tenant administrator holds that
right through `base:admin`; such a call acts in that administrator's identity, and every write is
checked as usual.)

`checkPlan` leaves out the rooms of a project (`check_project_rooms`) only for a project under
repair that the module's account alone changed: `NeedsRepair` attached or taken off in the order,
or carried by the project. The repair writes to projects whose rooms drifted, and must not fail on
what it is there to set right. Every other write is checked, also the module account's in
`removeStep`, `removeArea` or a hook, and a new project always.

The conversion of a project of an earlier build runs first, at the start of every repair (queue
and `repairAccess`), each step a unit that first looks whether it is done: (1) a removal begun:
`removal` cleared, `Archived` attached, the point `removal` in the finding, the removal not
continued; (2) the deprecated `status`: the state type of `on_hold`, `cancelled` or `archived`
attached (`OnHold` taken off for `Cancelled`; `OnHold` not attached beside `Cancelled` or
`Archived`; a type the project carries already stays), then `status` cleared; (3)
`projectManager` and (4) `projectMembers`: a party per account in the role `projects:manager`
or `projects:member` where none names it, then the link ended, at most 3 parties per unit. The
hooks of the new version treat both forms alike meanwhile. A closed project is not converted.
Counting mode (`count: true`) leaves the conversion out.

**Findings.** What the repair cannot settle goes to people as a finding: the project's part
`tasks:Task` with the role `projects:admin`, status `open`, origin `projects`, the subject
"Project needs an administrator of projects" and one line per point in its description
(`- [<key>] <text>`). A project carries at most one; a further point is a further line. The module
takes its points out when they are settled and the part off when none is left. It counts a task
part as its finding only by origin, role and subject: that tells it from a task part someone
attached for another purpose, but does not guard against someone writing the same values on
purpose. A project that carries a task part of someone else gets no finding: the point goes to
`NeedsRepair.lastError` instead (for a removal only while the project carries `NeedsRepair`). A
frozen project takes no part, so a closed project gets no finding (see `closedUnconverted`).

In 0.4.0 the members of a project read the documents and tasks whose `concerns` named the project
or one of its steps (conditions of the profiles). So that they keep reading them, the repair of a
project queued by the upgrade from a version before 0.5.0 links each such item, once, at
`attachments` of that project or step and places it in its read room, a placement of the module's
own; `created` counts these links. `repairAccess` does the same for such a project (it reads
`repairReason`). After the upgrade a link at `concerns` alone shares nothing
([decision 0015](../decisions/0015-attachments-placed-only-by-the-module.md)). Other repairs never
link items this way.

While the module syncs, the whole tenant answers `503 tenant.syncing`, not only the module's
routes. Since 0.6.0 the hook only queues, one write per project, so that window stays short; the
conversion and the reconciliation run in the schedule while the tenant works. A section, and a
run of the schedule, has the kernel's limits (10 s, see
[operations.md](operations.md#sections-and-the-write-budget)); the budget is the module's own.
