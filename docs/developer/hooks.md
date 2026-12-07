# Hooks and schedule rules

The module's hooks run inside the order that triggers them. Hooks of phase `commit` check the end
state of the order and may refuse it as a whole; hooks of phase `after` and filter hooks write
derived values in the same order. They run whatever started the order: an operation, the Gantt
chart, a direct API call or a file written through the file system.

## Hook table

| Trigger | Phase | Operation |
|---|---|---|
| `projects:Step` created or updated | commit | `checkSchedule` |
| `projects:Step` linked to or unlinked from a project (`stepProject`) | commit | `checkSchedule` |
| `projects:Step` linked to a room (`room`) | commit | `checkSchedule` |
| `projects:Dependency` updated, or one of its ends (`successor`, `predecessor`) linked | commit | `checkSchedule` |
| `projects:Project` linked to a room (`room`, `stepRooms`) | commit | `checkSchedule` |
| `projects:Step` linked to or unlinked from a project | after | `settleProject` |
| a step enters `@doneSteps` | filter | `onStepDone` |
| a step leaves `@doneSteps`, enters or leaves `@openSteps` | filter | `settleProject` |

`checkSchedule` reads as the module's account, so the rules hold even where the caller cannot read
every step concerned.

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

## Room links

The links between projects, steps and rooms decide who reaches what lies in a room, so
`checkSchedule` also checks them at the end of every order, whoever made them and however
(`projects.foreign_room` otherwise):

- a room newly linked to `stepRooms` is the room of one of the project's steps;
- a project's `room` lies directly below the module room and is no step room;
- a step's `room` is no project room and belongs to the step's project: linked to it through
  `stepRooms`, or, for a room made by 0.3 and not linked yet, directly below the project's room.

Moving a step to another project needs write on both projects (`projects.not_permitted`
otherwise). The step's room is relinked to the new project (`stepRooms`); the room itself stays
where it is in the room tree.

From kernel 0.11.2 on, the kernel itself refuses linking a room through a reference that decides rights unless the caller
may write both ends. These checks stay beside it as rules of the module: they also hold for
callers who may write everything, such as a tenant administrator, and they keep the links to the
module's own rooms. See [decision 0004](../decisions/0004-room-links-checked-by-the-module.md).

## Project status

- A step that becomes `done` gets progress 100 (`onStepDone`).
- When a step enters or leaves the open or done steps, is deleted, or is linked to or unlinked from
  a project, `settleProject` settles the project's status: it becomes `done` when every step is
  done or cancelled and at least one is done; a `done` project for which this no longer holds
  becomes `active`. A project that is `cancelled` or `on_hold` is left alone.
- `planned`, `on_hold` and `cancelled` are only set by hand. See
  [decision 0006](../decisions/0006-project-status-follows-steps-only-to-done.md).

## Planned changes (kernel 0.12)

> **Planned.** The schedule rules stay as they are. The checks of `stepRooms` go away with that
> reference; the remaining room checks stay as a second line next to the kernel's protection of
> room references. New hooks keep the groups of a project in line with `projectManager`,
> `projectMembers` and `stepLead`, file frozen attachments, and refuse a plain delete of a project
> or step with a pointer to the operations. Where a hook acts for a person, it checks that person's
> standing by reading the groups, memberships and assignments.
