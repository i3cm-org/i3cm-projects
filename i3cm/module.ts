import type { ProfileDef, FilterDef } from "@i3cm/lib";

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
  /** Writes the steps the account or one of its groups leads, and the tasks and documents attached to them. */
  { name: "lead",
    selfService: "whoever leads a step may hand it over to someone else by changing stepLead",
    rights: [
    { sign: "+", art: ["read", "write"], types: ["projects:Step"], room: "projects", when: "stepLead = %me" },
    { sign: "+", art: ["read"], types: ["dms:Document", "dms:Rendition", "tasks:Task", "tasks:Deadline"], room: "root", when: "concerns.stepLead = %me" },
    { sign: "+", art: ["write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects", when: "concerns.stepLead = %me" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
  /** Manages the projects that name the account or one of its groups as manager. */
  { name: "manager",
    selfService: "the manager names the members and may hand the project over to another manager",
    rights: [
    { sign: "+", art: ["read", "write", "delete"], types: ["projects:Project"], room: "projects", when: "projectManager = %me" },
    { sign: "+", art: ["read", "write", "delete"], types: ["projects:Step"], room: "projects", when: "stepProject.projectManager = %me" },
    { sign: "+", art: ["read", "write", "delete"], types: ["projects:Dependency"], room: "projects", when: "successor.stepProject.projectManager = %me" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "projects", when: "roomProject.projectManager = %me" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "projects", when: "roomStep.stepProject.projectManager = %me" },
    { sign: "+", art: ["read"], types: ["dms:Document", "dms:Rendition", "tasks:Task", "tasks:Deadline"], room: "root", when: "concerns.projectManager = %me" },
    { sign: "+", art: ["read"], types: ["dms:Document", "dms:Rendition", "tasks:Task", "tasks:Deadline"], room: "root", when: "concerns.stepProject.projectManager = %me" },
    { sign: "+", art: ["write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects", when: "concerns.projectManager = %me" },
    { sign: "+", art: ["write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects", when: "concerns.stepProject.projectManager = %me" },
    { sign: "+", art: ["read"], types: ["dms:Image"], room: "root", when: "document.concerns.projectManager = %me" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
  /**
   * May create projects, steps, dependencies, rooms, tasks and documents in the module room.
   * Transitional: the kernel allows creating only without a condition; what one creates becomes
   * readable through the conditions above. Reading rooms at the root is needed to link a new room
   * below the module room.
   */
  { name: "planner", rights: [
    { sign: "+", art: ["create"], types: ["projects:Project", "projects:Step", "projects:Dependency", "dms:Document", "tasks:Task", "base:Room"], room: "projects" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "root" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
  /** Administers every project of the tenant. */
  { name: "admin",
    selfService: "administers all projects, including who manages and who takes part",
    rights: [
    { sign: "+", art: ["read", "write", "create", "delete", "place", "remove"], types: ["projects:Project", "projects:Step", "projects:Dependency"], room: "projects" },
    { sign: "+", art: ["read", "write", "create", "delete", "place", "remove"], types: ["base:Room"], room: "projects" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "root" },
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" } ] },
];

export const filters: Record<string, FilterDef> = {
  activeProjects: { type: "projects:Project", where: "status in ('planned', 'active', 'on_hold')" },
  openSteps: { type: "projects:Step", where: "status in ('planned', 'active')" },
  closedSteps: { type: "projects:Step", where: "status in ('done', 'cancelled')" },
};
