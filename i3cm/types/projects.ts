import { ns, indexed, unique, partOf, noFreeze, noClone, notClonable, requires, weak, Ref, Text, LocalDate, DateTime, Int, Enum, AnyObject } from "@i3cm/lib";
import { Carrier, Room } from "@i3cm/base";

/**
 * A project. The module gives it two rooms when it is created: the project room below `projects`
 * (below `projects/archive` while archived), where the project, its steps and dependencies and the
 * project's own documents and tasks lie, and a read room below `projects/attached`, where items
 * attached to the project lie for reading. Who takes part, and in which role, are its parties
 * (`Party`); access comes from groups in the project room, one per role with access, that the
 * module keeps in step with the parties.
 * Its state is a set of types attached to it: `OnHold`, `Cancelled`, `Archived`.
 * Frozen only when it is closed (closeProject): an archived project frozen for good with its
 * parties, steps, dependencies and folders. Its links then show the state of that moment; nothing
 * is attached to it any more. Work goes on in a copy.
 * Copied through `cloneProject` (the kernel's `clone`): the copy takes the project's values, steps,
 * dependencies and parties, and the module builds its rooms, groups and access in the create hooks
 * (`clonedFrom`), so the references to the source's rooms, its attachments and the deprecated
 * manager and members are `@noClone`. The state types and `NeedsRepair` are `@noClone` too: a copy
 * is active. Folders and their entries are not copied yet (`@notClonable`), nor the parties named
 * for a folder.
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
   * Deprecated: the manager is the party in the role `projects:manager`. Projects of earlier builds
   * keep the link until they are converted; until then it counts as a manager party.
   */
  @noClone projectManager?: Ref<Carrier, "managedProjects">;
  /**
   * Deprecated: members are parties in the role `projects:member`. Projects of earlier builds keep
   * the links until they are converted; until then each counts as a member party.
   */
  @noClone projectMembers?: Ref<Carrier, "projectMemberships">[];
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
 * leading the step (`stepLead`) writes the step and what lies in its room. The step room is a
 * child of the project room, its read room a child of the project's read room. Part of its
 * project: deleted with it, frozen with it when the project is closed.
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
 * An archived project: attached by archiveProject (or directly), taken off by reopenProject. While
 * it is attached, the project room hangs below `projects/archive` and nobody taking part writes,
 * creates or deletes in the project's rooms, the manager included.
 */
@ns("projects")
@noClone
@requires(Project)
export class Archived {
  archivedAt!: DateTime;
  /** Who archived the project; set by the module's operations. `@weak`, as `heldBy`. */
  @weak archivedBy?: Ref<Carrier, "archivedProjects">;
  archiveReason?: Text<"MD">;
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
  /** Failed attempts in a row; the schedule repairQueue leaves the project to people at 5. */
  failures?: Int;
  /** The error of the last failed attempt, as far as it is known. */
  lastError?: string;
  /** When the schedule marked the attempt in progress; the next run works on it. */
  attemptAt?: DateTime;
  /** Where the repair goes on: set by the schedule when a run did not finish the project. */
  position?: string;
  /**
   * The finding of a project the schedule gave up on: `pending` until a run writes it, `raised`
   * once written, `failed` when it could not be written (`lastError` says why).
   */
  findingState?: Enum<"pending" | "raised" | "failed">;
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
   * A folder of the same project: the party takes its role in this folder and its subfolders
   * only, not in the project. Never for the manager.
   */
  folder?: Ref<Folder, "folderParties">;
  /**
   * Set by the module on the manager party it gives the creator of a project that names no
   * manager. A manager party added to the project later replaces it, rather than standing beside it.
   */
  byDefault?: boolean;
}

/**
 * A folder of a project ("Costs", "Reports"): part of the project, with a room of its own below
 * `projects/folders`, where the folder lies and where documents, mails and tasks are filed into
 * it. They do not become parts of the folder or the project. A subfolder names its parent at
 * `parentFolder`; the rooms of all folders lie side by side. Access in a folder follows the roles
 * of the project unless an entry (`FolderAccess`) gives a role other access there; the manager
 * reaches every folder. Deleted through `removeFolder`, empty.
 */
@ns("projects")
@notClonable
export class Folder {
  @partOf folderProject!: Ref<Project, "folders">;
  /** The folder this one is a subfolder of, of the same project. Missing: directly in the project. */
  parentFolder?: Ref<Folder, "subfolders">;
  @indexed name!: string;
  /** The folder room below `projects/folders`; set by the module only. */
  room!: Ref<Room, "roomFolder", "0..1">;
}

/**
 * The access a role has in a folder and, unless they have an entry of their own, its subfolders,
 * instead of the access it has above: narrower (none) or wider. Part of its folder. Only plus
 * rights: someone in two roles has the wider access.
 */
@ns("projects")
@notClonable
export class FolderAccess {
  @partOf accessFolder!: Ref<Folder, "accessEntries">;
  accessRole!: Ref<RoleKind, "folderAccessEntries">;
  access!: Enum<"none" | "read" | "write">;
}
