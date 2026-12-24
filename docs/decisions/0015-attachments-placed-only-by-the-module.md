# 0015 — Attached items are placed in read rooms only by the module itself

- Status: accepted
- Date: 2026-12-20

## Context

Items reach the read room of a project or step in two ways so far: through the module's own
placement when they are linked at `attachments` (hook `settleAttachments`, and `fileItem` for a
frozen item), and through the placement rules `attachedDocument` and `attachedTask`, which were to
place a document or task linked at its `concerns` there. `concerns` points to any object of the
tenant (its target type is `AnyObject`), and the kernel offers no placement rule over such a
polymorphic end: a package with these rules cannot be installed. Keeping both paths also needed
extra logic: the hook kept its own placement beside the rule's, on unlink it had to tell one from
the other, and the repair counted the rule's placements apart.

## Decision

1. The module declares no placement rule for attached items. The placement rules it keeps are
   `stepInRoom` and `archiveProject`, both over ends of its own types.
2. An item comes into the read room of a project or step only by a placement of the module's own
   (origin `own`). `settleAttachments` places it when it is linked at `attachments`, after the
   checks of [0010](0010-attaching-shares-only-what-the-caller-reads.md) (point 2: the caller reads
   every readable part). `fileItem` files an item into the project or step room; a frozen item it
   links at `attachments` instead.
3. Unlinking at `attachments` ends only that placement, once `attachments` of that project or step
   no longer names the item. Other placements of the item stay.
4. A link at `concerns` alone places nothing in a read room. It still says what an item is about,
   `fileItem` still makes it, and the removals still check frozen items linked through it, but it
   shares nothing for reading.
5. The upgrade from a version before 0.5.0 links every document and task whose `concerns` names a
   project or step at `attachments` of that project or step, once, and places it in its read room.
   Later upgrades and the repair never do this. In 0.4.0 the
   members read these items through conditions of the profiles; so they keep reading them.

## Alternatives considered

- **Keep the rules and wait for the kernel to allow polymorphic ends in them:** the package cannot
  be installed until then.
- **A rule per concrete type behind `concerns`:** the end is declared by other modules on
  `AnyObject`; the module cannot list every type that may point there.
- **Place on a `concerns` link through a hook of the module:** the hook would run for links of
  other modules' types, which the module does not own, and would share without the check of
  [0010](0010-attaching-shares-only-what-the-caller-reads.md).

## Consequences

Sharing for reading always goes through the project's or step's side, which needs write there, and
always checks that the caller reads what it shares. A person who writes only their own document
and reads the project can no longer share it by linking `concerns`; they ask someone who writes
the project or step, or call `fileItem` with write on the target. The repair no longer counts a
link at `concerns` as keeping an item in a read room.

Without point 5, members would lose read on the items 0.4.0 shared through `concerns`, because
nothing places them any more. The upgrade from a version before 0.5.0 keeps that reading by
linking them at `attachments` once, as the module's account. A link at `concerns` made after the upgrade shares nothing; to share
such an item, link it at `attachments` or file it with `fileItem`. This holds for subtype or part
items (a mail with a document part, for example) as well.

**Update of 2026-12-24.** The rule `archiveProject` is gone; the module keeps only `stepInRoom`
([0017](0017-project-state-is-attached-types-progress-is-computed.md)).
