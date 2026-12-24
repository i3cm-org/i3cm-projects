import type { ProfileDef, FilterDef, CarrierDef, OperationDef, HookDef } from "@i3cm/lib";

/**
 * Project management with graphical planning. Rights come from room assignments, which the module
 * keeps in step with the data: every project has a project room below `projects`, a room "General"
 * below that for content without a folder, every step a step room below the project room, and
 * every folder a room below `projects/folders`; groups in these rooms (one per role with access, among them `manager` and
 * `members`; `participants`; and `lead` per step) follow the project's parties (`Party`, in a role of
 * the catalog `RoleKind` in `projects/roles`) and `stepLead`, and the module's account assigns the
 * profiles below at these rooms (hook settleAccess). Items attached to a project or step lie,
 * readable only, in a separate read room below `projects/attached`. A project's state is a set of
 * types attached to it (`OnHold`, `Cancelled`, `Archived`); while `Archived` is attached its room
 * lies below `projects/archive` and carries a block on writing for everyone taking part.
 */
export const module = { name: "projects", requires: ["base", "tasks", "dms"], version: "0.6.0", minKernel: "0.13.0" };
export const rooms: string[] = ["projects", "projects/archive", "projects/attached", "projects/roles", "projects/folders"];

/*
 * The profiles member, contributor, manager, lead, planReader, attachedReader and archived name no room and are
 * assigned only by the module's account (hook settleAccess), at a project room, step room or read
 * room, where their rights act. The others are assigned by the tenant administrator.
 */
