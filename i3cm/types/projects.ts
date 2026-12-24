import { ns, indexed, partOf, noFreeze, requires, Ref, Text, LocalDate, DateTime, Int, Enum, AnyObject } from "@i3cm/lib";
import { Carrier, Room } from "@i3cm/base";

/**
 * A project. The module gives it two rooms when it is created: the project room below `projects`
 * (below `projects/archive` while archived), where the project, its steps and dependencies and the
 * project's own documents and tasks lie, and a read room below `projects/attached`, where items
 * attached to the project lie for reading. Access comes from groups in the project room (members,
 * manager, participants) that the module keeps in step with `projectMembers` and `projectManager`.
 * Its state is a set of types attached to it: `OnHold`, `Cancelled`, `Archived`.
 * Not frozen: a plan is a living record; an archived project is kept instead.
 */
@ns("projects")
@noFreeze
export class Project {
  @indexed name!: string;
  description?: Text<"MD">;
  /**
   * Deprecated: the state of a project is the state types attached to it (`OnHold`, `Cancelled`,
   * `Archived`) over the progress of its steps, which is computed. New projects leave this empty;
   * projects of earlier builds keep it until they are converted, and until then `on_hold`,
   * `cancelled` and `archived` here count as the state type of that name.
   */
  @indexed status?: Enum<"planned" | "active" | "on_hold" | "done" | "cancelled" | "archived">;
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
   * A removal begun by an earlier build, which removed projects in sections; projects are no longer
   * removed, and nothing sets it any more. Taking the project out of the archive clears it.
   * Missing on projects that no removal has begun.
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

/**
 * A project on hold: attached by holdProject (or directly by its manager or an administrator of
 * projects), taken off by resumeProject. Only on a project that is neither cancelled nor archived.
 * While attached it is the record of who put the project on hold, when and why; once taken off,
 * the project's versions keep it.
 */
@ns("projects")
@requires(Project)
export class OnHold {
  heldSince!: DateTime;
  /** Who put the project on hold; set by the module's operations. */
  heldBy?: Ref<Carrier, "heldProjects">;
  holdReason?: Text<"MD">;
}

/**
 * A cancelled project: attached by cancelProject (or directly), never taken off; work goes on in a
 * copy. Cancelling does not stop writing: the project stays readable and writable until it is
 * archived. Not on an archived project.
 */
@ns("projects")
@requires(Project)
export class Cancelled {
  cancelledAt!: DateTime;
  /** Who cancelled the project; set by the module's operations. */
  cancelledBy?: Ref<Carrier, "cancelledProjects">;
  cancelReason?: Text<"MD">;
}

/**
 * An archived project: attached by archiveProject (or directly), taken off by reopenProject. While
 * it is attached, the project room hangs below `projects/archive` and nobody taking part writes,
 * creates or deletes in the project's rooms, the manager included.
 */
@ns("projects")
@requires(Project)
export class Archived {
  archivedAt!: DateTime;
  /** Who archived the project; set by the module's operations. */
  archivedBy?: Ref<Carrier, "archivedProjects">;
  archiveReason?: Text<"MD">;
}

/**
 * A project that needs repair, work still to do: attached and taken off by an administrator of
 * projects or by the module's account. The project is not frozen while it is attached.
 */
@ns("projects")
@requires(Project)
@noFreeze
export class NeedsRepair {
  repairReason!: string;
  /** Failed attempts so far. */
  failures?: Int;
  lastError?: string;
}
