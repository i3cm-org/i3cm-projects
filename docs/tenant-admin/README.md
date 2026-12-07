# Setting up the module in a tenant

> **Status:** 0.5.0 is in development and cannot be used on an instance yet: creating or changing
> projects and steps, moving and removing them, and the upgrade are refused until the module's
> access hooks are built. No released kernel of the 0.12 line exists yet. Use 0.4.0
> ([tag v0.4.0](https://github.com/i3cm-org/i3cm-projects/tree/v0.4.0)) on the kernel 0.11 line.

A tenant administrator activates the module and assigns three of its profiles. The rights of the
people who work in projects follow from the data: the module keeps groups in each project's rooms
in line with who is named as manager, member or lead, and assigns its profiles to these groups. How
profiles, rooms, groups and assignments work in general is in the kernel's
[tenant administration guide](https://github.com/i3cm-org/i3cm-base/blob/main/docs/tenant-admin/README.md)
and [profiles-and-rights.md](https://github.com/i3cm-org/i3cm-base/blob/main/docs/tenant-admin/profiles-and-rights.md).

This page describes version 0.5.0 for the kernel 0.12 line, which is not released yet. Keeping the
groups and assignments **waits for the kernel** (support for groups, memberships and assignments in
orders); do not activate 0.5.0 in a tenant yet.

## Activating

```sh
curl -X POST -H "Authorization: Bearer $TOKEN" $SERVER/v1/modules/projects/activate
```

Activation needs `tasks` and `dms` active (they are, in every tenant). It creates the rooms
`projects`, `projects/archive` and `projects/attached`, the module's profiles and its account
`projects:system`. It assigns no profile to people.

## Who gets which profile

The tenant administrator assigns these three:

| Profile | Assign to | Grants |
|---|---|---|
| `directory` | everyone who works with projects | read accounts and groups (`base:Carrier`) in the root room, so that people can be named as manager, member or lead; without it nobody can link a member |
| `planner` | people who start projects; includes `directory` | create projects in `projects`. The rule that a planner names itself or one of its groups as manager **waits for the kernel**; the rest follows from `manager` |
| `admin` | the people who look after all projects; includes `directory` | read, write and create projects, steps and dependencies in the module room, delete dependencies, read the rooms there; projects and steps are deleted only through the operations; tasks and documents in the project rooms only as far as other profiles allow |

The module's account assigns the others, each to a group the module keeps in the project's rooms
(**waits for the kernel**). Nobody assigns them by hand.

| Profile | Assigned at | To the group | Grants there and below |
|---|---|---|---|
| `member` | project room | `members` (everyone at `projectMembers`) | read everything in the project room and its step rooms |
| `manager` | project room | `manager` (the carrier at `projectManager`) | read everything; write the project; create and write steps and dependencies; delete dependencies; create and write documents, tasks and deadlines |
| `lead` | step room | `lead` of the step (the carrier at `stepLead`) | read everything in the step room; write the step; create and write documents, tasks and deadlines |
| `planReader` | project room | `participants` (the groups `members`, `manager` and every step's `lead`) | read projects, steps and dependencies, nothing else; so a step's lead reads the whole plan but not the rooms of other steps |
| `attachedReader` | project's read room; step's read room | `members` and `manager` at the project's read room; the step's `lead` at the step's read room | read documents, renditions, images, tasks and deadlines attached to the project or step |
| `archived` | project room, only while the project is archived | `participants` | a block: nobody taking part writes, creates or deletes in the project's rooms |

Rights on a whole apply to its parts, so whoever reads or writes a project reads or writes its
steps and dependencies. Members also read the groups, memberships and assignments in the project
room, so they see who takes part. Who is removed from `projectMembers`, `projectManager` or
`stepLead` loses the rights from the project when the order ends. Changing a dependency needs write
on the project, even for the lead of its successor.

`system` belongs to the module's own account and is assigned by activation. It creates, moves and
deletes the rooms, keeps the groups and assignments, places items in the rooms, and sets a done
step's progress and the project's status. It holds every right of the profiles it assigns,
including create and write on documents, tasks and deadlines in the project rooms, because the
kernel lets an account assign only rights it holds itself; it uses them only to place items, never
to create or write tasks or documents. It is not subject to the block of the archive.

## Rooms

- `projects`: the module room. Each project gets a project room below it, each step a step room
  below its project's room. The project, its steps and dependencies lie in the project room.
- `projects/attached`: each project gets a read room below it, each step a read room below its
  project's read room. Attached items lie there for reading.
- `projects/archive`: the project room of an archived project lies below it (moving it there
  **waits for placement rules**).
- Whatever lies in a project room or step room is readable for the people of that project or step,
  whatever its type: placing something in such a room shares it, ending that placement ends the
  sharing. Only tasks, deadlines and documents become writable through a room, and only for the
  manager and the step's lead; renditions, images and other modules' types stay read-only, and
  nothing but dependencies becomes deletable.

## Attached tasks and documents

Who reads attached items: what is attached to a project is read by the groups assigned at
the project's read room, that is the project's members and its manager; what is attached to a
step is read by those and by the step's lead, through the step's read room. A step's lead who is
not a member does not read what is attached to the project.

Attached tasks and documents are readable this way, but
writable only where they are worked on in the project's rooms. Attaching an item from elsewhere
never makes it writable. To make an item a working item of the project, use `fileItem`: it attaches
the item and places it in the project or step room in addition to where it lies, and it needs write
on the item. See [decision 0002](../decisions/0002-attached-items-writable-only-in-the-module-room.md).

Mails and other frozen items are attached through `attachments` of the project or step: whoever
writes the project or step and reads the item in full may share it for reading, with the readers
named above. The same way is open to items that are not frozen. See [decision 0010](../decisions/0010-attaching-shares-only-what-the-caller-reads.md).

## Archived projects

A project set to `archived` is closed and kept: everyone taking part keeps reading but no longer
writes, creates or deletes in its rooms, also not objects that lie there and elsewhere. An
administrator who also takes part in the project is blocked like everyone else. A manager of the
project or an administrator takes it out of the archive with `reopenProject`. All of this **waits
for the kernel**; until then setting a project to `archived` is refused.

## Known limits

- Items that lie only in a deleted step's read room end up directly in `projects/attached`, where
  no profile of this module except its account reaches them; a tenant administrator can fetch them
  from there ([decision 0011](../decisions/0011-strays-from-a-deleted-steps-read-room-go-to-projects-attached.md)).
- A project cannot be removed while an item that is not part of the plan lies in its rooms and
  nowhere else, such as a document created there; it is kept. Items that also lie elsewhere, such
  as documents placed there by `fileItem`, do not stop the removal.
- `fileItem` may place an item that carries a part of a type the module's account cannot read,
  because it judges the item's types on that account's view. Such an item's other parts then
  become readable for the project's people. This fails open until it is resolved.
- Nobody but a tenant administrator takes an item out of a project room again once `fileItem` has
  placed it there.
- Room names follow the name of the project or step at its creation, not later renamings.
- A tenant administrator who moves a step room or read room elsewhere in the room tree triggers no
  check of the module; the room is checked again at the next change of the step.
- An attached item with types beyond the five readable types (document, rendition, image, task, deadline), such as a mail, is readable in a read room only
  with the parts of these types.
- Repairing groups and assignments that drifted, with `repairAccess`, waits for the kernel; drift
  does not heal by itself.
