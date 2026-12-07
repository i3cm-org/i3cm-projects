# Setting up the module in a tenant

A tenant administrator activates the module and assigns its profiles. Once they are assigned, the
rights follow from the data: whoever is named as manager, member or lead of a project or step gets
the matching rights on that project or step, and nothing elsewhere. How profiles, rooms, groups and assignments work in
general is in the kernel's
[tenant administration guide](https://github.com/i3cm-org/i3cm-base/blob/main/docs/tenant-admin/README.md)
and [profiles-and-rights.md](https://github.com/i3cm-org/i3cm-base/blob/main/docs/tenant-admin/profiles-and-rights.md).

## Activating

```sh
curl -X POST -H "Authorization: Bearer $TOKEN" $SERVER/v1/modules/projects/activate
```

Activation needs `tasks` and `dms` active (they are, in every tenant). It creates the room
`projects`, the module's profiles and its account `projects:system`. It assigns no profile to
people; that is the tenant administrator's task.

## Who gets which profile

The tenant administrator assigns all five profiles. These two go to selected groups or accounts:

| Profile | Assign to | Grants |
|---|---|---|
| `planner` | people who start projects | create projects that name themselves or one of their groups as manager; the rest follows from `manager` |
| `admin` | the people who look after all projects | everything on all projects, steps, dependencies and rooms inside the module room, including moving these objects in and out; tasks and documents in the project rooms only as far as other profiles allow |

The other profiles apply through the data. Assign them broadly, for example to a group of all
staff: each one grants something only where the account or one of its groups is named in the
project or step.

| Profile | Applies where the account or one of its groups is | Grants |
|---|---|---|
| `member` | in `projectMembers` | read the project, its steps, dependencies and rooms, and the tasks and documents attached to them, wherever they lie; read everything that lies in the project room or one of its step rooms |
| `lead` | `stepLead` of a step | read and write the step and read its room; create tasks and documents attached to the step inside the module room; read the attached ones everywhere, write them inside the module room; read everything in the step's room, create and write tasks, deadlines and documents there; read the project, all its steps and the dependencies of the steps led, without changing them |
| `manager` | `projectManager` | read, write and delete the project, its steps and dependencies; create steps and dependencies; read their rooms; create tasks and documents attached to the project or its steps inside the module room; read the attached ones everywhere, write them inside the module room; read everything in the project room and its step rooms, create and write tasks, deadlines and documents there |

Every profile except `system` also reads accounts and groups (`base:Carrier`) in the root room, so
that people can be named as manager, member or lead.

Each profile also lets its holders change who else holds rights, through the data:

- `lead`: whoever leads a step may hand it over to someone else by changing `stepLead`;
- `manager`: the manager names the members and may hand the project over to another manager;
- `admin`: administers all projects, including who manages and who takes part.

`system` belongs to the module's own account and is assigned by activation. It creates and deletes
rooms, moves items into them, and sets a done step's progress and the project's status. It never
writes tasks or documents.

## Rooms

- `projects`: the module room. Each project gets a room below it, each step a room below its
  project's room.
- Projects and steps lie in the project's room. A step's own room is for what is attached to the
  step.
- Whatever lies in a project room or step room is shared with the people of that project or step,
  whatever its type: putting something into such a room shares it, moving it out ends that.
- Through a room, only tasks, deadlines and documents become writable; renditions, images and other
  modules' types stay read-only, and nothing becomes deletable. A right that holds only because of
  the room never lets anyone move the item out.

## Attached tasks and documents

Tasks and documents attached to a project or step through their reference `concerns` are readable
by the project's people wherever they lie, but writable only inside the module room. Attaching an
item from elsewhere never makes it writable. To make an item a working item of the project, use
`fileItem`: it attaches the item and moves it into the room, and it needs write on the item. See
[decision 0002](../decisions/0002-attached-items-writable-only-in-the-module-room.md).

## Known limits

- The kernel's rights paths have at most three steps. Images of a document (`dms:Image`) that lies
  outside the project's rooms are therefore readable for members and managers only when the
  document is attached to the project itself, not to one of its steps, and not for a step's lead.
  Images in a project room or step room are readable through the room.
- A step room kept by `removeStep` because something still lies in it stays linked to the project.
  Whoever may write another step of the same project and read that room can link it as that step's
  room; this stays within the project.
- A room an administrator creates directly below the module room passes the module's check for a
  project's room.

## Planned changes (kernel 0.12)

> **Planned.** On the kernel 0.12 line the module creates groups per project and step (members,
> managers, everyone taking part, step leads) and assigns its profiles to them at the project and
> step rooms; nobody needs to assign `member`, `lead` or `manager` by hand any more. `planner` and
> `admin` stay, and people who work with projects also need to read accounts (a profile
> of the module until the kernel brings one). An administrator can repair the groups and
> assignments of a project with one operation, and archived projects are read-only for everyone
> taking part. This waits for kernel features still being built; details may change.
