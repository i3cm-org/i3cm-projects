import { ns, indexed, unique, partOf, noFreeze, noClone, notClonable, requires, weak, seat, Ref, Text, LocalDate, DateTime, Int, Enum, AnyObject } from "@i3cm/lib";
import { Carrier, Room, Folder as BaseFolder } from "@i3cm/base";

/**
 * A project. The module gives it two rooms when it is created: the project room below `projects`
 * (below `projects/archive` while archived), where the project, its steps and dependencies and the
 * project's own documents and tasks lie, and a read room below `projects/attached`, where items
 * attached to the project lie for reading. Who takes part, and in which role, are its parties
 * (`Party`); access comes from the seats of the project's rooms (room kinds `project`, `general`,
 * `attached`), which the module fills from the parties.
 * Its state is a set of types attached to it: `OnHold`, `Cancelled`, `Archived`.
 * Frozen only when it is closed (archiveProject): an archived project frozen for good with its
 * parties, steps, dependencies and folders. Its links then show the state of that moment; nothing
 * is attached to it any more. Work goes on in a copy.
 * Every project has one project folder (`ProjectFolder`), created with it: a folder that orders the
 * project's documents, mails and tasks without giving rights. Areas (`Area`) give rights other
 * than the project's, in rooms beside the project room.
 * Copied through `cloneProject` (the kernel's `clone`): the copy takes the project's values, steps,
 * dependencies and parties, and its project folder with the folders in it but without what they
 * file; the module builds its rooms and seats in the create hooks (`clonedFrom`), so the
 * references to the source's rooms and its attachments are `@noClone`, and the manager and
 * members derive from the copy's seats. The state types and `NeedsRepair` are `@noClone` too: a copy is active. Areas and
 * their entries are not copied (`@notClonable`), nor the parties named for an area.
 */
@ns("projects")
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
  @noClone room!: Ref<Room, "roomProject", "0..1">;
  /**
   * The read room of the project below `projects/attached`; set by the module only. Optional: a
   * project of an earlier build lacks it until the repair makes it, and a required end would make
   * the kernel refuse every write to such a project, the upgrade included.
   */
  @noClone attachedRoom?: Ref<Room, "attachedOfProject", "0..1">;
  /**
   * The room "General" below the project room, for what belongs to the project but to no folder:
   * where roles with access `write` file documents and tasks. Set by the module only; optional
   * for the same reason as `attachedRoom`.
   */
  @noClone generalRoom?: Ref<Room, "generalOfProject", "0..1">;
  /**
   * Who holds the seat `manager` of the project room: the account or group of the manager party.
   * Derived by the kernel from the seat, read only; the manager is named through the parties
   * (`handOverProject`).
   */
  @noClone @seat("project", "manager") projectManager?: Ref<Carrier, "managedProjects">[];
  /**
   * Who holds the seat `members` of the project room: everyone who reads the project through a
   * role, other than the manager's (the filled parties of the roles with access read or write).
   * Derived by the kernel from the seat, read only.
   */
  @noClone @seat("project", "members") projectMembers?: Ref<Carrier, "projectMemberships">[];
  /**
   * Whether a step's current lead may hand the step over, changing `stepLead` itself. Missing means
   * no: then only the manager, a member and an administrator of projects name a step's lead.
   */
  leadMayHandOver?: boolean;
  /**
   * Items shared with the project for reading, also frozen ones (a mail): whoever writes the
   * project and reads the item may attach it; it is placed in the project's read room.
   */
  @noClone attachments?: Ref<AnyObject, "attachedToProjects">[];
  /**
   * A removal begun by an earlier build, which removed projects in sections; projects are no longer
   * removed, and nothing sets it any more. Taking the project out of the archive clears it.
   * Missing on projects that no removal has begun.
   */
  @noClone removal?: string;
}

/**
 * A step of a project, with dates. `start` and `finish` are calendar days, both inclusive; a
 * milestone is a step with `milestone` set and `start` equal to `finish`. The person or group
 * leading the step (the seat `lead` of the step room, `stepLead`) writes the step and what lies in
 * its room. The step room is a child of the project room, its read room a child of the project's
 * read room. Part of its project: deleted with it, frozen with it when the project is closed.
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
  /**
   * Who leads the step: the holder of the seat `lead` of the step room, derived by the kernel, read
   * only. Set with the operation setStepLead (and `stepLead` of addStep).
   */
  @noClone @seat("step", "lead") stepLead?: Ref<Carrier, "ledSteps">[];
  /** The step room; set by the module only. */
  @noClone room!: Ref<Room, "roomStep", "0..1">;
  /** The read room of the step; set by the module only, optional as at the project. */
  @noClone attachedRoom?: Ref<Room, "attachedOfStep", "0..1">;
  /** Items shared with the step for reading, as at the project. */
  @noClone attachments?: Ref<AnyObject, "attachedToSteps">[];
}

