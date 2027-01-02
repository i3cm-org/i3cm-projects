import type { ProfileDef, FilterDef, CarrierDef, OperationDef, HookDef, ScheduleDef, FolderTypeDef, RoomKindDef } from "@i3cm/lib";

/**
 * Project management with graphical planning. Rights come from the seats of rooms (the kernel's
 * room kinds), which the module fills from the data: every project has a project room below
 * `projects` (kind `project`), a room "General" below that for content without an area
 * (`general`), every step a step room below the project room (`step`), and every area a room
 * below `projects/folders` (`area`). The module seats the project's parties (`Party`, in a role of
 * the catalog `RoleKind` in `projects/roles`) by the access of their role, and the step's lead,
 * which the operation setStepLead sets (hook settleAccess). Items attached to a project or step
 * lie, readable only, in a separate read room below `projects/attached` (`attached`,
 * `stepAttached`). A project's state is a set of types attached to it (`OnHold`, `Cancelled`,
 * `Archived`). A completed project (`Archived` attached, closeProject, "Complete") has its
 * project room protected against writing by the kernel (`protect`), for everyone, the module's
 * accounts included; its read room below `projects/attached` stays open. reopenProject lifts the
 * protection and takes `Archived` off. A completed project can be archived for good (archiveProject,
 * "Archive"): frozen with its parts and protected again, in two calls (the kernel checks the parts
 * of a freeze against the protection as a call began). Every project has a project
 * folder (`ProjectFolder`, a folder type of the kernel's `base:Folder`) with folders in it
 * (`Folder`): they order documents, mails and tasks without giving rights.
 */
/*
 * The kernel: from 0.13.0-beta.5 on (the first to list `query-room`), with the features `folders` (`base:Folder`, folder types),
 * `room-kinds` and `seats` (rooms with a kind and its seats, `@seat`, `seat-holders` in module
 * code),
 * `blockers` (a delete keeps links, live
 * references protect their target, `blockers` in module code, i3cm:module 0.13.0), `clone` and
 * `weak-references` (the records of who put a project on hold, cancelled or archived it are
 * `@weak`). Module code reads an object its order deleted as `"deleted": true` (from 0.13.0-beta.2
 * on, for a module naming such a `minKernel`), and moving an object needs the right on one type
 * it was created with (0.13.0-beta.3). Transaction hooks come with every such kernel.
 * `link-replace`: handOverProject, moveStep and moveFolder relink with `link` and `replace: true`, which a
 * kernel that checks the maximum of an end at the link needs to move a part in one step. Such a
 * kernel also runs link hooks for the links of `sameWholeAs` and clones (the parameter `new`
 * names the object not made yet) and delete hooks for parts deleted with a whole of another module
 * (`deletedWith`); the hooks below handle both, and older kernels pass them by. `get-with`: the
 * code reads objects without their references, or with the few ends it needs (i3cm:module
 * 0.13.0), rather than listing every reference with its read checks. `query-room`: the queue reads
 * the group `archived` an earlier version kept for an archived project by room. From
 * 0.13.0-beta.7 on: `room-protect` (the order operations `protect` and `unprotect`, which the
 * module's accounts hold on the module's rooms, and `room.protected`), `host-room-protection`
 * (`room-protection` in module code, i3cm:module 0.13.0), `object-protected-by` (`protectedBy` on an
 * object's view: a completed project is told apart from one someone else protected),
 * `hook-report` (upgradeAccess answers its counts as the report of the upgrade) and
 * `room-kind-later` (the repair gives a room of an early build its kind).
 */
export const module = { name: "projects", requires: ["base", "tasks", "dms"], version: "0.9.0-alpha.2",
  minKernel: "0.13.0-beta.7", kernelFeatures: ["folders", "room-kinds", "seats", "blockers", "clone", "weak-references", "link-replace", "get-with", "query-room", "room-protect", "host-room-protection", "object-protected-by", "hook-report", "room-kind-later"] };
/*
 * `projects/archive` stays: versions before 0.9.0 hung the room of an archived project below it,
 * and the repair leaves such a room where it hangs while the project stays completed (it moves
 * back below `projects` when the project is reopened). New projects never go there.
 */
export const rooms: string[] = ["projects", "projects/archive", "projects/attached", "projects/roles", "projects/folders"];

/*
 * The profiles member, contributor, manager, lead, planReader and attachedReader are the profiles
 * of the seats (roomKinds below): they name no room and act at the room of the seat and below it.
 * Only the module seats (`fill: "operation"`); they stay ordinary profiles, so a tenant
 * administrator with `grant` may also assign one directly at a room, which gives its rights but
 * no seat. archived names no room: versions before 0.9.0 assigned it to a group of an archived
 * project; the module assigns it no more and the repair queue ends such groups. The others are
 * assigned by the tenant administrator.
 */
