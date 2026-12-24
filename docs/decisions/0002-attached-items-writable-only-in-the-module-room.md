# 0002 — Attached tasks and documents are readable everywhere but writable only in the module room

- Status: accepted
- Date: 2026-11-28 (update for version 0.5.0 2026-12-07)

## Context

Tasks and documents attach to a project or step through their own reference `concerns`. If
attaching an item granted the project's people write on it, anyone who may attach could make an
item from elsewhere (another department's document, a private task) writable for a whole project.

## Decision

1. Items attached to a project or step are readable by its people wherever they lie.
2. They are writable through the project only inside the module room `projects`.
3. Making an item a working item of the project is an explicit step: `fileItem` attaches it and
   moves it into the project's or step's room, and it needs write on the item.

## Alternatives considered

- **Write wherever the item lies:** attaching would hand out write on foreign items.
- **A hook that moves an item when it is attached:** would make a read-only document writable for
  a step's lead.
- **No read either outside the module room:** people could not see what concerns their project.

## Consequences

Attaching is safe for the owner of an item. Who wants the project to work on an item moves it in,
with the right to do so. The rule costs a room restriction on the write rights of `lead` and
`manager`.

**Update for version 0.5.0.** The decision stands. On the kernel 0.12 line attached items are read
in the read rooms of the project and its steps, which lie in a branch of their own so that the
write rights at the project room do not reach them ([0008](0008-rights-through-room-assignments.md)).
`fileItem` places the item in the project or step room in addition to where it lies, instead of
moving it. Attached items of a project are read by its members and manager, those of a step also
by the step's lead ([0010](0010-attaching-shares-only-what-the-caller-reads.md)).

**Update of 2026-12-20.** Attaching through `concerns` alone no longer shares an item for reading;
items are shared only through `attachments` of the project or step, or by `fileItem`
([0015](0015-attachments-placed-only-by-the-module.md)). Points 1 to 3 hold for those.