/**
 * A dependency between two steps of the same project: the successor starts at the earliest on the
 * day after the predecessor finishes, plus `lag` days (negative for an overlap). This date rule is
 * not checked while one of the two steps is cancelled; the other rules still hold: same project, no
 * second dependency between the same steps, no cycle. Part of its successor: deleted with it,
 * frozen with it.
 */
@ns("projects")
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
@noClone
@requires(Project)
export class OnHold {
  heldSince!: DateTime;
  /**
   * Who put the project on hold; set by the module's operations. `@weak`: a record, so deleting
   * the account ends the link instead of being refused.
   */
  @weak heldBy?: Ref<Carrier, "heldProjects">;
  holdReason?: Text<"MD">;
}

/**
 * A cancelled project: attached by cancelProject (or directly), never taken off; work goes on in a
 * copy. Cancelling does not stop writing: the project stays readable and writable until it is
 * archived. Not on an archived project.
 */
@ns("projects")
@noClone
@requires(Project)
export class Cancelled {
  cancelledAt!: DateTime;
  /** Who cancelled the project; set by the module's operations. `@weak`, as `heldBy`. */
  @weak cancelledBy?: Ref<Carrier, "cancelledProjects">;
  cancelReason?: Text<"MD">;
}

/**
 * A completed project (the surface says "Completed"): attached by closeProject (or directly),
 * taken off by reopenProject. While it is attached, the project room and its area rooms are
 * protected against writing, so nobody writes, creates or deletes in them, the manager included.
 */
@ns("projects")
@noClone
@requires(Project)
export class Archived {
  archivedAt!: DateTime;
  /** Who archived the project; set by the module's operations. `@weak`, as `heldBy`. */
  @weak archivedBy?: Ref<Carrier, "archivedProjects">;
  archiveReason?: Text<"MD">;
  /**
   * When the module protected the project's rooms; set in the same order. An archived project
   * without it was never protected by the module (archived by an earlier version, or not yet
   * protected) and gets the protection; one with it whose project room is no longer protected
   * counts as reopened.
   */
  protectedAt?: DateTime;
  /**
   * When archiving the project for good began (archiveProject): the protection is lifted for the
   * freeze, which the next call of archiveProject or the repair queue finishes. The kernel freezes
   * at the end of a call and checks the parts against the protection as the call began, so the
   * call that lifts the protection cannot freeze yet.
   */
  freezingSince?: DateTime;
}

/**
 * A project that needs repair, work still to do: attached and taken off by an administrator of
 * projects or by the module's account. The project is not frozen (closed) while it is attached,
 * and a closed project takes it no more.
 */
@ns("projects")
@noClone
@requires(Project)
@noFreeze
export class NeedsRepair {
  /** Why: `upgrade` (and `upgrade from before 0.5.0`) from the upgrade, or what an administrator wrote. */
  repairReason!: string;
  /** Failed attempts, halved by each attempt that ends well; the schedule repairQueue leaves the project to people at 5. */
  failures?: Int;
  /** The error of the last failed attempt, as far as it is known. */
  lastError?: string;
  /** When the schedule marked the attempt in progress; the next run works on it. */
  attemptAt?: DateTime;
  /** Where the repair goes on: set by the schedule when a run did not finish the project; `core>…` is the core (seats left for the queue) and then that position. */
  position?: string;
  /**
   * The finding of a project the schedule gave up on: `pending` until a run writes it, `raised`
   * once written, `failed` when it could not be written (`lastError` says why).
   */
  findingState?: Enum<"pending" | "raised" | "failed">;
  /** Sections in a row the schedule gave the project while its seats were open; at 3 it gives way to another project of the queue that waits. */
  turns?: Int;
  /** When the project last gave way to another project of the queue (after its turns with seats open, or as one of the rest for a project with seats open); of the projects with seats open that all had their turns, the one that gave way first goes next, and the rest gets a run once each of them gave way since it last did. */
  yieldedAt?: DateTime;
  /** The area (its ID) where the schedule's reading of seats goes on: the areas before it were settled when it read them. A change that leaves seats to the queue takes it back to the first area (empty). */
  seatsFrom?: string;
  /** The area (its ID) where the schedule's sweep for unseats goes on: a change that leaves unseats to the queue starts a round over every area from here, and the schedule reads for unseats ahead of any seat until the round is through. */
  unseatsFrom?: string;
  /** How many areas the sweep for unseats still reads; empty when no sweep is on. */
  unseatsLeft?: Int;
}

/**
 * A role a party takes in a project. The module brings `projects:manager` (write, exactly one per
 * project), `projects:member` (read, many) and `projects:contributor` (write, many); other modules
 * and the tenant add their own. Kept in the room `projects/roles`.
 */