export const profiles: ProfileDef[] = [
  /** Reads everything in the project room, the step rooms below it included. The seat `members` of a project room, `informed` of an area room. */
  { name: "member", rights: [
    { sign: "+", art: ["read"], types: ["*"] } ] },
  /**
   * Reads everything in its room and creates and writes documents and tasks there. The seat
   * `editors` of the project's room "General" (roles with access write other than the manager's;
   * the project room itself they read through `member`) and of an area room where the role has
   * access write (it reads everything there as `member` does, so an editor sits on `editors`
   * only). There it also files into the folders that lie in the area (`defaultArea`): the
   * right on the module's folder type covers their `base:Folder` part, at every level, since every
   * folder of a project carries `projects:Folder`, as the hook guardFolder keeps it (the kernel
   * carries the right through `parent` one level down only, and never into another module's
   * folders). Renaming and moving folders, and their `defaultArea`, guardFolder keeps to the
   * manager and administrators.
   */
  { name: "contributor", rights: [
    { sign: "+", art: ["read"], types: ["*"] },
    { sign: "+", art: ["create", "write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"] },
    { sign: "+", art: ["write"], types: ["projects:Folder"] } ] },
  /**
   * Writes the project, creates and writes steps, dependencies, documents and tasks in its rooms,
   * assigns the roles (assign roles), puts the project on hold, cancels and archives it (attaches the state types;
   * takes off OnHold and Archived). Creates, renames, moves and deletes the folders of the project,
   * files into every folder, and creates areas and changes and deletes their entries (at the rooms
   * of its own projects only; the hooks ask the right to assign roles at the entry's project). Holds no
   * `place`: a folder that follows its new parent into rooms it does not lie in yet (another
   * project's room, an area's room) moves through moveFolder. Deletes steps and areas through
   * removeStep and removeArea (the hooks guardDelete and guardArea refuse deleting them directly). Holds `freeze` on the
   * project and its state types, for archiveProject: the hook guardFreeze lets only the module's
   * account `clerk` freeze a project, so the right counts only as the operation's check. The seat
   * `manager` of the project room and of every area room of the project.
   */
  { name: "manager", rights: [
    { sign: "+", art: ["read"], types: ["*"] },
    { sign: "+", art: ["write"], types: ["projects:Project"] },
    { sign: "+", art: ["create", "write", "delete"], types: ["projects:Party"] },
    { sign: "+", art: ["create", "write", "delete"], types: ["projects:Folder"] },
    { sign: "+", art: ["write"], types: ["projects:ProjectFolder"] },
    { sign: "+", art: ["create", "delete"], types: ["projects:Area"] },
    { sign: "+", art: ["create", "write", "delete"], types: ["projects:AreaAccess"] },
    { sign: "+", art: ["create", "write"], types: ["projects:Step", "projects:Dependency"] },
    { sign: "+", art: ["delete"], types: ["projects:Step", "projects:Dependency"] },
    { sign: "+", art: ["create"], types: ["projects:OnHold", "projects:Cancelled", "projects:Archived"] },
    { sign: "+", art: ["delete"], types: ["projects:OnHold", "projects:Archived"] },
    { sign: "+", art: ["freeze"], types: ["projects:Project", "projects:OnHold", "projects:Cancelled", "projects:Archived"] },
    { sign: "+", art: ["create", "write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"] } ] },
  /** Writes the step and creates and writes documents and tasks in its room. The seat `lead` of the step room. */
  { name: "lead", rights: [
    { sign: "+", art: ["read"], types: ["*"] },
    { sign: "+", art: ["write"], types: ["projects:Step"] },
    { sign: "+", art: ["create", "write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"] } ] },
  /** Reads the plan of the project, nothing else. The seat `participants` of the project room. */
  { name: "planReader", rights: [
    { sign: "+", art: ["read"], types: ["projects:Project", "projects:Step", "projects:Dependency", "projects:OnHold", "projects:Cancelled", "projects:Archived"] } ] },
  /** Reads the documents and tasks attached to a project or step. The seat `informed` of its read rooms. */
  { name: "attachedReader", rights: [
    { sign: "+", art: ["read"], types: ["dms:Document", "dms:Rendition", "dms:Image", "tasks:Task", "tasks:Deadline"] } ] },
  /**
   * The block versions before 0.9.0 assigned to the group `archived` of an archived project. Kept
   * so that the assignments of such a group stay valid until the repair queue ends them (and for
   * a project closed before 0.9.0, whose frozen group stays); assigned by nobody any more. A
   * completed project is protected by the kernel's room protection instead.
   */
  { name: "archived", assign: "data", rights: [
    { sign: "block", art: ["write", "create", "delete"], types: ["*"] } ] },
  /** Reads the accounts and groups of the tenant and the catalog of roles, to name parties or a lead. */
  { name: "directory", rights: [
    { sign: "+", art: ["read"], types: ["base:Carrier"], room: "root" },
    { sign: "+", art: ["read"], types: ["projects:RoleKind"], room: "projects/roles" } ] },
  /**
   * Creates projects. Whoever creates a project without naming a manager becomes its manager; the
   * module refuses a new project whose manager is not the caller or one of its groups. The module
   * creates the project folder; copying a project is cloneProject (or the kernel's clone by an
   * administrator of projects, who creates every part of the copy).
   */
  { name: "planner", includes: ["projects:directory"], rights: [
    { sign: "+", art: ["create"], types: ["projects:Project"], room: "projects" } ] },
  /**
   * Administers every project of the tenant. Deletes steps and areas only through the operations
   * (removeStep, removeArea); projects are completed and archived, never deleted. Attaches and takes off the
   * state types and NeedsRepair (Cancelled is never taken off). Assigns the roles of every project,
   * also of an archived one, and keeps the tenant's roles in the catalog: `create` on RoleKind in
   * `projects/roles` is the right repairAccess asks for, since no other profile of people holds it.
   * Holds `freeze` on projects for archiveProject, as the manager does. Creates project folders, as
   * it creates projects, for a copy of a project (the kernel's clone). Holds no `place`: folders
   * move into other rooms through moveFolder, as the manager's do.
   */
  { name: "admin", includes: ["projects:directory"], rights: [
    { sign: "+", art: ["read", "write", "create"], types: ["projects:Project", "projects:Step", "projects:Dependency"], room: "projects" },
    { sign: "+", art: ["read", "write", "create", "delete"], types: ["projects:Party"], room: "projects" },
    { sign: "+", art: ["read", "write", "create", "delete"], types: ["projects:Folder", "projects:Area", "projects:AreaAccess"], room: "projects" },
    { sign: "+", art: ["read", "write", "create"], types: ["projects:ProjectFolder"], room: "projects" },
    { sign: "+", art: ["read", "write", "create", "delete"], types: ["projects:RoleKind"], room: "projects/roles" },
    { sign: "+", art: ["read", "create"], types: ["projects:OnHold", "projects:Cancelled", "projects:Archived", "projects:NeedsRepair"], room: "projects" },
    { sign: "+", art: ["delete"], types: ["projects:OnHold", "projects:Archived", "projects:NeedsRepair"], room: "projects" },
    { sign: "+", art: ["delete"], types: ["projects:Step", "projects:Dependency"], room: "projects" },
    { sign: "+", art: ["freeze"], types: ["projects:Project", "projects:OnHold", "projects:Cancelled", "projects:Archived"], room: "projects" },
    { sign: "+", art: ["read"], types: ["base:Room"], room: "projects" } ] },
  /**
   * Only for the module's account `system`, which acts in hooks, in the schedule repairQueue and
   * in the operations that act on rooms, groups and content in ways no direct right covers
   * (removeStep, removeArea, repairAccess, retryRepair, settleFinding, moveFolder, each after
   * checking the caller's right):
   * builds and removes rooms (with their kinds), fills the seats, creates the project folder,
   * places items in read rooms and folders in their areas (the rule folderInArea), moves folders
   * into the rooms of their new parent (moveFolder), protects the project room of a completed
   * project and lifts and sets that protection again around the repair (`protect`, which a
   * module's account holds on the module's rooms without a profile), and ends the group `archived`
   * an earlier version kept. Holds every right of the
   * profiles it assigns, except the block, so also `freeze` on projects (the manager's); the hook
   * guardFreeze refuses it all the same. Reads every type in the root room, so that it sees every
   * part of an item.
   */
  { name: "system",
    selfService: "module account: keeps rooms, seats and the protection of completed projects in step with the project data inside hooks, which check the writer first",
    rights: [
    { sign: "+", art: ["read", "place", "remove"], types: ["*"], room: "projects" },
    { sign: "+", art: ["create", "write", "delete", "place", "remove"], types: ["base:Room"], room: "projects" },
    { sign: "+", art: ["grant"], types: ["base:Group", "base:GroupMembership", "base:Assignment"], room: "projects" },
    { sign: "+", art: ["create", "write"], types: ["projects:Project"], room: "projects" },
    { sign: "+", art: ["create", "write", "delete"], types: ["projects:Step", "projects:Dependency", "projects:Party", "projects:Area", "projects:AreaAccess"], room: "projects" },
    { sign: "+", art: ["create", "write", "delete"], types: ["projects:ProjectFolder", "projects:Folder"], room: "projects" },
    { sign: "+", art: ["create", "write"], types: ["projects:RoleKind"], room: "projects/roles" },
    { sign: "+", art: ["create", "write"], types: ["projects:OnHold", "projects:Cancelled", "projects:Archived", "projects:NeedsRepair"], room: "projects" },
    { sign: "+", art: ["delete"], types: ["projects:OnHold", "projects:Archived", "projects:NeedsRepair"], room: "projects" },
    { sign: "+", art: ["freeze"], types: ["projects:Project", "projects:OnHold", "projects:Cancelled", "projects:Archived"], room: "projects" },
    { sign: "+", art: ["create", "write"], types: ["dms:Document", "tasks:Task", "tasks:Deadline"], room: "projects" },
    { sign: "+", art: ["delete"], types: ["tasks:Task", "tasks:Deadline"], room: "projects" },
    { sign: "+", art: ["read"], types: ["*"], room: "root" } ] },
  /**
   * Only for the module's account `clerk`, which never grants. Operations use it, after checking
   * the caller, for the few things the kernel offers the caller no right or check for: placing a
   * document or task into a project's room "General" or a step room (fileItem) and a step into
   * the project room it moves to (moveStep), lifting the protection of a completed project and
   * taking Archived (and OnHold) off (reopenProject, resumeProject), taking OnHold or
   * Archived off for the state operations with the link at its `by` end, which needs `write` on
   * the type (resumeProject, reopenProject, cancelProject), lifting and setting the protection
   * around a change of seats on a completed project and writing that change of parties itself,
   * in the same order, after checking the caller (handOverProject, removeParty), and around
   * freezing a completed project (archiveProject, after checking that the caller holds `freeze` on
   * it: its first call lifts the protection and queues the freeze with NeedsRepair, its second
   * takes that off, freezes and protects again; the hook guardFreeze lets only the module's
   * accounts freeze a project, so there is one way for everyone), and protecting again a completed project whose protection was lifted
   * (closeProject). `protect` it holds on the module's rooms as a module's account. It reads
   * everything in the module's rooms and every type in the root room, for the checks.
   */
  { name: "clerk", rights: [
    { sign: "+", art: ["read"], types: ["*"], room: "projects" },
    { sign: "+", art: ["place"], types: ["dms:Document", "dms:Rendition", "tasks:Task", "tasks:Deadline", "projects:Step"], room: "projects" },
    { sign: "+", art: ["delete"], types: ["projects:OnHold", "projects:Archived"], room: "projects" },
    { sign: "+", art: ["write"], types: ["projects:Project", "projects:OnHold", "projects:Archived"], room: "projects" },
    { sign: "+", art: ["create", "write", "delete"], types: ["projects:Party"], room: "projects" },
    { sign: "+", art: ["create", "delete"], types: ["projects:NeedsRepair"], room: "projects" },
    { sign: "+", art: ["freeze"], types: ["projects:Project", "projects:OnHold", "projects:Cancelled", "projects:Archived", "projects:NeedsRepair"], room: "projects" },
    { sign: "+", art: ["read"], types: ["*"], room: "root" } ] },
];