export const profiles: ProfileDef[] = [
  /** Reads everything in the project room, the step rooms below it included. Assigned to the group of a role with access read (`members`). */
  { name: "member", assign: "data", rights: [
    { sign: "+", art: ["read"], types: ["*"] } ] },
  /**
   * Reads everything in its room and creates and writes documents and tasks there. Assigned to the
   * group of a role with access write other than the manager's at the project's room "General"
   * (the project room itself they read through `member`), and at a folder room where the role has
   * access write.
   */
  { name: "contributor", assign: "data", rights: [
    { sign: "+", art: ["read"], types: ["*"] },
    { sign: "+", art: ["create", "write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"] } ] },
  /**
   * Writes the project, creates and writes steps, dependencies, documents and tasks in its rooms,
   * names the parties, puts the project on hold, cancels and archives it (attaches the state types;
   * takes off OnHold and Archived). Assigned to the group `manager`.
   */
  { name: "manager", assign: "data", rights: [
    { sign: "+", art: ["read"], types: ["*"] },
    { sign: "+", art: ["write"], types: ["projects:Project"] },
    { sign: "+", art: ["create", "write", "delete"], types: ["projects:Party"] },
    { sign: "+", art: ["create"], types: ["projects:Folder", "projects:FolderAccess"] },
    { sign: "+", art: ["delete"], types: ["projects:FolderAccess"] },
    { sign: "+", art: ["create", "write"], types: ["projects:Step", "projects:Dependency"] },
    { sign: "+", art: ["delete"], types: ["projects:Dependency"] },
    { sign: "+", art: ["create"], types: ["projects:OnHold", "projects:Cancelled", "projects:Archived"] },
    { sign: "+", art: ["delete"], types: ["projects:OnHold", "projects:Archived"] },
    { sign: "+", art: ["create", "write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"] } ] },
  /** Writes the step and creates and writes documents and tasks in its room. Assigned to the group `lead` at the step room. */
  { name: "lead", assign: "data", rights: [
    { sign: "+", art: ["read"], types: ["*"] },
    { sign: "+", art: ["write"], types: ["projects:Step"] },
    { sign: "+", art: ["create", "write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"] } ] },
  /** Reads the plan of the project, nothing else. Assigned to the group `participants`. */
  { name: "planReader", assign: "data", rights: [
    { sign: "+", art: ["read"], types: ["projects:Project", "projects:Step", "projects:Dependency", "projects:OnHold", "projects:Cancelled", "projects:Archived"] } ] },
  /** Reads the documents and tasks attached to a project or step. Assigned at its read rooms. */
  { name: "attachedReader", assign: "data", rights: [
    { sign: "+", art: ["read"], types: ["dms:Document", "dms:Rendition", "dms:Image", "tasks:Task", "tasks:Deadline"] } ] },
  /** Nobody taking part writes, creates or deletes in an archived project. Assigned to `participants` while archived. */
  { name: "archived", assign: "data", rights: [
    { sign: "block", art: ["write", "create", "delete"], types: ["*"] } ] },
  /** Reads the accounts and groups of the tenant and the catalog of roles, to name parties or a lead. */
  { name: "directory", rights: [
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" },
    { sign: "+", art: ["read"], types: ["projects:RoleKind"], room: "projects/roles" } ] },
  /**
   * Creates projects. Whoever creates a project without naming a manager becomes its manager; the
   * module refuses a new project whose manager is not the caller or one of its groups.
   */
  { name: "planner", includes: ["projects:directory"], rights: [
    { sign: "+", art: ["create"], types: ["projects:Project"], room: "projects" } ] },
  /**
   * Administers every project of the tenant. Deletes steps only through the operation; projects are
   * archived, never deleted. Attaches and takes off the state types and NeedsRepair (Cancelled is
   * never taken off). Names the parties of every project, also of an archived one, and keeps the
   * tenant's roles in the catalog.
   */
  { name: "admin", includes: ["projects:directory"], rights: [
    { sign: "+", art: ["read", "write", "create"], types: ["projects:Project", "projects:Step", "projects:Dependency"], room: "projects" },
    { sign: "+", art: ["read", "write", "create", "delete"], types: ["projects:Party"], room: "projects" },
    { sign: "+", art: ["read", "write", "create", "delete"], types: ["projects:Folder", "projects:FolderAccess"], room: "projects" },
    { sign: "+", art: ["read", "write", "create", "delete"], types: ["projects:RoleKind"], room: "projects/roles" },
    { sign: "+", art: ["read", "create"], types: ["projects:OnHold", "projects:Cancelled", "projects:Archived", "projects:NeedsRepair"], room: "projects" },
    { sign: "+", art: ["delete"], types: ["projects:OnHold", "projects:Archived", "projects:NeedsRepair"], room: "projects" },
    { sign: "+", art: ["delete"], types: ["projects:Dependency"], room: "projects" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "projects" } ] },
  /**
   * Only for the module's account: builds and removes rooms, groups, memberships and assignments,
   * places items, hangs the room of an archived project below `projects/archive`, and attaches and
   * takes off the state types in the operations that change a project's state. Holds every
   * right of the profiles it assigns, except the block. Reads every type in the root room, so that
   * it sees every part of an item before placing it. Operations check the caller first.
   */
  { name: "system",
    selfService: "module account: keeps rooms, groups and assignments in step with the project data inside operations and hooks that check the caller first",
    rights: [
    { sign: "+", art: ["read", "place", "remove"], types: ["*"], room: "projects" },
    { sign: "+", art: ["create", "write", "delete", "place", "remove"], types: ["base:Room"], room: "projects" },
    { sign: "+", art: ["grant"], types: ["base:Group", "base:GroupMembership", "base:Assignment"], room: "projects" },
    { sign: "+", art: ["create", "write"], types: ["projects:Project"], room: "projects" },
    { sign: "+", art: ["create", "write", "delete"], types: ["projects:Step", "projects:Dependency", "projects:Party", "projects:Folder", "projects:FolderAccess"], room: "projects" },
    { sign: "+", art: ["create", "write"], types: ["projects:RoleKind"], room: "projects/roles" },
    { sign: "+", art: ["create", "write"], types: ["projects:OnHold", "projects:Cancelled", "projects:Archived", "projects:NeedsRepair"], room: "projects" },
    { sign: "+", art: ["delete"], types: ["projects:OnHold", "projects:Archived", "projects:NeedsRepair"], room: "projects" },
    { sign: "+", art: ["create", "write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects" },
    { sign: "+", art: ["read"], types: ["*"], room: "root" } ] },
];

/** The module's own account. */
export const carriers: CarrierDef[] = [ { name: "system", profiles: ["system"] } ];

/**
 * Placement rules, applied by the kernel as the module's account at the end of every order:
 * - stepInRoom: a step lies in its step room as well.
 * The room of an archived project is hung below `projects/archive` by the hook settleAccess, not by
 * a rule: a rule triggers only on an attribute or a data end of its own type, not on a type
 * attached to the object.
 */
export const placements = [
  { name: "stepInRoom", type: "projects:Step", on: "room", action: "place", target: "room", fallback: "@projects" },
];

/**
 * Code in ops/. Operations ask the caller's rights first and act as the module's account only for
 * what the caller may not do directly (rooms, groups, assignments, placements). Those that make or
 * end memberships, assignments or the block through the module's account run only on a person's
 * own request (humanOnly).
 * - createProject, addStep, addDependency, moveStep: build the plan; the hook settleAccess builds the
 *   rooms, groups and assignments of a new project or step in the same order.
 * - removeStep: refuses while frozen items are attached through concerns; this check and then the
 *   deletion run in sections within a budget of reads and writes (`done: false` asks the caller to
 *   call again). Projects are not deleted: they are archived.
 * - fileItem: attaches a document or task to a project or step and places it in its room; a
 *   frozen item it links at `attachments` instead. A link at `concerns` alone places nothing.
 * - archiveProject, holdProject, resumeProject, cancelProject, reopenProject change a project's
 *   state: they attach or take off Archived, OnHold or Cancelled as the module's account after
 *   checking that the caller manages the project or administers projects (also while archived).
 * - handOverProject: the project's manager or an administrator of projects names the next manager;
 *   the module's account relinks `who` of the manager party in one order.
 * - removeFolder: the project's manager or an administrator of projects removes a folder without
 *   subfolders; its content is refused, or with moveContent moved to the project's room "General"
 *   in the same order; its parties, groups and room go with it.
 * - setupRoles (lifecycle activate; upgradeAccess does it too): puts the module's roles
 *   projects:manager, projects:member and projects:contributor into the catalog, by key, once.
 * - projectState (data source): progress() and state() of a project, computed from its steps and
 *   its state types; nothing stores them.
 * - repairAccess (projects:admin): full reconciliation of a project's rooms, groups, memberships,
 *   assignments and placements in sections, or counts what it would change; without a project it
 *   counts across the tenant.
 * Hook handlers (hookOnly):
 * - settleAccess: the rooms, groups, memberships and assignments a single change needs; with
 *   Archived attached or taken off, the block and the place of the project room. A project created
 *   by a person gets a manager party for its creator (byDefault), which a manager party added
 *   later replaces. A party linked or unlinked brings the group of its role in step with the
 *   project's parties of that role; naming someone in a role with access needs the right to grant
 *   at the project (its manager, an administrator of projects).
 * - guardParty (phase before): a party that names someone in a role with access does not leave
 *   its project or move to another one.
 * - settleAccess on folders, entries and a party's folder: a folder gets its room below
 *   projects/folders; the assignments at every folder room of the project follow the roles, the
 *   entries and the parties named for a folder (plus rights only; the manager reaches every
 *   folder; the block of an archived project reaches every folder room).
 * - guardFolder (phase before): a folder stays in its project and an entry at its folder; a folder
 *   is deleted through removeFolder; an entry is unlinked from its folder before it is deleted.
 * - checkParties (phase transaction, on projects, parties, folders and entries): exactly one
 *   manager, the cardinality and minimum of every role (parties named for a folder do not count),
 *   and an account or group at every filled party of a role with access, in the project or in a
 *   folder; a party named for a folder never as manager and only for a folder of its project.
 * - guardRole (phase before): the access of a role is fixed once a party has it; the module's own
 *   roles are changed and deleted by the module's account only.
 * - settleAttachments: places an item linked at `attachments` in the read room of the project or
 *   step, a placement of the module's own, and ends only that placement on unlink.
 * - checkPlan (phase transaction): once per order and type, on the end state, as the module's
 *   account: dates, dependencies, rooms and placements, and the manager rule for every account that
 *   wrote a new project.
 * - guardPlan (phase before, in the writer's identity): linking a step to a project or unlinking it
 *   needs write on that project; changing a dependency needs write on its successor's project.
 * - guardState (phase before): attaching or taking off a state type or NeedsRepair; who may, and
 *   which states go together (OnHold not on a cancelled or archived project, Cancelled not on an
 *   archived one or one on hold and never taken off, NeedsRepair only by an administrator of
 *   projects or the module's account). On a project it guards the deprecated status: only the
 *   module's account writes a value, cancelled is never cleared, archived and on_hold only by the
 *   manager or an administrator.
 * - guardDelete refuses deleting a project, for everyone, a step past removeStep, and a party that
 *   still names someone in a role with access (unlink `who` first, in the same order).
 * - upgradeAccess (lifecycle upgrade): full reconciliation of every project, in sections.
 */
export const operations: OperationDef[] = [
  { name: "createProject", impersonates: ["system"], humanOnly: true },
  { name: "addStep", impersonates: ["system"], humanOnly: true },
  { name: "addDependency", impersonates: ["system"] },
  { name: "moveStep", impersonates: ["system"], humanOnly: true },
  { name: "removeStep", impersonates: ["system"], humanOnly: true },
  { name: "fileItem", impersonates: ["system"] },
  { name: "archiveProject", impersonates: ["system"], humanOnly: true },
  { name: "holdProject", impersonates: ["system"] },
  { name: "resumeProject", impersonates: ["system"] },
  { name: "cancelProject", impersonates: ["system"] },
  { name: "reopenProject", impersonates: ["system"], humanOnly: true },
  { name: "handOverProject", impersonates: ["system"], humanOnly: true },
  { name: "removeFolder", impersonates: ["system"], humanOnly: true },
  { name: "projectState", dataSource: true },
  { name: "repairAccess", impersonates: ["system"], humanOnly: true },
  { name: "settleAccess", impersonates: ["system"], hookOnly: true },
  { name: "settleAttachments", impersonates: ["system"], hookOnly: true },
  { name: "checkPlan", hookOnly: true },
  { name: "guardPlan", impersonates: ["system"], hookOnly: true },
  { name: "guardState", impersonates: ["system"], hookOnly: true },
  { name: "guardDelete", impersonates: ["system"], hookOnly: true },
  { name: "checkParties", hookOnly: true },
  { name: "guardRole", impersonates: ["system"], hookOnly: true },
  { name: "guardParty", impersonates: ["system"], hookOnly: true },
  { name: "guardFolder", impersonates: ["system"], hookOnly: true },
  { name: "setupRoles", impersonates: ["system"], hookOnly: true },
  { name: "upgradeAccess", impersonates: ["system"], hookOnly: true },
];
export const hooks: HookDef[] = [
  { type: "projects:Project", on: "create", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "update", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "link", end: "projectMembers", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "unlink", end: "projectMembers", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "link", end: "projectManager", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "unlink", end: "projectManager", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "link", end: "partyProject", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "unlink", end: "partyProject", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "link", end: "role", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "unlink", end: "role", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "link", end: "who", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "unlink", end: "who", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "link", end: "folder", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "unlink", end: "folder", phase: "after", op: "settleAccess" },
  { type: "projects:Folder", on: "link", end: "folderProject", phase: "after", op: "settleAccess" },
  { type: "projects:Folder", on: "unlink", end: "folderProject", phase: "after", op: "settleAccess" },
  { type: "projects:Folder", on: "link", end: "parentFolder", phase: "after", op: "settleAccess" },
  { type: "projects:Folder", on: "unlink", end: "parentFolder", phase: "after", op: "settleAccess" },
  { type: "projects:FolderAccess", on: "link", end: "accessFolder", phase: "after", op: "settleAccess" },
  { type: "projects:FolderAccess", on: "unlink", end: "accessFolder", phase: "after", op: "settleAccess" },
  { type: "projects:FolderAccess", on: "link", end: "accessRole", phase: "after", op: "settleAccess" },
  { type: "projects:FolderAccess", on: "unlink", end: "accessRole", phase: "after", op: "settleAccess" },
  { type: "projects:FolderAccess", on: "update", phase: "after", op: "settleAccess" },
  { type: "projects:Step", on: "link", end: "stepLead", phase: "after", op: "settleAccess" },
  { type: "projects:Step", on: "unlink", end: "stepLead", phase: "after", op: "settleAccess" },
  { type: "projects:Step", on: "link", end: "stepProject", phase: "after", op: "settleAccess" },
  { type: "projects:Step", on: "unlink", end: "stepProject", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "link", end: "attachments", phase: "after", op: "settleAttachments" },
  { type: "projects:Project", on: "unlink", end: "attachments", phase: "after", op: "settleAttachments" },
  { type: "projects:Step", on: "link", end: "attachments", phase: "after", op: "settleAttachments" },
  { type: "projects:Step", on: "unlink", end: "attachments", phase: "after", op: "settleAttachments" },
  { type: "projects:Project", on: "delete", phase: "before", op: "guardDelete" },
  { type: "projects:Step", on: "delete", phase: "before", op: "guardDelete" },
  { type: "projects:Party", on: "delete", phase: "before", op: "guardDelete" },
  { type: "projects:Party", on: "link", end: "partyProject", phase: "before", op: "guardParty" },
  { type: "projects:Party", on: "unlink", end: "partyProject", phase: "before", op: "guardParty" },
  { type: "projects:Folder", on: "link", end: "folderProject", phase: "before", op: "guardFolder" },
  { type: "projects:Folder", on: "unlink", end: "folderProject", phase: "before", op: "guardFolder" },
  { type: "projects:Folder", on: "delete", phase: "before", op: "guardFolder" },
  { type: "projects:FolderAccess", on: "link", end: "accessFolder", phase: "before", op: "guardFolder" },
  { type: "projects:FolderAccess", on: "delete", phase: "before", op: "guardFolder" },
  { type: "projects:RoleKind", on: "update", phase: "before", op: "guardRole" },
  { type: "projects:RoleKind", on: "delete", phase: "before", op: "guardRole" },
  { type: "projects:Step", on: "link", end: "stepProject", phase: "before", op: "guardPlan" },
  { type: "projects:Step", on: "unlink", end: "stepProject", phase: "before", op: "guardPlan" },
  { type: "projects:Dependency", on: "update", phase: "before", op: "guardPlan" },
  { type: "projects:Dependency", on: "link", end: "successor", phase: "before", op: "guardPlan" },
  { type: "projects:Dependency", on: "link", end: "predecessor", phase: "before", op: "guardPlan" },
  { type: "projects:Project", phase: "transaction", on: ["create", "attach", "detach", "update", "link", "unlink"], op: "checkPlan" },
  { type: "projects:Step", phase: "transaction", on: ["create", "attach", "update", "link", "unlink", "part"], op: "checkPlan" },
  { type: "projects:Dependency", phase: "transaction", on: ["create", "attach", "update", "link", "unlink"], op: "checkPlan" },
  { type: "projects:Project", phase: "transaction", on: ["create", "link", "unlink", "part"], op: "checkParties" },
  { type: "projects:Party", phase: "transaction", on: ["create", "update", "link", "unlink", "delete"], op: "checkParties" },
  { type: "projects:Folder", phase: "transaction", on: ["create", "link", "unlink"], op: "checkParties" },
  { type: "projects:FolderAccess", phase: "transaction", on: ["create", "update", "link", "unlink"], op: "checkParties" },
  { type: "projects:Project", on: "create", phase: "before", op: "guardState" },
  { type: "projects:Project", on: "update", phase: "before", op: "guardState" },
  { type: "projects:OnHold", on: "create", phase: "before", op: "guardState" },
  { type: "projects:OnHold", on: "delete", phase: "before", op: "guardState" },
  { type: "projects:Cancelled", on: "create", phase: "before", op: "guardState" },
  { type: "projects:Cancelled", on: "delete", phase: "before", op: "guardState" },
  { type: "projects:Archived", on: "create", phase: "before", op: "guardState" },
  { type: "projects:Archived", on: "delete", phase: "before", op: "guardState" },
  { type: "projects:NeedsRepair", on: "create", phase: "before", op: "guardState" },
  { type: "projects:NeedsRepair", on: "delete", phase: "before", op: "guardState" },
  { type: "projects:Archived", on: "create", phase: "after", op: "settleAccess" },
  { type: "projects:Archived", on: "delete", phase: "after", op: "settleAccess" },
  { on: "activate", op: "setupRoles" },
  { on: "upgrade", op: "upgradeAccess" },
];

/*
 * A project counts as cancelled or archived while it carries the state type, or while the
 * deprecated `status` of an earlier build says so. Done is computed: a step done and none planned
 * or active.
 */
export const filters: Record<string, FilterDef> = {
  /** Open projects: not cancelled, not archived, not done; on hold counts as open. */
  activeProjects: { type: "projects:Project", where: "cancelledAt.empty() and archivedAt.empty() and not(status in ('cancelled', 'archived')) and (steps.status in ('planned', 'active') or not(steps.status = 'done'))" },
  openSteps: { type: "projects:Step", where: "status in ('planned', 'active')" },
  doneSteps: { type: "projects:Step", where: "status = 'done'" },
  closedSteps: { type: "projects:Step", where: "status in ('done', 'cancelled')" },
  archivedProjects: { type: "projects:Project", where: "archivedAt.exists() or status = 'archived'" },
  /** Projects with a step; projectState asks it, and the next three, for one project. */
  withSteps: { type: "projects:Project", where: "steps.exists()" },
  /** Projects with a step that is active or done. */
  withStartedSteps: { type: "projects:Project", where: "steps.status in ('active', 'done')" },
  /** Projects with a step that is planned or active. */
  withOpenSteps: { type: "projects:Project", where: "steps.status in ('planned', 'active')" },
  /** Projects with a step that is done. */
  withDoneSteps: { type: "projects:Project", where: "steps.status = 'done'" },
  /** Roles every project needs at least one filled party of; checkParties asks it. */
  rolesWithMinimum: { type: "projects:RoleKind", where: "minimum > 0" },
};
