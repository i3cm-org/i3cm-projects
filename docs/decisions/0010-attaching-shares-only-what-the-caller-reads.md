# 0010 — Attaching shares only what the caller reads

- Status: accepted
- Date: 2026-12-07

## Context

On the kernel 0.12 line an item attached to a project or step lies in the read room of that project
or step, and everyone taking part reads it there. Frozen items, such as an imported mail, can no
longer change their own reference `concerns`; they are attached from the project's or step's side
through `attachments` ([0008](0008-rights-through-room-assignments.md)). Writing the item cannot be
asked of whoever attaches it, because nobody writes a frozen item. Yet attaching must not become a
way to hand others what the caller could not read.

## Decision

1. A frozen item is attached through `attachments` of the project or step. This needs write on the
   project or step and read on the item, not write. `fileItem` takes this path for a frozen item
   and answers `reason: "frozen"`; it does not place the item in the project or step room.
2. The hook that places an attached item in the read room first checks that the identity of the
   order reads every part of the item that the read room makes readable: documents, renditions,
   images, tasks and deadlines. One part it cannot read refuses the whole order with
   `projects.not_permitted`.
3. Only items with a document or task part can be attached (`projects.wrong_type` otherwise).

## Alternatives considered

- **Write on the item, as for `concerns`:** nobody writes a frozen item, so mails could not be
  attached at all.
- **Check only the part the caller asked about:** an item with several parts, such as a document
  with images, would share parts the caller cannot see.
- **No check, the module's account reads everything:** anyone who writes a project could share
  anything the module's account reads.

## Consequences

Whoever shares passes on only the reading they have, as when forwarding a mail. Managers and leads
can share any document or task they read with everyone taking part, which is intended. Parts of
other types, such as the mail part of a mail, are not made readable by the read room. The check
runs as the identity of the order, so an order that attaches several items is refused as a whole
when one of them is not readable in full.
