# 0007 — Dates are calendar days, dependencies are finish to start

- Status: accepted
- Date: 2026-11-28

## Context

The module is kept deliberately small: it should give teams a clear plan with rights, checks and a
chart, without becoming a full scheduling engine. Working calendars, hours,
resources and the other kinds of dependency each add rules and edge cases.

## Decision

1. `start` and `finish` are calendar days, both inclusive; a milestone starts and finishes on the
   same day.
2. The only kind of dependency is finish to start, with a lag in whole days; a negative lag allows
   an overlap.
3. The rule of a dependency is not checked while one of its two steps is cancelled.
4. A step stores start and finish, never a duration, so the two cannot drift apart; a milestone is
   a flag on a step, not a type of its own, so it shares rights, views and dependencies with steps;
   a dependency is an object that is part of its successor, with room for `kind` and `lag`.

## Alternatives considered

- **Working calendars and hours:** much more logic in the hooks and the chart than most
  plans need.
- **All four kinds of dependency:** more rules, and the chart's moving of successors becomes harder
  to follow.

## Consequences

The rules are simple to check and to explain. The `kind` attribute keeps room for more kinds later
without changing the data.
