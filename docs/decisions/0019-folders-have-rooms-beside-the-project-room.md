# 0019 — Folders have rooms beside the project room, with plus rights only

- Status: accepted, partly built
- Date: 2026-12-24

## Context

A project needs divisions with access rules of their own: a role that reads the project but not
"Costs", a role without access to the project that reads "Costs", a person named for one folder
only. Rights in the kernel come from assignments at rooms and flow down the room tree; they are
only ever added, and the one way to take a right away, a block, acts on the person through every
group, so it cannot narrow one role and leave another. Every role group holds its profile at the
project room, which reaches every room below it.

## Decision

1. A folder (`projects:Folder`) is a part of its project, so whoever reads the project sees its
   name. Subfolders name their parent (`parentFolder`).
2. Each folder has a room of its own below the module room `projects/folders`, beside the project
   room rather than below it, and the folder lies in it. Content is filed into a folder by placing
   it in that room; it never becomes a part of the folder or the project, or everyone who reads the
   project would read it.
3. Content without a folder lies in the project's room "General" below the project room. Roles
   with access `write` hold `member` at the project room and `contributor` at "General": they write
   there, not in the project room.
4. The module assigns at each folder room, from scratch on every change: `manager` to the
   project's group `manager`; to every other role group `member` or `contributor` as the role's
   access in that folder says (the nearest entry up the folders, `projects:FolderAccess`, else the
   role's own access; `none` is no assignment); the same to a group per folder and role for the
   parties named for that folder, in that folder and its subfolders only; and `archived` to all of
   them while the project is archived.
5. Only plus rights: someone in two roles has the wider access. Parties named for a folder join no
   project group and count for no cardinality or minimum; the manager is never named for a folder.
6. A folder is deleted empty, through `removeFolder`, which can move the content to "General" in
   the same order. That makes the content visible to more roles, so it is asked for explicitly.

## Alternatives considered

- **Folder rooms below the project room:** what the folder concept first sketched. It would work
  with a profile at the project room that reads only the project (its parts with it) and the
  roles' access moved to "General" and to every step room. It was not chosen because that rebuilds
  the rights of every existing project and doubles the assignments per step, not because it could
  not be done. Today every role group's profile at the project room reaches the rooms below it, so
  below the project room an entry could widen but never narrow.
- **Limiting the inheritance of rights down the room tree:** the kernel does not offer it yet; it
  is planned for a later kernel. Until then rooms beside the project room are the way.
- **Blocks for narrowing:** a block acts on the person through any group, so a person in two
  roles would lose what the other role gives.
- **Folder content as parts of the folder:** parts take the rights on their whole, and the folder
  is a part of the project, so the content would be readable by everyone who reads the project.

## Consequences

- Listing "General" shows only content without a folder. The kernel lists a room without the
  rooms below it through `GET /v1/rooms/{id}/objects`, and a filter names the room an object lies
  in directly with `_room` (`_room.name = 'General'`); search and lists by type still take the
  rooms below a room along.
- The folder rooms are not moved with an archived project; the block reaches them through their
  own assignments.
- `repairAccess` brings the folder rooms' groups, memberships and assignments in step, the block
  included; it does not count orphaned rooms below `projects/folders`.
- The upgrade moves what lies of its own in a project room into "General".
- Not built yet: a reference number of the project copied to the folder for those who see only
  the folder, and views of folders in the aspect.