/**
 * The module's accounts: `system` grants and acts in hooks; `clerk` never grants and acts in
 * operations. `system` comes first: the kernel applies the placement rules as the first carrier.
 */
export const carriers: CarrierDef[] = [ { name: "system", profiles: ["system"] }, { name: "clerk", profiles: ["clerk"] } ];

/**
 * The kinds of the module's rooms, each with its seats. Every seat is filled by the module only
 * (`fill: "operation"`), from the project's parties and the step's lead, in the hook settleAccess:
 * - project (the project room, serving the project at `room`): `manager` the filled manager party,
 *   `members` the filled parties of every other role with access read or write, `participants`
 *   the holders of `manager` and `members` and every step's lead (it reads the plan);
 * - general (the project's room "General"): `editors` the filled parties of the roles with access
 *   write other than the manager's;
 * - step (a step room, serving the step at `room`): `lead`, set by the operation setStepLead;
 * - attached (the project's read room, serving it at `attachedRoom`): `informed` the holders of
 *   the project room's `manager` and `members`;
 * - stepAttached (a step's read room): `informed` the step's lead (the project's informed reach
 *   it from the room above);
 * - area (an area room, serving the area at `room`): `manager` the project's manager, `informed`
 *   whoever has access read in the area and `editors` those with access write (by the access of
 *   the roles in the area: its entries, else the role's own), for the project's parties and the
 *   parties named for the area; the manager sits on `manager` only, also where another party names
 *   the manager (the profile manager reads and writes all that contributor does).
 * A seat is a role at a room, not a right: it carries every profile its role needs, and a person
 * sits on the one seat of their role there. An editor of an area sits on `editors` only, not on
 * `informed` as well; a role whose access in an area moves between read and write moves its people
 * from one seat to the other: from write to read the unseat goes first and the seat may follow
 * with the repair queue, from read to write the unseat and the seat go together, in the same
 * order or both with the queue, so nobody is without a seat of the room meanwhile. The rule holds
 * per holder: a person who sits directly on a read seat and through a group on a write seat holds
 * both. Seats of different rooms are summed: whoever is in two roles holds the seats of both, and
 * in an area room the one of the wider access. Parties named for an area sit in that
 * area only. No seat is `single`: a group may hold the manager's seat; checkParties keeps one
 * manager party. The references `projectManager`, `projectMembers` and `stepLead` derive from the
 * seats (`@seat`).
 */
export const roomKinds: RoomKindDef[] = [
  { name: "project", title: { en: "Project", de: "Projekt" }, serves: { type: "Project", via: "room" }, seats: [
    { name: "manager", title: { en: "Manager", de: "Projektleitung" }, profiles: ["manager"], fill: "operation",
      operation: "handOverProject", operationTitle: { en: "Hand the project over", de: "Projekt übergeben" } },
    { name: "members", title: { en: "Members", de: "Mitglieder" }, profiles: ["member"], fill: "operation",
      description: { en: "Everyone in a role with access, other than the manager's", de: "Alle in einer Rolle mit Zugriff außer der Leitung" } },
    { name: "participants", title: { en: "Participants", de: "Beteiligte" }, profiles: ["planReader"], fill: "operation",
      description: { en: "The manager, the members and every step's lead: they read the plan", de: "Leitung, Mitglieder und die Schrittleitungen: sie lesen den Plan" } },
  ] },
  { name: "general", title: { en: "General", de: "Allgemein" }, seats: [
    { name: "editors", title: { en: "Editors", de: "Bearbeitende" }, profiles: ["contributor"], fill: "operation" },
  ] },
  { name: "step", title: { en: "Step", de: "Schritt" }, serves: { type: "Step", via: "room" }, seats: [
    { name: "lead", title: { en: "Lead", de: "Verantwortlich" }, profiles: ["lead"], fill: "operation",
      operation: "setStepLead", operationTitle: { en: "Set the step's lead", de: "Verantwortung festlegen" } },
  ] },
  { name: "attached", title: { en: "Attached to the project", de: "Am Projekt geteilt" }, serves: { type: "Project", via: "attachedRoom" }, seats: [
    { name: "informed", title: { en: "Informed", de: "Informierte" }, profiles: ["attachedReader"], fill: "operation" },
  ] },
  { name: "stepAttached", title: { en: "Attached to the step", de: "Am Schritt geteilt" }, serves: { type: "Step", via: "attachedRoom" }, seats: [
    { name: "informed", title: { en: "Informed", de: "Informierte" }, profiles: ["attachedReader"], fill: "operation" },
  ] },
  { name: "area", title: { en: "Area", de: "Bereich" }, serves: { type: "Area", via: "room" }, seats: [
    { name: "manager", title: { en: "Manager", de: "Projektleitung" }, profiles: ["manager"], fill: "operation" },
    { name: "informed", title: { en: "Informed", de: "Informierte" }, profiles: ["member"], fill: "operation",
      description: { en: "Everyone in a role with access read in the area", de: "Alle in einer Rolle mit Lesezugriff im Bereich" } },
    { name: "editors", title: { en: "Editors", de: "Bearbeitende" }, profiles: ["contributor"], fill: "operation",
      description: { en: "Everyone in a role with access write in the area; they sit here only", de: "Alle in einer Rolle mit Schreibzugriff im Bereich; sie sitzen nur hier" } },
  ] },
];

