# Types

The module declares the types of the namespace `projects:` in `i3cm/types/projects.ts`: the
project, its steps and their dependencies, its parties and the catalog of roles they take
(`Party`, `RoleKind`), its folders (`ProjectFolder`, `Folder`, subtypes of the kernel's
`base:Folder`), its access areas (`Area`, `AreaAccess`), and four types attached to a project for its state (`OnHold`, `Cancelled`,
`Archived`) and for work still to do (`NeedsRepair`). `i3cm/index.ts`
re-exports them, so other modules can declare references to them. How types,
references and decorators work in general is in the kernel's
[types.md](https://github.com/i3cm-org/i3cm-base/blob/main/docs/developer/types.md).

Nothing freezes a project, its parties, steps, dependencies or areas while the project lives: a
plan is a living record, and a finished project is archived (`Archived` attached). An archived
project can then be closed for good with `archiveProject`: the module's account `clerk` freezes it,
and the kernel freezes its parts with it ([operations.md](operations.md#archiveproject)). The hook
`guardFreeze` refuses every other freeze of the module's types; roles of the catalog are never
frozen. Up to 0.5.x project, step and dependency carried `@noFreeze`; from 0.6.0 only
`NeedsRepair` does, as work still to do: a project is not closed while it hangs there.

From kernel 0.13.0-beta.1 on, a closed project no longer keeps from deletion what it or a part
points to: references held by frozen objects do not count. Only a role a party has stays, through
`guardRole` (`projects.role_in_use`); on earlier kernels the kernel kept every target at a data
end of a closed project (`object.frozen`) ([operations.md](operations.md#archiveproject)). A live
project does keep its targets: a delete keeps the object's links, and a reference from a live
object protects its target (`object.referenced`), so an account or group that a live party names
at `who`, or that leads a step, is not deleted while the project names it. The records of who
attached a state type (`heldBy`, `cancelledBy`, `archivedBy`) are `@weak` (kernel feature
`weak-references`, kernel 0.13.0-beta.2 on; the module needs 0.13.0-beta.3): they protect no
target, and deleting the account ends the link.

Cloning (`clone`, kernel 0.13.0-beta.1 on; [cloneProject](operations.md#cloneproject)): a project
is copied with its steps, dependencies and parties, and the module's create hooks build the copy's
rooms, seats and access. So the references to the source's rooms are `@noClone`
(`Project.room`, `attachedRoom`, `generalRoom`, `Step.room`, `attachedRoom`: each room takes one
such link), and so are the attachments of project and steps, the references derived from seats
(`projectManager`, `projectMembers`, `stepLead`), and `Project.removal`. `OnHold`, `Cancelled`, `Archived` and `NeedsRepair` are
`@noClone`: a copy is active. `Area` and `AreaAccess` stay `@notClonable` (`object.no_clone`;
left out of a project's clone, with the parties named for an area). The project folder and its
folders are cloned with the project, without what they file (`base:Folder.items` is `@noClone`
in the kernel) and without their default area (`Folder.defaultArea`, `@noClone`)
([decision 0024](../decisions/0024-live-references-protect-and-no-clone-yet.md)). A role of the
catalog (`RoleKind`) may be cloned; its `key` is unique, so the clone names a new one.
`@notClonable` and `@noClone` are inherited: a subtype of one of these types, also one of another
module, is not cloned either, and its state types are left out the same way.

## `projects:Project`

| Attribute or reference | Type | Meaning |
|---|---|---|
| `name` | string, indexed | required |
| `description` | Markdown text | optional |
| `status` | `planned`, `active`, `on_hold`, `done`, `cancelled`, `archived`, indexed | deprecated, optional: new projects leave it empty, and `createProject` refuses it. Projects of earlier builds keep it until they are converted; until then `on_hold`, `cancelled` and `archived` here count as the state type of that name ([hooks.md](hooks.md#project-state)). `resumeProject`, `cancelProject` (ending a hold) and `reopenProject` clear the value they end |
| `room` | reference to `base:Room`, end `roomProject`, `0..1` | the project room, below `projects` (below `projects/archive` while archived); set by the module only |
| `attachedRoom` | reference to `base:Room`, end `attachedOfProject`, `0..1` | the project's read room below `projects/attached`, where attached items lie for reading; set by the module only |
| `parties` | the parties of the project (end of `projects:Party.partyProject`) | who takes part, and in which role; see [Parties and roles](#parties-and-roles) |
| `projectManager` | references to carriers (accounts or groups), end `managedProjects` | derived from the seat `manager` of the project room (`@seat`), read only (`attribute.derived`): who holds it. The module seats the filled party of the role `projects:manager` there |
| `projectMembers` | references to carriers, end `projectMemberships` | derived from the seat `members` of the project room, read only: every filled party of a role with access `read` or `write` other than the manager's |
| `leadMayHandOver` | boolean, optional | `true`: a step's current lead may set the step's lead with `setStepLead` itself and so hand the step over ([hooks.md](hooks.md#who-may-assign-roles)); missing means `false` |
| `attachments` | references to any object, end `attachedToProjects` | items shared with the project for reading, frozen ones (a mail) included; see [operations.md](operations.md#attaching) |
| `removal` | text, optional | set by the module only, by the removal of projects in earlier builds; projects are no longer removed and nothing sets it any more. Cleared when the project leaves the archive; see [operations.md](operations.md#versions). Missing on projects that no removal has begun, also those from before 0.5.0 |

## `projects:Step`

| Attribute or reference | Type | Meaning |
|---|---|---|
| `name` | string, indexed | required |
| `description` | Markdown text | optional |
| `stepProject` | reference to `projects:Project`, end `steps`, `@partOf` | the project; the step is deleted with it |
| `start`, `finish` | calendar days, indexed | required; both inclusive |
| `milestone` | boolean | a milestone starts and finishes on the same day |
| `status` | `planned`, `active`, `done`, `cancelled`, indexed | required |
| `progress` | integer, percent | 0 to 100, written by hand; the Gantt chart shows a done step as complete |
| `stepLead` | references to carriers, end `ledSteps` | derived from the seat `lead` of the step room (`@seat`), read only (`attribute.derived`): who leads the step. Set with [setStepLead](operations.md#setsteplead) or `stepLead` of `addStep` |
| `room` | reference to `base:Room`, end `roomStep`, `0..1` | the step room, directly below the project room; set by the module only |
| `attachedRoom` | reference to `base:Room`, end `attachedOfStep`, `0..1` | the step's read room, directly below the project's read room; set by the module only |
| `attachments` | references to any object, end `attachedToSteps` | items shared with the step for reading, as at the project |

The four room references are `0..1`. The hook `settleAccess` sets them, as the module's account,
in the order that creates the project or first links the step to its project, whether that order
comes from `createProject`, `addStep` or a plain create through the API. Every room the module makes
has a kind of the module with seats ([Room kinds and seats](#room-kinds-and-seats)); the module
keeps no groups for access
([decision 0026](../decisions/0026-seats-of-room-kinds-replace-the-modules-groups.md)); from 0.9.0
also no group `archived`: a completed project is protected by the kernel
([decision 0027](../decisions/0027-completed-projects-are-protected-rooms.md)). The
reference `stepRooms` of version 0.4.0 is gone; the room tree alone links a project to the rooms
of its steps.

## Room kinds and seats

The module declares six room kinds (kernel features `room-kinds` and `seats`). A room gets its
kind when the module creates it; every seat is filled by the module only (`fill: "operation"`),
as the parties and the access of their roles say. A seat is a group of the kernel in its room with
an assignment of each of its profiles there.

| Kind | Room | Seat | Profiles | Holders |
|---|---|---|---|---|
| `projects:project` | the project room | `manager` | `manager` | the filled party of `projects:manager` |
| | | `members` | `member` | every filled party of a role with access, but the manager's |
| | | `participants` | `planReader` | the manager, the members and every step's lead |
| `projects:general` | the room "General" | `editors` ("Editors") | `contributor` | every filled party of a role with access `write` |
| `projects:step` | a step room | `lead` | `lead` | the step's lead |
| `projects:attached` | the project's read room | `informed` ("Informed") | `attachedReader` | the manager, the members |
| `projects:stepAttached` | a step's read room | `informed` ("Informed") | `attachedReader` | the step's lead |
| `projects:area` | an area room | `manager`, `informed` ("Informed"), `editors` ("Editors") | `manager`; `member`; `contributor` | the manager; parties whose role reads in the area; parties whose role writes there |

A seat is a role at a room, not a right: it carries every profile its role needs, and a person
sits on the one seat of their role there (0.8.0). An editor of an area sits on `editors` only,
not on `informed` as well (`contributor` reads everything in the room as `member` does); someone
in a read role and a write role there sits on `editors`, and the manager on `manager` only. The
rule is per holder: a person named directly by a read party and through a group by a write party
sits on both. A role whose access in an area changes from write to read moves its people down,
unseated first; from read to write it moves them up, each person's unseat and seat together (in
the same order, or both with the repair queue), so nobody is without a seat of the room meanwhile.
In earlier 0.8.0 pre-release builds the seats were named `readers` and `writers`, and an area's
writers sat among its readers as well; an upgrade from such a build is refused while the tenant
has projects (`projects.upgrade_unsupported`).

The kernel lets any holder leave a seat; the next change of the project's parties, or
`repairAccess`, seats it again where the parties still name it. A tenant administrator who may
grant can assign a seat's profile directly at a room: that gives its rights, not a seat.

## `projects:Dependency`

| Attribute or reference | Type | Meaning |
|---|---|---|
| `successor` | reference to `projects:Step`, end `predecessorLinks`, `@partOf` | the later step; the dependency is deleted with it |
| `predecessor` | reference to `projects:Step`, end `successorLinks` | the earlier step |
| `kind` | `finish_start` | required; the only kind |
| `lag` | integer, days | optional, default 0; negative for an overlap |

The successor starts at the earliest on the day after the predecessor finishes, plus the lag. The
full set of rules is in [hooks.md](hooks.md#schedule-rules).

## State types

Each is attached to a project (`@requires(projects:Project)`) and taken off again; while attached it
is the record of when, by whom and why, and once taken off the project's versions keep it. The
operations set the time from the clock and link the caller's account; a direct attach gives the
time and may leave the account out (the project's versions name it in any case). Why so:

- The times are `DateTime` (a point in time, stored in UTC): the kernel has no local date-time,
  and when something was decided is an instant.
- The names differ per type (`heldSince`, `cancelledAt`, `archivedAt`, …): a name may occur only
  once within a module, and the named filters on `projects:Project` read them by name.
- Who (`…By`) is optional: a required reference must be linked in the same order as the attach,
  and the hook `guardState`, which runs before the attach, cannot check it. Since 0.6.0 the hook
  `settleAccess` links it, right after the attach and in the same order, as the module's account,
  to the account that attached the type, for the operations and for a direct attach alike; the
  caller does not link it (a second link is refused at the end of the order). Attaches by the
  module's accounts name nobody.

`projects:Archived` marks a **completed** project ("Complete", `closeProject`), not an archived
one: the name comes from earlier versions, and projects frozen under 0.8.0 carry the type, so it
stays. A project archived for good ("Archive", `archiveProject`) carries `Archived` and is frozen.

| Type | Attributes and references | Attached by | Taken off by |
|---|---|---|---|
| `projects:OnHold` | `heldSince` (date-time, required), `heldBy` (carrier, end `heldProjects`, optional; the module links the account that attached it, none for an invited agent's account, which the module does not read), `holdReason` (Markdown, optional) | `holdProject`, or directly; only on a project that is neither cancelled nor archived | `resumeProject` (directly only with `heldBy` unlinked in the same order, which needs `write` on the type: only the module's accounts) |
| `projects:Cancelled` | `cancelledAt`, `cancelledBy` (end `cancelledProjects`; empty for an invited agent's account, as at `heldBy`), `cancelReason` | `cancelProject` (which ends a hold), or directly; not on an archived project, directly not on one on hold | nobody: work goes on in a copy |
| `projects:Archived` | `archivedAt`, `archivedBy` (end `archivedProjects`; empty for an invited agent's account, as at `heldBy`), `archiveReason`, `protectedAt` (date-time, optional, from 0.9.0: set by the module in the order that first protects the project's rooms; an archived project without it gets the protection from the repair queue, one with it whose project room is no longer protected counts as reopened), `freezingSince` (date-time, optional, from 0.9.0-alpha.2: set by the first call of `archiveProject`, which lifts the protection for the freeze; cleared when the freeze is done or taken back) | `closeProject`. Attaching it directly is refused for the project's manager (`rights.denied`, 404, by the kernel), so people complete a project through `closeProject`; the module's accounts attach it when converting an earlier build | `reopenProject` (the protection stops the manager's own `delete`; `archivedBy` goes in the same order, as at `OnHold`) |
| `projects:NeedsRepair` | `repairReason` (string, required), `failures` (integer), `lastError` (string), and the queue's own bookkeeping (`attemptAt`, `position`, `findingState`, `turns`, `yieldedAt`; `seatsFrom`, `unseatsFrom`, `unseatsLeft`: where its reading of seats and its sweep for unseats go on; `unseatsLeft` 1000 right after a change means a full round, not 1000 areas, and the round's first run sets it to the areas still to read); `@noFreeze` | an administrator of projects or the module's account | the same |

`state()` is the progress of the steps, overlaid by the state types in this rank: on hold, then
cancelled, then archived; the last one wins, and a frozen archived project is `closed`. Cancelling
does not stop anyone from writing; archiving does ([architecture.md](../architecture.md#archive)).
The rules for attaching and taking off are checked by the hook `guardState`
([hooks.md](hooks.md#project-state)).

## Parties and roles

Who takes part in a project is data: one `projects:Party` per person, group or organisation and
role. The roles come from a catalog, `projects:RoleKind`, kept in the module room
`projects/roles`.

### `projects:RoleKind`

| Attribute | Type | Meaning |
|---|---|---|
| `key` | string, indexed, unique in the tenant (a second role with the same key: `value.not_unique`) | with a namespace: `projects:manager`, `tenant:surveyor`, so that roles of modules and of the tenant do not collide |
| `label` | string, indexed | the name people see |
| `access` | `none`, `read`, `write` | what a filled party of the role reaches in its project: nothing; reading everything in the project room, its room "General" and its step rooms (profile `member`); the same, and creating and writing documents and tasks in "General" (profile `contributor` there). An area entry may give the role other access in an area ([areas](#areas)). The project, its plan, its parties and its state are written by the manager and administrators of projects only, whatever the role. Fixed once a party has the role, and a role parties have is not deleted (`projects.role_in_use`) |
| `cardinality` | `one`, `many`, optional | `one`: at most one party of the role per project (filled or not). Missing means many |
| `minimum` | integer, optional | filled parties of the role every project needs. Missing means none. It applies to every project of the tenant, so a tenant role with a minimum makes every project name someone in it |

The module brings three roles and puts them into the catalog when it is activated (lifecycle hook
`setupRoles`), when it is upgraded, and whenever it needs one that is missing:

| Key | Access | Cardinality | Minimum | Seats in the project's rooms |
|---|---|---|---|---|
| `projects:manager` | write (profile `manager`) | one | 1 | `manager`, `participants`, read room `informed` |
| `projects:member` | read | many | – | `members`, `participants`, read room `informed` |
| `projects:contributor` | write | many | – | as a member, and `editors` of "General" |

Their key, access, cardinality and minimum are changed, and the roles deleted, by the module's
account only (`projects.module_role`); their label may be changed. Other modules and the tenant add
roles of their own (profile `admin` creates, writes and deletes in `projects/roles`); a filled
party of a role with access takes the seats its access gives.

### `projects:Party`

| Attribute or reference | Type | Meaning |
|---|---|---|
| `partyProject` | reference to `projects:Project`, end `parties`, `@partOf` | the project; a change of a party is a change of the project (a new version, kind `part` for its transaction hooks), and a party takes the rights the caller has on the project. Set once: a party stays in its project until it is deleted, and only who writes the project or may assign roles there adds a party to it ([reference policies](hooks.md#reference-policies)) |
| `role` | reference to `projects:RoleKind`, end `roleParties` | required; one at a time: unlink the old role before linking another (`projects.one_role`) |
| `who` | reference to any object, end `partyIn`, optional | who fills the role: an account, a group, a person, a company. Empty is a role not filled yet: it gives nobody access. A role with access needs an account or a group here (`projects.party_needs_account`) |
| `from`, `until` | calendar days, optional | describe only; they change no rights. Deleting the party ends the access |
| `note` | Markdown text, optional | describes only |
| `area` | reference to `projects:Area`, end `areaParties`, optional | an area of the same project: the party takes its role in this area only, not in the project (`projects.area_foreign` for another project's area). Never for the manager (`projects.area_manager`). It counts for no cardinality or minimum of the project |
| `byDefault` | boolean, optional | set by the module on the manager party it gives the creator of a project that names no manager; a manager party added to the project later replaces it rather than standing beside it, which needs the right to assign roles; setting it needs the module's account or the right to assign roles (`guardParty`), clearing it is free |

A party lies in the project room. The manager creates, writes and deletes parties (profile
`manager`), administrators of projects in every project (profile `admin`), the archived one
included. Naming someone in a role with access needs the right to grant at the project; a filled
party of a role with access is emptied (`who` unlinked) before it is deleted or moved to another
project, in the same order. The manager hands the project over with `handOverProject`.
How access follows the parties is in [hooks.md](hooks.md#parties).

## Folders

From 0.8.0 the module's folders are the kernel's folders (`base:Folder`, kernel feature
`folders`): a tree of structure that files items (`items`) without becoming their whole, and that
the kernel serves under `/v1/folders`. Access does not come from a folder but from the rooms an
item lies in; a folder can name an area for that ([below](#areas)).

### `projects:ProjectFolder`

The module's folder type (`folderTypes` in `i3cm/module.ts`), a subtype of `base:Folder`. Every
project gets one when it is created, named after the project; it is the root of the project's
folders.

| Attribute or reference | Type | Meaning |
|---|---|---|
| `project` | reference to `projects:Project`, end `projectFolder` (0..1), `@partOf` | the project; set by the module. A project folder is created by the module only, or along with a copy of its project (the type is not attached to other objects); it stays with its project, is not hung below another folder and is not deleted on its own (`projects.folder_fixed`); the manager and administrators of projects rename it |

### `projects:Folder`

A folder below the project folder, a subtype of `base:Folder`. Folders form a free tree through
the kernel's `base:Folder.parent` (`@partOf`, end `children`); being parts, they lie in the
project room and need no room of their own.

| Attribute or reference | Type | Meaning |
|---|---|---|
| `defaultArea` | reference to `projects:Area`, end `defaultFolders`, optional, `@weak`, `@noClone` | an area of the same project (`projects.area_foreign`). The placement rule `folderInArea` puts the folder, with its sub-folders, in the area's room as well, and `fileItem` places what is filed into the folder there. Removing the area ends the link |

Inherited from `base:Folder`: `name`, `parent`, `items` (`@weak`, `@noClone`, any type, end
`_folders`) and `compartment`. A folder stays below the project folder of its project
(`projects.folder_moves`); the manager and administrators of projects create, move (directly
within the rooms a folder lies in, else with `moveFolder`, also into another project they
manage), rename and delete folders (`removeFolder` or a plain delete: its sub-folders go with it
as parts, the filed items stay). Who may write a folder files items into it. The profiles name
`projects:ProjectFolder` and `projects:Folder`, never `base:Folder`: a right on a folder type
covers the `base:Folder` part of its objects (kernel feature `folders`), and one level down the
`base:Folder` part of the sub-folders of folders that carry it, never of another module's folders.
Deeper levels need a right on `base:Folder` or on the folder type there; since every folder of a
project carries `projects:Folder` itself, the profiles reach the whole tree without one. A folder
of the project is created as `projects:Folder`, lying of its own only in rooms its parent lies in
(`projects.folder_room`): the project room, or an area's room its parent lies in. The kernel's
route `POST /v1/folders/{id}/children` does so by default below the project folder (its folder
type names `children: "projects:Folder"`) and below every `projects:Folder`, at any depth: the
route creates the new folder where its parent lies of its own, else where the parent lies through
its whole (the project room), and the kernel ends that own placement once `parent` is linked,
since the folder lies there through its parent then. A plain `base:Folder` or another
module's folder is not hung below the module's folders (`projects.folder_plain`), a folder hung
into a project has only `projects:Folder`s below it (`projects.folder_plain`) and at most 200
sub-folders at all levels (`projects.too_many_folders`), and the type `projects:Folder` is not
detached (`projects.folder_type_fixed`).

The kernel ends a folder's own placements in the rooms its parent lies in only when the folder is
created in the same order that links it. Hanging an existing folder below a folder of a project
whose rooms it does not lie in yet is placing it there: the kernel asks for the right `place` on
`projects:Folder` in those rooms, for the folder and every sub-folder that follows it. No profile
of people holds it: such a direct link is refused with `rights.denied` (`art: "place"`). A move
of a folder of a project into rooms it does not lie in yet (below a folder in an area, or into
another project) goes through `moveFolder`, which checks the caller and links as the module's
account ([operations.md](operations.md#movefolder)); a folder made of its own in another room
is not hung in, it is created where it belongs instead. A folder made of its own in an area's
room and never hung in is content of that area, and `removeArea` asks for `moveContent` for it.
The same holds for a dependency, a part of its successor: hung at another successor it would
follow that step into its step room, so the successor is changed by deleting the dependency and
adding a new one.

## Areas

An area divides a project's content by access ("Costs", "Reports", "Letters"): each has a room of
its own and may carry access rules. Areas do not nest and inherit nothing from each other. Content
without an area lies in the project's room "General" (`generalRoom` of the project, below the
project room, built with the project). An area room has the kind `projects:area`; its seats carry
the access ([Room kinds and seats](#room-kinds-and-seats)).

### `projects:Area`

| Attribute or reference | Type | Meaning |
|---|---|---|
| `areaProject` | reference to `projects:Project`, end `areas`, `@partOf` | the project; whoever reads the project sees the area's name, whatever access they have inside it. An area stays in its project (`projects.area_moves`) |
| `name` | string, indexed | |
| `room` | reference to `base:Room`, end `roomArea` | set by the module: a room of its own below `projects/folders`. The area lies in it, and documents, mails and tasks are filed into the area by placing them there; they never become parts of the area or the project |
| `removing` | boolean, optional | set by `removeArea` only (`guardArea` refuses it to anyone else, at a create or an update, `projects.use_operation`): the area is being removed in parts, and the hooks seat nobody new in its room until the last call deletes it; nothing links into it meanwhile (`projects.area_removing`); `removeArea` with `cancel: true` clears it. `@noClone` (areas are not cloned anyway) |

### `projects:AreaAccess`

| Attribute or reference | Type | Meaning |
|---|---|---|
| `accessArea` | reference to `projects:Area`, end `accessEntries`, `@partOf` | the area; an entry stays at its area (`projects.area_moves`) and is unlinked from it before it is deleted (`projects.entry_linked`) |
| `accessRole` | reference to `projects:RoleKind`, end `areaAccessEntries` | the role |
| `access` | `none`, `read`, `write` | the role's access in the area, instead of the access it has in the project: narrower (`none` for a role that reads the project) or wider (`read` for a role without access to the project) |

Rights are only ever added: someone in two roles has the wider access, and an entry `none` only
leaves out what the entry's role would give. The manager reaches every area; an administrator of
projects manages areas and entries but does not read their content. Areas are created by the
manager (profile `manager`) and by administrators of projects; creating an entry, like naming
someone in a role, needs the right to grant at the project. An area is deleted through
`removeArea` ([operations.md](operations.md#overview)). How the rooms follow is in
[hooks.md](hooks.md#areas).

## Named filters

| Filter | Type | Where |
|---|---|---|
| `activeProjects` | `projects:Project` | open projects: neither `Cancelled` nor `Archived` attached nor the deprecated `status` `cancelled` or `archived`, and not done (a step planned or active, or none done); on hold counts as open. The Gantt chart's project list |
| `openSteps` | `projects:Step` | `status in ('planned', 'active')` |
| `doneSteps` | `projects:Step` | `status = 'done'` |
| `closedSteps` | `projects:Step` | `status in ('done', 'cancelled')`; offered for views, the module does not use it |
| `archivedProjects` | `projects:Project` | `archivedAt.exists() or status = 'archived'`; offered for views |
| `withSteps` | `projects:Project` | `steps.exists()`: projects with a step |
| `withStartedSteps` | `projects:Project` | `steps.status in ('active', 'done')`: projects with a step begun or done |
| `withOpenSteps` | `projects:Project` | `steps.status in ('planned', 'active')`: projects with an open step |
| `withDoneSteps` | `projects:Project` | `steps.status = 'done'`: projects with a done step; offered for views |
| `rolesWithMinimum` | `projects:RoleKind` | `minimum > 0`: the roles `checkParties` counts in every project |

A filter on `projects:Project` reads the attributes of the state types by name; they are absent
where the type is not attached. `projectState` asks `withSteps`, `withStartedSteps` and
`withOpenSteps` for one project at a time (one object each, by ID), so that computing the progress
does not read all its steps. A step's `status` is required, so the filters need no case for a step
without one. No hook binds a filter any more.

## Attached tasks and documents

Tasks (`tasks:Task`, `tasks:Deadline`) and documents (`dms:Document`, `dms:Rendition`) carry their
own reference `concerns`, which may point to a project or a step. The views show them in the tabs
*Tasks* and *Documents*. An item that can no longer change its own references, because it is
frozen, is attached from the project's or step's side through `attachments` instead.

- Items linked at `attachments` get a placement of the module's own in the read room of the
  project or step from the hook `settleAttachments`; unlinking takes back only that placement
  (**built**).
- A link at `concerns` alone places nothing in a read room: the kernel has no placement rule over
  this polymorphic end ([decision 0015](../decisions/0015-attachments-placed-only-by-the-module.md)).
- [operations.md](operations.md#fileitem) explains `fileItem`, which attaches an item and also
  places it in the project or step room, where the project's people work on it.
