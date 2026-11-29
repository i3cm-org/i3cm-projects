import type { ProfileDef, FilterDef, CarrierDef, OperationDef, HookDef } from "@i3cm/lib";

/**
 * Project management with graphical planning. Access comes from the data, not from a group per
 * project: members read, the manager writes the project, the person or group leading a step writes
 * that step; the same holds for tasks and documents attached to a project or step through their
 * `concerns` reference. Attached items are readable wherever they live, but writable only inside
 * the module room, so attaching an item from elsewhere never makes it writable.
 */
export const module = { name: "projects", requires: ["base", "tasks", "dms"] };
export const rooms: string[] = ["projects"];

export const profiles: ProfileDef[] = [
  /** Reads the projects that name the account or one of its groups as a member, and what belongs to them. */
  { name: "member", rights: [
    { sign: "+", art: ["read"], types: ["projects:Project"], room: "projects", when: "projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["projects:Step"], room: "projects", when: "stepProject.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["projects:Dependency"], room: "projects", when: "successor.stepProject.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "projects", when: "roomProject.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "projects", when: "roomStep.stepProject.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["dms:Document", "dms:Rendition", "tasks:Task", "tasks:Deadline"], room: "root", when: "concerns.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["dms:Document", "dms:Rendition", "tasks:Task", "tasks:Deadline"], room: "root", when: "concerns.stepProject.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["dms:Image"], room: "root", when: "document.concerns.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
  /** Writes the steps the account or one of its groups leads, and creates and writes the tasks and documents attached to them. */
  { name: "lead",
    selfService: "whoever leads a step may hand it over to someone else by changing stepLead",
    rights: [
    { sign: "+", art: ["read", "write"], types: ["projects:Step"], room: "projects", when: "stepLead = %me" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "projects", when: "roomStep.stepLead = %me" },
    { sign: "+", art: ["create"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects", when: "concerns.stepLead = %me" },
    { sign: "+", art: ["read"], types: ["dms:Document", "dms:Rendition", "tasks:Task", "tasks:Deadline"], room: "root", when: "concerns.stepLead = %me" },
    { sign: "+", art: ["write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects", when: "concerns.stepLead = %me" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
  /** Manages the projects that name the account or one of its groups as manager: their steps, dependencies, tasks and documents. */
  { name: "manager",
    selfService: "the manager names the members and may hand the project over to another manager",
    rights: [
    { sign: "+", art: ["read", "write", "delete"], types: ["projects:Project"], room: "projects", when: "projectManager = %me" },
    { sign: "+", art: ["read", "write", "delete"], types: ["projects:Step"], room: "projects", when: "stepProject.projectManager = %me" },
    { sign: "+", art: ["read", "write", "delete"], types: ["projects:Dependency"], room: "projects", when: "successor.stepProject.projectManager = %me" },
    { sign: "+", art: ["create"], types: ["projects:Step"], room: "projects", when: "stepProject.projectManager = %me" },
    { sign: "+", art: ["create"], types: ["projects:Dependency"], room: "projects", when: "successor.stepProject.projectManager = %me" },
    { sign: "+", art: ["create"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects", when: "concerns.projectManager = %me" },
    { sign: "+", art: ["create"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects", when: "concerns.stepProject.projectManager = %me" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "projects", when: "roomProject.projectManager = %me" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "projects", when: "roomStep.stepProject.projectManager = %me" },
    { sign: "+", art: ["read"], types: ["dms:Document", "dms:Rendition", "tasks:Task", "tasks:Deadline"], room: "root", when: "concerns.projectManager = %me" },
    { sign: "+", art: ["read"], types: ["dms:Document", "dms:Rendition", "tasks:Task", "tasks:Deadline"], room: "root", when: "concerns.stepProject.projectManager = %me" },
    { sign: "+", art: ["write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects", when: "concerns.projectManager = %me" },
    { sign: "+", art: ["write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects", when: "concerns.stepProject.projectManager = %me" },
    { sign: "+", art: ["read"], types: ["dms:Image"], room: "root", when: "document.concerns.projectManager = %me" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
  /** May start projects that the account or one of its groups manages; the rest follows from manager. */
  { name: "planner", rights: [
    { sign: "+", art: ["create"], types: ["projects:Project"], room: "projects", when: "projectManager = %me" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
  /** Administers every project of the tenant. */
  { name: "admin",
    selfService: "administers all projects, including who manages and who takes part",
    rights: [
    { sign: "+", art: ["read", "write", "create", "delete", "place", "remove"], types: ["projects:Project", "projects:Step", "projects:Dependency"], room: "projects" },
    { sign: "+", art: ["read", "write", "create", "delete", "place", "remove"], types: ["base:Room"], room: "projects" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "root" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
  /**
   * Only for the module's account: creates and deletes rooms, files items and sets the project
   * status inside the module's operations, which check the caller first. Reads everything in the
   * module room to know whether a room is empty before deleting it. Never writes tasks or documents.
   */
  { name: "system",
    selfService: "module account: creates and deletes rooms, files items and sets the project status inside the module's operations, which check the caller first",
    rights: [
    { sign: "+", art: ["read"], types: ["base:Room"], room: "root" },
    { sign: "+", art: ["read"], types: ["*"], room: "projects" },
    { sign: "+", art: ["create", "write", "delete"], types: ["base:Room"], room: "projects" },
    { sign: "+", art: ["write", "remove", "place"], types: ["projects:Project", "projects:Step", "projects:Dependency"], room: "projects" },
    { sign: "+", art: ["read", "remove", "place"], types: ["dms:Document", "dms:Rendition", "dms:Image", "tasks:Task", "tasks:Deadline"], room: "root" } ] },
];

/** The module's own account. */
export const carriers: CarrierDef[] = [ { name: "system", profiles: ["system"] } ];

/**
 * Code in ops/. Operations ask the caller's rights first, act in the caller's identity and switch
 * to the module's account only to create and delete rooms, move items and read what a check needs.
 * They take an optional expectVersions for the objects they write.
 * - createProject: project, its room, and the project moved into its room, in one order.
 * - addStep: step and step room. addDependency: checks project, duplicates, cycles and dates.
 * - removeStep, removeProject: delete with dependencies; rooms left empty are deleted.
 * - fileItem: attaches a document or task to a project or step and moves it into its room.
 * - checkSchedule: on the end state of every order, refuses invalid dates, broken dependencies,
 *   duplicates and cycles. onStepDone, settleProject: progress and project status from the steps.
 */
export const operations: OperationDef[] = [
  { name: "createProject", impersonates: ["system"] },
  { name: "addStep", impersonates: ["system"] },
  { name: "addDependency", impersonates: ["system"] },
  { name: "removeStep", impersonates: ["system"] },
  { name: "removeProject", impersonates: ["system"] },
  { name: "fileItem", impersonates: ["system"] },
  { name: "checkSchedule", impersonates: ["system"] },
  { name: "onStepDone", impersonates: ["system"] },
  { name: "settleProject", impersonates: ["system"] },
];
export const hooks: HookDef[] = [
  { type: "projects:Step", on: "create", phase: "commit", op: "checkSchedule" },
  { type: "projects:Step", on: "update", phase: "commit", op: "checkSchedule" },
  { type: "projects:Step", on: "link", end: "stepProject", phase: "commit", op: "checkSchedule" },
  { type: "projects:Dependency", on: "update", phase: "commit", op: "checkSchedule" },
  { type: "projects:Dependency", on: "link", end: "successor", phase: "commit", op: "checkSchedule" },
  { type: "projects:Dependency", on: "link", end: "predecessor", phase: "commit", op: "checkSchedule" },
  { type: "projects:Step", on: "link", end: "stepProject", phase: "after", op: "settleProject" },
  { type: "projects:Step", on: "unlink", end: "stepProject", phase: "after", op: "settleProject" },
  { filter: "@doneSteps", on: "enter", op: "onStepDone" },
  { filter: "@doneSteps", on: "leave", op: "settleProject" },
  { filter: "@openSteps", on: "enter", op: "settleProject" },
  { filter: "@openSteps", on: "leave", op: "settleProject" },
];

export const filters: Record<string, FilterDef> = {
  activeProjects: { type: "projects:Project", where: "status in ('planned', 'active', 'on_hold')" },
  openSteps: { type: "projects:Step", where: "status in ('planned', 'active')" },
  doneSteps: { type: "projects:Step", where: "status = 'done'" },
  closedSteps: { type: "projects:Step", where: "status in ('done', 'cancelled')" },
};
