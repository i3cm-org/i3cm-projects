import { ns, indexed, partOf, noFreeze, Ref, Text, LocalDate, Int, Enum, AnyObject } from "@i3cm/lib";
import { Carrier, Room } from "@i3cm/base";

/**
 * A project. The module gives it two rooms when it is created: the project room below `projects`
 * (below `projects/archive` while archived), where the project, its steps and dependencies and the
 * project's own documents and tasks lie, and a read room below `projects/attached`, where items
 * attached to the project lie for reading. Access comes from groups in the project room (members,
 * manager, participants) that the module keeps in step with `projectMembers` and `projectManager`.
 * Not frozen: a plan is a living record; an archived project is kept instead.
 */
@ns("projects")
@noFreeze
export class Project {
  @indexed name!: string;
  description?: Text<"MD">;
  /** `archived`: closed and kept; nobody taking part writes in its rooms any more. */
  @indexed status!: Enum<"planned" | "active" | "on_hold" | "done" | "cancelled" | "archived">;
  /** The project room; set by the module only. */
  room!: Ref<Room, "roomProject", "0..1">;
  /** The read room of the project below `projects/attached`; set by the module only. */
  attachedRoom!: Ref<Room, "attachedOfProject", "0..1">;
  /** Who manages the project: writes the project, its steps and dependencies. */
  projectManager!: Ref<Carrier, "managedProjects">;
  /** Who takes part: reads the project, its steps and what is attached to them. */
  projectMembers!: Ref<Carrier, "projectMemberships">[];
  /**
   * Whether a step's current lead may hand the step over, changing `stepLead` itself. Missing means
   * no: then only the manager, a member and an administrator of projects name a step's lead.
   */
  leadMayHandOver?: boolean;
  /**
   * Items shared with the project for reading, also frozen ones (a mail): whoever writes the
   * project and reads the item may attach it; it is placed in the project's read room.
   */
  attachments?: Ref<AnyObject, "attachedToProjects">[];
  /**
   * The removal under way, set by the module only: `removeProject` writes a fresh value when its
   * checks pass, and taking the project out of the archive clears it, so that a reopen ends that
   * removal for good. Missing on projects that no removal has begun.
   */
  removal?: string;
}

/**
 * A step of a project, with dates. `start` and `finish` are calendar days, both inclusive; a
 * milestone is a step with `milestone` set and `start` equal to `finish`. The person or group
 * leading the step (`stepLead`) writes the step and what lies in its room. The step room is a
 * child of the project room, its read room a child of the project's read room. Part of its
 * project: deleted with it.
 */
@ns("projects")
@noFreeze
export class Step {
  @indexed name!: string;
  description?: Text<"MD">;
  @partOf stepProject!: Ref<Project, "steps">;
  @indexed start!: LocalDate;
  @indexed finish!: LocalDate;
  milestone?: boolean;
  @indexed status!: Enum<"planned" | "active" | "done" | "cancelled">;
  /** Progress in percent, 0 to 100. Set to 100 by the module when the step becomes done. */
  progress?: Int;
  stepLead?: Ref<Carrier, "ledSteps">;
  /** The step room; set by the module only. */
  room!: Ref<Room, "roomStep", "0..1">;
  /** The read room of the step; set by the module only. */
  attachedRoom!: Ref<Room, "attachedOfStep", "0..1">;
  /** Items shared with the step for reading, as at the project. */
  attachments?: Ref<AnyObject, "attachedToSteps">[];
}

/**
 * A dependency between two steps of the same project: the successor starts at the earliest on the
 * day after the predecessor finishes, plus `lag` days (negative for an overlap). This date rule is
 * not checked while one of the two steps is cancelled; the other rules still hold: same project, no
 * second dependency between the same steps, no cycle. Part of its successor: deleted with it.
 */
@ns("projects")
@noFreeze
export class Dependency {
  @partOf successor!: Ref<Step, "predecessorLinks">;
  predecessor!: Ref<Step, "successorLinks">;
  kind!: Enum<"finish_start">;
  lag?: Int;
}
