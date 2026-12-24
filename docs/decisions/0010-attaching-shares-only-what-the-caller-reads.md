# 0010 — Attaching shares only what the caller reads

- Status: accepted
- Date: 2026-12-07

## Context

On the kernel 0.12 line an item attached to a project or step lies in the read room of that project
or step. What is attached to a project is read there by the project's members and its manager;
what is attached to a step is read by those and by the step's lead. A step's lead who is not a
member does not read what is attached to the project. The read rooms make five types readable:
document, rendition, image, task and deadline.

Frozen items, such as an imported mail, can no longer change their own reference `concerns`; they
are attached from the project's or step's side through `attachments`
([0008](0008-rights-through-room-assignments.md)). Writing the item cannot be asked of whoever
attaches it, because nobody writes a frozen item. Yet attaching must not become a way to hand
others what the caller could not read.

## Decision

1. Items are attached through `attachments` of the project or step. This needs write on the
   project or step and read on the item, not write. The reference is open to every item with a
   document or task part, frozen or not: whoever writes the project or step and reads the item may
   share it for reading.
2. The hook that places an attached item in the read room first checks that the identity of the
   order reads every part of the item of the five readable types (document, rendition, image,
   task, deadline). One part it cannot read refuses the whole order with `projects.not_permitted`.
   Sharing passes on only the reading the caller has.
3. Only items with a document or task part can be attached (`projects.wrong_type` otherwise).
4. `fileItem` takes this path for a frozen item and answers `reason: "frozen"`; it does not place
   the item in the project or step room.

## Alternatives considered

- **Write on the item, as for `concerns`:** nobody writes a frozen item, so mails could not be
  attached at all.
- **Check only the part the caller asked about:** an item with several parts, such as a document
  with images, would share parts the caller cannot see.
- **No check, the module's account reads everything:** anyone who writes a project could share
  anything the module's account reads.

## Consequences

Whoever shares passes on only the reading they have, as when forwarding a mail. Managers and leads
can share any document or task they read with the readers of the read room, which is intended.
Parts of other types, such as the mail part of a mail, are not made readable by the read room.
The check runs when the item is attached: parts that a mutable item gets later, such as a new
rendition or image, are shared too, without a new check. The check runs as the identity of the
order, so an order that attaches several items is refused as a whole when one of them is not
readable in full.

**Update of 2026-12-16.** The placement rules `attachedDocument` and `attachedTask` are built.
They cover the other way of attaching: anyone who may write their own document or task and reads a
project or step can link the item's `concerns` to it. The rule then places the item, as the
module's account, in the read room of that project or step, where every holder of
`attachedReader` there reads it. This needs no write on the project or step; only `fileItem` and
`attachments` do. Unlike point 2, no hook checks that the caller reads every part of the item of
the five readable types; the caller chooses who reads it next: everyone who reads what is attached
to that project or step.

**Second update of 2026-12-16.** An item can be attached both ways at once, through its
`concerns` and through `attachments` of the same project or step. The hook `settleAttachments`
now keeps a placement of its own in the read room, also where the rule of `concerns` has placed the
item there already, and on unlink ends only its own placement, once `attachments` no longer names
the item. The kernel keeps both placements side by side and takes each back on its own, so the
item stays readable while either link lasts; before, unlinking `concerns` could drop the item from
the read room although `attachments` still named it. An own placement that is the item's last
placement anywhere stays, and `repairAccess` counts the item as stranded.

**Update of 2026-12-20.** The placement rules `attachedDocument` and `attachedTask` are dropped
([0015](0015-attachments-placed-only-by-the-module.md)): the kernel has no placement rule over the
polymorphic end `concerns`. A link at `concerns` places nothing any more. Both earlier updates
no longer apply: the update of 2026-12-16 (the placement rules over `concerns`) and its second
update of the same day (the own placement beside the rule's). Attaching goes only through
`attachments` (or `fileItem`), always with the check of point 2. The upgrade from a version before
0.5.0 links the items whose `concerns` named a project or step at its `attachments` once, as the
module's account; later upgrades and the repair do not. `settleAttachments` places the item as the
module's own placement and on unlink ends only that one.
