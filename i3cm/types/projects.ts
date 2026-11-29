import { ns, indexed, partOf, Ref, Text, LocalDate, Int, Enum } from "@i3cm/lib";
import { Carrier, Room } from "@i3cm/base";

/**
 * A project. It has exactly one room of its own (created by the module when the project is
 * created) below the module room `projects`; its steps get rooms below that one. Access does not
 * come from the rooms but from the project's references: members read, the manager writes (see the
 * profiles in module.ts). Tasks and documents attach to a project or a step through their own
 * `concerns` reference.
 */
@ns("projects")
export class Project {
  @indexed name!: string;
  description?: Text<"MD">;
  @indexed status!: Enum<"planned" | "active" | "on_hold" | "done" | "cancelled">;
  /** The room of the project; one room belongs to at most one project. */
  room!: Ref<Room, "roomProject", "0..1">;
  /** Who manages the project: writes the project, its steps and dependencies. */
  projectManager!: Ref<Carrier, "managedProjects">;
  /** Who takes part: reads the project, its steps, and the tasks and documents attached to them. */
  projectMembers!: Ref<Carrier, "projectMemberships">[];
}

/**
 * A step of a project, with dates. `start` and `finish` are calendar days, both inclusive; a
 * milestone is a step with `milestone` set and `start` equal to `finish`. The person or group
 * leading the step (`stepLead`) writes the step and what is attached to it. The step's room is a
 * child of the project room. Part of its project: deleted with it.
 */
@ns("projects")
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
  room?: Ref<Room, "roomStep", "0..1">;
}

/**
 * A dependency between two steps of the same project: the successor starts at the earliest on the
 * day after the predecessor finishes, plus `lag` days (negative for an overlap). This date rule is
 * not checked while one of the two steps is cancelled; the other rules still hold: same project, no
 * second dependency between the same steps, no cycle. Part of its successor: deleted with it.
 */
@ns("projects")
export class Dependency {
  @partOf successor!: Ref<Step, "predecessorLinks">;
  predecessor!: Ref<Step, "successorLinks">;
  kind!: Enum<"finish_start">;
  lag?: Int;
}
