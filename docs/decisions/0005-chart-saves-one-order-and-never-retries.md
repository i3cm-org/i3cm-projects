# 0005 — The Gantt chart saves a draft as one order and never retries by itself

- Status: accepted
- Date: 2026-11-29

## Context

Dragging one step often moves its successors too. Saving each step on its own would leave the plan
broken between two writes and would be refused by the schedule rules. Several people may edit the
same plan; the chart must not overwrite changes it has not seen. Network errors and busy servers
happen.

## Decision

1. Changes go into a draft first; the chart shows rule violations as feedback but does not block
   saving.
2. **Save** sends the whole draft as one order, with only the changed dates, the versions read when
   the chart was loaded, and an idempotency key.
3. The server has the last word. On a conflict, a missing step or missing rights, the draft is
   dropped and the current state shown. On a busy server or a lock, the draft stays and saving again
   repeats the same order with the same key.
4. The chart never retries by itself.
5. The chart edits dates only; status, progress, dependencies and new steps are edited in the
   views and through operations. Moving successors along only pushes forward, starting from the
   step that changed, so steps elsewhere in the plan stay where they are.
6. The chart does not ask for rights beforehand; the server refuses what the person may not
   change.

## Alternatives considered

- **Save each step at once:** intermediate plans break the rules and conflicts are lost.
- **Block saving on a local violation:** the server's rules are the reference; a local copy can be
  stale.
- **Automatic retries:** a person should see why a save did not go through.

## Consequences

A save is all or nothing, and repeated saves are safe. A person may lose a draft when someone else
changed the plan meanwhile; the chart then shows the newer state.