/**
 * Placement rules, applied by the kernel as the module's account at the end of every order:
 * - stepInRoom: a step lies in its step room as well.
 * - folderInArea: a folder that names an area at `defaultArea` lies in that area's room as well,
 *   with its sub-folders (parts go where their whole goes).
 * A rule passes over an object that would come into or out of a protected room (a completed
 * project's); lifting the protection applies it again.
 */
export const placements = [
  { name: "stepInRoom", type: "projects:Step", on: "room", action: "place", target: "room", fallback: "@projects" },
  { name: "folderInArea", type: "projects:Folder", on: "defaultArea", action: "place", target: "defaultArea.room", fallback: "@projects" },
];

/**
 * The folder type of the module: the project folder, a subtype of the kernel's `base:Folder`. It
 * has no compartments and takes any type. Its sub-folders are folders of projects (`children`):
 * the kernel's route for sub-folders creates a `projects:Folder` below it, and below every
 * `projects:Folder` (a folder's own type), without a type named. Uploading into it (`upload`)
 * comes with a kernel that calls an upload operation of the module.
 */
export const folderTypes: FolderTypeDef[] = [ { type: "ProjectFolder", children: "projects:Folder" } ];

/**
 * Code in ops/. Rights come from the profiles and rooms: whoever holds the right writes directly,
 * and the hooks hold the rules of the module for every writer, a person or an agent alike. No
 * operation asks whether the caller is a person: whoever holds the right of a profile runs the
 * operation that needs it, and an agent a person invited holds it only through a copy of that
 * person's assignment. The operations are comfort: they write in the caller's identity what the
 * caller may write directly, bundled in one call. The account `system`, which grants, writes only
 * in hooks and in operations that act through it on content and rooms in ways no direct right
 * covers yet, after checking the caller's right, among them: removeStep (`delete` on the step),
 * removeArea (`delete` on the area), repairAccess (`create` on RoleKind in `projects/roles`,
 * which only projects:admin holds), moveFolder (the caller manages both projects; the link of the
 * new parent needs `place` in its rooms). The kernel refuses module code acting for an invited agent to
 * create or end assignments, groups, memberships or tokens and to move rooms (404 grant.reserved,
 * reason delegated), and the whole order goes back. So such an agent, whatever rights were copied
 * to it, does not create projects, add, move or remove steps, name a step's lead, create or remove
 * areas (every area room has seats the module fills), fill or empty a
 * role with access, hand a project over, complete or reopen it, nor take Archived off directly;
 * repairAccess run by it stops where it would write an assignment or a membership. Each call is
 * one order: an operation that runs in several calls (removeStep, repairAccess with a cursor)
 * keeps what its earlier calls wrote. It holds, resumes and cancels projects, files items, adds dependencies, changes
 * dates and closes projects within the rights copied to it. The account `clerk`, which never grants, does in some operations, after they
 * checked the caller, what the kernel offers the caller no right for (see its profile):
 * reopenProject and resumeProject lift the protection of a completed project for its manager or
 * an administrator of projects, the profiles that hold `delete` on Archived and OnHold;
 * archiveProject freezes for whoever holds `freeze` on the project; handOverProject and removeParty
 * lift and set the protection around the caller's change of seats on a completed project.
 * - createProject, addStep, addDependency: as the caller; the hook settleAccess builds the rooms
 *   and seats of a new project or step in the same order, and the project folder of
 *   a new project. The parties a new project
 *   names are written by `system`: the kernel fixes a call's rights when it starts, so the
 *   manager's seat the caller has just got acts only from its next call.
 * - cloneProject: the project's manager or an administrator of projects, who may create a project,
 *   copies a project as `system` (the kernel's clone, which creates every object in `projects`):
 *   values, steps, dependencies, parties and the project folder with its folders (without what
 *   they file and without `defaultArea`), not its state types, attachments, areas and area
 *   parties; the create hooks settleAccess of the copy and of each cloned step, party,
 *   dependency and folder (`clonedFrom`) build its rooms, seats and access and move each part
 *   into the copy's project room. The copy is active, also of an archived or closed project.
 * - moveStep: the clerk places the step in the new project room; the caller relinks it (guardPlan);
 *   the hook settleAccess moves its placements and rooms and seats its lead.
 * - removeStep (`delete` on the step): refuses while live references from outside that protect
 *   their target point at the step (blockers; weak ones end with it, and the tasks that lose its
 *   group as assignee are counted, `unassignedTasks`); the deletion runs in sections within a budget of reads and writes (`done: false` asks
 *   the caller to call again), and the step's content moves to the project's room "General", where
 *   more roles write it than in the step room. Projects are not deleted: they are completed.
 * - fileItem: links a document or task to a project or step as the caller, and with `folder` files
 *   it into a folder of the project as the caller (write on the folder); the clerk places it in
 *   the area given (`area`, for the project's manager or an administrator of projects), else in
 *   the folder's `defaultArea`, else in the room "General" or the step room; a frozen item it
 *   links at `attachments` instead. A link at `concerns` alone places nothing.
 * - closeProject ("Complete"), holdProject, resumeProject, cancelProject: attach or take off
 *   Archived, OnHold or Cancelled as the caller (guardState); with Archived attached the hook
 *   settleAccess protects the project room in the same order, so a completed project refuses
 *   every write, for everyone (`projects.completed` from the operations, `room.protected` from the
 *   kernel). closeProject on a completed project whose protection an administrator lifted sets
 *   it again as the clerk. reopenProject, and resumeProject on a completed project, lift the
 *   protection and take the type off as the clerk after checking that the caller manages the
 *   project or administers projects (the profiles with `delete` on Archived and OnHold); the hook
 *   puts the project into the repair queue for what was passed over meanwhile.
 * - archiveProject ("Archive", `freeze` on the project): whoever holds it, the project's manager or
 *   an administrator of projects, archives a completed project for good, in two calls: the kernel
 *   freezes at the end of a call and checks the parts against the protection as the call began.
 *   The first call lifts the protection as the clerk (after asking `may` whether the project
 *   freezes now), marks `freezingSince` and queues the freeze (NeedsRepair, reason `archiving`),
 *   answering `pending: true`; the second takes that off, freezes the project with its parts
 *   (parties, steps, dependencies, the project folder with its folders, areas and entries) and
 *   protects it again. Where nobody calls again the repair queue finishes it, and takes the
 *   archiving back (protected again) if the freeze fails; closeProject takes it back as well.
 *   Documents and tasks are not frozen. Refused for a project an earlier build left in its old
 *   form. An archived (frozen) project refuses reopenProject, resumeProject and fileItem (`projects.frozen`); the kernel
 *   refuses every other change to it. Work goes on in a copy.
 * - handOverProject: the project's manager or an administrator of projects names the next manager
 *   in its own order; the hook settleAccess checks it and ends the earlier `who`. On a completed
 *   project the clerk checks the caller and writes the change itself, in one order that lifts the
 *   protection first and sets it again last (the kernel lifts a protection only for the account
 *   that lifted it within a call).
 * - removeParty: takes a party out of its project in the caller's order (its `who` unlinked, the
 *   party deleted); on a completed project around it as handOverProject.
 * - removeFolder (`delete` on the folder): deletes a folder of a project with its sub-folders
 *   (at most 150), as the caller; what they file stays where it lies. The project folder goes only with its project.
 * - moveFolder: the caller manages the folder's project and the new parent's project (seat
 *   `manager` or an administrator of projects), neither archived; no cycle, at most 200 sub-folders,
 *   and into another project the rules of hanging a folder in (rooms, folders below, no default
 *   area of the old project). Then `system` links the new parent with `replace: true`: the folder
 *   follows it into its rooms, for which the kernel asks `place`, which no profile of people holds.
 * - removeArea (`delete` on the area): the project's manager or an administrator of projects
 *   removes an area; its content is refused, or with moveContent moved to the project's
 *   room "General" in the same order, where more roles read it; its parties, seats and room go
 *   with it, and folders naming it as `defaultArea` lose it (refused while a protecting reference
 *   points at them; tasks that lose a group as assignee are counted, `unassignedTasks`). An area
 *   whose room seats too many people for one order is removed in parts: each call marks it
 *   `removing` and unseats at most 60 holders (`done: false`), until the call that fits deletes it;
 *   each part needs the right to assign roles, and what would stop the delete (a protecting reference
 *   at the area, a task with links of other tasks) is refused before the first part. With
 *   `cancel: true` it takes a removal begun back: the mark goes and the seats come back (132 at
 *   once, the rest by the repair queue). Nothing links into a marked area (`projects.area_removing`).
 * - setupRoles (lifecycle activate; upgradeAccess does it too): puts the module's roles
 *   projects:manager, projects:member and projects:contributor into the catalog, by key, once.
 * - projectState (data source): progress() and state() of a project, computed from its steps and
 *   its state types; nothing stores them. A project with Archived whose protection was lifted
 *   and that the module protected once (`protectedAt` at Archived) counts as reopened
 *   (`protectionLifted`); it reads in the caller's identity only.
 * - repairAccess (projects:admin, proven by `create` on RoleKind in `projects/roles`, or for one
 *   project by projects:admin assigned at its room or above): full reconciliation of a project's rooms, seats
 *   and placements in sections, or counts what it would change; without a
 *   project it counts across the tenant. It seats and unseats through `system`, outside its write budget.
 *   It converts a project of an earlier build first (as repairQueue does); complete and with
 *   nothing left out, it takes NeedsRepair off. On a completed project it lifts the protection the
 *   module set and sets it again at the end of the call.
 * - repairQueue (schedule, every minute, as `system`): one project carrying NeedsRepair per run
 *   (filter repairQueue): marks an attempt, and in the next run converts the project from the
 *   form of an earlier build (removal, status, the group `archived` of 0.8: ended, the project
 *   protected instead; Archived taken off where an administrator lifted the protection) and
 *   reconciles it as far as the budget goes; done, it takes NeedsRepair off. On a completed
 *   project it lifts the protection the module set for the run and sets it again at its end; a
 *   protection someone else set is passed over and named. A run that finds nothing queued looks
 *   at some archived projects (filter archivedProjects) for one that nothing protects and queues it. A failed attempt counts in
 *   `failures`; after 5 the project stays with NeedsRepair and its finding (a tasks:Task part with
 *   the role projects:admin) names the point, until repairAccess or retryRepair.
 * - retryRepair (projects:admin, the same right as repairAccess for one project): puts a project
 *   the queue gave up on back into it.
 * - settleFinding (the same right): takes the finding off the project as `system`, with all its
 *   points; tasks lets nobody close a task with a role, so this is how a person settles one.
 * Hook handlers (hookOnly):
 * - settleAccess: the rooms and seats a single change needs; with
 *   Archived attached, the protection of the project room; taken off, the project into the repair
 *   queue (and a room an earlier version hung below `projects/archive` back below `projects`); with a state type
 *   attached, who attached it (`heldBy`, `cancelledBy`, `archivedBy`); with a step linked to
 *   another project, its placement in the old project room ends and its rooms move along. A project created
 *   by a person gets a manager party for its creator (byDefault), which a manager party added
 *   later replaces (which needs the right to grant at the project, as it empties the seat
 *   manager). A party linked or unlinked brings the seats its role gives in step with the
 *   project's parties of that role; naming someone in a role with access needs the right to grant
 *   at the project (its manager, an administrator of projects).
 *   A party has one role: linking a second one before the first is unlinked is refused.
 * - guardParty (phase before): a party's project is set once (no second project, no unlink but
 *   the module's); its first project needs write on that project or the right to grant there; a
 *   party names one role and one area at a time (unlink the old one first, or link with
 *   `replace: true`); a party that names
 *   someone in a role with access (in the project or in one of its areas) does not leave its
 *   project; only the module or whoever may grant at the project marks a party byDefault, at its
 *   create as at an update.
 * - settleAccess on areas, entries and a party's area: an area gets its room below
 *   projects/folders; the seats of every area room of the project follow the roles, the
 *   entries and the parties named for an area (plus rights only, nothing inherited from another
 *   area; the manager reaches every area). A new project gets its project folder; a cloned folder moves into the copy's project
 *   room.
 * - guardArea (phase before): an area stays in its project and an entry at its area; an entry
 *   names one role at a time; an area is deleted through removeArea, and only the module marks it
 *   `removing`; an entry is unlinked from its area before it is deleted.
 * - checkFolders (phase transaction, on the module's folder types for `part`, on projects:Folder
 *   also for `unlink`): every sub-folder of a folder of projects is a projects:Folder, also one
 *   created with `sameWholeAs`, which hangs below its parent without a link event; a folder whose
 *   old parent was unlinked (moved) ends the order below a parent.
 * - guardEnds (phase before): the rooms of a project, a step and an area (`room`,
 *   `attachedRoom`, `generalRoom`) are linked and unlinked by the module's account only.
 * - guardTypes (phase before, for everyone): an object of the module carries one of the module's
 *   types (with the state types on a project, the supertypes on a folder) and of other modules'
 *   types only a task with its deadline, marker and escalation record; such an object never
 *   becomes a part of another object (a task's `parent`, a folder's `of`), and a plain folder is
 *   not linked `of` an object of the module. Parts deleted with a whole of another module run
 *   the module's delete guards only on kernels after 0.13.0-beta.4.1 (`deletedWith`), so this
 *   keeps every part of the module inside the module's own wholes on every kernel.
 * - guardFolder (phase before): a folder stays below the project folder of its project, and only
 *   the project's manager and administrators of projects create it there (lying of its own only
 *   in rooms its parent lies in, with only folders of projects below it), rename or move it, or
 *   link or unlink its `defaultArea` (an area of the same project; a folder moved to another
 *   project brings no area of the first along); a move is a link of the new parent with
 *   `replace: true`, by who manages the project (into another project: who manages both; where the
 *   folder follows its new parent into rooms it does not lie in yet, the kernel asks `place`, which
 *   no profile of people holds, so such a move goes through moveFolder); the
 *   type `projects:Folder` is
 *   not detached; the project folder is created or attached, linked to its project, deleted and
 *   hung below another folder by the module's account only (a clone of its project takes it along;
 *   settleAccess refuses a cloned project folder that is not the folder of the copied project). On `base:Folder`, only for hanging a folder below another
 *   (it passes at once when the new parent is none of the module's folders): a folder of another
 *   type, a plain `base:Folder` included, is not hung below any of the module's folders.
 * - checkParties (phase transaction, on projects, parties, areas and entries): exactly one
 *   manager, the cardinality and minimum of every role (parties named for an area do not count),
 *   and an account or group at every filled party of a role with access, in the project or in an
 *   area; a party named for an area never as manager and only for an area of its project.
 * - guardRole (phase before): the access of a role is fixed once a party has it; the module's own
 *   roles are changed and deleted by the module's account only.
 * - settleAttachments: places an item linked at `attachments` in the read room of the project or
 *   step, a placement of the module's own, and ends only that placement on unlink.
 * - checkPlan (phase transaction): once per order and type, on the end state, as the module's
 *   account: dates, dependencies, rooms and placements, and the manager rule for every account that
 *   wrote a new project.
 * - guardPlan (phase before, in the writer's identity): a step names one project, a dependency one
 *   successor and one predecessor (a link while one is linked is refused); linking a step to a
 *   project or unlinking it needs write on that project; changing a dependency, its ends
 *   included, needs write on its successor's project.
 * - guardState (phase before): attaching or taking off a state type or NeedsRepair; who may, and
 *   which states go together (OnHold not on a cancelled or archived project, Cancelled not on an
 *   archived one or one on hold and never taken off, NeedsRepair only by an administrator of
 *   projects or the module's account). On a project it guards the deprecated status: only the
 *   module's account writes a value, cancelled is never cleared, archived and on_hold only by the
 *   manager or an administrator.
 * - guardFreeze (phase before, on freeze): a project is frozen only by the module's accounts (the
 *   clerk in archiveProject, `system` in the repair queue finishing it), never directly, also not by its manager or an administrator, who hold `freeze` for the
 *   operation's check; a party, step, dependency, folder, area or entry only with its project; a
 *   role of the catalog never.
 * - guardDelete refuses deleting a project, for everyone, a step by anyone but the module's account
 *   (removeStep), a party that still names someone in a role with access (unlink `who` first,
 *   in the same order), and a dependency by anyone but the manager of its successor's project, an
 *   administrator of projects or the module's account. guardArea refuses deleting an area by anyone but the module's account
 *   (removeArea). The manager and administrators hold `delete` on steps and areas only for the
 *   check of these operations.
 * - upgradeAccess (lifecycle upgrade): the module's roles, then NeedsRepair on every project that
 *   is neither closed nor completed, in sections; repairQueue does the rest after the upgrade. A
 *   completed project is passed over and counted (`completed`); reopening it queues it. The last
 *   answer carries the counts as `report`, which the kernel logs and puts into the sync report.
 * - settleAccount (after an update of base:Account that switches it on again): a deactivated
 *   account gets no new seat (from kernel 0.13.0-beta.6 on the kernel refuses one); switched on
 *   again, every project in which a party names it goes into the repair queue for its seats, and
 *   every project of a step it leads into the queue for the whole repair (at most 50 projects
 *   queued; `more: true` where some are left).
 */
