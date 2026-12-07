import type { ProfileDef, FilterDef, CarrierDef, OperationDef, HookDef } from "@i3cm/lib";

/**
 * Project management with graphical planning. Rights come from room assignments, which the module
 * keeps in step with the data: every project has a project room below `projects` and every step a
 * step room below that (created today by the operations createProject and addStep); groups in these
 * rooms (`members`, `manager`, `participants`, and `lead` per step) follow `projectMembers`,
 * `projectManager` and `stepLead`, and the module's account assigns the profiles below at these
 * rooms (planned: the hook settleAccess, which waits for kernel support for groups, memberships and
 * assignments in orders). Items attached to a project or step lie, readable only, in a
 * separate read room below `projects/attached`; an archived project room lies below
 * `projects/archive` and carries a block on writing for everyone taking part (planned: moving the
 * room needs placement rules, the block assignments in orders).
 */
export const module = { name: "projects", requires: ["base", "tasks", "dms"], version: "0.5.0" };
export const rooms: string[] = ["projects", "projects/archive", "projects/attached"];

const docsAndTasks = ["dms:Document", "tasks:Task", "tasks:Deadline"];
const readable = ["dms:Document", "dms:Rendition", "dms:Image", "tasks:Task", "tasks:Deadline"];
const plan = ["projects:Project", "projects:Step", "projects:Dependency"];

/*
 * The profiles member, manager, lead, planReader, attachedReader and archived are assigned only by
 * the module's account, at a project room, step room or read room; each right acts at the room of
 * its assignment (the room named below is the module room, where the profiles are never assigned).
 * The others are assigned by the tenant administrator. Planned: the module's account assigns them in
 * the hook settleAccess, which waits for the kernel; until then nobody holds them.
 */
