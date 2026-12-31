# Setting up the module in a tenant

> **Status:** 0.7.1 for kernel 0.13.0-beta.3 (features
> `blockers`, `clone` and `weak-references`), after 0.6.1 (kernel 0.13.0, 0.13.0-alpha.1 or later,
> which brings transaction hooks), 0.6.0 (folders) and 0.5.0. 0.7.0 adds live references that
> protect their target, weak records of who changed a project's state, and copies of projects
> (`cloneProject`); 0.7.1 makes its hooks and `removeStep` cheaper. 0.7.0 is unit-tested and has
> passed its runtime checks, except those under the known limitation below, on a kernel
> 0.13.0-beta.3 test tenant, fresh and upgraded from 0.5.0; 0.7.1 is unit-tested and has passed its runtime checks on a kernel
> 0.13.0-beta.4 test tenant, fresh and upgraded from 0.5.0, without a timeout.
> Its access hooks, the removal of steps in sections, the repair of drifted access
> (`repairAccess`) and the upgrade from 0.4.0 (`upgradeAccess`) are built: on such a kernel it
> creates, changes, moves, archives and reopens projects, and creates, changes, moves and removes
> steps, keeping their seats. Projects are archived, never deleted. For production use
> 0.4.0 ([tag v0.4.0](https://github.com/i3cm-org/i3cm-projects/tree/v0.4.0)) on the kernel 0.11
> line.
>
> **Known limitation:** on kernel 0.13.0-beta.3 and the betas after it, operations that write or
> check many objects in one request (creating a project with many parties, copying a project with
> many steps or a step with many dependencies, adding a dependency to a step that has many, the
> first call of `removeStep` for a step with many dependencies) can exceed the kernel's time limit
> for module code and answer `module.timeout`; nothing is written then. 0.7.1 makes this rarer, not
> impossible: its hooks read each object about once instead of once per dependency, and
> `removeStep` deletes at most 16 dependencies per call. How large a case still fits depends on the
> kernel's cost per read and write, which is expected to drop with a later kernel. Create a project
> with fewer parties and add the rest afterwards, copy smaller projects, and remove dependencies
> before removing a heavily linked step.

A tenant administrator activates the module and assigns three of its profiles. The rights of the
people who work in projects follow from the data: the module seats whoever is named as manager,
member or lead on the seats of each project's rooms, and the kernel assigns the seats' profiles. How
profiles, rooms, groups and assignments work in general is in the kernel's
[tenant administration guide](https://github.com/i3cm-org/i3cm-base/blob/main/docs/tenant-admin/README.md)
and [profiles-and-rights.md](https://github.com/i3cm-org/i3cm-base/blob/main/docs/tenant-admin/profiles-and-rights.md).

This page describes version 0.7.1 of the module, for kernel 0.13.0-beta.3 or later. Its status
and known limitation are in the box at the top of this page.

## Activating

```sh
curl -X POST -H "Authorization: Bearer $TOKEN" "$SERVER/v1/modules/projects/activate"
```

Activation needs `tasks` and `dms` active (they are, in every tenant). It creates the rooms
`projects`, `projects/archive` and `projects/attached`, the module's profiles and its account
`projects:system`. It assigns no profile to people.

## Who gets which profile

The tenant administrator assigns these three:

| Profile | Assign to | Grants |
|---|---|---|
| `directory` | everyone who works with projects | read accounts and groups (`base:Carrier`) in the root room, so that people can be named as manager, member or lead; without it nobody can link a member |
| `planner` | people who start projects; includes `directory` | create projects in `projects` (the module creates their project folders; a copy of a project is `cloneProject`, run by its manager). A planner must name itself or one of its groups (also through groups) as manager, or the module refuses the project; the rest follows from `manager` |
| `admin` | the people who look after all projects; includes `directory` | read, write and create projects, steps and dependencies in the module room, create project folders (for a direct copy of a project), delete steps, folders, areas and dependencies, freeze projects, read the rooms there; name anyone as manager, member or lead; keep the catalog of roles, which is also the right `repairAccess` asks for; reopen and close any project with `reopenProject` and `closeProject`; steps and areas are deleted only through `removeStep` and `removeArea`, projects never, and a project is frozen only through `closeProject`; tasks and documents in the project rooms only as far as other profiles allow |

The others belong to the seats of the module's rooms. Every room the module makes has a kind
(project room, "General", step room, read rooms, area room), and each kind has seats; the module's
account seats the parties there, and the kernel keeps a group per seat in the room with the
seat's profiles assigned. You do not set up these groups; you can see them, and who holds each
seat, at the room. A seat is a role at a room, not a right: it carries every profile its role
needs, and a person sits on the one seat of their role there. In an area room, whoever writes sits
on "Editors" (`editors`) only, whoever reads on "Informed" (`informed`) only, and the manager on
"Manager" (`manager`) only. The rule is per account or group a party names: someone named directly
by a party that reads and through a group by a party that writes sits on both. When a role's
access in an area changes between read and write, its people move from one seat to the other:
from write to read the write seat goes first and the read seat may follow a minute or two later
with the repair queue. **Until then those people do not see the area at all**: whoever you set
from write to read loses the area at once and gets it back, to read, with the queue's next run
(about one to two minutes; in a large project, or with several changes waiting, longer). Tell them,
or make such changes when nobody needs the area. From read to write each person's old and new seat
change together, so nobody is without a seat of the area meanwhile, and such a promotion is never
refused for its size: some 20 to 25 people move at once, the rest with the queue, about 10 a
minute on a small server (100 people: about 9 minutes); until their turn they keep reading. The
profiles are ordinary profiles: someone who may grant can also assign one at a room by hand,
which gives its rights but no seat, and the module neither makes nor ends such an assignment.

| Profile | Seat | Holders | Grants there and below |
|---|---|---|---|
| `member` | project room `members`; area room `informed` | every filled party of a role with access, other than the manager's; in an area, the parties whose role reads there | read everything in the project room and its step rooms |
| `contributor` | "General" `editors`; area room `editors` | the parties of a role with access `write` (`projects:contributor` and the tenant's own such roles) | read everything in the project room and its step rooms (in an area room everything there); create and write documents, tasks and deadlines; from 0.8.0 file into the project's folders that lie in its area rooms (write on `projects:Folder`; renaming, moving and the default area stay with the manager) |
| `manager` | project room `manager`; area room `manager` | the party in the role `projects:manager` | read everything; write the project; create, write and delete its parties; create and write steps and dependencies; create, rename, move and delete the project's folders (`projects:Folder`; rename the project folder); delete steps, areas and dependencies (steps and areas through `removeStep` and `removeArea`); freeze the project, which counts only as the check of `closeProject`; create and write documents, tasks and deadlines |
| `lead` | step room `lead` | the step's lead (set with `setStepLead`) | read everything in the step room; write the step; create and write documents, tasks and deadlines |
| `planReader` | project room `participants` | the manager, the members and every step's lead | read projects, steps and dependencies, nothing else; so a step's lead reads the whole plan but not the rooms of other steps |
| `attachedReader` | project's read room `informed`; step's read room `informed` | the manager and the members; the step's lead | read documents, renditions, images, tasks and deadlines attached to the project or step |
| `archived` | none: a group of the module's own, `projects:<project id>:archived`, at the project room and every area room, only while the project is archived | every holder of a seat of the project's rooms, and whoever holds a seat profile directly at one of them | a block: nobody taking part writes, creates or deletes in the project's rooms |

Rights on a whole apply to its parts, so whoever reads or writes a project reads or writes its
steps and dependencies. Members also read the groups, memberships and assignments in the project
room, so they see who takes part. Who leaves a party (its `who` unlinked, or the party deleted),
or stops leading a step, loses the seat and with it the rights from the project when the order
ends. `projectManager`, `projectMembers` and `stepLead` show who holds the seats; they cannot be
linked by hand.

### Parties and the catalog of roles

Who takes part in a project, and in which role, are its parties (`projects:Party`). The roles are
a catalog (`projects:RoleKind`) in the module room `projects/roles`. The module brings
`projects:manager` (writes, exactly one per project), `projects:member` (reads) and
`projects:contributor` (reads, files documents and tasks); an administrator of projects adds the
tenant's own roles there, each with a key with a namespace (`tenant:surveyor`), a label, an
access (`none`, `read`, `write`), optionally a cardinality (`one`) and a minimum of filled parties
every project needs. A role with access needs an account or a group to fill it; a person or
company without an account takes a role without access. The access of a role is fixed once a
party has it, and a role parties have is not deleted; add a new role instead. The manager hands a
project over with the operation `handOverProject`. The module's own roles keep their rules; only their label
may change.

### Areas (the folders of 0.6.0, renamed in 0.8.0)

A project can be divided into areas (`projects:Area`, "Costs", "Reports"), each with a room of
its own below `projects/folders`. Documents, mails and tasks are filed into an area by placing
them in its room; content without an area lies in the project's room "General". An area entry
(`projects:AreaAccess`) gives a role other access in an area: narrower (the
role "surveyor" reads the project but not "Costs") or wider (a role "cost auditor" without access
to the project reads "Costs"). A party can be named for one area only (`area` of the party):
that person sees the area, not the project. Areas do not nest. Rights are only added, never
taken: someone in two roles has the wider access. The manager reaches every area and creates,
changes (the role or access of an entry, a link with `replace`) and deletes entries; `admin`
creates and changes areas and entries but does not read what lies in them. An area is removed
empty with the operation `removeArea`, which can move the content to "General" first; that makes
it visible to more roles, so it is a deliberate choice. A large area (more than about 100 people
with write, or about 175 with read) is removed in steps: its entries first, one at a time, then the
area (the bounds of size and time are under [Archived projects](#archived-projects)). In an
archived project the block reaches every area.

### Folders (from 0.8.0)

**Do not install 0.8.0 on an instance whose tenants have project data from 0.7.0 or earlier, or
from any 0.8.0 pre-release build.** 0.8.0 replaces the folders of 0.6.0 and 0.7.0 by the kernel's
folders and access areas, and the module's groups by the seats of room kinds; the seats
themselves changed during the 0.8.0 pre-releases (earlier pre-release builds seated `readers`
and `writers`). The kernel does not bring the kind of an existing room up to date on an update,
`GET /rooms/{id}/seats` lists only the seats its kind declares, and the module cannot empty a
seat that is no longer declared: whoever held an old seat would keep its rights unseen. 0.8.0
cannot take over existing projects yet. Its upgrade hook (`upgradeAccess`) therefore fails for an
upgrade from any version before 0.8.0, every 0.8.0 pre-release included (also from one
pre-release to the next, and from the last pre-release to 0.8.0), while the tenant has any project
(`projects.upgrade_unsupported`); the same version installed again is no upgrade and is not
refused. The kernel does not take the new package back: the module's sync
of that tenant stays undone, retried at every start, and until it succeeds the module is held
there. Its operations and schedules answer `module.upgrade_pending` (409), and so do other
modules' orders that would run its hooks: in that tenant projects cannot be used, and hanging any
folder below another is refused as well, since the module's hook on `base:Folder` runs for it. The
data stays as it was and nobody gains rights. The way out: install the earlier package again (the
kernel installs a package with another version name again; the upgrade hook of 0.8.0 then no
longer runs, and the held module is released in its next sync), or restore the backup taken
before the install. Install 0.8.0 only on instances without project data, or wait for the release
that converts existing projects.

Every project gets a project folder when it is created (`projects:ProjectFolder`, a folder of the
kernel, `base:Folder`); below it the manager and `admin` create folders (`projects:Folder`) as a
free tree, move them within the project or into another project they manage as well, rename and
delete them (directly or with `removeFolder`; sub-folders go with a folder, filed items stay). A
moved folder follows its new parent into its rooms, for which the kernel asks `place` on
`projects:Folder`, and no profile of people holds `place`: a move within the rooms the folder
lies in already is a plain link of its new parent, a move below a folder in an area or into
another project goes through `moveFolder`, which checks that the caller manages both projects
and then moves the folder as the module's account. A dependency is changed to another successor
by deleting it and adding a new one. A step moves to another project with `moveStep` only. Folders file items without owning them
(`fileItem` with `folder`) and carry no access of their own: they lie in the project room. A
folder can name an area as its default area; it then lies in that area's room as well, and items
filed into it with `fileItem` are placed there. In a copy of a project the folders come along
empty.

The profiles name only the module's folder types (`projects:ProjectFolder`, `projects:Folder`),
never `base:Folder`: the kernel lets a right on a folder type cover the `base:Folder` part of its
own folders, and, one level down, of the sub-folders of folders that carry the type; never those
of another module's folder that lies in a project's rooms. Every folder of a project, at any depth,
carries `projects:Folder` itself (a plain folder is refused below any of the module's folders, a
folder hung into a project brings only `projects:Folder`s along, and the type is not taken off),
so the profiles reach the whole tree. Create a folder of a project with the kernel's route for
sub-folders (`POST /v1/folders/{id}/children`): below the project folder and below a
`projects:Folder` it makes a `projects:Folder` by default, at any depth (the project folder's type
names it as `children`), where the parent lies of its own or through its project, so in the
project room; hanging it in ends that own placement. A plain order
works as well: create the `projects:Folder` in the project room and link it at `parent` in the
same order (`POST /v1/orders`). A plain `base:Folder` or another module's folder is refused below
the module's folders (`projects.folder_plain`).

Writing the project is not enough to change who takes part, because such a link grants rights.
Assigning, changing and removing roles needs the permission "assign roles": members and the
manager are assigned by the holder of the project's seat `manager` or by a holder of
`admin` at the project; a step's lead (operation `setStepLead`) also by a member of the project
and, where the project has `leadMayHandOver` set, by the step's current lead, who hands the step
over in one call. It loses its say once it has left. `admin` counts only as an
assignment without a mask at the project's room or a room above it. While a project has no
manager, anyone who writes it may name one; so when the last manager leaves, an administrator
should name a new one
([developer/hooks.md](../developer/hooks.md#who-may-assign-roles)). Changing a dependency needs write
on the project, even for the lead of its successor.

`system` belongs to the module's own account and is assigned by activation. It creates, moves and
deletes the rooms, fills the seats, keeps the group `archived`, places items in the read rooms and hangs the
room of an archived project below `projects/archive`, in the module's hooks. It reads every type
in the root room, so that it sees every part of an item before placing it. It holds every right of
the profiles it assigns, including create and write on documents, tasks and deadlines in the
project rooms, because the kernel lets an account assign only rights it holds itself; it uses them
only to place items, never to create or write tasks or documents. It is not subject to the block
of the archive.

`clerk` (from 0.6.0) belongs to the module's second account, also assigned by activation. It never
grants and creates nothing. The operations use it, after checking the caller, to place documents
and tasks into a project's room "General" or a step room (`fileItem`), a step into the project
room it moves to (`moveStep`), and to take `Archived` or `OnHold` off an archived project, whose
block stops its manager (`reopenProject`, `resumeProject`).

From 0.6.0 rights come from these profiles and rooms alone: whoever holds the right writes
directly, and the operations write in the caller's identity what the caller may write directly
([decision 0020](../decisions/0020-rights-from-profiles-and-rooms-operations-are-comfort.md)).
Agents get rights by assignment: an agent account you make and name, for example, as a project's
manager works like a person in that role, and an agent account that holds `planner` creates
projects. Assign `planner` and `admin` to agent accounts as deliberately as to people. From 0.6.0
no operation asks whether the caller is a person
([decision 0023](../decisions/0023-profile-rights-instead-of-human-only-operations.md)): each asks
for a right of a profile, and an agent a person invited holds it only through a copy of that
person's assignment. With a copy of `admin` such an agent closes and resumes archived projects,
retries repairs, takes findings off (`settleFinding`) and counts with `repairAccess`; an agent of a manager holds none of these, since
the manager's profile comes from the seat `manager` of the project room, a group of the kernel. A tenant administrator whose `base:admin` holds `freeze` on every type closes
projects as well, deliberately. `closeProject` (the manager or `admin`, who hold `freeze`) closes an archived project for good: it is
frozen with its parts and shows the state of that moment; work goes on in a copy. Nothing else
freezes a project; while it needs repair it is not closed. Access to a closed project ends
through its seats and its group `archived`, which you keep: a seating, membership or assignment you
end there stays ended, since
`repairAccess` creates no access at a closed project again. A role one of its parties has can no
longer be deleted (`projects.role_in_use`). From kernel 0.13.0-beta.1 on everything else a closed
project names (the items attached to it, accounts, a role used only at an area entry) can be
deleted: references held by frozen objects do not protect their targets; the closed project then
names a deleted target. A project that is not closed does protect what it names: from that kernel
on a delete keeps the links, and the kernel refuses to delete an account, group, room or item that
a live project, step or party points to (`409 object.referenced`, naming the
`blockers`). End the party, name another step lead, or have the project's manager take the
attachment off first. Two consequences to plan for:

- An account that put a project on hold, cancelled or archived it (`heldBy`, `cancelledBy`,
  `archivedBy`) can be deleted: these records are weak references, the link ends and the state
  type stays without it. Up to the 0.7.0 builds for kernel 0.13.0-beta.1 such an account could
  not be deleted while the project was not closed.
- An item attached to a live project or step (`attachments`), a document or a mail, cannot be
  deleted by its owner until the project's manager takes it off the project or step.
 The kernel keeps agents a person invited from changing
access: module code acting for one creates and ends no assignment, group, membership or token and
moves no room (404 `grant.reserved`, `reason` `delegated`), and that call's order goes back. So they fail at every
order that would create or end one (creating projects, adding, moving and removing steps, creating
and removing areas, naming
or unnaming someone in a role with access, handing a project over, archiving and reopening,
taking `Archived` off directly, repairs that would write access), whatever rights were copied to
them. Taking `OnHold` or `Archived`
off by a plain order works for nobody but the module: the kernel keeps no link of a type an
object no longer carries, so `heldBy` or `archivedBy` has to go in the same order, and unlinking
them needs `write` on the state type, which no profile of people holds. People use
`resumeProject`, `reopenProject` and `cancelProject`.

## Rooms

- `projects`: the module room. Each project gets a project room below it, with (from 0.6.0) a
  room "General" for its content without an area, and each step a step room below its project's
  room. The project, its steps, dependencies, parties and areas lie in the project room.
- `projects/folders` (0.6.0): the room of every area of every project lies below it, side by side.
- `projects/roles`: the catalog of roles.
- `projects/attached`: each project gets a read room below it, each step a read room below its
  project's read room. Attached items lie there for reading.
- `projects/archive`: the project room of an archived project lies below it; the module's account
  moves it there when `Archived` is attached to the project and back when it is taken off.
- Whatever lies in a project room or step room is readable for the people of that project or step,
  whatever its type: placing something in such a room shares it, ending that placement ends the
  sharing. Only tasks, deadlines and documents become writable through a room, and only for the
  manager and the step's lead; renditions, images and other modules' types stay read-only, and
  nothing but dependencies becomes deletable.

## Attached tasks and documents

Who reads attached items: what is attached to a project is read by the holders of the seat
`informed` of the project's read room, that is the project's members and its manager; what is attached to a
step is read by those and by the step's lead, through the step's read room. A step's lead who is
not a member does not read what is attached to the project.

Attached tasks and documents are readable this way, but
writable only where they are worked on in the project's rooms. Attaching an item from elsewhere
never makes it writable. To make an item a working item of the project, use `fileItem`: it attaches
the item and places it in the project or step room in addition to where it lies, and it needs write
on the item. See [decision 0002](../decisions/0002-attached-items-writable-only-in-the-module-room.md).

Items are shared for reading only through `attachments` of the project or step: whoever writes
the project or step and reads the item in full may share it, with the readers named above. This
holds for mails and other frozen items and for every other item; `fileItem` takes this way for a
frozen item. Linking an item's own `concerns` to a project or step says what it is about, but
shares nothing: it does not place the item in a read room
([decision 0015](../decisions/0015-attachments-placed-only-by-the-module.md)). An item of another
type, such as a mail, that `fileItem` only links (answer `reason: "subtype"` or `"part"`) is not
shared either; link it at `attachments` to share it. See [decision 0010](../decisions/0010-attaching-shares-only-what-the-caller-reads.md).
The upgrade from a version before 0.5.0 linked the items whose `concerns` named a project or step at its
`attachments` once, so that members kept reading what they read in 0.4.0.

## Archived projects

A project set to `archived` is closed and kept: everyone taking part keeps reading but no longer
writes, creates or deletes in its rooms, also not objects that lie there and elsewhere. An
administrator who also takes part in the project is blocked like everyone else. A manager of the
project or an administrator takes it out of the archive with `reopenProject`. Projects are not
deleted, archived ones neither: deleting a project is refused for everyone, administrators
included. Documents, mails and tasks in a project are deleted on their own.

The block reaches whoever holds a seat of the project's rooms, and whoever holds a seat profile
assigned directly at one of them. Someone who holds `projects:manager` there directly (not through
the seat) is blocked as well, but cannot reopen the project: `reopenProject` asks for a manager
named in the project's parties or `projects:admin`. A seat profile you assign directly after the
project was archived does not block its holder at once, since the module sees no assignment of the
kernel: run `repairAccess` for the project, which closes that gap. A direct holder the module's
account cannot read (an agent a person invited) is left out of the block.

Archiving finds the direct holders of seat profiles by asking the kernel for the assignments at
each of the project's rooms: the project room, "General", the read room, the area rooms, the step
rooms and their read rooms (read from the steps), and every other room lying directly in the
project room or in the read room, such as a room you made there by hand or a step room whose step
is gone. What else lies in those rooms does not matter, so there is no bound on the objects in the
rooms. Rooms further down are not looked at: a seat profile assigned directly in a room you made
below a step room, or below a room you made in the project room, does not block its holder.
Neither do the rooms above: a seat profile assigned directly at `projects/archive`, at `projects`
or at the tenant's root room reaches the archived projects below it with its rights, and the block
does not cover its holder. Assign seat profiles at the project's own rooms, or end such
assignments when a project is archived. `archiveProject` is
refused with `projects.too_large`, before anything is written, where setting the block would take
longer than one call may run. The module estimates the work in the kernel's statements and allows
12 000 (the estimate lies 5 to 8 % above what was measured, so a block that passes takes at most
about 11 100 to 11 400 statements, about 4.5 to 7 seconds on a moderately loaded test server, under
the kernel's limit of 10 seconds):

- 500 for the rest of the archiving call;
- 75 for each account or group that joins the block (everyone on a seat of the project's rooms,
  step leads included, and every direct holder of a seat profile there), and 150 for the block's
  assignment at the project room and at each area room;
- 25 for each room looked at (3 for the project, 1 per area, 2 per step, 1 per other room lying
  directly in the project room or the read room);
- 5 for each assignment found at those rooms (those of the seats, one to three per room, and the
  direct ones).

The weights are measured with the kernel's query by room (kernel 0.13.0-beta.5). In practice, with
every step led by a person of its own: 150 people (the manager included) in a project without
steps or areas (about one fewer per step), 60 people with 49 steps, 30 people with 66 steps or 10 people with 77 steps fit; 151
people without steps, 148 parties with one step, 60 people with 50 steps, 30 people with 67 steps and 10 people with 78 steps do not.
Measured, archiving 60 people took about 5 000 statements and 2 seconds, 139 people about 10 700
statements and 4.3 to 4.5 seconds, 120 people about 9 300 statements and 5.7 seconds (the slowest), 60 people with 35 steps about 9 400 statements and 4 seconds on a
moderately loaded test server. The number of objects in the project's rooms does not change the
number of statements, but it does change the time: the kernel's query by room goes through
everything lying in a room, so each room with many objects adds to the time of archiving (about
23 ms per room at 5 000 objects in it, against under 1 ms for a room with little in it). A project
with 100 step rooms of 5 000 objects each would take about 2 to 3 seconds longer to archive. Remove the steps or parties the
project no longer needs, end direct assignments at the project's rooms (each direct holder joins
the block), or split the project. The error names the people who would join (`holders`), the
rooms looked at (`rooms`) and the assignments found there so far (`found`). The same bound holds while the project is archived: adding
someone to the block (a lead or party named by an administrator, a direct assignment found by
`repairAccess`, an area added by an administrator) is refused where the block would then be too
large to take apart again in one call (950 plus 30 per member and 150 per area room of the block:
about 350 members). `repairAccess` on an archived project that adds nobody is never refused for
its size.
Reopening ends the block in one step: the group is deleted with its memberships, which the kernel
still checks one by one, so reopening also takes longer with more people; it takes about half as
long as archiving. Archiving, a change of a project's areas and `repairAccess` write the seats of
all the project's rooms at once; the time they take grows with the number of steps, areas and
people taking part. Taking a seat away costs the server about three times as long as giving one
(about 78 against 26 milliseconds per person). A change of an area or of an area's entry is
refused with `projects.too_large` before anything is written where it would take too long: it may
seat up to 132 people at once (an area for 131 parties and the manager; about 3.6 seconds), but
unseat only up to 70 (5.6 seconds measured in a project with one area; the time of each unseat
grows with the project's areas), and less where it does both (in an archived project
fewer, as the block follows: with 55 people up to 14 areas, with 66 people 12). While the repair
queue still has seats of the project to settle (an area for many people seats only part of them
at once), seats past 132 are left to the queue instead, so that an entry right after its area is
not refused for the seats the queue has yet to give; only the seats taken away still count then
(the refusal says `queued: true`, and waiting for the queue does not help, unless it also says
`sweeping: true`: the queue is still taking seats away in the project, and some of the people
counted may be ones it is about to unseat, so try again once it is through). It uses the
archive's budget of 12 000; measured, an area for 107 parties took 2.9 seconds, and removing an
entry that let 99 people write took 7.9 seconds, for 131 people longer than the server allows.
So an entry, or a change of its access or its role, that takes the access away from more than
about 70 people at once is refused; change fewer people at a time (move some of the role's people
to another role in smaller orders), or remove the area as a whole. Taking one person's access
away (a party removed, emptied or given another role, a hand-over) is not refused for its size:
one person holds up to two seats per area, and where that is more than the server unseats in one
go (a writer in 34 areas or more, the manager handing over in 68 or more), or more than fits
into about 3.5 seconds from the start of the change (in a project with many areas: some 15 to 20
area seats go at once at 110 areas, some 30 at 40), the project's rooms and the first area seats
go at once and the rest with the repair queue (`handOverProject` says `pending: true`). The queue
takes access away before it seats anyone: within a few minutes it goes through every area for
the seats a removal left, however many seats of people added are still waiting. Where it still
has seats of the project to settle, a further removal looks only at the area rooms that person
sits in, takes about half a second of area seats at once and leaves the rest to it (about one
second per removal, some seven removals in one order); in a large project, remove one person per
order all the same: that is the fastest way. Adding people works the same way, after any seats taken
away: a member or contributor gets a seat in every area room their role reaches (areas inherit
nothing from the project), so adding one to a project of 110 areas means some 110 to 220 seats.
The project's own rooms are seated at once, the area rooms as far as 3 seconds go, and
the queue seats the rest within the next few minutes; where the queue already has seats of the
project to settle, a newly added person's area seats are all left to it. So adding several
people in one order to a large project no longer runs out of time (three members at 111 areas
did before). The server counts the time a change waits for a lock
against the same 10 seconds it allows the change; as a run of the queue holds a project about 3
seconds at most, a change that waits for one still ends in time. A change that runs out of time
all the same (`module.timeout`, 400; several large changes in one order, or a heavily loaded
server) wrote nothing: make it again. The queue takes such a project before any other work and
takes the rest off in parts, one a minute, each about 20 to 28 seats (it depends on the
server: some 20 to 22 on a server of two cores, 25 to 26 on a faster one, and fewer late in a
large project, whose reads take part of the run's time): a writer in 110 areas loses the last of about
180 remaining seats after about ten minutes, in 40 areas the last of 45 after about three, and
where the project was in the queue for these seats alone, it leaves the queue with the run that
takes the last seat off. Where several projects wait with seats, they take turns: three runs
each, and one run for other work waiting in the queue after each round. This also holds where
the project was in the queue already (after an update of the module) or the queue had given up on
it: the project's seats go first, and its other repair work goes on where it stood afterwards.
While the queue (or `repairAccess`) works on a project, changes to that project wait until the
run (or the `repairAccess` call) is through: the queue and `repairAccess` hold a project about 3
seconds at most. A change that waits longer than 5 s is refused with
`order.retry` (409); so is, now and then, a change right after such a wait, or one the database
ends in a deadlock with another; make it again. Projects whose room hangs outside `projects` are
not held this way. While someone holds a lock on the project (an explicit transaction's lock, or a
transaction still open that wrote it), a change of a step's lead or of who fills a party may be
refused with `lock.held` (409); make it again once the transaction has ended. Until then that person
can still reach the remaining areas; where that cannot wait, deactivate the account in the
kernel. A deactivated account stops nothing in its projects (from 0.8.0-alpha.5 on): it keeps the
seats it holds until a change takes them away, gets no new seat (from kernel 0.13.0-beta.6 on the
kernel would refuse one, and with it the whole change), and everyone else is seated as usual.
Switched on again (`"deactivated": false`), every project in which it fills a party goes into the
repair queue, which gives it its seats within a few minutes; in more than 50 projects, run
`repairAccess` for the others. Meanwhile a change of an area of the project may still be refused for its size where it
also changes someone who keeps some access in the project; wait until the queue is through. An order that creates
an area together with an entry counts as two such changes, each checked on its own, but the
kernel's limit of 10 seconds holds for the whole order: an area and a write entry took 5.1
seconds for 100 people and 6.7 seconds for 131 people on a server with little load, which a
busier server could push past the limit. Do not create an area and its entries for more than
about 60 people in one order; add the entries in an order of their own. Removing an area ends its
seats with its room, which is the cheap way (about a third of unseating). In one order it removes
an area without entries for up to 113 people, an area whose entry lets all of them write for up
to 58 (at most about 4.5 seconds, also on a server of two cores). A larger area is removed in parts: call `removeArea`
again while it answers `done: false`. Each such call marks the area for removal and takes up to 60
seats of its room off (as many as fit into about 3.5 seconds: some 30 to 40, depending on the
server and its load; whoever writes there loses that first), and from then on
nobody new is seated there and nothing new is linked into it (`projects.area_removing`: no new
entry, party, default folder or filed item); the call that fits deletes the area. Each call needs
the right to name people (the project's manager or an administrator of projects). An area with a
write entry for 131 people goes in four to six calls. What would stop the removal at its end (a protecting
link of another module to the area, a task on it with subtasks) is refused before anything is
taken apart; a link to the area's room or groups only shows at the last call. To stop a removal
begun, call `removeArea` with `cancel: true`: the mark goes and the seats come back, up to 132 at
once and the rest with the repair queue, in parts, one a minute (or at once with a further
`cancel: true`). Content and parties named for the area are not taken off in parts:
where it holds much content (more than about 75 items) or many people named for it (more than
about 17), move the content out and unname them first, a few at a time. Folders: a folder hung into a project or moved takes at most 200 sub-folders
along (`projects.too_many_folders`, `moveFolder` as well; 200 took about 4 seconds), `removeFolder`
deletes at most 150 with a folder (`projects.too_large`: remove some of them first; 200 took about 8
seconds, too near the limit); a folder with many more sub-folders deleted
directly may run past the kernel's limit of 10 seconds for one call, so delete large trees with
`removeFolder`; create at most about 50 folders in one order.

## Repairing access

The module keeps the seats in step with each change, but it does not notice changes made past it:
a holder who left a seat, a room hung elsewhere, a room without its kind.
A holder of `projects:admin` (without a mask; the operation asks for its right to keep the catalog
of roles, or, for one project, for `projects:admin` assigned at the project's room or above)
finds and repairs such drift with the operation `repairAccess`:

- `{}`: counts only, across the tenant, in sections (pass the answer's `cursor` until `done`, and
  add up the counts): the projects whose project room is missing or has no kind (`withoutSeats`,
  the first 50 in `items`), then rooms that belong to no project (`orphanRooms`) and items lying directly in
  `projects/attached` (`strandedItems`).
- `{"project": "<project id>", "count": true}`: counts what a repair of that project would create, end
  and move, and writes nothing; in sections as well.
- `{"project": "<project id>"}`: repairs the project in full, in sections; while the answer has
  `done: false`, call again with its `cursor` (when that is `null`, call again without one). It
  recreates missing rooms, seats as the parties say and unseats who they no longer name, and
  sets rooms and placements right, also for the project's steps. After a complete repair, a second one answers
  `created: 0, ended: 0, moved: 0`.

A step whose dates break a schedule rule is left out and listed in `failedItems`; correct it and
repair again. A project or step whose room hangs outside `projects` (or that lies of its own in a
room outside it) is left out as well, with `projects.out_of_reach`, before anything of it is
written: the module's account moves and removes only below `projects`. Hang the room back below
`projects`, then repair again. A project whose project room, read room or "General" has no kind (made
by a build before 0.8.0-alpha.2) is left out with `projects.room_without_kind`. Details are in [developer/operations.md](../developer/operations.md#repairaccess).

## Partly removed projects

Projects are not deleted. Earlier development builds of 0.5.0 removed projects over several calls;
such a removal may have stopped halfway. A project left partly removed by such a build shows the
deprecated status `archived`, a value in its attribute `removal`, and fewer steps than it had (each step that
is gone went completely, with its dependencies and its two rooms). It cannot be removed further. Reopen it, which clears the status `archived` and
`removal` and lifts the archive's write block:

```sh
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' -X POST \
  "$SERVER/v1/modules/projects/ops/reopenProject" \
  -d '{"project": "<project id>"}'
```

Then run `repairAccess` for it (a holder of `projects:admin` without a mask). It seats again whoever the parties name and writes nothing
where nothing is missing:

```sh
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' -X POST \
  "$SERVER/v1/modules/projects/ops/repairAccess" \
  -d '{"project": "<project id>"}'
```

While the answer has `done: false`, call again with its `cursor`. The deleted steps stay deleted;
add them again with `addStep` if they are needed. Archive the project again if it is to stay closed.

## Known limits

- Items that lie only in a deleted step's read room end up directly in `projects/attached`, where
  no profile of this module except its account reaches them; a tenant administrator can fetch them
  from there ([decision 0011](../decisions/0011-strays-from-a-deleted-steps-read-room-go-to-projects-attached.md)).
- Nobody but a tenant administrator takes an item out of a project room again once `fileItem` has
  placed it there.
- Room names follow the name of the project, step or area at its creation, not later renamings.
- A room's object list (`GET /v1/rooms/{id}/objects`) shows only what lies directly there, and a
  filter on `_room` (`_room.name = 'General'`) does the same; search and lists by type take the
  rooms below a room along (a search in the project room finds what lies in "General" and in the
  step rooms).
- 0.6.0: `repairAccess` does not count orphaned rooms below `projects/folders`.
- 0.6.0: upgrading moves what lies of its own in a project room (documents, mails and tasks filed
  there before) into "General".
- A tenant administrator who moves a step room or read room elsewhere in the room tree triggers no
  check of the module; the room is checked again at the next change of the step.
- An attached item with types beyond the five readable types (document, rendition, image, task, deadline), such as a mail, is readable in a read room only
  with the parts of these types.
- Drift does not heal by itself; it shows only when an administrator runs `repairAccess`
  ([above](#repairing-access)). Do not move or delete the module's rooms by hand: a room carries
  its seats, and deleting it ends them. Deleting a project is refused in any case.
- A step or area that a live reference protecting its target points at (a clone's
  `clonedFrom`, a document's `concerns` with `dms` before 0.7.0-alpha.22, a task's with `tasks`
  before 0.8.0-alpha.8, and with those a task assigned to the group of a seat of its rooms) is
  not removed (`projects.referenced`, naming the blockers): release those links first, or cancel
  the step. Weak references (`concerns` and assignees from `tasks` 0.8.0-alpha.8 and `dms`
  0.7.0-alpha.22 on) end with the step or area instead; the answer counts the tasks that lost a
  group as assignee (`unassignedTasks`). The seats of an area end with its room; a group you made in an area's room stops `removeArea`
  (`projects.area_not_empty`, `params.groups`): move or delete that group first.
  A task attached to the step or area that has subtasks or occurrences of other tasks stops it
  too (`projects.task_linked`): take those off in `tasks` first.
  Frozen items no longer hinder (kernel 0.13.0-beta.1 on). Something
  put into one of its rooms meanwhile, lying only there, stops the removal
  (`projects.rooms_not_empty`) instead of being deleted. A room you hung outside `projects` stops
  it as well (`projects.out_of_reach`); hang it back first.
- While the module is upgraded, the whole tenant answers `503 tenant.syncing`; plan upgrades
  outside working hours. From 0.6.0 the upgrade itself only marks every project with
  `NeedsRepair`, which keeps that time short; the module's schedule `repairQueue` then converts
  and repairs one project a minute while the tenant works. Until its turn a project cannot be
  closed.
- Protecting a project's room against writing (`POST /v1/rooms/{id}/protect`, kernel 0.13.0-beta.6
  on) holds back the repair queue for that project: the kernel refuses every write there, the
  module's as well, so the project gets no failure count and no finding while it is protected.
  Each run passes it over and names it in its answer (`protected`, with `room.protected` and the
  room), which the kernel keeps with the runs of the schedule `projects` `repairQueue`; other
  projects are not held up, and `retryRepair` answers `room.protected`. People whose seats the
  queue still had to give wait meanwhile, also in area rooms that are not protected. Before you
  protect a project room, check that the project carries no `NeedsRepair`; after lifting the
  protection (`unprotect`) the queue takes the project up again within a few minutes.
  Changes that happen while the room is protected do not reach the queue for it: an account
  switched on again, for example, is not queued for a protected project, and nothing marks that
  afterwards. After lifting the protection, run `repairAccess` for the project until `done: true`
  (or let the next change to its parties or areas settle it).
- A project the schedule cannot repair after five attempts keeps `NeedsRepair` and gets a
  finding: a task part of the project with the role `projects:admin` (give that role in `tasks` to
  the same people who hold the profile `projects:admin`), whose description names the point.
  Mend the cause (`lastError` of `NeedsRepair` names the error, for example a room hung outside
  `projects`), then call `retryRepair` with `{"project": "<id>"}` to put it back into the queue, or
  run `repairAccess` for it until `done: true`. Either way the finding goes when nothing is left
  open. A project an earlier build had begun to remove is archived instead, with a finding that
  says so; reopen it if it is still needed. That point the module cannot settle: once you have
  looked at the project, call `settleFinding` with `{"project": "<id>"}`; it takes the finding off
  (also from an archived project) and answers the points it removed. The task itself cannot be
  set to `done`: `tasks` reserves closing a task with a role to the module that attached it. A
  project that still carries a finding is not closed (`projects.open_finding`).
- The profile `projects:admin` holds no right on tasks (a decision of the module, to be
  confirmed): it sees findings at the project and settles them with `settleFinding`. Whoever
  holds a profile of `tasks` at the root room sees the findings in their task list as well.