export const operations: OperationDef[] = [
  { name: "createProject", impersonates: ["system"] },
  { name: "cloneProject", impersonates: ["system"] },
  { name: "addStep", impersonates: ["system"] },
  { name: "setStepLead", impersonates: ["system"] },
  { name: "addDependency" },
  { name: "moveStep", impersonates: ["clerk"] },
  { name: "removeStep", impersonates: ["system"] },
  { name: "fileItem", impersonates: ["clerk"] },
  { name: "closeProject", impersonates: ["clerk"] },
  { name: "holdProject" },
  { name: "resumeProject", impersonates: ["clerk"] },
  { name: "cancelProject", impersonates: ["clerk"] },
  { name: "reopenProject", impersonates: ["clerk"] },
  { name: "archiveProject", impersonates: ["clerk"] },
  { name: "handOverProject", impersonates: ["clerk"] },
  { name: "removeParty", impersonates: ["clerk"] },
  { name: "removeFolder" },
  { name: "moveFolder", impersonates: ["system"] },
  { name: "removeArea", impersonates: ["system"] },
  { name: "projectState", dataSource: true },
  { name: "repairAccess", impersonates: ["system"] },
  { name: "retryRepair", impersonates: ["system"] },
  { name: "settleFinding", impersonates: ["system"] },
  { name: "repairQueue" },
  { name: "settleAccess", impersonates: ["system", "clerk"], hookOnly: true },
  { name: "settleAttachments", impersonates: ["system"], hookOnly: true },
  { name: "checkPlan", hookOnly: true },
  { name: "guardPlan", impersonates: ["system"], hookOnly: true },
  { name: "guardState", impersonates: ["system", "clerk"], hookOnly: true },
  { name: "guardFreeze", impersonates: ["clerk", "system"], hookOnly: true },
  { name: "guardDelete", impersonates: ["system"], hookOnly: true },
  { name: "checkParties", hookOnly: true },
  { name: "guardRole", impersonates: ["system"], hookOnly: true },
  { name: "guardParty", impersonates: ["system", "clerk"], hookOnly: true },
  { name: "guardFolder", impersonates: ["system"], hookOnly: true },
  { name: "guardArea", impersonates: ["system"], hookOnly: true },
  { name: "guardEnds", impersonates: ["system"], hookOnly: true },
  { name: "guardTypes", impersonates: ["system"], hookOnly: true },
  { name: "checkFolders", hookOnly: true },
  { name: "setupRoles", impersonates: ["system"], hookOnly: true },
  { name: "upgradeAccess", impersonates: ["system"], hookOnly: true },
  { name: "settleAccount", impersonates: ["system"], hookOnly: true },
];
/** The repair queue: one project carrying NeedsRepair per run, as the module's account `system`. */
export const schedules: ScheduleDef[] = [ { op: "repairQueue", rrule: "FREQ=MINUTELY" } ];
export const hooks: HookDef[] = [
  { type: "projects:Project", on: "create", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "update", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "link", end: "partyProject", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "unlink", end: "partyProject", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "link", end: "role", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "unlink", end: "role", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "link", end: "who", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "unlink", end: "who", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "link", end: "area", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "unlink", end: "area", phase: "after", op: "settleAccess" },
  { type: "projects:Area", on: "link", end: "areaProject", phase: "after", op: "settleAccess" },
  { type: "projects:Area", on: "unlink", end: "areaProject", phase: "after", op: "settleAccess" },
  { type: "projects:AreaAccess", on: "link", end: "accessArea", phase: "after", op: "settleAccess" },
  { type: "projects:AreaAccess", on: "unlink", end: "accessArea", phase: "after", op: "settleAccess" },
  { type: "projects:AreaAccess", on: "link", end: "accessRole", phase: "after", op: "settleAccess" },
  { type: "projects:AreaAccess", on: "unlink", end: "accessRole", phase: "after", op: "settleAccess" },
  { type: "projects:AreaAccess", on: "update", phase: "after", op: "settleAccess" },
  /**
   * A part created into its whole (`sameWholeAs`) has its whole linked inside the create, without
   * a link event: the create hooks of parties, steps, dependencies, areas, entries and folders
   * run the rules of that link. A plain create links nothing and passes.
   */
  { type: "projects:Area", on: "create", phase: "after", op: "settleAccess" },
  { type: "projects:AreaAccess", on: "create", phase: "after", op: "settleAccess" },
  /**
   * A copy (`clone`): the kernel creates every object of a clone in `projects`; a cloned step,
   * party, dependency and folder move into the copy's project room and build their access. Other
   * creates pass.
   */
  { type: "projects:Step", on: "create", phase: "after", op: "settleAccess" },
  { type: "projects:ProjectFolder", on: "create", phase: "after", op: "settleAccess" },
  { type: "projects:Folder", on: "create", phase: "after", op: "settleAccess" },
  { type: "projects:Party", on: "create", phase: "after", op: "settleAccess" },
  { type: "projects:Dependency", on: "create", phase: "after", op: "settleAccess" },
  { type: "projects:Step", on: "link", end: "stepProject", phase: "after", op: "settleAccess" },
  { type: "projects:Step", on: "unlink", end: "stepProject", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "link", end: "attachments", phase: "after", op: "settleAttachments" },
  { type: "projects:Project", on: "unlink", end: "attachments", phase: "after", op: "settleAttachments" },
  { type: "projects:Step", on: "link", end: "attachments", phase: "after", op: "settleAttachments" },
  { type: "projects:Step", on: "unlink", end: "attachments", phase: "after", op: "settleAttachments" },
  { type: "projects:Project", on: "delete", phase: "before", op: "guardDelete" },
  { type: "projects:Step", on: "delete", phase: "before", op: "guardDelete" },
  { type: "projects:Party", on: "delete", phase: "before", op: "guardDelete" },
  { type: "projects:Dependency", on: "delete", phase: "before", op: "guardDelete" },
  { type: "projects:Party", on: "link", end: "partyProject", phase: "before", op: "guardParty" },
  { type: "projects:Party", on: "unlink", end: "partyProject", phase: "before", op: "guardParty" },
  { type: "projects:Party", on: "update", phase: "before", op: "guardParty" },
  { type: "projects:Party", on: "link", end: "role", phase: "before", op: "guardParty" },
  { type: "projects:Party", on: "link", end: "area", phase: "before", op: "guardParty" },
  // on base:Folder only hanging a folder below another: so that no other folder hangs in a
  // project (every folder of a project stays a projects:Folder, which the profiles' rights reach
  // at every level); every other hook on the module's own folder types, which no other module's
  // orders touch
  { type: "base:Folder", on: "link", end: "parent", phase: "before", op: "guardFolder" },
  { type: "projects:ProjectFolder", on: "create", phase: "before", op: "guardFolder" },
  { type: "projects:ProjectFolder", on: "link", end: "project", phase: "before", op: "guardFolder" },
  { type: "projects:ProjectFolder", on: "unlink", end: "project", phase: "before", op: "guardFolder" },
  { type: "projects:ProjectFolder", on: "unlink", end: "parent", phase: "before", op: "guardFolder" },
  { type: "projects:ProjectFolder", on: "update", phase: "before", op: "guardFolder" },
  { type: "projects:ProjectFolder", on: "delete", phase: "before", op: "guardFolder" },
  { type: "projects:Folder", on: "unlink", end: "parent", phase: "before", op: "guardFolder" },
  { type: "projects:Folder", on: "update", phase: "before", op: "guardFolder" },
  { type: "projects:Folder", on: "link", end: "defaultArea", phase: "before", op: "guardFolder" },
  { type: "projects:Folder", on: "unlink", end: "defaultArea", phase: "before", op: "guardFolder" },
  { type: "projects:Folder", on: "delete", phase: "before", op: "guardFolder" },
  { type: "projects:ProjectFolder", on: "link", end: "of", phase: "before", op: "guardFolder" },
  { type: "projects:ProjectFolder", on: "unlink", end: "of", phase: "before", op: "guardFolder" },
  { type: "projects:Folder", on: "link", end: "of", phase: "before", op: "guardFolder" },
  { type: "projects:Folder", on: "unlink", end: "of", phase: "before", op: "guardFolder" },
  { type: "projects:Area", on: "link", end: "areaProject", phase: "before", op: "guardArea" },
  { type: "projects:Area", on: "unlink", end: "areaProject", phase: "before", op: "guardArea" },
  { type: "projects:Area", on: "delete", phase: "before", op: "guardArea" },
  { type: "projects:Area", on: "create", phase: "before", op: "guardArea" },
  { type: "projects:Area", on: "update", phase: "before", op: "guardArea" },
  { type: "projects:AreaAccess", on: "link", end: "accessArea", phase: "before", op: "guardArea" },
  { type: "projects:AreaAccess", on: "link", end: "accessRole", phase: "before", op: "guardArea" },
  { type: "projects:AreaAccess", on: "delete", phase: "before", op: "guardArea" },
  { type: "projects:RoleKind", on: "update", phase: "before", op: "guardRole" },
  { type: "projects:RoleKind", on: "delete", phase: "before", op: "guardRole" },
  { type: "projects:Step", on: "link", end: "stepProject", phase: "before", op: "guardPlan" },
  { type: "projects:Step", on: "unlink", end: "stepProject", phase: "before", op: "guardPlan" },
  { type: "projects:Dependency", on: "update", phase: "before", op: "guardPlan" },
  { type: "projects:Dependency", on: "link", end: "successor", phase: "before", op: "guardPlan" },
  { type: "projects:Dependency", on: "link", end: "predecessor", phase: "before", op: "guardPlan" },
  { type: "projects:Dependency", on: "unlink", end: "successor", phase: "before", op: "guardPlan" },
  { type: "projects:Dependency", on: "unlink", end: "predecessor", phase: "before", op: "guardPlan" },
  // the rooms of a project, a step and an area are the module's: nobody else links or unlinks them
  { type: "projects:Project", on: "link", end: "room", phase: "before", op: "guardEnds" },
  { type: "projects:Project", on: "unlink", end: "room", phase: "before", op: "guardEnds" },
  { type: "projects:Project", on: "link", end: "attachedRoom", phase: "before", op: "guardEnds" },
  { type: "projects:Project", on: "unlink", end: "attachedRoom", phase: "before", op: "guardEnds" },
  { type: "projects:Project", on: "link", end: "generalRoom", phase: "before", op: "guardEnds" },
  { type: "projects:Project", on: "unlink", end: "generalRoom", phase: "before", op: "guardEnds" },
  { type: "projects:Step", on: "link", end: "room", phase: "before", op: "guardEnds" },
  { type: "projects:Step", on: "unlink", end: "room", phase: "before", op: "guardEnds" },
  { type: "projects:Step", on: "link", end: "attachedRoom", phase: "before", op: "guardEnds" },
  { type: "projects:Step", on: "unlink", end: "attachedRoom", phase: "before", op: "guardEnds" },
  { type: "projects:Area", on: "link", end: "room", phase: "before", op: "guardEnds" },
  { type: "projects:Area", on: "unlink", end: "room", phase: "before", op: "guardEnds" },
  // an object of the module carries one of its main types, besides only the types the module
  // allows (a task); a part end of another module is never linked at it, so no module object
  // becomes a part of another module's object and is deleted with it past the delete guards
  // (parts deleted with their whole ran no delete hooks of their own before kernels after
  // 0.13.0-beta.4.1; on those the delete guards run for them as well)
  { type: "projects:Project", on: "attach", phase: "before", op: "guardTypes" },
  { type: "projects:Step", on: "attach", phase: "before", op: "guardTypes" },
  { type: "projects:Dependency", on: "attach", phase: "before", op: "guardTypes" },
  { type: "projects:Party", on: "attach", phase: "before", op: "guardTypes" },
  { type: "projects:RoleKind", on: "attach", phase: "before", op: "guardTypes" },
  { type: "projects:ProjectFolder", on: "attach", phase: "before", op: "guardTypes" },
  { type: "projects:Folder", on: "attach", phase: "before", op: "guardTypes" },
  { type: "projects:Area", on: "attach", phase: "before", op: "guardTypes" },
  { type: "projects:AreaAccess", on: "attach", phase: "before", op: "guardTypes" },
  { type: "projects:Project", on: "create", phase: "before", op: "guardTypes" },
  { type: "projects:Step", on: "create", phase: "before", op: "guardTypes" },
  { type: "projects:Dependency", on: "create", phase: "before", op: "guardTypes" },
  { type: "projects:Party", on: "create", phase: "before", op: "guardTypes" },
  { type: "projects:RoleKind", on: "create", phase: "before", op: "guardTypes" },
  { type: "projects:ProjectFolder", on: "create", phase: "before", op: "guardTypes" },
  { type: "projects:Folder", on: "create", phase: "before", op: "guardTypes" },
  { type: "projects:Area", on: "create", phase: "before", op: "guardTypes" },
  { type: "projects:AreaAccess", on: "create", phase: "before", op: "guardTypes" },
  { type: "tasks:Task", on: "link", end: "parent", phase: "before", op: "guardTypes" },
  { type: "base:Folder", on: "link", end: "of", phase: "before", op: "guardTypes" },
  { type: "projects:Project", phase: "transaction", on: ["create", "attach", "detach", "update", "link", "unlink"], op: "checkPlan" },
  { type: "projects:Step", phase: "transaction", on: ["create", "attach", "update", "link", "unlink", "part"], op: "checkPlan" },
  { type: "projects:Dependency", phase: "transaction", on: ["create", "attach", "update", "link", "unlink"], op: "checkPlan" },
  // a folder created into the whole of a folder of projects (`sameWholeAs`) hangs below it without
  // a link event: on the end state, every sub-folder of the module's folders is a projects:Folder
  { type: "projects:ProjectFolder", phase: "transaction", on: ["part"], op: "checkFolders" },
  { type: "projects:Folder", phase: "transaction", on: ["part", "unlink"], op: "checkFolders" },
  { type: "projects:Project", phase: "transaction", on: ["create", "link", "unlink", "part"], op: "checkParties" },
  { type: "projects:Party", phase: "transaction", on: ["create", "update", "link", "unlink", "delete"], op: "checkParties" },
  { type: "projects:Area", phase: "transaction", on: ["create", "link", "unlink"], op: "checkParties" },
  { type: "projects:AreaAccess", phase: "transaction", on: ["create", "update", "link", "unlink"], op: "checkParties" },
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
  { type: "projects:OnHold", on: "create", phase: "after", op: "settleAccess" },
  { type: "projects:Cancelled", on: "create", phase: "after", op: "settleAccess" },
  { type: "projects:Archived", on: "create", phase: "after", op: "settleAccess" },
  { type: "projects:Archived", on: "delete", phase: "after", op: "settleAccess" },
  { type: "projects:Project", on: "freeze", phase: "before", op: "guardFreeze" },
  { type: "projects:Step", on: "freeze", phase: "before", op: "guardFreeze" },
  { type: "projects:Dependency", on: "freeze", phase: "before", op: "guardFreeze" },
  { type: "projects:Party", on: "freeze", phase: "before", op: "guardFreeze" },
  { type: "projects:ProjectFolder", on: "freeze", phase: "before", op: "guardFreeze" },
  { type: "projects:Folder", on: "freeze", phase: "before", op: "guardFreeze" },
  { type: "projects:Area", on: "freeze", phase: "before", op: "guardFreeze" },
  { type: "projects:AreaAccess", on: "freeze", phase: "before", op: "guardFreeze" },
  { type: "projects:RoleKind", on: "freeze", phase: "before", op: "guardFreeze" },
  // an account switched on again: it got no new seat while deactivated, so its projects go into
  // the repair queue for their seats (other updates of accounts pass at once)
  { type: "base:Account", on: "update", phase: "after", op: "settleAccount" },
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
  /** Projects the schedule repairQueue still works on: NeedsRepair attached, fewer than 5 failures. */
  repairQueue: { type: "projects:Project", where: "repairReason.exists() and (failures.empty() or failures < 5)" },
  /** Projects of the repair queue with an attempt marked; the schedule takes them first. */
  repairInProgress: { type: "projects:Project", where: "repairReason.exists() and attemptAt.exists()" },
  /** Projects of the repair queue whose seats are still open: queued for seats, at the core (`core`, or `core>…` with the position after it), not given up; the schedule takes them before the rest of the queue. */
  repairSeats: { type: "projects:Project", where: "repairReason in ('seats left for the queue', 'seats left for the queue, upgrade from before 0.5.0') and (position.empty() or position.startsWith('core')) and (failures.empty() or failures < 5) and findingState.empty()" },
  /** Projects the repair queue gave up on whose finding is still to be written. */
  repairFindings: { type: "projects:Project", where: "findingState = 'pending'" },
  /** Roles every project needs at least one filled party of; checkParties asks it. */
  rolesWithMinimum: { type: "projects:RoleKind", where: "minimum > 0" },
};
