import { aspect } from "@i3cm/lib";

const projectNode = {
  attributes: { name: "name", stepCount: "steps.count()", leadMayHandOver: "leadMayHandOver" },
  subNodes: { steps: { path: "steps", folder: true } },
  tabs: {
    steps: { path: "steps", columns: { name: "name", start: "start", finish: "finish", status: "status", progress: "progress" } },
    projectMembers: { path: "projectMembers" },
    projectManager: { path: "projectManager" },
    relatedTasks: { path: "relatedTasks", columns: { subject: "subject", status: "status", due: "due" } },
    documents: { path: "documents" },
  },
};

const stepNode = {
  attributes: { name: "name", start: "start", finish: "finish", milestone: "milestone", status: "status", progress: "progress" },
  tabs: {
    predecessors: { path: "predecessorLinks.predecessor", columns: { name: "name", finish: "finish" } },
    successors: { path: "successorLinks.successor", columns: { name: "name", start: "start" } },
    stepLead: { path: "stepLead" },
    relatedTasks: { path: "relatedTasks", columns: { subject: "subject", status: "status", due: "due" } },
    documents: { path: "documents" },
  },
};

/**
 * Projects with their steps; the snippet of a project shows the Gantt chart. Not grouped by state:
 * a project's state is the types attached to it over the computed progress of its steps, which a
 * grouping rule (an attribute of the entry type) cannot express; the operation projectState
 * computes it.
 */
export const projects = aspect("projects", {
  entry: { type: "projects:Project" },
  nodes: { "projects:Project": projectNode, "projects:Step": stepNode },
});

/** My steps: open steps led by me or one of my groups, by status. */
export const mySteps = aspect("mySteps", {
  entry: { type: "projects:Step", groupBy: ["status"], where: "stepLead = %me and @openSteps" },
  nodes: { "projects:Step": stepNode },
});

/** Milestones by the month of their date. */
export const milestones = aspect("milestones", {
  entry: { type: "projects:Step", groupBy: ["start.toString().substring(0, 7)"], where: "milestone = true" },
  nodes: { "projects:Step": stepNode },
});
