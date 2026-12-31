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
| `projects:Dependency` about to be updated, or one of its ends (`successor`, `predecessor`) about to be linked or unlinked | before | `guardPlan` | built (unlink: 0.8.0-alpha.3) |
| `projects:Project` about to be linked or unlinked at `room`, `attachedRoom` or `generalRoom`; `projects:Step` at `room` or `attachedRoom`; `projects:Area` at `room` | before | `guardEnds` | built (0.8.0-alpha.3) |
| `projects:Party`, `projects:Step`, `projects:Dependency`, `projects:Folder`, `projects:Area` or `projects:AreaAccess` created (not as a copy) with its whole linked inside the create (`sameWholeAs`) | after | `settleAccess` (the rules of linking the whole) | built (0.8.0-alpha.3) |
| an item linked at or unlinked from `attachments` of a project or step | after | `settleAttachments` | built |
| `projects:OnHold`, `projects:Cancelled`, `projects:Archived` or `projects:NeedsRepair` about to be attached or detached (their `create` and `delete` hooks) | before | `guardState` | built |
| `projects:Project`, `projects:Step`, `projects:Dependency`, `projects:Party`, `projects:ProjectFolder`, `projects:Folder`, `projects:Area`, `projects:AreaAccess` or `projects:RoleKind` about to be frozen (the object named, not the parts frozen with it) | before | `guardFreeze` | built |
| `projects:Project` created or updated | after | `settleAccess` | built |
| `projects:Party` linked to or unlinked from its project (`partyProject`), its role (`role`) or who fills it (`who`) | after | `settleAccess` | built |
| `projects:Project` created, linked or unlinked, or one of its parties (a part) changed (`part`) | transaction | `checkParties` | built |
| `projects:Party` about to be deleted | before | `guardDelete` | built |
| `projects:Party` about to be linked to or unlinked from a project (`partyProject`), or linked at `role` or `area` | before | `guardParty` | built (`role`, `area`: 0.8.0-alpha.3) |
| `projects:Party` created, updated, linked, unlinked or deleted | transaction | `checkParties` | built |
| `projects:RoleKind` about to be updated or deleted | before | `guardRole` | built |
| `projects:Archived` attached to or detached from a project | after | `settleAccess` | built |
| `projects:OnHold` or `projects:Cancelled` attached to a project | after | `settleAccess` (links who attached it) | built (0.6.0) |
| `projects:Step` linked to or unlinked from a project (`stepProject`) | after | `settleAccess` | built |
| `projects:Step`, `projects:Party` or `projects:Dependency` created as a clone (`clonedFrom`; other creates pass) | after | `settleAccess` (moves it from `projects` into the copy's project room; a step's rooms, as for a new step, without a lead; a party's seats, a party named for an area deleted) | built (0.7.0) |
| `projects:Project` or `projects:Step` deleted | before | `guardDelete` | built |
| `projects:Dependency` about to be deleted (only the project's manager, an administrator of projects or the module's account) | before | `guardDelete` | built (0.8.0-alpha.3) |
| `projects:ProjectFolder` or `projects:Folder` created (a project folder also by the module when a project is created; a clone moved into the copy's project room) | after | `settleAccess` | built (0.8.0-alpha.1) |
| any `base:Folder` (the module's folder types included) about to be linked at `parent`; `projects:ProjectFolder` about to be created or attached (also each object of a clone), linked or unlinked at `project` or `of`, unlinked at `parent`, updated or deleted; `projects:Folder` about to be unlinked at `parent`, updated, linked or unlinked at `defaultArea` or `of`, deleted or detached | before | `guardFolder` | built (0.8.0-alpha.1; `of`: 0.8.0-alpha.3) |
| `projects:ProjectFolder` or `projects:Folder` with a part changed (`part`: a sub-folder created into it with `sameWholeAs`) | transaction | `checkFolders` (every sub-folder is a `projects:Folder`) | built (0.8.0-alpha.3) |
| `projects:Area` about to be created, updated, linked or unlinked at `areaProject` or deleted; `projects:AreaAccess` about to be linked at `accessArea` or `accessRole`, or deleted | before | `guardArea` | built (`accessRole`: 0.8.0-alpha.3) |
| any of the module's main types (`projects:Project`, `Step`, `Dependency`, `Party`, `RoleKind`, `ProjectFolder`, `Folder`, `Area`, `AreaAccess`) about to be created, or a type about to be attached to an object that carries one or gets one; `tasks:Task` about to be linked at `parent`; `base:Folder` about to be linked at `of` | before | `guardTypes` ([parts and wholes](#parts-and-wholes)) | built (0.8.0-alpha.3) |
| `projects:Folder` unlinked (`unlink`: a move unlinks its old parent) | transaction | `checkFolders` (a folder ends the order below a parent) | built (0.8.0-alpha.3) |
| `base:Account` updated (an account switched on again, `deactivated: false`; other updates pass at once) | after | `settleAccount` (puts every project in which a party names the account, and every project of a step it leads, into the repair queue for its seats) | built (0.8.0-alpha.5; queues projects not queued yet from 0.8.0-alpha.6; led steps, limits that count only queued projects, `more` from 0.8.0) |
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

## Reference policies

The kernel checks the maximum of an end at each link (`integrity.violated` with
`cardinality.violated`), so an end of one target never names two after a link. A change is an
unlink and then a link in one order, or one `link` with `"replace": true`, which ends the links at
a full end in the same step: the kernel runs the `unlink` hooks of each link it ends first (with
`op` the link), then the `link` hooks of the new one. A `before` hook of that link still sees the
links it ends; in phase `after` the new link is in place for the unlink events as well, and
`settleAccess` judges such an unlink on the party as it was before the link. Within one order such
an end can name none for a while. Every reference end of the module's types has one policy, and the
guard named refuses a second target whatever else the object names (also on a kernel that does not
check the maximum at the link):

- **module**: linked and unlinked by the module's account only (`projects.end_fixed`, 409; for the
  project folder `projects.folder_fixed`).
- **once**: linked once; a second link is refused for everyone, the module's account included, also
  with `replace`, and only the module's account unlinks it (`projects.end_set`, 409). The object
  goes with a delete.
- **once (detach to delete)**: as `once`, but unlinked as the step before deleting the object;
  that unlink, and any later link, changes access and is checked as a role assignment.
- **replace**: one target; a plain link while one is linked is refused for everyone
  (`projects.end_taken`, 409; a party's role `projects.one_role`). A change is an unlink and a
  link, or a link with `replace`, each part checked as the guard says.
- **handover**: a party's `who`. A change is an unlink and then a link in the same order, or a link
  with `replace` (`handOverProject`), each part checked as a role assignment. Where a kernel still lets
  a second `who` be linked beside the first, that link is checked as a role assignment as well, then
  the module's account unlinks the earlier `who` before anything reads the party again.
- **within**: a folder's `parent`: every target lies below the project folder of a project. A
  folder moves with a link of its new parent with `replace` (a second parent is refused by the
  kernel, and unlinking the only parent of a folder that lies nowhere else with
  `object.last_room`): the ended link asks who manages the old project, the new one who manages
  the new project, so a move into another project needs both and is judged as hanging a folder in.
  A folder unlinked from its parent ends the order below one (`projects.folder_moves`,
  `checkFolders`).
- **free**: changes no access (the reason is in the table).
- **derived**: written by the kernel from a seat; nobody links it (`attribute.derived`).

Besides the guard, the module reads every end of one target it takes access from as one target:
an end that names two is refused (`projects.ambiguous`, 409) rather than read by its first
target, and a party counts for a project's seats and for the right to assign roles only where it names
that project and no other.

Some ends are linked by the kernel for a new object: a create with `sameWholeAs` links the new
object's whole inside the create, and a copy (`clone`) carries the links of its source over. The
column "Create" names the ends that can come so. Kernels after 0.13.0-beta.4.1 run the link hooks
for these links like for an explicit link; in phase `before` the new object does not exist yet, and
the hook parameter `new` (`"id"` or `"other"`) names it. The guards judge such an object as one
without links and with the types of the operation, from the other end; a link at any other object
the module's account does not read is refused (`projects.not_permitted`, `params.art: "link"`)
rather than judged as one without links, at either end (a step or dependency the module's
account does not read is refused at its own end, as the project at the other). `new` names only
an object that does not exist yet: a project at `partyProject` or `stepProject` that the
module's account reads is judged as any other, whatever `new` says. One exception: a link of
`base:Folder.parent` at a folder the module's account does not read (one in a room it does not
read, a parked one) is judged by the folder's types as the writer and the module's account see
them, as `guardTypes` does. It is refused where nobody reads it or one of them sees a type of the
module; otherwise it is another module's folder, which moves freely unless its new parent is one
of the module's folders (`projects.folder_plain`). A guard refusing such a link refuses the create or clone;
where the caller cannot read the whole, the kernel answers with the generic 409
`create.link_refused` or `clone.link_refused`. The create hooks (`settleAccess` after the create)
and, for a folder hung below one of the module's folders, the transaction hook `checkFolders` on
that folder run the same rules again, on every kernel: the right to add a party (`may_join`
below), write on the plan, hanging a folder in, one target; `settleAccess` settles these links
there once (its link hooks leave links whose `op` is a create to it). A part copied along with its
whole lands in the copy of the whole, which is checked as a whole; a part copied alone lands in its
source's whole and is checked as a link there.

| End | Policy | Guard | Create | Why |
|---|---|---|---|---|
| `projects:Project.room` | module | `guardEnds` | | the room access is read from; without it a check that reads the room would pass |
| `projects:Project.attachedRoom` | module | `guardEnds` | | the read room, seated by the module |
| `projects:Project.generalRoom` | module | `guardEnds` | | the room "General", seated by the module |
| `projects:Project.projectManager` | derived | | | from the seat `manager` |
| `projects:Project.projectMembers` | derived | | | from the seat `members` |
| `projects:Project.attachments` | free | `settleAttachments` | | many targets; the hook asks the caller's read on each item and places only it in the read room |
| `projects:Step.stepProject` | replace | `guardPlan` | `sameWholeAs`, clone | moved with `moveStep` (a link with `replace`, as the module's account), write on both projects; with a lead, the right to assign roles a lead in the new one. A step follows its project into its rooms, which the kernel asks `place` on `projects:Step` for; no profile of people holds it, so a direct link with `replace` is refused by the kernel (`rights.denied`, `art: "place"`) |
| `projects:Step.stepLead` | derived | | | from the seat `lead` |
| `projects:Step.room` | module | `guardEnds` | | the step room, seated by the module |
| `projects:Step.attachedRoom` | module | `guardEnds` | | the step's read room |
| `projects:Step.attachments` | free | `settleAttachments` | | as at the project |
| `projects:Dependency.successor` | replace | `guardPlan` | `sameWholeAs`, clone | plan only; write on the successor's project. A dependency is a part of its successor and lies in its step room: hung at another successor it follows that step into its step room, which the kernel asks `place` on `projects:Dependency` for; no profile of people holds it, so the successor is changed by deleting the dependency and adding a new one (`addDependency`) |
| `projects:Dependency.predecessor` | replace | `guardPlan` | clone | plan only; write on the successor's project |
| `projects:OnHold.heldBy` | free | | | a record of who did it (`@weak`); gives no access |
| `projects:Cancelled.cancelledBy` | free | | | as `heldBy` |
| `projects:Archived.archivedBy` | free | | | as `heldBy` |
| `projects:Party.partyProject` | once | `guardParty` | `sameWholeAs`, clone | the first project needs write on it or the right to assign roles there |
| `projects:Party.role` | replace | `guardParty` | clone | a change on a filled party is a role assignment (`settleAccess`) |
| `projects:Party.who` | handover | `settleAccess` | clone | naming and taking out are role assignments; a handover links the next one with `replace` (or unlinks the earlier `who`, then links the next one); a second `who` linked beside the first (a kernel that does not check the maximum at the link) counts as the newest, and `settleAccess` unlinks the earlier one in the same order |
| `projects:Party.area` | replace | `guardParty` | clone (a copy named for an area is deleted) | naming someone for an area is a role assignment |
| `projects:ProjectFolder.project` | module | `guardFolder` | `sameWholeAs` | the module creates the project folder (its create is guarded as well) |
| `projects:ProjectFolder.parent` | module | `guardFolder` | | the project folder hangs below no folder |
| `projects:ProjectFolder.of` | module | `guardFolder` | | the project folder belongs to its project over `project` |
| `projects:ProjectFolder.items` | free | | | filing gives no rights; the kernel asks write on the folder and read on the item |
| `projects:Folder.parent` | within | `guardFolder` | `sameWholeAs`, clone | the manager hangs folders in and moves them within the rooms they lie in (a link of the new parent with `replace`); `checkFolders` refuses a folder left without a parent. A folder that follows its new parent into rooms it does not lie in yet (another project's room, an area's room) needs `place` on `projects:Folder` there, which no profile of people holds: such a move goes through `moveFolder` (who manages both projects), which links as the module's account |
| `projects:Folder.of` | module | `guardFolder` | `sameWholeAs` | a folder of a project hangs below its project folder only |
| `projects:Folder.items` | free | | | as at the project folder |
| `projects:Folder.defaultArea` | replace | `guardFolder` | | places the folder in an area's room; the manager links it, one area of the same project |
| `projects:Area.areaProject` | once | `guardArea` | `sameWholeAs` | an area stays in its project (`projects.area_moves`) |
| `projects:Area.room` | module | `guardEnds` | | the area room, seated by the module |
| `projects:AreaAccess.accessArea` | once (detach to delete) | `guardArea` | `sameWholeAs` | an entry stays at its area (`projects.area_moves`); unlinked before its delete, a role assignment |
| `projects:AreaAccess.accessRole` | replace | `guardArea` | | a change is a role assignment (`settleAccess`, the right to assign roles at the entry's project); the manager holds write on entries at the rooms of its own projects only, administrators of projects below `projects` |

### Parts and wholes

The kernel deletes the parts of an object (`@partOf`) with it. Kernels after 0.13.0-beta.4.1 run
the `delete` hooks of such a part for every module whose type it carries (`id` the part,
`deletedWith` the object deleted, `op` that delete), unless the part hangs at its whole of this
delete over part references of that module only: a cascade within the module's own wholes runs
no hooks for the parts, by design. The kernel's references (`base:Folder.parent`,
`base:Folder.of`) and other modules' references count as foreign. So a sub-folder deleted with its
folder runs `guardFolder`; where the hook runs on `projects:Folder` for a sub-folder and the whole
deleted (`deletedWith`, the hook's `op` a delete) is a folder of projects or a project folder, its
own `guardFolder` judged the delete already, in the same identity and before the hooks of its
parts, and every sub-folder below it lies in the same project: the hook passes after reading that
whole alone (without it, each sub-folder walked the chain above it and asked for the manager
again, about 140 statements and 0.1 s each). This leans on `guardTypes`, which keeps a folder of
projects free of the module's other main types and out of other modules' wholes, so the shortcut
skips no judgement of a project, step or project folder carried by the same object. The hook on
`projects:ProjectFolder` never takes it: a project folder is deleted by the module's account only,
also when it hangs below a folder deleted. A party, step,
dependency, area, entry or folder deleted with a whole of another module passes the same guards
as a direct delete (`guardDelete`, `guardArea`, `guardFolder`; a refusal refuses the whole delete,
and the kernel answers 409 `delete.part_refused` where the caller cannot read the part). Kernels
up to 0.13.0-beta.4.1 run no delete hook of a part and do not ask a second whole of a part; for
them the guards hold only while each of the module's objects is a part of the module's own
wholes, which `guardTypes` keeps on every kernel (below). Kernel objects (rooms, groups,
memberships, assignments, compartments, save conflicts, objects the module sync manages) are never
parts over a module's reference (409 `partOf.kernel_object`). Every part end of the module's types,
against the guard of its whole:

| Part end | Whole | How the whole is deleted | Parts that go with it |
|---|---|---|---|
| `projects:Party.partyProject` | project | never (`guardDelete`, `projects.not_deletable`, for everyone) | none |
| `projects:Step.stepProject` | project | never | none |
| `projects:Area.areaProject` | project | never | none |
| `projects:ProjectFolder.project` | project | never | none |
| `projects:Dependency.successor` | step | only by `removeStep` (`guardDelete`), which checks the step | its dependencies, by design (a dependency itself is deleted directly only by the manager of its successor's project or an administrator of projects, `guardDelete`) |
| `projects:AreaAccess.accessArea` | area | only by `removeArea` (`guardArea`), which unlinks the entries first and seats again | none left |
| `projects:Folder.parent` (`base:Folder.parent`, `within`) | the project folder or a folder of the same project | the project folder never; a folder by its project's manager (`removeFolder`, at most 150 sub-folders, or a plain delete) | its sub-folders, by design; each runs `guardFolder` (the kernel's reference is foreign), which passes after one read when its folder is the one deleted |
| `projects:Folder.of`, `projects:ProjectFolder.of`, `projects:ProjectFolder.parent` | | never linked (`module`) | |

A project has no part end of its own, so every chain of wholes ends at a project, which is never
deleted. What keeps the chain inside the module is `guardTypes` (phase `before`, for everyone):

- An object of the module carries one of the module's main types (project, step, dependency,
  party, role, project folder, folder, area, entry), with the state types and `NeedsRepair` on a
  project and `base:Folder` and `base:Structure` on a folder. Of other modules' types it carries
  only a task: `tasks:Task`, `tasks:Deadline`, `tasks:Open`, `tasks:Escalation` (a task attached
  to a step, a party, a folder or an area, and the module's finding on a project). Anything else
  is refused at its attach and at a create (`projects.foreign_type`, 409): a document
  (`dms:Document.container`), a second type of the module (an entry's `accessArea` at a party), a
  plain `base:Folder` at a step. The kernel runs hooks on `attach` for every type the object
  carries and for the type attached, so the hook sees a foreign type attached to the module's
  objects and the module's type attached to a foreign object alike.
- The part ends of the types allowed beside them are never linked at an object of the module:

| End at a module object | Policy | Guard | Why |
|---|---|---|---|
| `tasks:Task.parent` | never | `guardTypes` (link; attach of a module type to a subtask; create with `sameWholeAs`) | the module object would be a part of another task, deleted with it past the module's delete guards; a subtask of the module object's task is that task's part and is allowed |
| `base:Folder.of` | never at a module object (`module` at the module's folders, `guardFolder`); linked to a module object by the module's account only | `guardTypes` (link) | the folder would make the module object a part of another object; a plain folder `of` a module object would lie in that object's rooms as its part |
| `base:Folder.parent` | only at the module's folders (`within`, `guardFolder`) | `guardTypes` (attach of a module type to a folder hanging below another) | no other module object carries `base:Folder` |

  A module object created with `sameWholeAs` while it carries a task is refused as well
  (`projects.foreign_part`, 409): such a create links the part end inside the create, without a
  link event up to kernel 0.13.0-beta.4.1. Later kernels run the link hook for it, with `new`
  naming the object the create makes; `guardTypes` then judges that object by the types of the
  operation and refuses at the link.

A project whose manager party names nobody lets anyone assign roles only while the project room's seat
`manager` is empty as well ([below](#who-may-assign-roles)): a manager party gone without its seat
being emptied, as a part deleted with a whole on an older kernel would be, opens nothing.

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
hold stops the work, not the planning). It covers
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
before: a transaction hook names the kind of change, not the end, so a link at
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
- the state types are attached and taken off by the project's manager (a holder of its seat
  `manager`, also through groups) or an administrator of projects, `NeedsRepair` only by an
  administrator of projects (`projects.not_permitted`); whoever keeps the catalog of roles (the
  tenant administrator) also takes `NeedsRepair` off, but does not attach it;
- `NeedsRepair` attached by anyone but the module's account names every attribute
  (`repairReason`, and `attemptAt`, `failures`, `lastError`, `position`, `findingState`, `null`
  where unknown; `projects.needs_repair_incomplete`, 422): the kernel brings back the values of a
  type attached to the object before. Not required are the queue's sharing of runs (`turns`,
  `yieldedAt`) and the cursor of its reading of areas (`seatsFrom`, `unseatsFrom`, `unseatsLeft`):
  a cursor that comes back only moves where the reading starts; name them `null` to have the
  repair read every area from the first. The module's account passes, and so does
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

Every room the module makes has a kind with seats ([types.md](types.md#room-kinds-and-seats)),
and the module fills every seat itself (`fill: "operation"`): it seats and unseats as the
module's account, and the kernel writes the seat's group, its assignments and the derived
references `projectManager`, `projectMembers` and `stepLead` in the same order
([decision 0026](../decisions/0026-seats-of-room-kinds-replace-the-modules-groups.md)).

**`settleAccess`** (phase `after`, as the module's account) brings the seats in step with what the
change touches: who should sit is computed from the parties and their roles, compared with who
sits, and only the difference is seated or unseated. Only accounts and groups sit.

- **A project is created:** it must be created directly in `projects` (`projects.foreign_room`
  otherwise). The hook creates its project room (kind `projects:project`), its room "General"
  (`projects:general`) and its read room (`projects:attached`), seats the parties, and moves the
  project into its project room.
- **A step is linked to its first project:** the hook creates its step room (`projects:step`) and
  read room (`projects:stepAttached`). A step gets its lead through `addStep` or
  [setStepLead](operations.md#setsteplead), never through a link: `stepLead` is derived.
- **A project created by a person:** when it names no manager yet, the creator becomes its manager
  as a party in the role `projects:manager` marked `byDefault` ([Parties](#parties)).
- **A link or unlink at a party's `partyProject`, `role` or `who`:** see [Parties](#parties).
- **A step is linked to a later project or unlinked from one:** its lead takes or leaves the seat
  `participants` of that project. On the link, the step's own placements in other project rooms
  end, and its step room and read room hang below the new project's rooms with everything in them
  (this is how `moveStep` moves it, 0.6.0). A step with a lead (or holders on its read room) is
  linked to the new project only by someone who may name a step's lead there (`projects.not_permitted`,
  `params.art: "assignRoles"`; [operations.md](operations.md#movestep)).
- **A project is updated, or `Archived` is attached to it or taken off:** the block of the archive
  and the place of the project room follow whether the project is archived: while it is, the group
  `archived` ([below](#the-archive-block)) holds the block and the project room hangs directly
  below `projects/archive`; otherwise the group ends and the room hangs directly below `projects`.
  A project room that hangs anywhere else (moved by hand) is left to `repairAccess`. A project out
  of the archive loses a `removal` an earlier build left.

The hook reads no overall state. A seat left by its holder, or a room without its kind, does not
heal by itself; the next change of the project's parties seats again, and an administrator repairs
the rest with `repairAccess` ([operations.md](operations.md#repairaccess)).

The same holds for a seat profile a tenant administrator assigns directly at one of the rooms of a
project that is already archived: no hook of the module runs on an assignment of the kernel, so the
holder is not blocked until the group `archived` is settled again, by the next change of the
project's seats or by `repairAccess` for the project, which closes the gap.

### The archive block

Only the kernel writes the assignments of a seat's group, so the block `archived` of an archived
project needs a group of the module's own: `projects:<project id>:archived` in the project room. It
holds `archived` at the project room and at every area room of the project, one order per
assignment, and its members are every holder of a seat of the project's rooms (project room,
"General", read room, step rooms, step read rooms, area rooms) and whoever holds a seat profile
directly at one of these rooms or at any other room lying directly in the project room or the read
room. The step rooms and step read rooms are read from the project's steps (each step's `room` and
`attachedRoom`); the rooms lying directly in the project room and in the read room are read with
the same query by room (`query("base:Room", {"room": r})`, in pages of 500 until the kernel gives
no `next`; a room lies in its parent), so a room a tenant administrator made there by hand, or a
step room whose step is gone, is looked at as well, each once. The check for one holder alone (a
seat that changes) takes the same rooms: a room is the project's where it is one of its own rooms
by its ends or its parent is the project room or the read room. Rooms further down (a room made
below a step room or below a room made by hand) are not looked at. Neither are the rooms above the
project room: a seat profile assigned directly at `projects/archive`, at `projects` or at the
tenant's root room reaches the archived project with its rights, and the block does not cover its
holder. The direct holders are found with the kernel's query by room (feature
`query-room`): `query("base:Assignment", {"room": r, "references": true})` per room, in pages of
500 until the kernel gives no `next` (a page may carry fewer views than IDs, even none), gives the assignments at that room with their holders, read from the room's placements without
the rest of what lies there; what else lies in the rooms does not matter, and there is no bound on
it. The archive is refused with `projects.too_large` (409), before the group exists, where the
block would take longer than one call may run. The module estimates the work in statements of the
kernel, with weights measured on the kernel image of 0.13.0-beta.5 with the query by room
(members × steps, every step led by a person of its own): about 70 to 72 statements for each
holder, about 27 for each room with the assignment found there (the query is one SQL statement per
room), and a base of about 650. The estimate: 500 for the rest of the archiving order, counted
where the group is made; 75 for each member still to make (a membership with its two links); 150
for each assignment of the block still to make; 25 for each room looked at (its seats, the step's
room end and the query of its assignments; a room lying directly in the project room or the read
room that is no step's counts the same); 5 for each assignment found there (one to three of the
seat groups per room, besides the direct ones). It lies 5 to 8 % above every archive measured:

| members × steps | archive measured | estimate |
|---|---|---|
| 60 × 0 | 5 069 | 5 320 |
| 60 × 20 | 7 534 | 8 020 |
| 30 × 25 | 6 022 | 6 445 |
| 10 × 50 | 7 699 | 8 320 |
| 30 × 50 | 9 123 | 9 820 |
| 60 × 35 | 9 398 | 10 045 |
| 10 × 60 | 8 946 | 9 670 |
| 120 × 0 | 9 329 | 9 820 |
| 139 × 0 | 10 696 | 11 245 |

The query by room takes longer the more objects lie in a room, whatever their type (about 0.6 ms a
call in an empty room, about 23 ms at 5 000 objects): that adds time to the archive, not
statements. It allows 12 000, checked on the seats before the assignments are read, after every page of
them, and on everyone found. A block that passes takes at most about 11 100 to 11 400 statements
(the most where nearly all of it is new members), about 4.5 to 7 seconds at the 0.4 to 0.6 ms per
statement measured on a moderately loaded server (the slowest archive measured, 120 × 0 with
9 329 statements, took 5.7 s; the largest, 139 × 0 with 10 696 statements, took 4.3 to 4.5 s),
which leaves the kernel's limit of 10 seconds for one call some room. With every step led by a
person of its own, 150 people (the manager included) in a project without steps or areas fit
(about one fewer per step: 149 × 0 estimates 11 995, 147 × 1 11 980), 60 people with 49 steps,
30 with 66 or 10 with 77 (estimated: 60 × 49 11 935, 30 × 66 11 980, 10 × 77 11 965; an accepted
block finds one assignment more than it looks at rooms); 151 people without steps, 148 parties
with one step, 60 people with 50 steps, 30 with 67 and 10 with 78 people do not. The first two
are refused on the seats, before any assignment is read (`params.cost` 12 050 for 150 × 0 and
12 025 for 148 × 1, `params.found` 0); the others while the assignments are read (`params.cost`
12 005 each). Only work that is done counts toward this budget: a block set already that adds
nobody and misses no assignment passes whatever its size, so `repairAccess` on an archived project
that writes nothing is never refused. A refusal names `holders` (the members still to make),
`rooms` (the rooms looked at), `found` (the assignments found at them so far), `cost` and `max`,
and its hint: remove steps or parties the project no longer needs, end direct assignments at the
project's rooms, or split the project. A member added to the block of an archived
project (by `settleAccess` for a seat that changes, or by `repairAccess`), or an assignment added
(an area added to an archived project), is checked as well, and also the whole group as it would
then be, as reopening takes it apart: 950, plus 30 for each membership and 150 for each assignment
(measured: 2 365 to 2 627 statements for 56 members), so that the group stays small enough to take
apart in one call; that allows about 350 members. A direct holder the module's
account cannot read (an agent a person invited, for example) cannot be made a member and is left
out; the block reaches it only through the person's own seat or assignment. Taking `Archived` off
deletes the group, and the kernel ends its memberships and assignments with it: one delete by the
module, but the kernel checks each membership it ends, so reopening also grows with the group.
Reopening costs about half of archiving, which reads the rooms' seats and assignments as well. A closed project keeps the group.

A direct holder of `projects:manager` at an archived project is blocked like any seat holder, and
it cannot reopen the project either: `reopenProject` asks whether the caller is named in a
manager party of the project (directly or through a group) or holds `projects:admin`.

### Parties

Who takes part in a project are its parties (`projects:Party`, [types.md](types.md#parties-and-roles)).
A filled party of a role with access sits, by its `who`, where its access says:

| Access of the role | Seats |
|---|---|
| `projects:manager` | `manager` and `participants` of the project room, `informed` of the read room, `manager` of every area room |
| `read` | `members` and `participants` of the project room, `informed` of the read room |
| `write` | as `read`, and `editors` of "General" |

A seat is a role at a room, not a right: each seat carries every profile its role needs, and a
person sits on the one seat of their role at a room. Content is written in "General", not in the
project room: a contributor reads the project room and writes in "General". A step's lead sits in
`lead` of the step room, `informed` of the step's
read room and `participants` of the project room. A person in two roles holds the seats of both:
the rights add up, the widest access wins. An unfilled party (`who` empty) gives nobody access.
Parties named for an area (`area`) are not counted here: they sit in their area only
([below](#areas)).

**`settleAccess` on a party** (a link or unlink at `partyProject`, `role` or `who`):

1. Once the party has a project and a role with access and names someone, the caller's right to
   assign roles is checked ([below](#who-may-assign-roles)). A role has access here where it gives access in
   the project (`read`, `write`, the manager), where the party is named for an area, or where an
   entry of one of the project's areas opens an area to it: its filled parties sit in that area's
   room, so they are assigned, taken out, kept in the project and deleted as any party of a role
   with access (0.8.0-alpha.3). Naming someone in a role with access grants
   rights through the module's account. Taking someone out needs the same right: unlinking `who`
   of a party in a role with access, and linking or unlinking the role of a filled party where a
   role it has before or after the change gives access (0.8.0-alpha.3). A party has one role:
   linking a role while another one is still linked is refused (`projects.one_role`, 409); unlink
   the old role first, in the same order, then link the new one, or link it with `replace`. A
   kernel that checks a reference's cardinality only at the end of an order would otherwise let a
   party hold two roles between the two operations. Access is always read
   from every role a party names, never from the first one only. The check reads the manager parties as they were
   before this change, and runs before any seat moves: unlinking the manager's `who` is checked
   with the manager party still naming the manager, so an order cannot empty it and then claim
   the project. Linking `who` is checked without the `who` just linked, so nobody names
   themselves into the manager party. A party's project is set once (`guardParty`), so no party
   leaves its project on the way. An unfilled party, or one in a role without access in the
   project and in its areas, needs no such right. A
   party names one `who`: a change unlinks the earlier `who` and then links the next one, in one
   order, or links the next one with `replace`. For the unlink a `replace` makes, the hook runs
   once the new link is in place; the check reads the party as it was before the link (naming the
   earlier `who` alone), so it asks exactly what an explicit unlink asks. Where a kernel lets a
   second `who` be linked beside the first, that link replaces the earlier one: the check runs
   first, in the caller's identity; then the module's account unlinks the earlier `who` (0.6.0).
2. A manager party that is not a default party replaces the project's default manager party: the
   hook unlinks its `who` and deletes it. That empties the seat `manager`, so where a default party
   is found the caller's right to assign roles is checked first, whether or not the new party names
   anyone yet (0.8.0-alpha.3): a writer without the seat cannot add an empty manager party, let it
   delete the default party and then claim the empty seat. `createProject` writes its parties as
   the module's account, so a manager named there still replaces the creator's default party.
3. The seats of the party's project are brought in step for the one it names (or named before);
   on an unlink at `partyProject` or a link at `role`, for everyone in the project.

**`guardParty`** (phase `before`, a link or unlink at `partyProject`, a link at `role` or `area`,
or an update) holds the [reference policies](#reference-policies) of a party: its project is set
once. A second project is refused for everyone (`projects.end_set`, 409; for a filled party of a
role with access, in the project or one of its areas, `projects.party_filled` as before), and only
the module's account unlinks it (`projects.end_set`): a party leaves its project only with its
delete. A party names one role and one area at a time (`projects.one_role`, `projects.end_taken`,
409); unlink the old one first, in the same order. Linking a party to its first project needs
write on that project (`write@projects:Project`: its manager, an administrator of projects) or the
right to assign roles there (`projects.not_permitted`, `params.end: "partyProject"`, 0.8.0-alpha.3); a
party created into the project's parties with `sameWholeAs`, and a party copied alone, are checked
the same way after their create. On an update it guards the default mark: setting
`byDefault` on a party needs the module's account or the right to assign roles at the party's project
(`projects.not_permitted`, `params.art: "assignRoles"`), since the next manager party would replace a
party so marked; clearing it is free (0.8.0-alpha.3). The guard on `delete` (`guardDelete`) uses
the same notion of a role with access for a filled party.

**The creator becomes the manager.** A project created by a person (not by the module's own
account) that names no manager yet gets a manager party for its creator, marked `byDefault`, in the
same order. A manager party added to the project later replaces it; `createProject` relies on this when it names another manager. A
hook cannot see the rest of the order, so the default party is made at once and removed again,
rather than made only where the order names no one else. A transaction hook sees the whole order,
but it only reads (`module.read_only`), so it cannot add the party.

**`checkParties`** (phase `transaction`, as the module's account) runs on `projects:Project` and on
`projects:Party` (create, update, link, unlink, delete), so a project is checked even where a link
at a party's `who` or `role` does not reach it as `part`. It checks every project the order
created, linked or changed a party of, on the end state, and only reads: where the catalog lacks
the manager role, the check passes.

- exactly one manager, filled: one party in `projects:manager`, and it names someone
  (`projects.manager_count`, 409);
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
deleted party can break only the manager or a minimum rule, which this covers.

The manager hands the project over with `handOverProject`
([operations.md](operations.md#overview)), which links the next manager at `who` of the manager
party with `replace: true`, or by a plain order: that link with `replace`, or the unlink of the
earlier `who` and then the link of the next manager. The unlink (explicit, or the one `replace`
makes) is checked against the manager party as it was, so the caller still manages the project
for it; the link finds the manager party naming nobody and passes, and the end state must name a
manager again (`checkParties`). Who may assign roles is read from the manager parties, not from the
seat, so the seat the unlink ends takes no right away within the order (0.8.0-alpha.3; before,
unlinking oneself first did not work, and the next manager was linked first: a kernel that checks
the maximum of an end at the link refuses that with `cardinality.violated`; older ones accept it,
and the module's account then unlinks the earlier `who`). An
administrator may also change the manager by any plain
order (unlink `who` of the old party, delete it, add a new one, or relink `who`). The state between,
without a manager, does not count. On an archived project the block stops the manager; an
administrator of projects hands it over.

Wherever the module deletes a step, dependency, area or party, in an operation or in a hook
(the default party of the manager, replaced), it takes a task attached to it off first, in the
same order ([operations.md](operations.md#rights)): `tasks` 0.8 marks an open task with
`tasks:Open`, on which the module's accounts hold no `delete`.

**`guardDelete` on a party** refuses deleting a party that still names someone in a role with access
(`projects.party_filled`, 409): unlink `who` first, in the same order. Unlinking ends the
seats at once; a delete runs no unlink hook the module could rely on.

**`guardRole`** (phase `before`) keeps the access of a role once a party has it
(`projects.role_in_use`, 409): a different access would change the rights in every project at
once; add a new role and move the parties to it instead. A role that parties have is not deleted
either (`projects.role_in_use`). The module's own roles keep their key,
access, cardinality and minimum and are not deleted, except by the module's account
(`projects.module_role`, 409); their label may change.

**`setupRoles`** (lifecycle `activate`) and `upgradeAccess` put the module's roles into the catalog
by key, once; a role that exists stays as it is. The module also creates them when it needs one
that is missing.

### Deactivated accounts

A deactivated account (`deactivated: true`, which the kernel keeps in `base:Account` whichever
account type it was written through) gets no new seat (0.8.0-alpha.5). From kernel 0.13.0-beta.6
on `seat` refuses such an account unless it holds the seat already (`seat.holder_invalid`,
`reason: deactivated`), and a refused seat takes back the whole order: one deactivated member
would stop a new area, a role's move from read to write in an area, a further party of that person
and every work run of the repair queue for the project, everyone else's seats included. So every
settle of seats (the hooks, `reseat_area` for `removeArea` with `cancel`, the seats that follow a
step's lead, the repair and the queue) reads, with each holder it reads anyway, whether the account
is deactivated, and leaves out the seats it would give it; all others are written as before, and
nothing is refused. Kernels before 0.13.0-beta.6 seat a deactivated account; the module does not
seat it there either.

- A seat it holds stays where nothing takes it away: deactivating changes no seat (the kernel ends
  none either). An unseat goes as for anyone: a party removed, a role ended or moved down from
  write to read in an area. A move up (from `informed` to `editors`, either to `manager`) is left
  out whole, so the account keeps its old seat rather than lose it for one it cannot take.
- The repair and the queue count such a seat as settled: a project is not held in the queue, and
  counts no failure, for a deactivated account.
- Switched on again (an update of `base:Account` with `deactivated: false`), the hook
  `settleAccount` puts, as the module's account, every project in which a party names the account
  into the repair queue for its seats (`NeedsRepair`, as a change that left seats over), and the
  queue's next runs seat it wherever its parties say. A project with a step the account leads is
  queued for the whole repair instead: after the seats its runs go through the steps, and each
  step gives its lead the seats that follow it (the read room's `informed`, the project room's
  `participants`), also where the person has no party in the project. The kernel passes the hook
  the update, not the account as it was before: an update that writes `deactivated: false` (or
  `null`) to an account that was switched on already queues its projects as well, and the queue
  then finds nothing to seat.
- The hook reads the account's parties page by page, at most 500, and the steps it leads, at most
  100, and queues at most 50 projects; closed projects and those passed over count toward none of
  these. It passes over a closed project and one the module's account may not write at all: its
  room is protected against writing (listed in `protected`), or hangs outside `projects` (listed
  in `outOfReach`; it then gets its seats with `repairAccess` once that is mended). Where it
  stopped at a limit it answers `more: true`: for the rest of the person's projects run
  `repairAccess` (or wait for the next change of each). The projects are held in the order of
  their IDs, so two such updates never wait for each other in a circle.
- The right it asks for is the one its write needs: the kernel's `may(id, "write@T")` and
  `may(id, "delete@T")` answer `false` for a type the object does not carry, so for a project not
  queued yet the hook asks whether `NeedsRepair` may be attached (`create@projects:NeedsRepair`),
  and only for one queued already whether it may be written and taken off. 0.8.0-alpha.5 asked
  `write` for every project and so passed over every project not queued yet: switched on, the
  account got none of its missing seats. The hook holds the project before it asks for the write,
  and reads it again: a run of the queue may have taken `NeedsRepair` off in between. A project
  the module's account writes but, held and read again, may not queue (a profile changed by hand)
  refuses the update with `projects.queue_refused` (409, `params.project`, `params.art`) rather
  than leave the account without its seats unnoticed. Other updates of accounts pass at once,
  before any read. A run of the queue holding one of those projects makes the update wait for it
  (about 3 s at most, as any change of the project).
- `setStepLead` naming a deactivated account as the new lead is refused by the kernel from
  0.13.0-beta.6 on (`seat.holder_invalid`): the lead is named on purpose, so the refusal stands.
  A lead that was deactivated after it was set keeps its seat and gets no further one until it is
  switched on again (see above).
- A deactivated account does not become a project's manager: `handOverProject` to it, and a
  relink of `who` of the manager party to it (`checkParties`), are refused with
  `seat.holder_invalid` (400, `params.reason` `deactivated`, `params.holder`), as the kernel
  refuses its seat, on every kernel. The module would seat it nowhere, and the project would be
  left without a holder of `manager`. A manager deactivated after it took the project over keeps
  its seat, and its party may still change.

### Areas

Areas (`projects:Area`, [types.md](types.md#areas)) have rooms of their own below
`projects/folders`, of the kind `projects:area`. From the project's parties, the area entries and
the area parties the module seats, at every area room of a project:

| Seat | Profile | Holders |
|---|---|---|
| `manager` | `manager` | the project's manager, in every area |
| `informed` | `member` | the parties whose role reads there: the area's entry for the role, else the role's own access, is `read` |
| `editors` | `contributor` | the parties whose role writes there (`contributor` reads everything in the room as `member` does, so they sit here only) |

A seat is a role, not a right (0.8.0; earlier 0.8.0 pre-release builds seated an editor among the
readers as well): whoever writes in an area sits on `editors` only, whoever reads there on
`informed` only, and someone in a read role and a write role there sits on `editors`; the manager
sits on `manager` only, also where another party names the manager. The rule is per holder: the
module seats each account or group a party names, so a person named directly by a party that
reads and a member of a group named by a party that writes sits on `informed` directly and on
`editors` through the group, effectively on both. A task or a share addressed to `informed`
reaches the readers alone; address both seats' groups for everyone with access to the area.

An entry that turns a role's access from write to read moves each of its people down: an unseat
from `editors` and a seat on `informed` per person, the unseat first. Where the seats of such a
change pass what one change takes, they go to the repair queue as other seats do, and a person
waits on neither seat until the queue gives the new one ([below](#bounds)); where an unseat is left
to the queue, the seat of that person in that area room waits with it, so the person keeps the old
seat until the queue moves them, never sitting on both in normal operation. An entry that turns a
role's access from read to write moves each of its people up, which takes nobody's access: the
unseat from `informed` and the seat on `editors` of one person in one area room are one move,
written in the same order or left to the queue together, never the unseat alone, so a promotion
leaves nobody without a seat of the room.

A party named for an area counts in that area only, the project's parties in every area. Only plus
rights are given; a person in two roles has the wider access. A party named for an area holds no
seat of the project, so someone named only there sees the area, not the project. Areas do not
nest: an entry or a party counts in its own area only. While the project is archived, the group
`archived` holds the block at every area room as well.

**`settleAccess` on areas**, after a link or unlink at `areaProject` of an
area, at `accessArea` or `accessRole` of an entry, an update of an entry, and a link or unlink
at `area` of a party: an area linked to its first project gets its room below
`projects/folders` and is placed there; then every area room's seats are brought in step as the
table above says. An entry, naming someone for an area, and an area coming to its project (a
link at `areaProject`, or a create into the project's areas with `sameWholeAs`) need the right to
assign roles ([below](#who-may-assign-roles)): an area made outside any project brings the entries made
there along, unchecked until then (0.8.0-alpha.3). Archiving and reopening bring the area rooms in step as well.
Because the entry is the role assignment, a filled party of a role without access anywhere can be
added by whoever may add a party to the project (who writes the project, or may assign roles there,
`guardParty`), without a separate role assignment of the person; when the
manager later adds an entry that opens an area to that role, everyone already named in it gets
access to the area at once, with no role assignment of each person. Check who fills a role before
giving it an entry. Removing an area that is someone's only access (a filled party named for it, or one let in by
an entry) needs the right to assign roles as well (`removeArea`).

An entry linked to its area before its role (as one order that creates both does) seats nobody
until its role is linked, so that link settles the area rooms once. Unlinking an entry's role
settles nothing: an entry needs a role (`accessRole`, at least one), so the order either links
another role, whose link settles the area rooms once for the old role and the new, or unlinks the
entry from its area, which settles, or the kernel refuses it at its end before any seat was
written (an entry for 131 people whose role alone was unlinked ran 9.7 s into that refusal
before; now the refusal costs no seat work). A change of an area or an
entry writes all its seat changes in one order of the module; the cost of each is the kernel's: a
membership of the seat's group with its checks, about 85 statements and 26 ms to seat someone,
about 95 statements but 78 ms to unseat someone (most of that time lies outside PostgreSQL; an
entry that gave 20, 60 and 99 people write took 1.8, 4.9 and 7.9 s to remove, for 131 people it
ran into the kernel's limit of 10 seconds after 11 499 statements). Seats past the budget of one
change go to the repair queue, as seating may wait (0.8.0; before, the whole change was refused).
The change is refused with `projects.too_large` (409; `params.seats` the seat changes,
`params.unseats` those that unseat, `params.cost`, `params.max`) before any seat is written where
the estimate of its unseats alone (with the block of an archived project) passes that budget,
12 000: 750, plus 85 per person seated and 160 per person unseated (that weight
follows the time, not the statements), and in an archived project 1 700 plus 320 per area room for
the block that follows (fitted to the measurements: an area with 40 parties 4 132 statements, one
with 131 parties 11 610, an area of an archived project with 55 parties 7 263 to 9 174, with 66
parties 8 495 to 12 443). The budget is that of the archive block. Measured on the kernel image of
0.13.0-beta.5, seating in an area took about 0.30 ms per statement, as the archive does, since
the module reads each person as the object alone (not by type): an area for 107 parties took
2.9 s (9 614 statements, estimate 3 % above), areas of an archived project with 66 people 2.4 to
2.9 s (7 391 to 8 409, estimate 13 to 19 % above; each further area room took about 201 to 215
statements, not 320: that weight is kept on purpose and errs on the safe side). The budget allows
132 people seated at once (the rest goes to the queue), about 3.6 s by that rate (an area for 131 parties and the manager, or,
in an archived project with 55 people, 14 areas, with 66 people 12), and 70 people unseated at
once (11 950; 71: 12 110), measured 5.6 s for an entry in a project with one area room. The time
of an unseat grows with the project's area rooms: one person's 70 unseats took 6.7 s at 40 areas
and 8.2 s at 110 areas at little load, the reads of the call included. Removing an entry, changing its access from write to read
or to none, or giving it another role therefore unseats at most 70 people in one order: since a
seat is a role, a change from write to read unseats every person of the role there and seats them
on `informed` (the seats count as above, those past the budget go to the queue); for an entry
that gives 131 people write, removing it is refused with `params.cost` 21 710, and so is turning
it to read. Turning an entry from read to write moves its people up, and a move up counts as a
seat and an unseat by weight and time but not against the 70: it is never refused for its size.
A move weighs 85 + 160 = 245, so one change would take about 45 by weight (750 + 45 x 245 = 11 775),
but the time is the bound: by the estimates (30 ms a seat, 80 ms and more an unseat) about 27 end
within the 3 s the module keeps to for seats (below), fewer where the call's reads took longer; the
writes go in orders of ten as far as 3.5 s from the start of the call, each move whole in one order,
and the moves past any of these bounds go to the queue whole. Measured on a host of two cores
(kernel 0.13.0-beta.5): 25 moves at once of 40 (2.9 s), 22 of 100 (3.1 s), 13 for one person across
110 areas (3.9 s, the reads of 110 area rooms first). In the queue a run weighs a move 160 + 60 =
220 (about 110 ms) against the time its reads left of `REPAIR_SEAT_TIME` (2.3 s);
on a host of two cores (kernel 0.13.0-beta.5) a run holds the project about 2.2 s, of which its reads take a share that grows with the project (about 1.1 s in a project of 100 people) and each move about 100 to 110 ms of the rest: 15 moves in one run at 40 people, 9 to 10 a run at 100, 12 to 17 a run for one person across 110 areas; plan with about 10 a run, a minute apart (one a minute). The people whose move waits keep their seat on `informed` until then. A
change of a role's access from read to write in an area of 40 people (40 moves, 10 550) so moves
some 25 people at once and the rest within a minute or two; its way back, write to read, unseats
40 (on a host of two cores 3.1 to 4.6 s, 78 to 116 ms each) and leaves their seats on `informed`,
and past 3.5 s some unseats, to the queue's next one or two runs, during which those people are on
neither seat. Such a change goes in smaller steps through the parties: move some of the role's
people to another role in orders of their own, then change the entry; or remove the area as a
whole, which ends its seats the cheap way (below).

The same bound holds for every other change the hooks settle, counted on the people they unseat
only (seating in the project's rooms is cheap, and a new project seats all its people at once): a
change at one party (`who`, its role, its project, its area) unseats one account or group, from at
most the project room's three seats, "General", the read room and one seat per area room: an
editor holds 4 seats and one per area, so past 70 from 67 areas on (a reader, 3 and one per area,
from 68 on; earlier 0.8.0 pre-release builds seated an editor on both area seats, 4 and two per
area, past 70 from 34 areas on). A role changed between read and write moves its holder in every
area where the role's own access counts, an unseat and a seat per area room: down (write to read)
the unseat first, and where an area unseat is left to the queue, the seat in that area room waits
with it; up (read to write) each area room's unseat and seat go together or with the queue
together, and they count for the time of the call, not against the 70. `setStepLead` and `removeStep` unseat one lead. Taking someone's access away is not refused
for its size, by design: where one account's or group's unseats pass the bound, or would run past
3.5 s from the start of the hook's call (`ORDER_SEAT_TIME_MS`), the unseats at the project's rooms
(they come first, and always go, a few at most) and as many area unseats as fit go in this order,
and the same order puts the project into the repair queue (below). The time is measured from the
start of the hook's call: the reads of the project's rooms count, and so does a wait for a hold
the hook takes itself; each further unseat is estimated at 80 ms plus 1 ms per three area rooms of
the project (93 ms at 40 areas, 116 ms at 110), each seat of the same order at 30 ms. So a person
removed from a project of 110 areas loses some 15 to 20 area seats at once at little load, at 40
areas some 30; the rest goes with the queue. The writes themselves follow the clock: they go in
orders of ten, and before each further one the hook reads the clock and writes it only where it
still ends within the 3.5 s by the time the orders before it took per change (at least the
estimate); the rest goes to the queue. So the bound holds where the kernel takes longer than the
estimate, under load or in an explicit transaction, whose pending state makes each write dearer.

**Adding people is bounded the same way, after the unseats.** Seating someone at the project's
rooms goes at once (a few seats), but a role with access read or write gives its people a seat in
every area room without an entry of its own (areas lie beside the project room and inherit
nothing, so each area room seats them: a reader 3 seats and one per area, a writer 4 and one per
area): one member
added to a project of 111 areas meant 114 seats and took 5.23 s (14 953 statements) on a host of
two cores, three members in one order ran into `module.timeout`. Every settle but the repair's
(a party linked or relinked, its role changed, an area or an entry changed, a hand-over) now
seats in the area rooms only as many as end within 3 s of the call's start beside the unseats it
keeps (`ORDER_SEAT_ADD_MS`, half a second below the bound of the unseats, as a seat left to the
queue only delays someone's access), at 30 ms each: taking access away goes first, seating gets
the time that is left. The rest goes
to the repair queue (the same order attaches `NeedsRepair`, `core>.`), whose next runs seat them
as they take seats off (one run a minute, below): the person reads the project at once and
reaches the remaining area rooms within a few minutes (114 seats: some 60 at once on a host of
two cores, where 3.5 s gave 77 and 4.93 s for the whole order, the rest in one or two runs). Where the queue still has seats of the project to settle
when a person is linked to a party (`who`) or a filled party to the project, which only adds to
that person's access, the settle does not even read the area rooms and leaves all of that
person's area seats to the queue: so in an order that adds several people to a project of many
areas, the first spends the time on area seats and the others seat the project's rooms only
(some 0.3 s each). The same holds for the first person added once the queue has seats of the
project open from an earlier change: no area seat at once, all from the queue. A new project seats all its people at its own rooms at once; it has no areas
yet.

The kernel counts the wait for a lock against the same 10 s of the order as the hooks, and it
takes the locks of the changed object and its wholes (a party's project) before the hooks run, so
a hook does not see that wait. The other side bounds it instead: a run of the queue or a call of
`repairAccess` holds the project about 3 s at most (below). The worst case of a change that meets
such a hold is then about 3 s of waiting, 3.5 s of its own seats and the rest of its order
and the kernel's work, below the 10 s also under moderate load. Measured on a host of two cores
with the earlier 4 s (kernel 0.13.0-beta.5, little load, 111 areas): a person removed 0.3 s after
a run began waited 2.2 to 2.5 s for the run's hold and took 4.5 to 6.0 s for the rest, 6.7 to
8.5 s in all, four times of four accepted, only 1.5 to 3.3 s below the limit (a faster host: 2.10 to
2.14 s in all). 3.5 s and the writes that follow the clock keep about 1 to 2 s more there. With the earlier budgets (6 s for
a change, 6 s for a run's seats from the run's start) a person removed while a run held the
project waited about 4.5 s, spent its 6 s and ended in `module.timeout` (400) after 10.1 s, in
three tries of three. Hooks that ran before this one in the same order are not seen by its clock
either, so a large order of several changes can still reach the limit; `module.timeout` takes the
whole order back, and the caller may repeat it. Where the queue already has seats of the project
open when the order reaches a removal (an earlier removal of the same order, or of an earlier
one, left some), that removal reads only the area rooms the person sits in (the kernel's
`seats-of` for the person, the list of the project's areas, and as many of those rooms as its
share takes: some 35 reads at 110 areas against some 350 for reading every area room), takes the
unseats at the project's rooms and about 0.5 s of area unseats (`QUEUED_UNSEAT_MS`: 4 at 110
areas, 5 at 40), leaves the rest to the queue's sweep, and leaves any area seat the person may
gain (another role still naming them) to the queue as well. Such a removal took 2.7 to 3.1 s on a
host of two cores while it read every area room (seven in one order: `module.timeout`); with the
reads bounded it took 2.2 s on a host of two cores for a person who sat in 110 areas and about
0.8 s per person with few area seats (five in one order 4.25 s, seven 5.45 s; kernel
0.13.0-beta.5, little load), so some seven people with few area seats fit into one order, three
or four who sit in many areas. Adding a member while the queue is open took 1.6 s there. What
bounds it: `seats-of` names the person's area seats in other projects too, and only a read of
each room's `roomArea` tells them apart, so the removal looks up at most 24 rooms
(`HELD_LOOKUPS`) and for at most 0.5 s (`HELD_READ_MS`), reads in full only the rooms of this
project its share takes, and leaves the rooms it did not look up to the queue's sweep (a room
found to be another project's is not left to it); those times hold where the person sits in few
areas of other projects, and the lookups add at most some 0.3 s. One
person removed per order is still the fastest way in a large project. A hand-over unseats the earlier manager from the project room's
`manager` and `participants`, the read room and each area room's `manager`, 3 and one per area, and
the same order seats the next manager on as many; each settle bounds its own seats and unseats
by its own clock, so the earlier manager's area unseats are left to the queue past 70 (from 68
areas on) or where the 3.5 s are short (on a host of two cores already at 50 areas), and
`handOverProject` answers `pending: true` where the project's seats are open in the queue after
its order. Once the earlier manager's settle left seats to the queue, the next manager's settle in
the same order finds the queue open and leaves all of the next manager's area seats to it (the
project's rooms at once); the queue's next runs seat them.

The order that leaves seats over attaches `NeedsRepair` (reason "seats left for the queue") with
`position` `core>.`: queued for its seats alone, the repair ends with the project's core, and the
run that takes the last seat off takes `NeedsRepair` off as well (as does a `repairAccess` call
that settled the core); an upgrade that finds such a project makes it a full repair (`core>a:`).
Where the project carries `NeedsRepair` already, the order updates it instead: reason "seats left for
the queue" ("…, upgrade from before 0.5.0" where the upgrade queued it with linking). A repair
past its core goes back to the core, where the seats are settled, and keeps where it stood for
afterwards: `position` `core>` and the earlier position (`core>s:…`); once the seats are off, the
run goes on there. A project the queue gave up on (5 `failures`, or a `findingState`) goes back
into the queue: `failures`, `lastError`, `attemptAt` and `findingState` cleared, as `retryRepair`
clears them. Any other keeps its failures and its mark, so that a change that leaves seats over
again and again does not reset a project that fails. The order always writes `NeedsRepair`, also
where the project's seats are open in the queue already and nothing changes: the project gets a
new version. Hold first, then read: every change that may leave seats over (a settle of the
project or of its areas, giving an area's seats back) holds the project (`hold`: a row lock until
the request commits, no new version, no expected version) before it reads the project and its
seats; every work run of the queue and every call of `repairAccess` that writes holds it before
it reads anything of it. All orders of a request share one database transaction, so a hold the
hook sends as an order of its own lasts until the request commits. So a run and such a change
never write over each other: the one that comes second waits for the first and reads what it
committed. No expected version is involved, so this holds inside an explicit transaction as well
(where the kernel checks expected versions only at its end, against the version before the
transaction's first write). The hold lasts until the request commits: for a run of the queue from
the hold it takes once it found its project, for `repairAccess` from its hold on. Both keep it
short, about 3 s at most: their seats run until 2.3 s from the hold (`REPAIR_SEAT_TIME`, below),
further units start only within 1.5 s of it (`HELD_LIMIT`; none at all past 2 s), and the writes
that end the call and the commit follow. A change of the project waits meanwhile: every order of
the kernel waits for a row lock up to 5 s (its lock timeout, set when the order begins), then
refuses the change with `order.retry` (409), and the caller repeats it; a hold of about 3 s ends
well before that, so the change goes on once the run commits. The wait counts against the 10 s of the
change's own order: a change that has much to do after it (a person removed from many areas)
bounds its seats by the time left (above). `order.retry` may also come right after the
wait: a request that wrote something before its hold meets a project that a newer request
committed meanwhile; and two requests that hold the same objects in opposite order end in a
deadlock, which the database breaks by ending one of them, answered with `order.retry` as well.
Repeat the change in either case. A run that waits for a change loses nothing and counts no
failure; where the other request was a `repairAccess` that took `NeedsRepair` off, the run finds
nothing waiting and ends without writing (`project: null`). A project deleted while a run waits
answers its hold with `object.not_found`; the kernel takes the run back (it wrote nothing), and
the next run no longer finds the project. A project the module's account may not write (out of
reach: its room hangs outside `projects`) is not held, neither by a change nor by `repairAccess`:
the kernel lets only who may write one of an object's types hold it, and a refused hold would take
back the whole change (the queue passes such a project over). Holding meets a lock of someone
else as a write does: while another holds the project by a lock (of an explicit transaction, or a
transaction still open that wrote it), a change that may leave seats over is refused with
`lock.held` (409), also where it writes nothing of the project itself, such as a change of a
step's lead or of a party's `who`. The same holds where a change of an area leaves a removed
person's unseats to the queue.
The queue takes such a project (filter `repairSeats`) before the rest of the queue, and a project
of the rest that is in progress gives way after its current section. A project with seats open
counts its sections in a row in `turns`: after 3 (`SEAT_TURNS`) it gives way after its section
(`yielded: true`, `yieldedAt` set) where any other project of the queue waits, with seats open or
not. The queue serves the projects with seats open in turns: the next run takes the first of them
(by ID) that has not had its row of turns yet; once each had one, the one that gave way first
(`yieldedAt`, never first) starts a new row, unless the first project of the rest gave way before
every one of them had a row since: then the rest gets one run (marking it, then working one
section, after which it gives way again and notes `yieldedAt` as well). So the projects with seats
open take their rows oldest first, however many there are (the run reads up to 200 of them to
find the oldest), no one waits for more than a row of each other one, and the rest of the queue
gets a section once each of them had a row. Choosing writes and holds nothing: the run holds only
the project it takes and writes its new row (`turns` 1) under that hold.

The repair settles the seats in parts (`settle_project_repair`, bounded by `RepairLimit`): the
kernel's 10 s hold for the whole run of a schedule, its reads and every order of it included, as
for an operation (the kernel sets the same deadline for both), and a change of the project waits
for the run's hold (above). The seat changes of a run may take it up to 2.3 s from its hold
(`REPAIR_SEAT_TIME`), its reads after the hold included, weighed by their time: about two weights
a millisecond, an unseat 160 (about 80 ms), a seat 60 (30 ms; a run writes its seats in one
order, about 26 ms each on a host of two cores), so a run that begins its seats at once writes
up to 4 600, 28 unseats or 76 seats, less by what its reads took; after failed attempts a share
of `1 / (1 + failures)`; always at least one change. The project's rooms come first, then the
area rooms, read one by one from where the queue's reading stands, kept in `NeedsRepair` by area
ID:

- **Sweep for unseats** (`unseatsFrom`, `unseatsLeft`): a change that leaves unseats to the queue
  (a person removed from a large project, a hand-over, an entry narrowed) starts a round over
  every area from where the sweep stands. While a round is on, a run reads around the areas from
  `unseatsFrom` until the unseats found fill the run or its reads took half of the seat time left
  when they began (1.15 s where the run starts at once; `reads_done`), but at least 20 areas
  (`SWEEP_MIN_AREAS`) while the run's seat time (2.3 s) lasts, so a run whose start took long
  still moves the round on,
  writes those unseats first and seats only with the time left, and notes where the round goes on
  (the first area with an unseat it had no time for, else the first area it did not read). So a
  person removed loses every area seat within a few runs, whatever seats are open before them:
  at about 25 ms an area a run reads some 46 areas, and the round over 110 areas takes three
  runs, plus a run for every 20 to 28 unseats beyond what those runs write. A further removal
  during a round starts it anew from where it stands. An area removed where the round stood
  (`removeArea` deletes without a settle) leaves it no place to go on from: the round starts anew
  at the first area and reads every area. Right after the change that starts a round,
  `unseatsLeft` is 1000 (`SWEEP_ALL`): "a full round", not a number of areas; the round's first
  run sets it to the areas it still has to read (at most the project's 200). **A consequence:**
  while a round is on, the queue gives seats only with the time its unseats leave, and where they
  fill its runs it gives none: people added to the project meanwhile get their area seats once the
  round is through (the project's rooms they get at once). On a host of two cores a run takes 21
  to 28 unseats, so a removal that leaves S area unseats holds the area seats of people added for
  about `ceil(S / 22)` runs, one a minute: removing a person from 110 areas (in earlier 0.8.0 pre-release builds, with two
  seats per area, 216 unseats) held them about 10 minutes, with one seat per area about half of
  that.
- **Reading of seats** (`seatsFrom`): without a round on, a run reads from the first area whose
  seats it has not yet settled, until the changes found fill the run, and notes where it goes on
  (the first area with a change it had no time for, else the first area it did not read). A
  change that leaves seats to the queue (a person added, an area) takes `seatsFrom` back to the
  first area. A run that reads to the last area and writes everything it found settles the
  project's seats, as does a round that reads every area in one run and writes everything.

The run writes the changes at the project's rooms, then the unseats at the area rooms, then the
seats there, as far as its time goes. Where seats are left, the run keeps `position` at `core`
(`core>.`, `core>…`) and marks the next attempt (`phase: section`), a partial part being progress,
not a failure; the next run (the minute after) goes on. An unseat that no change left to the queue
(someone seated by hand) waits for the reading of seats to reach its area. The earlier bound (6 s
from the run's start) took 55 to 57 unseats a run at 110 areas in 6.0 to 6.3 s, and a change that
met such a run timed out (above); now a run takes about 20 to 28 unseats and holds the project
about 2.5 to 3 s. How many depends on the host: on kernel 0.13.0-beta.5 a host of two cores took
20 to 22 a run and held 2.5 to 2.8 s, a faster host 25 to 26 and held 0.9 to 1.0 s. So a person
removed from A areas loses the last area seat after about `ceil(S / 22)` work runs on the slower
host (`ceil(S / 25)` on the faster) for S seats left, one a minute after the run that marks the
project, and at least the runs of one round: 110 areas, 181 seats left, about nine work runs,
about ten minutes; 40 areas, 45 seats left, two work runs, about three minutes. Seats left by a
person added go the same way: a run writes up to about 60 to 70 of them where it reads only the
areas with seats open (`seatsFrom`); the earlier reading from the first area every run, until
half of its time, gave 26 to 27 a run on a host of two cores. Other projects with seats open share the queue in rounds (above). The queue gives a project up only after five failed attempts, each taking a
smaller share; an attempt that ends well halves the count (so the share grows back step by step,
not at once); the next change that leaves seats over puts a given-up project back, as does
`retryRepair` or `repairAccess`. `repairAccess` holds the project as a run does, call by call
(also where the project carries no `NeedsRepair`), and takes `NeedsRepair` off only under that
hold; a change that leaves seats over between two calls, after the call that settled the core,
keeps `NeedsRepair` on the project at the end of the run, and the queue takes those seats off. A
call that settled the core of a project whose seats the queue has open, and left nothing out,
moves the queue's `position` to where the queue goes on after its core (`core>s:…` becomes
`s:…`, a bare `core` becomes `a:`), never to the call's own cursor; a project queued for its seats
alone (`core>.`) needs nothing more, and `NeedsRepair` goes. Until the last part the person still reads and writes in the area
rooms left; where that cannot wait, deactivate the account in the kernel (it then reaches
nothing, and it keeps its seats until the change that takes them is through; see
[deactivated accounts](#deactivated-accounts)). A change of many people at once (an entry, a role's access) is still refused as above.
While the queue has a project's seats open, a change of an area or an entry and a full settle
leave the unseats of holders whom no party of the project seats anywhere any more to the queue,
so that they count their own seats only; a person who keeps some access (a role changed) is not
told apart, and such a change may still meet `projects.too_large` until the queue is through (its
hint says so). `repairAccess` settles the seats the same way, in parts: its answer says
`done: false` with the cursor `core` while seats are left. Archiving unseats nobody (it adds members to the group `archived`); reopening
deletes that group, which ends its memberships as the room's delete ends seats (about 30 statements
each, bounded with the block, see above).

Several changes of areas or entries in one order are each checked on their own
against the budget, while the kernel's limit of 10 seconds holds for the whole order: an area and
a write entry for 60 parties took 10 888 statements, about 4 to 5 s on an idle server; for 100
parties 16 116 statements in 5.1 s, for 131 parties 20 381 statements in 6.7 s (about 0.33 ms per
statement, at little load), each accepted. At the 0.4 to 0.6 ms per statement of a moderately
loaded server 131 parties would take 8 to 12 s, near or past the limit (those were measured
in earlier 0.8.0 pre-release builds, when the write entry only added a seat; now it moves each
person from `informed` to `editors`, a move up each, an unseat and a seat that go together and
weigh 245 against the 85 of a seat; the second change takes some 20 to 25 moves at once, bounded by
its time, and leaves the rest to the queue, about 10 a run). Do not
create an area and its entries for more than about 60 people in one order; link the entries in
an order of their own. Where the entries are linked to the area before the area is linked to its
project (the area's first settle comes with that link), each person is seated once, on the seat
of their access.

Removing an area (`removeArea`) is one order as well: the kernel ends every seat of its room with
it, at about 23 to 30 ms per seat, a third of unseating. It is estimated before anything is
written (`params.parties`, `params.seats`, `params.items`, `params.named`, `params.cost`,
`params.max`): 950, plus 2 per party of the project, 32 per seat of the area room (each holder of
each seat), 90 per item that moves to "General" or leaves the area and per folder that loses it as
its default (measured 86 per document moved), and 400 per party named for the area (measured
about 380 besides its party and its seat). The estimate lies 6 to 12 % above every removal
measured (10 to 131 parties, with and without a write entry, 50 documents, 10 named parties).
The budget is 4 800; the removals took 0.46 to 0.87 ms per statement at little load on a host of
several cores (the most where seats end), and on a host of two cores the last call of a removal in
parts took 5.64 s for 5 465 statements (about 1.03 ms each; 1.24 s for about as many on a faster
host). At about 0.95 ms an accepted removal (at most about 4 700 statements measured at the
budget) runs at most about 4.5 s (the last call of a removal in parts at 4 404 statements: 3.92 s
and 4.52 s on a host of two cores, kernel 0.13.0-beta.5 at little load; parts took 2.7 to
4.15 s there), near the 3.5 s every other seat change of a caller keeps to, so
that a wait of up to about 3 s for a run of the repair queue before the hooks still leaves it
within the kernel's 10 s. In one order that removes an area without entries for up to 113
parties (the manager's included; 4 792), with or without an entry, since each of them holds one
seat of the room (in earlier 0.8.0 pre-release builds an editor held two, and an area whose entry gave all of them write
went for up to 58), and in a project of 11 parties an area with up to 38 items to move (4 744) or
8 parties named for it (4 796).

**A larger area is removed in parts.** Where only the seats are too many, `removeArea` does not
refuse: the call marks the area `removing` (an attribute only the module sets, `guardArea`) and
unseats as many holders of the room as must go before the rest fits (against the same budget of
4 800), at most 60 per call (about
4.7 s at 78 ms each, besides the call's reads; 750 + 60 × 160 = 10 350 by the weights of an area
change), and only as many as end within 3.5 s of the call's start by the estimate of the time per
unseat (above; at least one, so that every part gets on): the number depends on the host and its
load, about 36 to 40 on a host of two cores and 46 to 47 on a faster one with the earlier 4 s, so
some 30 to 40 now, so that a part
that waited for the hold of a run of the queue still ends in time (parts took 7.0 to 7.2 s at
moderate load with the earlier 6 s), editors before the informed, in one order,
and answers `done: false` with `unseated` and `seats` (what the room still seats). From the mark on
the hooks seat nobody new in that room: whoever still sits keeps the seat while the data justifies
it, whoever loses the justification is unseated as usual, and no settle undoes a part. Nothing
links into a marked area either (`projects.area_removing`, 409): no new entry (`guardArea`), no
party named for it (`guardParty`), no folder's `defaultArea` (`guardFolder`), no item filed there
(`fileItem`, with `area` or through a folder's default area). The caller calls `removeArea` again
until it answers `done: true`, with `expectVersions` only on the call that marks the area (the
mark changes its version); the call that fits deletes the area as above.

A part asks the same of the caller as the removal in one call: `delete` on the area, and the right
to assign roles at the project (`check_assign_roles`) only where the area is someone's only access.
The seats a part takes off are ones the last call would end anyway; where nobody loses their only
access, the people keep the project in "General", where the content moves (in earlier 0.8.0
pre-release builds every part needed the right to assign roles, so a small area went in one call
without it and a large one did not). What would stop the last call is refused before the
first part writes anything: a task on the area that other tasks link to (`projects.task_linked`),
and a live reference that protects the area (`projects.referenced`): the kernel's `blockers`
deletes the area with its entries on trial for the caller (the project's parties named for the
area point at it and are passed over: the last call deletes them; a party of another project that
points at the area stops the part). That trial costs about what deleting the
area and its entries takes, without the room (not measured on its own; well below a part). The
room is not tried: its trial would end every seat of the room, 32 per seat (263 seats: about
8 400 statements), as costly as the removal the parts are there to avoid. A reference at the room
or its seat groups, or at a party named for the area, therefore still stops the last call, which
asks about the whole order after its deletes; the way back below takes the removal back then. A
part reads the seats before its order: a holder who left meanwhile (another order's settle, a
second call at the same time) makes the kernel refuse the unseat (`seat.not_holder`); the call
answers `projects.seats_changed` (409), nothing was written, and the next call reads anew. Each
part also writes the mark again and expects the area's version as it read it before the seats
(`expectVersions`, beside the caller's; the kernel compares an expected version only for an
object the order writes): a `cancel` that took the mark back and gave seats back meanwhile makes
the kernel refuse the part (`version.changed`), which the call answers as `projects.seats_changed`
as well, unless the caller gave that version itself.

**The way back.** `removeArea` with `cancel: true` (the rights of `removeArea`, with the right to
assign roles where the area is someone's only access, as for the parts) clears the mark as the module's account (with `expectVersions`, the area) and
gives the seats back as a settle of the areas would, as many as one change seats (132 at 85 each,
11 970), and as many as end within 3.5 s of the call (30 ms each). Where more are missing (an
area of 200 editors after two parts: 94, a cancel 1 s into its call gives back 83), the same order
attaches `NeedsRepair` to the project, and the repair queue's next run gives back the rest (a
further call with `cancel: true` gives back the next 132 at once). Until they are back, a change of
the area's entries settles them all and may meet `projects.too_large`. It answers `{area, project,
cancelled, seated, pending}`; on an area without the mark it only gives back missing seats. An area of 131 people (132 seats with the manager's, 5 438),
with or without a write entry, loses 20 seats in a part first, then goes with its 112 seats
(4 798): two calls (in earlier 0.8.0 pre-release builds, with a write entry, 263 seats: four to six calls). An area of
200 editors (201 seats, 7 784) loses 94 in parts (60 and 34 where no clock bounds them, some 30 to
40 a part on a host of two cores), then the last call deletes it. Every state
between two calls is a valid one: the area exists, marked, with fewer seats; its content stays in
its room until the last call moves it. What a part does not take away is refused at once with
`projects.too_large`, before anything is written: content to move and parties named for the area
that are too many even with the room's seats gone but the manager's (in a project of 11 parties:
43 items, 4 874 that way, or 10 parties named for the area; up to 42 items or 9 named parties go
once the parts have taken seats off). Move the content out and unname those parties first, a few
at a time, then call `removeArea` again.

**`guardArea`** (phase `before`) keeps an area in its project and an entry at its area
(`projects.area_moves`, 409), refuses every plain delete of an area by anyone but the module's
account, also of one without its room (`projects.use_operation`, 409: use `removeArea`; the
manager and administrators hold `delete` on areas only for the operation's check), a create or
update of an area that sets or clears `removing` (`projects.use_operation`, 409: the mark of an
area `removeArea` takes apart in parts), and a delete of an entry still linked to its
area (`projects.entry_linked`, 409: unlink `accessArea` first, in the same order, so that the
change reaches the rooms; a delete runs no unlink hook). The module's account passes the last three.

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
folder created as a clone (`clonedFrom`) lies afterwards only in the copy's project room; a cloned
project folder must be the only folder of the copied project (`projects.folder_fixed`).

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
  `projects:Folder` below the project folder and below a `projects:Folder` by default, at any
  depth, and it passes. A folder the module's account does not read is judged by the types the
  writer sees ([Reference policies](#reference-policies)): another module's folder moves freely
  below folders that are not the module's;
- on a project folder: a create or an attach of the type by anyone but the module's account is
  refused (`projects.folder_fixed`, 409, `params.op` `create` or `attach`), except for the project
  folder a clone of a project takes along (`clonedFrom`); `settleAccess` then refuses a cloned
  project folder that is not the only folder of its project (a clone of the folder alone, which
  hangs at the same project; `params.op` `clone`). Attaching the type to another object would make
  that object undeletable, as a project folder is never deleted on its own. A link or unlink at
  `project`, a link at `parent` and a delete are refused (`projects.folder_fixed`, 409); an update (its name) needs the project's manager or `write` on
  projects of an administrator (`projects.not_permitted`);
- on a folder: a link at `parent` to a folder outside the project folder of its project is
  refused (`projects.folder_moves`, 409). A folder moves with one link of its new parent with
  `"replace": true`: the kernel ends the link to the old parent in the same step and lets the
  folder's rooms follow the new parent before it checks that the folder lies in a room
  (`object.last_room`). A plain link beside the old parent is refused by the kernel
  (`cardinality.violated`), and unlinking the only parent of a folder that lies nowhere else first
  as well (`object.last_room`). The unlink the `replace` makes runs `guardFolder` as an explicit
  unlink: who manages the folder's project. Within the project, the link needs the same; into
  another project it needs who manages that one and is judged as hanging the folder in (below:
  its own rooms, the folders below it, and no default area of the first project in it,
  `projects.area_foreign`), so a move into another project needs whoever manages both (as
  `moveStep` for a step). The folder and its sub-folders follow their new parent into its rooms
  (another project's room, an area's room), for which the kernel asks `place` on
  `projects:Folder` in each room the folder does not lie in yet. No profile of people holds
  `place` (nor `remove`): a direct link is refused there by the kernel (`rights.denied`,
  `art: "place"`), and such a move goes through the operation `moveFolder`, which checks the
  caller as this hook does and then links the new parent as the module's account, which the hook
  lets through ([operations.md](operations.md#movefolder)). A `place` right of people would let
  them put any folder or dependency they read into the rooms of their projects, which no hook
  sees. A move within the rooms the folder lies in already (below another folder of the project
  room) stays a direct link. The same holds for an existing folder hung in from another room
  (made in an area's room, then hung below a folder of the project room): create it where it
  belongs instead (the kernel's route for sub-folders). A folder left without a parent at the end of an order is refused
  (`projects.folder_moves`, `checkFolders`). On a kernel without `replace`, a folder that lies in
  a room of its own as well may be unlinked first and then hung in anew, under the same rules
  (0.8.0-alpha.3; before, every unlink at `parent` was refused). Hanging a
  new folder in, a move and an update need the project's manager or an administrator of projects
  (`projects.not_permitted`); a folder hung in lies of its own only in rooms its new parent lies
  in, of any origin (`projects.folder_room`, 409). The kernel ends those own placements when
  `parent` is linked, since the folder lies there through its parent then (placements in other
  rooms stay, which is why they are refused); its route for sub-folders creates the new folder
  where the parent lies of its own, else through its whole, so in the project room. A folder hung in
  has only `projects:Folder`s below it (`projects.folder_plain`) and at most 200 sub-folders at
  all levels (`projects.too_many_folders`, 409), also one that got its type after its
  sub-folders; a folder moved within its project takes at most 200 sub-folders along as well
  (`projects.too_many_folders`: the kernel moves the placements of each, 4 to 5.7 s and 6 900 to
  8 400 statements for 200). Creating folders below a folder of a project cost about 250 statements each
  with the hooks (50 in one order: 12 543 statements, 7.7 s), most of it for reading the folders
  above with every sub-folder they list and the writer by type; the hooks now read the chain
  above with its end `parent` only and the writer alone. Create at most about 50 in one order
  (100 in one order ran past the kernel's limit of 10 seconds before); a link at `defaultArea` names an area of the same project (`projects.area_foreign`), and a link or unlink
  at `defaultArea` needs the manager or an administrator as well; detaching the type
  `projects:Folder` is refused (`projects.folder_type_fixed`, 409); a delete of a folder of a
  project needs the project's manager or an administrator of projects as well, or the module's
  account (`projects.not_permitted`): a profile given directly at the project room is not enough.

A folder is deleted directly or with `removeFolder`; its sub-folders go with it as parts, the
items it files stay. `removeFolder` refuses a folder with more than 150 sub-folders at all levels
(`projects.too_large`, 409, `params.max` 150): remove some of them first. Each sub-folder runs
`guardFolder`, which passes after one read when its folder is the one deleted ([Parts and
wholes](#parts-and-wholes)); before, each took about 140 statements and 0.1 s, and 50 sub-folders
ran past the kernel's limit on a loaded server. Measured on the kernel image of 0.13.0-beta.5, a
sub-folder deleted takes about 69 statements and 0.04 s: 200 took 8.0 to 8.3 s at moderate load,
too near the limit, so the bound is 150 (about 6 s), below the 200 a move takes along (about 40
statements and 0.02 s per sub-folder, 4 s for 200). The kernel's own work for each sub-folder
deleted stays, so a direct `delete` of a large tree (beyond about 150 sub-folders) may run past
the kernel's limit of 10 seconds for one call and be refused as a whole. The module does not bound a direct
delete (only `removeFolder` counts the sub-folders): delete large trees with `removeFolder`, part
by part. The placement rule `folderInArea` puts a folder with a default area in that
area's room, and its sub-folders with it.

### Who may assign roles

Naming someone in a party of a role with access, and setting a step's lead, grants or takes rights
through the module's account, so write on the project is not enough. It is allowed for:

- whoever a manager party of the project names (also through groups): a party in the manager
  role that names this project alone, the manager role alone, no area and one `who`, read as it
  was before the link or unlink the hook runs for (0.8.0-alpha.3; before, the holders of the seat
  `manager` of the project room);
- a holder of `projects:admin` at the project;
- the module's account itself.

A step's lead may also be set by a holder of the seat `members` of the project room. Where the
project has `leadMayHandOver` set to `true`, the step's current lead (a holder of the seat `lead`
of the step room, also through groups) may also set that step's lead with `setStepLead`, to hand
the step over; once it has left the seat, it no longer may. For `leadMayHandOver`, a missing value
counts as `false`; `createProject` takes it as a parameter. Whoever sets a step's lead (with
`setStepLead` or `stepLead` of `addStep`), the module's account aside, must in addition write the
step, as linking `stepLead` asked before the seats: a member whose role only reads the plan names
no lead, and neither does anyone the block of an archived project stops.

While no party of the project in the manager role names anyone and the seat `manager` of the
project room is empty as well, anyone who may write the project may assign roles. This covers the order
that creates a project, where the manager rule then checks the creator at the end of the order,
and a handover, which unlinks the earlier `who` first and so empties the seat. While no manager
party names anyone but someone still holds the seat `manager` (a manager party gone without its
hooks, as a part deleted with a whole on a kernel that runs no delete hooks for parts), only that holder (also through groups), an administrator
of projects and the module's account assign roles (0.8.0-alpha.3). For a step's lead, the module asks for write on the project
explicitly in that case, besides the write on the step. Neither an empty seat `manager` nor a
missing project room opens a project (0.8.0-alpha.3): the rooms are the module's
([reference policies](#reference-policies)), and a manager who takes itself off the seat (the
kernel lets every holder do that) still manages through its party, so nobody else claims the
project. Its write on the project and its parties came from the seat, though: until `repairAccess`
by an administrator of projects, or the next full settle of the project's seats, seats it again,
`handOverProject` and the writes at the parties refuse it (`projects.not_permitted`). The other
way round, a full settle of the seats (after a change of a party that names nobody, such as one
moving into an area, which needs no right to assign roles) never empties the seat `manager` while no
manager party names anyone: whoever holds it keeps it, so that such a change does not open the
project to anyone. Only `repairAccess` empties it then. No order
empties the manager party on the way: unlinking the manager's `who` or the manager party's role is
itself checked as a role assignment, on the parties as they were (step 1 above); its project is set
once and a filled party is not deleted; adding a manager party that replaces the default party is
checked before the default party goes (step 2), and marking a party `byDefault` needs the right to
assign roles (`guardParty` at an update, `settleAccess` at its create); and no party of the module
becomes a part of another module's object, deleted with it past `guardDelete`
([parts and wholes](#parts-and-wholes)). A party in an ambiguous state (two projects, two roles, an area) gives
nobody the right, and still keeps the project from counting as without a manager.

An agent a person invited holds the person's profiles only as a copy of their assignments; it
holds no seat. The check of who may assign roles asks for the seat or `projects:admin` without a mask,
so such an agent never assigns roles, also where it may write the parties: naming and taking out
people stays with the persons themselves, as granting rights does in the kernel.

A seat change that alters a derived reference (`projectManager`, `projectMembers`, `stepLead`)
writes the project or step; while another order holds a lock on it, the kernel refuses the change
with `lock.held`. A change that may leave seats over holds the project first ([the repair
queue](#areas)), so a change of a step's lead meets a lock on the project the
same way, also where it writes only the step.

Otherwise the order is refused with `projects.not_permitted` (404), `params.art: "assignRoles"` and
`params.end` naming the end. The check runs in the identity of the order, right after the
operation, and sees the parties and seats as the earlier operations of the order left them.

`projects:admin` counts only as an assignment without a mask at the project's room or a room above
it. A masked copy, such as an agent's read-only copy of a person's assignments, does not count.
This holds for every check of the module that names `projects:admin`.

### The manager rule

In `checkPlan`, when a project is created: every account that wrote it in the order (`by` of the
transaction hook), other than the module's own account, must be the project's manager (named by
the manager party), belong to a group named there (also through groups), or
hold `projects:admin` at the project;
otherwise `projects.not_permitted`. The check reads the groups, memberships and assignments as
they stand within the order, because rights count from the start of an order. It looks through at
most 500 groups of the caller (`projects.too_many_groups` beyond that).

### Deletes and the upgrade

**Copies (`clone`, 0.7.0).** The kernel creates every object of a clone in the rooms of the
operation (`projects` for `cloneProject`), fixed before any hook runs; it clones the whole before
its parts and runs, per object, its `before` hooks, its `create` and its `after` hooks, with the
flat parameter `clonedFrom`; links and content taken over run no link hooks. So `settleAccess` on
the create of a project builds the copy's rooms and seats as for a new project and
moves it into its project room, but gives the one who copies no default manager party (the cloned
parties come next). A cloned step, party or dependency moves into the copy's project room (a
dependency into the project room of its successor, the step it is a part of) and ends its
placement in `projects`: the copy already exists when a part's hook runs. A cloned step is a
create like any other plus its link: it gets its rooms and seats exactly as a new step does, and
no lead (seats are not cloned; 0.8.0 no longer takes over the first lead of the source step), so
its lead is set with `setStepLead`, as for a new step. A party seats its `who`, as linking `who` does. A party named for an area is emptied and
deleted: areas are not cloned, so it would name the source's area. The link of a dependency to
the predecessor's copy comes with that step, and `checkPlan` judges it on the end state.

**`guardDelete`** (phase `before`) refuses deleting a project, for everyone, an administrator of
projects and the module's own account included, with `projects.not_deletable` (409): projects are
archived, not deleted. Documents, mails and tasks in a project are deleted on their own. This
holds also when the right to delete comes through a type the project carries (the manager holds
`delete` on `OnHold` and `Archived`, administrators of projects on `NeedsRepair`): a plain delete of
the object deletes it whole, and `guardState` lets such a delete pass to `guardDelete`: the kernel
runs the `delete` hooks of every type an object carries, and of their supertypes, whichever type
gave the right (a detach runs only the hooks of the detached type). A part deleted along with a
whole of another module, or below a folder over the kernel's `parent`, runs these hooks as well,
with `deletedWith` naming the object deleted, and they judge it as a direct delete; a cascade over
the module's own part references (a step's dependencies with `removeStep`) runs none, by design
([parts and wholes](#parts-and-wholes)). It refuses
every plain delete of a step by anyone but the module's account with `projects.use_operation`
(409), naming `removeStep` (the manager and administrators hold `delete` on steps only for the
operation's check). Deleting the step room ends its seat. It refuses deleting a filled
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
`status` or a removal begun) is listed in `closedUnconverted`
(at most 50) and counted in `closedUnconvertedCount`. A project it cannot read is listed in `failedItems` (`{project, errorId}`) and left
out. A run that starts over ends in the same state.

**`repairQueue`** (schedule, `FREQ=MINUTELY`, as the module's account `projects:system`) does the
work, one project per run, in one order. It takes, by ID, first a project with an attempt marked
(filter `repairInProgress`), so that its mark does not grow old while another project is worked
on; then a project whose finding is still to be written (`repairFindings`); then a project
whose seats are open (`repairSeats`: reason "seats left for the queue", `position` empty or
starting with `core`, fewer than 5 `failures`, no `findingState`; in rounds: the first that has
not had its `turns`, then one run for the rest, see the seats above); then the queue (`repairQueue`: `NeedsRepair`
attached, fewer than 5 `failures`). A project past its core that ends a section while a project
with seats open waits gives way: it keeps its `position` without a mark (`yielded: true`), and the
queue comes back to it once no seats are open. A refused order takes back
everything a run wrote (the kernel aborts the whole order at its end, also when the code goes
on), so an attempt takes two runs. The kernel counts a run that ends in an error (also one whose
code answered success after a refused order) as a failure of the schedule's generator, and lets
the generator rest after three in a row (`state: resting`, until an administrator resumes it):
then the queue stops for every project. Only `lock.held`, `lock.expired`, `version.changed`,
`order.retry` and `tenant.busy` pass uncounted. So no run may fail for one project again and
again: a run takes the first project of the queue whose `NeedsRepair` the module's account may
write and delete (`may`), and passes over the others (at most 50 looked at per run), listing them
in `outOfReach` with `projects.out_of_reach`. Nothing can be counted at such a project, since
counting writes to it as well; it waits until its room hangs below `projects` again. A project
whose room lies below `projects` but which the module's account may not write all the same lies
in a room protected against writing (`protect`, kernel feature `room-protect`), the project room
itself or a room above it: the run passes it over the same way and lists it in `protected`
(`{project, room, errorId: "room.protected"}`, `room` the project's room) with `protectedCount`,
not in `outOfReach`. The kernel refuses every write in a protected room, the module's account and
its code included, so neither `NeedsRepair` (failures, `lastError`) nor the finding can be written
there: the run's answer, which the kernel keeps with the schedule's runs, is where the protection
shows, and `retryRepair` refuses with `room.protected` (400, `params.room`: the kernel lets a
module answer 400, 404, 409 or 422 only, and 403 becomes 400). The module asks no
`room-protection` of the kernel (it needs a later kernel than the module's `minKernel`): it reads
the project and its rooms, so a block an administrator gave the module's account on the project
would be listed the same way. Once the protection is lifted, the next run takes the project up
where it stood. Seats in an area room that is protected on its own (the project room not) are
refused within a work run: the run is taken back and counted as any failed attempt, and the
finding follows at the limit as below. A run refused
for another reason (a hook of another module, a lock) is followed by one that counts it (step 3),
so the failed runs never come three in a row.

1. A run that finds no `attemptAt` writes it (`phase: marked`). The attempt belongs to the
   minute after the mark, counted in whole minutes of the schedule (`ATTEMPT_MINUTE_SECS`): a run
   in the mark's own minute does nothing (`phase: waiting`), however late in that minute the mark
   was written.
2. A run in the minute after the mark does the work: the conversion (below) and the full
   reconciliation of `repairAccess` ([operations.md](operations.md#repairaccess)), with the room
   "General" and moving what lies of its own in the project room and is not of the plan into it,
   from `position`, within the budget. The project's core (rooms, its own placement) reads a
   bounded amount and has no position of its own; as long as the call wrote nothing, neither
   budget nor time stops it, so that every call gets past it. The seats of the project and its
   steps are brought in step as the hooks do, outside the budget; the project's seats in parts
   bounded by the time of the run (see the seats above): while some are left, the run ends at the
   core with `position` `core`. A party naming something that
   is no account or group takes no seat; `checkParties` refuses it in a role with access. A party
   naming an account is found through the project's `parties` and the account's `partyIn`, so
   neither a large project nor an account in many projects is read
   object by object. Done, it takes `NeedsRepair` off and the point `repair` out
   of the finding (`phase: done`). Cut short by the budget, it writes the position to `position`
   (`core` while the conversion or the core is not done: both find from what exists where they
   stand),
   halves `failures` (clearing `lastError` once none is left) and marks the next attempt in
   `attemptAt` (`phase: section`),
   so that the run of the next minute goes on from there. After a failure (`failures` above 0) it
   works in smaller pieces, one party per unit and a fifth of the budget, so that a project slow
   for its size is not given up.

   The kernel gives module code 10 s per call, the reads and the hooks of its writes included,
   the same for a schedule run and an operation; past that it ends the call with `module.timeout`,
   which takes the run back and counts toward the generator's rest. So a work run has a budget of
   its own (`QUEUE_BUDGET`, 100 writes; `repairAccess` keeps `BUDGET`, 50) and, once it wrote,
   starts no further unit after 1.5 s from its hold (`HELD_LIMIT`), whatever is left of the
   budget; one that wrote nothing yet starts none after 2 s (`HELD_HARD_LIMIT`), so that the hold
   a change of the project waits for stays at about 3 s (the seats above). A call of
   `repairAccess` that writes counts the same limits from its hold; one that only counts holds
   nothing and starts no unit after 3 s (`TIME_LIMIT`) or 4 s (`HARD_LIMIT`) from its start. Units
   that only read move the position on, so the next call goes on after them. A read is a tenth of a write in the budget but takes the
   kernel 12 to 15 ms on a test server, so a call also starts no unit after 250 reads
   (`READ_MAX`, some 3 to 4 s). A call aims at 5 s at most, half the kernel's limit. The limits are asked at
   the start of a unit: a unit that reserved its writes (a room and the placements it relies on)
   always runs to its end. Whether the writer manages the project
   or administers projects is read from the seat `manager`'s and the `projects:admin`
   assignments' side, not from the writer's groups: the writer is the holder itself, or a
   member of it, directly (two reads of IDs) or through groups among its members at any depth
   (up to 500 groups, as before). A holder that is no group (a person's account) has no members;
   a miss reads the memberships of the groups passed through and their members, so its cost
   follows the size of those groups, not the number of projects the writer takes part in. A known risk remains: every change of a party
   settles the seats of the project's rooms, the area rooms included, which reads all parties of
   the project; a large project costs more per party.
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
`{project: null, outOfReach}` when nothing it reaches waits (with `protected` and
`protectedCount` when it passed over projects in protected rooms). A call by an account that may not create rooms in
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
`Archived`; a type the project carries already stays), then `status` cleared. The hooks of the
new version treat both forms alike meanwhile. A closed project is not converted.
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
