# 0006 — The project status follows its steps only towards done and back to active

- Status: superseded by [0017](0017-project-state-is-attached-types-progress-is-computed.md)
- Date: 2026-11-28

## Context

A project whose steps are all finished is finished, and people forget to say so. Other states of a
project, such as on hold or cancelled, are decisions that the steps cannot express.

## Decision

1. A step that becomes done gets progress 100.
2. A project becomes `done` when every step is done or cancelled and at least one is done; a done
   project for which this no longer holds becomes `active` again.
3. `planned`, `on_hold` and `cancelled` are set only by hand; a project in `on_hold` or `cancelled`
   is left alone.

## Alternatives considered

- **Status entirely by hand:** done projects stay active.
- **Status entirely derived:** decisions such as putting a project on hold cannot be recorded.

## Consequences

The derived part is small and predictable. The hooks run whenever a step enters or leaves the open
or done steps, is deleted, or moves between projects.

**Update of 2026-12-24.** Superseded: the progress is computed and stored nowhere, and on hold,
cancelled and archived are types attached to the project
([0017](0017-project-state-is-attached-types-progress-is-computed.md)). The hooks of points 1 and 2
are gone.
