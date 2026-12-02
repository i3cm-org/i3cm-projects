import type { ProfileDef, FilterDef, CarrierDef, OperationDef, HookDef } from "@i3cm/lib";

/**
 * Project management with graphical planning. Access comes from the data, not from a group per
 * project: members read, the manager writes the project, the person or group leading a step writes
 * that step; the same holds for tasks and documents attached to a project or step through their
 * `concerns` reference. Attached items are readable wherever they live, but writable only inside
 * the module room, so attaching an item from elsewhere never makes it writable.
 *
 * Whatever lies in a project room or a step room is shared with the project: members read every
 * type there (mails, images and renditions as well), the manager and the step's lead also create
 * and write documents, tasks and deadlines there. Moved out of the room, it is no longer shared.
 * These rules run over the room an object lies in (`_room`); a step room reaches its project over
 * `Project.stepRooms`, because the way over the step would take four steps, one more than a rights
 * path may have. For the same reason images of a document that lies outside the project rooms are
 * readable only when the document is attached to the project itself.
 */
export const module = { name: "projects", requires: ["base", "tasks", "dms"] };
export const rooms: string[] = ["projects"];

export const profiles: ProfileDef[] = [
  /** Reads the projects that name the account or one of its groups as a member, what is attached to them and what lies in their rooms. */
  { name: "member", rights: [
    { sign: "+", art: ["read"], types: ["projects:Project"], room: "projects", when: "projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["projects:Step"], room: "projects", when: "stepProject.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["projects:Dependency"], room: "projects", when: "successor.stepProject.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "projects", when: "roomProject.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "projects", when: "roomStep.stepProject.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["dms:Document", "dms:Rendition", "tasks:Task", "tasks:Deadline"], room: "root", when: "concerns.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["dms:Document", "dms:Rendition", "tasks:Task", "tasks:Deadline"], room: "root", when: "concerns.stepProject.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["dms:Image"], room: "root", when: "document.concerns.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["*"], room: "projects", when: "_room.roomProject.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["*"], room: "projects", when: "_room.stepRoomProject.projectMembers = %me" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
  /**
   * Reads and writes the steps the account or one of its groups leads, and creates, reads and writes
   * the tasks and documents attached to them or lying in their rooms; reads everything in those
   * rooms. Reads the project and its plan (all steps, the dependencies of its own steps) but does
   * not write them.
   */
  { name: "lead",
    selfService: "whoever leads a step may hand it over to someone else by changing stepLead",
    rights: [
    { sign: "+", art: ["read", "write"], types: ["projects:Step"], room: "projects", when: "stepLead = %me" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "projects", when: "roomStep.stepLead = %me" },
    { sign: "+", art: ["create"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects", when: "concerns.stepLead = %me" },
    { sign: "+", art: ["read"], types: ["dms:Document", "dms:Rendition", "tasks:Task", "tasks:Deadline"], room: "root", when: "concerns.stepLead = %me" },
    { sign: "+", art: ["write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects", when: "concerns.stepLead = %me" },
    { sign: "+", art: ["read"], types: ["projects:Project"], room: "projects", when: "steps.stepLead = %me" },
    { sign: "+", art: ["read"], types: ["projects:Step"], room: "projects", when: "stepProject.steps.stepLead = %me" },
    { sign: "+", art: ["read"], types: ["projects:Dependency"], room: "projects", when: "successor.stepLead = %me" },
    { sign: "+", art: ["read"], types: ["projects:Dependency"], room: "projects", when: "predecessor.stepLead = %me" },
    { sign: "+", art: ["read"], types: ["*"], room: "projects", when: "_room.roomStep.stepLead = %me" },
    { sign: "+", art: ["create", "write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects", when: "_room.roomStep.stepLead = %me" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
  /** Manages the projects that name the account or one of its groups as manager: their steps, dependencies, tasks and documents, and reads what lies in their rooms. */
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
    { sign: "+", art: ["read"], types: ["*"], room: "projects", when: "_room.roomProject.projectManager = %me" },
    { sign: "+", art: ["read"], types: ["*"], room: "projects", when: "_room.stepRoomProject.projectManager = %me" },
    { sign: "+", art: ["create", "write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects", when: "_room.roomProject.projectManager = %me" },
    { sign: "+", art: ["create", "write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects", when: "_room.stepRoomProject.projectManager = %me" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
  /** May create projects that name the account or one of its groups as manager; the rest follows from manager. */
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
   * Only for the module's account: creates and deletes rooms, moves items into them and, in the
   * hooks, sets a done step's progress and the project status. Operations check the caller first.
   * Reads everything in the module room to know whether a room is empty before deleting it. Never
   * writes tasks or documents.
   */
  { name: "system",
    selfService: "module account: creates and deletes rooms and files items inside the module's operations, which check the caller first; its hooks set a done step's progress and the project status",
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
 * createProject asks nothing itself: it creates the project in the caller's identity, and the
 * kernel decides by the caller's create right on the end state of the order (planner: only with
 * the caller or one of its groups as manager; admin: any project).
 * All but createProject take an optional expectVersions for the objects they write.
 * - createProject: project, its room, and the project moved into its room, in one order.
 * - addStep: step and step room, linked to the project. addDependency: checks project, duplicates, cycles and dates.
 * - removeStep, removeProject: delete with dependencies; rooms left empty are deleted. removeStep
 *   first moves the attached items lying in the step room into the project room.
 * - fileItem: attaches a document or task to a project or step and moves it into its room.
 * - linkStepRooms: links the step rooms of a project made before 0.4 to it (stepRooms).
 * - checkSchedule (hook): on the end state of every order, refuses invalid dates, a progress
 *   outside 0 to 100, broken dependencies, dependencies across projects, duplicates and cycles.
 *   Only the date rule of a dependency is skipped while one of its steps is cancelled.
 *   On the end state it also refuses rooms that are not the project's own: a room newly linked
 *   to stepRooms must be the room of one of its steps, a project room lies below the module
 *   room, a step room belongs to the step's project. Moving a step to another project needs
 *   write on both. These links give the project's people access to what lies in the room.
 * - onStepDone, settleProject (hooks): progress of a done step and project status from the steps;
 *   settleProject also relinks the room of a step moved to another project.
 */
export const operations: OperationDef[] = [
  { name: "createProject", impersonates: ["system"] },
  { name: "addStep", impersonates: ["system"] },
  { name: "addDependency", impersonates: ["system"] },
  { name: "removeStep", impersonates: ["system"] },
  { name: "removeProject", impersonates: ["system"] },
  { name: "fileItem", impersonates: ["system"] },
  { name: "linkStepRooms", impersonates: ["system"] },
  { name: "checkSchedule", impersonates: ["system"] },
  { name: "onStepDone", impersonates: ["system"] },
  { name: "settleProject", impersonates: ["system"] },
];
export const hooks: HookDef[] = [
  { type: "projects:Step", on: "create", phase: "commit", op: "checkSchedule" },
  { type: "projects:Step", on: "update", phase: "commit", op: "checkSchedule" },
  { type: "projects:Step", on: "link", end: "stepProject", phase: "commit", op: "checkSchedule" },
  { type: "projects:Step", on: "unlink", end: "stepProject", phase: "commit", op: "checkSchedule" },
  { type: "projects:Dependency", on: "update", phase: "commit", op: "checkSchedule" },
  { type: "projects:Dependency", on: "link", end: "successor", phase: "commit", op: "checkSchedule" },
  { type: "projects:Dependency", on: "link", end: "predecessor", phase: "commit", op: "checkSchedule" },
  { type: "projects:Project", on: "link", end: "stepRooms", phase: "commit", op: "checkSchedule" },
  { type: "projects:Project", on: "link", end: "room", phase: "commit", op: "checkSchedule" },
  { type: "projects:Step", on: "link", end: "room", phase: "commit", op: "checkSchedule" },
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