@ns("projects")
export class RoleKind {
  /** With a namespace (`projects:manager`, `tenant:surveyor`), so that roles of modules and of the tenant do not collide. */
  @indexed @unique key!: string;
  @indexed label!: string;
  /**
   * What a filled party of this role reaches in its project: nothing, reading everything, or
   * reading everything and creating and writing documents and tasks. The project, its plan, its
   * parties and its state are written by the manager (and administrators of projects) only. Fixed
   * once a party has the role.
   */
  access!: Enum<"none" | "read" | "write">;
  /** `one`: at most one party of this role per project. Missing means many. */
  cardinality?: Enum<"one" | "many">;
  /** Filled parties of this role every project needs. Missing means none. */
  minimum?: Int;
}

/**
 * Someone taking part in a project, in a role. Part of the project. An empty `who` is a role not
 * filled yet: it gives nobody access. A role with access needs an account or a group at `who`.
 * `from`, `until` and `note` only describe; they change no rights (deleting the party ends the
 * access).
 */
@ns("projects")
export class Party {
  @partOf partyProject!: Ref<Project, "parties">;
  role!: Ref<RoleKind, "roleParties">;
  who?: Ref<AnyObject, "partyIn">;
  from?: LocalDate;
  until?: LocalDate;
  note?: Text<"MD">;
  /**
   * An area of the same project: the party takes its role in this area only, not in the project.
   * Never for the manager.
   */
  area?: Ref<Area, "areaParties">;
  /**
   * Set by the module on the manager party it gives the creator of a project that names no
   * manager. A manager party added to the project later replaces it, rather than standing beside it.
   */
  byDefault?: boolean;
}

/**
 * The folder of a project: created with the project (`createProject`, or any create of a project),
 * a part of it, and the top of the project's folders. A folder orders documents, mails and tasks
 * without giving rights: filing an object (`base:Folder.items`) needs write on the folder and read
 * on the object, and the object stays in its rooms. The project folder lies in the project's rooms
 * as a part of the project; it goes only with the project, so never (projects are not deleted).
 * Copied with the project, with its folders and without what they file.
 */
@ns("projects")
export class ProjectFolder extends BaseFolder {
  /** The project; set by the module when it creates the folder. */
  @partOf project?: Ref<Project, "projectFolder", "0..1">;
}

/**
 * A folder in the folder of a project ("Costs", "Reports"): a sub-folder (`base:Folder.parent`)
 * of the project folder or of another folder of the same project, and a part of it, so it lies
 * where the project folder lies, the project room. It stays below the project folder of its
 * project; the project's manager and administrators of projects rename and move it. Naming an
 * area at `defaultArea` places the folder in that area's room as well (the placement rule
 * `folderInArea`): who takes part only in the area sees the folder there, and `fileItem` places
 * what it files into the folder in that area unless told otherwise. Deleting a folder deletes its
 * sub-folders; what they file stays where it lies.
 */
@ns("projects")
export class Folder extends BaseFolder {
  /**
   * The area this folder lies in as well, and where fileItem places what it files into this
   * folder. An area of the same project. Not copied; ends when the area is deleted.
   */
  @weak @noClone defaultArea?: Ref<Area, "defaultFolders">;
}

/**
 * An area of a project ("Costs", "Board"): a room of its own below `projects/folders` (room kind
 * `area`), beside the project room, where roles get other access than in the project. Part of the project. Access in
 * an area follows the roles of the project unless an entry (`AreaAccess`) gives a role other
 * access there; parties named for the area (`Party.area`) take their role there only; the manager
 * reaches every area. Areas lie side by side and inherit nothing from each other. Documents and
 * tasks lie in an area when they are created there or filed there (`fileItem`); they do not
 * become parts of the area or the project. Deleted through `removeArea`.
 */
@ns("projects")
@notClonable
export class Area {
  @partOf areaProject!: Ref<Project, "areas">;
  @indexed name!: string;
  /** The area room below `projects/folders`; set by the module only. */
  room!: Ref<Room, "roomArea", "0..1">;
  /**
   * Set by `removeArea` only, while it takes the seats of a large area's room off in parts: from
   * then on the hooks seat nobody new there, and the call that fits deletes the area. Not copied.
   */
  @noClone removing?: boolean;
}

/**
 * The access a role has in an area instead of the access it has in the project: narrower (none) or
 * wider. Part of its area. Only plus rights: someone in two roles has the wider access.
 */
@ns("projects")
@notClonable
export class AreaAccess {
  @partOf accessArea!: Ref<Area, "accessEntries">;
  accessRole!: Ref<RoleKind, "areaAccessEntries">;
  access!: Enum<"none" | "read" | "write">;
}
