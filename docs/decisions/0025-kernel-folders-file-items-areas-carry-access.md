# 0025 — Kernel folders file a project's items; areas carry the access

- Status: accepted, partly built (folders and areas; room kinds and seats in [0026](0026-seats-of-room-kinds-replace-the-modules-groups.md))
- Date: 2026-12-28
- Updates [0019](0019-folders-have-rooms-beside-the-project-room.md)

## Context

Up to 0.7.0 a folder of a project (`projects:Folder`) did two things at once: it divided the
project's content, and it carried access, through a room of its own below `projects/folders`,
entries per role and parties named for it, inherited by its subfolders. Filing an item into a
folder meant placing it in the folder's room.

The kernel now brings folders of its own (`base:Folder`, kernel feature `folders`): a tree of
structure that files items through a weak link (`items`) without becoming their whole, served
under `/v1/folders`, with folder types a module declares (`folderTypes`). Access stays with rooms.
Room kinds and seats, which are to take over the groups and assignments a module keeps in rooms,
are not there yet.

## Decision

1. Every project gets a project folder (`projects:ProjectFolder`, a subtype of `base:Folder` and
   the module's folder type), created by the module with the project, a part of it. It stays with
   its project.
2. Folders of a project (`projects:Folder`, a subtype of `base:Folder`) form a free tree below the
   project folder through the kernel's `parent`. They are parts and lie in the project room; they
   have no room and no access of their own. They stay within their project.
3. The access part of the former folders becomes the area (`projects:Area`, `projects:AreaAccess`,
   `Party.area`): a room of its own below `projects/folders`, entries per role, parties named for
   it, plus rights only, as [0019](0019-folders-have-rooms-beside-the-project-room.md) decided for
   folders. Areas do not nest and inherit nothing.
4. A folder may name a default area; a placement rule puts the folder, with its sub-folders, in
   the area's room as well, and `fileItem` places what it files there.
5. A copy of a project takes the project folder and its folders, empty and without default
   areas; areas stay with the source, as before.
6. Only new data is covered in this step; an upgrade from 0.7.0 follows separately.

## Alternatives considered

- **Keep folders with rooms and inheritance:** duplicates the kernel's folders and keeps the cost
  of settling every folder room on every party change.
- **Give each folder a room of its own again, below the project room:** rights would flow down
  into every folder, and no entry could narrow them; areas keep rooms beside the project room.

## Consequences

- Filing (structure) and access (rooms) are separate: an item can be filed in several folders and
  lie in an area room or not.
- The kernel applies a right on a folder type to the `base:Folder` part of its objects, so the
  profiles name only the module's folder types; a profile naming `base:Folder` would reach every
  module's folders in its rooms. Through `parent` the kernel lets a right on a folder type reach
  the `base:Folder` part one level down only, and only below folders that carry that type, never
  the sub-folders of another module's folder in the same room. Deeper levels need a right on
  `base:Folder` or on the folder type there.
- The module guards hanging a folder below another on `base:Folder` (only that: a hook there runs
  for every module's folders) and refuses a plain folder or another module's folder below any of
  the module's folders, and a folder hung into a project with such a folder anywhere below it; the
  type `projects:Folder` is not detached. So every folder of a project,
  at any depth, carries `projects:Folder` itself: no folder of a project escapes the guard, and the
  profiles' rights on `projects:Folder` reach every level without a right on `base:Folder`. The
  kernel's check of the parent (writable, not frozen, no cycle) does not replace these rules.
- The kernel's sub-folder route creates the parent's folder type by default, or the type the
  caller names: below a `projects:Folder` it makes a `projects:Folder`, at any depth; below the
  project folder the caller names `projects:Folder`, since the default there would be a second
  project folder. Below the first level a folder lies in its rooms only through its whole, so the
  route creates the new folder in one of the rooms the parent lies in, an area's room included;
  the module accepts any room the parent lies in, since the kernel ends the new folder's own
  placement there once it is linked, and refuses others.
- The kernel ends those own placements only for a folder created in the order that links it. An
  existing folder hung in later from an area's room its parent lies in keeps its own placement
  there, also after the parent's default area is unlinked or a move within the project; that
  area's roles reach it and its sub-folders there. The manager alone hangs folders in, so this is
  the manager's choice, but it outlives the parent's default area. The module does not end that
  placement at the hang-in (a further hook writing placements was not worth it for this case);
  `removeArea` ends it instead of counting the folder as content, so a folder hung in below a
  folder of the project never moves to "General", where every contributor would write it, and
  never blocks removing the area. A folder whose parent lies outside the project still counts as
  content.
- A folder hung into a project brings at most 200 sub-folders along: the hook reads each one and
  its ends within the time the kernel gives a hook.
- The upgrade hook fails for an upgrade from 0.7.0 or earlier while a tenant has projects, until
  the conversion is built. The kernel keeps the new package and holds the module in that tenant
  (`module.upgrade_pending`): projects are unusable there, and so is hanging any folder below
  another, while the data stays and nobody gains rights. The operator installs the earlier package
  again or restores the backup.
- Room kinds and seats are the next step: they replace the groups and assignments at area rooms.
