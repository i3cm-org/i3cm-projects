# 0003 — Every project and every step has a room of its own

- Status: accepted
- Date: 2026-11-28 (sharing through rooms added 2026-11-30)

## Context

Projects collect material of every kind: documents, tasks, mails, images. Rights that name each
type and each reference miss what other modules bring later. People also expect that putting
something "into the project" shares it, and taking it out ends that.

## Decision

1. Each project gets a room below the module room; each step gets a room below its project's room.
2. Projects and steps lie in the project's room; a step's own room holds what is attached to that
   step.
3. Whatever lies in a project room or step room is readable for the people of that project or
   step, whatever its type. Only tasks, deadlines and documents become writable through a room.
4. The module creates and deletes these rooms in its operations; a room that still holds something
   is kept and named in the answer.

## Alternatives considered

- **One room for all projects:** sharing would depend on references only, and types of other
  modules would stay invisible.
- **A group per project, assigned by hand:** every project would need an administrator.
- **Write on everything in a room:** the project's people could change renditions, images and mails
  that other modules keep.

## Consequences

Sharing by placing works for every type. Removing steps and projects has to move or keep what lies
in their rooms: `removeStep` moves what it can into the project's room and keeps the step room only
for items of other modules' types or parts of other objects; `removeProject` deletes the project
room only when it is empty. The step rooms have to be linked to their project so that the project's people
reach them (`stepRooms`), which needs its own checks ([0004](0004-room-links-checked-by-the-module.md)).