export const profiles: ProfileDef[] = [
  /** Reads everything in the project room, the step rooms below it included. Assigned to the group `members`. */
  { name: "member", rights: [
    { sign: "+", art: ["read"], types: ["*"], room: "projects" } ] },
  /** Writes the project, creates and writes steps, dependencies, documents and tasks in its rooms. Assigned to the group `manager`. */
  { name: "manager", rights: [
    { sign: "+", art: ["read"], types: ["*"], room: "projects" },
    { sign: "+", art: ["write"], types: ["projects:Project"], room: "projects" },
    { sign: "+", art: ["create", "write"], types: ["projects:Step", "projects:Dependency"], room: "projects" },
    { sign: "+", art: ["delete"], types: ["projects:Dependency"], room: "projects" },
    { sign: "+", art: ["create", "write"], types: docsAndTasks, room: "projects" } ] },
  /** Writes the step and creates and writes documents and tasks in its room. Assigned to the group `lead` at the step room. */
  { name: "lead", rights: [
    { sign: "+", art: ["read"], types: ["*"], room: "projects" },
    { sign: "+", art: ["write"], types: ["projects:Step"], room: "projects" },
    { sign: "+", art: ["create", "write"], types: docsAndTasks, room: "projects" } ] },
  /** Reads the plan of the project, nothing else. Assigned to the group `participants`. */
  { name: "planReader", rights: [
    { sign: "+", art: ["read"], types: plan, room: "projects" } ] },
  /** Reads the documents and tasks attached to a project or step. Assigned at its read rooms. */
  { name: "attachedReader", rights: [
    { sign: "+", art: ["read"], types: readable, room: "projects/attached" } ] },
  /** Nobody taking part writes, creates or deletes in an archived project. Assigned to `participants` while archived. */
  { name: "archived", rights: [
    { sign: "block", art: ["write", "create", "delete"], types: ["*"], room: "projects" } ] },
  /** Reads the accounts and groups of the tenant, to name members, a manager or a lead. */
  { name: "directory", rights: [
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
  /** Creates projects. Planned: the module refuses one that does not name the caller or one of its groups as manager. */
  { name: "planner", includes: ["directory"], rights: [
    { sign: "+", art: ["create"], types: ["projects:Project"], room: "projects" } ] },
  /** Administers every project of the tenant. Deletes projects and steps only through the operations. */
  { name: "admin", includes: ["directory"], rights: [
    { sign: "+", art: ["read", "write", "create"], types: plan, room: "projects" },
    { sign: "+", art: ["delete"], types: ["projects:Dependency"], room: "projects" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "projects" } ] },
  /**
   * Only for the module's account: builds and removes rooms, groups, memberships and assignments,
   * places items, and in the hooks sets a done step's progress and the project status. Holds every
   * right of the profiles it assigns, except the block. Operations check the caller first.
   */
  { name: "system",
    selfService: "module account: keeps rooms, groups and assignments in step with the project data inside operations and hooks that check the caller first",
    rights: [
    { sign: "+", art: ["read", "place", "remove"], types: ["*"], room: "projects" },
    { sign: "+", art: ["create", "write", "delete", "place", "remove"], types: ["base:Room"], room: "projects" },
    { sign: "+", art: ["grant"], types: ["base:Group", "base:GroupMembership", "base:Assignment"], room: "projects" },
    { sign: "+", art: ["create", "write", "delete"], types: plan, room: "projects" },
    { sign: "+", art: ["create", "write"], types: docsAndTasks, room: "projects" },
    { sign: "+", art: ["read"], types: [...readable, "base:Carrier", "base:Room", "base:Group", "base:GroupMembership", "base:Assignment"], room: "root" } ] },
];

/** The module's own account. */
export const carriers: CarrierDef[] = [ { name: "system", profiles: ["system"] } ];

/**
 * Code in ops/. Operations ask the caller's rights first and act as the module's account only for
 * what the caller may not do directly (rooms, groups, assignments, placements).
 * - createProject, addStep, addDependency, moveStep: build the plan; createProject and addStep also
 *   create the rooms of the project or step; groups follow in the hooks (planned).
 * - removeStep, removeProject: removeProject refuses while own content lies only in the project's
 *   rooms. Planned: check frozen attachments and locks first, then delete in sections within a
 *   write budget (`done: false` asks the caller to call again).
 * - fileItem: attaches a document or task to a project or step and places it in its room.
 * - Planned: reopenProject takes a project out of the archive; repairAccess: full reconciliation of
 *   rooms, groups and assignments of a project, or counts what it would change.
 * Hook handlers (hookOnly):
 * - Planned: settleAccess: the groups, memberships and assignments a single change needs.
 * - settleAttachments: places an item linked at `attachments` in the read room, removes it on unlink.
 * - checkSchedule: on the end state, dates, dependencies and rooms (planned: the manager rule).
 * - onStepDone, settleProject: progress of a done step and project status from the steps.
 * - Planned: guardDelete refuses deleting a project or step past the module's operations.
 * - Planned: upgradeAccess, full reconciliation of every project after an upgrade, in sections.
 */
const op = (name: string): OperationDef => ({ name, impersonates: ["system"] });
const hookOp = (name: string): OperationDef => ({ name, impersonates: ["system"], hookOnly: true });
export const operations: OperationDef[] = [
  op("createProject"), op("addStep"), op("addDependency"), op("moveStep"), op("removeStep"),
  op("removeProject"), op("fileItem"), op("reopenProject"), op("repairAccess"),
  hookOp("settleAccess"), hookOp("settleAttachments"), hookOp("checkSchedule"), hookOp("onStepDone"),
  hookOp("settleProject"), hookOp("guardDelete"), hookOp("upgradeAccess"),
];
export const hooks: HookDef[] = [
  { type: "projects:Project", on: "create", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "update", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "link", end: "projectMembers", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "unlink", end: "projectMembers", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "link", end: "projectManager", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "unlink", end: "projectManager", phase: "after", op: "settleAccess" },
  { type: "projects:Step", on: "create", phase: "after", op: "settleAccess" },
  { type: "projects:Step", on: "link", end: "stepLead", phase: "after", op: "settleAccess" },
  { type: "projects:Step", on: "unlink", end: "stepLead", phase: "after", op: "settleAccess" },
  { type: "projects:Step", on: "link", end: "stepProject", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "link", end: "attachments", phase: "after", op: "settleAttachments" },
  { type: "projects:Project", on: "unlink", end: "attachments", phase: "after", op: "settleAttachments" },
  { type: "projects:Step", on: "link", end: "attachments", phase: "after", op: "settleAttachments" },
  { type: "projects:Step", on: "unlink", end: "attachments", phase: "after", op: "settleAttachments" },
  { type: "projects:Project", on: "delete", phase: "before", op: "guardDelete" },
  { type: "projects:Step", on: "delete", phase: "before", op: "guardDelete" },
  { type: "projects:Project", on: "create", phase: "commit", op: "checkSchedule" },
  { type: "projects:Project", on: "update", phase: "commit", op: "checkSchedule" },
  { type: "projects:Project", on: "link", end: "room", phase: "commit", op: "checkSchedule" },
  { type: "projects:Project", on: "link", end: "attachedRoom", phase: "commit", op: "checkSchedule" },
  { type: "projects:Step", on: "create", phase: "commit", op: "checkSchedule" },
  { type: "projects:Step", on: "update", phase: "commit", op: "checkSchedule" },
  { type: "projects:Step", on: "link", end: "stepProject", phase: "commit", op: "checkSchedule" },
  { type: "projects:Step", on: "unlink", end: "stepProject", phase: "commit", op: "checkSchedule" },
  { type: "projects:Step", on: "link", end: "room", phase: "commit", op: "checkSchedule" },
  { type: "projects:Step", on: "link", end: "attachedRoom", phase: "commit", op: "checkSchedule" },
  { type: "projects:Dependency", on: "create", phase: "commit", op: "checkSchedule" },
  { type: "projects:Dependency", on: "update", phase: "commit", op: "checkSchedule" },
  { type: "projects:Dependency", on: "link", end: "successor", phase: "commit", op: "checkSchedule" },
  { type: "projects:Dependency", on: "link", end: "predecessor", phase: "commit", op: "checkSchedule" },
  { type: "projects:Step", on: "link", end: "stepProject", phase: "after", op: "settleProject" },
  { type: "projects:Step", on: "unlink", end: "stepProject", phase: "after", op: "settleProject" },
  { filter: "@doneSteps", on: "enter", op: "onStepDone" },
  { filter: "@doneSteps", on: "leave", op: "settleProject" },
  { filter: "@openSteps", on: "enter", op: "settleProject" },
  { filter: "@openSteps", on: "leave", op: "settleProject" },
  { on: "upgrade", op: "upgradeAccess" },
];

export const filters: Record<string, FilterDef> = {
  activeProjects: { type: "projects:Project", where: "status in ('planned', 'active', 'on_hold')" },
  openSteps: { type: "projects:Step", where: "status in ('planned', 'active')" },
  doneSteps: { type: "projects:Step", where: "status = 'done'" },
  closedSteps: { type: "projects:Step", where: "status in ('done', 'cancelled')" },
  archivedProjects: { type: "projects:Project", where: "status = 'archived'" },
};
