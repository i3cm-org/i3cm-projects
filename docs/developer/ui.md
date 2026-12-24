# Views and the Gantt chart

The module brings three views, a tool page and one component of its own, the Gantt chart
`<projects-gantt>`. The views and templates are declarative; the chart is browser code that the
kernel's frame loads. How views, templates and module code in the browser work in general is in
the kernel's [ui.md](https://github.com/i3cm-org/i3cm-base/blob/main/docs/developer/ui.md).

## Views

- **Projects** (`projects`): all projects, archived ones included, not grouped: a project's state
  is the types attached to it over the computed progress of its steps, and a view groups only by an
  attribute of the entry type; the operation `projectState` computes it per project. A project node
  has the attributes name, number of steps and whether a lead may hand over its step, its steps as
  sub nodes, and tabs for steps (name, start, finish, status, progress), members, manager, tasks and
  documents. Its snippet shows the number of steps and the Gantt chart, whose toolbar shows the
  state. A step node has the attributes name, start, finish, milestone, status
  and progress, and tabs for predecessors, successors, lead, tasks and documents. Its snippet
  shows start, finish, status and progress.
- **My steps** (`mySteps`): open steps you lead, grouped by status; same step node and snippet.
- **Milestones** (`milestones`): steps with `milestone` set, grouped by the month of their start;
  same step node, the snippet shows start and status.

## The chart

`<projects-gantt>` appears in the view **Projects** above the tabs of a project, and on the tool
page **Gantt**, where you choose the project from a list. The list offers up to 100 projects: the
open ones (named filter `activeProjects`: neither cancelled, archived nor done; on hold included),
or all projects if that filter cannot be read.

The toolbar shows the project's state (`state()`: planned, active, done, on hold, cancelled,
archived, closed, or no steps), which the chart asks from the data source `projectState` through the
frame's `api` each time it loads the project. If that cannot be asked, the chart works without it.

Progress: the tabs and snippets of the views show a step's stored `progress`, as it was written by
hand; the chart draws a done step as complete (100 %) whatever is stored, since nothing writes the
progress of a done step any more.

Each step is a row, sorted by start and then by name, with its name and status. A step is a bar
with its progress filled in (a done step as complete), a milestone is a diamond, a dependency is an arrow from the end of the
predecessor to the start of the successor. Done and cancelled steps are faded. A dashed line marks
today. The button **Weeks** / **Days** switches the scale; the browser remembers the choice.

### Changing dates

- **Mouse:** drag a bar to move it. Drag its left or right end to change start or finish; an end
  never passes the other one. A milestone only moves.
- **Keyboard:** bars can be focused with Tab. Left and Right move the bar by one day, Shift+Left
  and Shift+Right change the finish. Enter saves, Escape discards.
- **Move successors along** (on by default): when a step moves or grows, its successors move
  forward as far as their dependencies demand, over all levels. Nothing is pulled backward, and
  steps that already start late enough stay.

Changes first go into a draft. Changed bars get a dashed outline. A bar that breaks a date rule
turns red, as does the arrow of the broken dependency; the tooltip of the bar names the rule and
the earliest start. Like the server, the chart skips the date rule of a dependency while one of
its steps is cancelled; such a dependency also pulls no successor along. This check is feedback
only and does not block saving. When the server refuses a step, that bar is marked as well.

### Saving

**Save** sends the whole draft as one order: one update per changed step with only the changed
dates, the versions the steps had when the chart was loaded, and an idempotency key. The server
checks rights and schedule rules and has the last word. After a successful save the chart loads
again. **Discard** drops the draft. See
[decision 0005](../decisions/0005-chart-saves-one-order-and-never-retries.md).

When the server refuses:

- Someone else changed a step meanwhile (`version.changed`), the step is gone, or you may not
  change it: the draft is dropped and the chart shows the current state with a message of its own
  (the kernel's hint, which speaks of the API, is not shown).
- The server was busy or the steps are locked (`lock.held`, `order.retry`, `tenant.busy`): the
  draft stays; saving again repeats the same order with the same key. The chart never retries by
  itself.
- A schedule rule is broken, or anything else: the draft stays, the message shows the reason and
  the server's hint, and you can correct the dates and save again.

### Limits

- The chart shows at most 200 steps of a project and says so when there are more. Steps without
  start or finish and steps you cannot read are left out, and so are dependencies to them.
- Per step and side the chart reads at most 200 dependencies.
- Who only leads a step is to see the whole plan with all its arrows (the profile `planReader`),
  and can change only the steps they lead. The module assigns the profile to the project's group
  `participants`, of which every step's `lead` group is a member.

## Code layout

| File | Content |
|---|---|
| `i3cm/ui/projects.html` | the templates of the snippets and the tool page |
| `i3cm/ui/projects.ts` | registers the component |
| `i3cm/ui/gantt.ts` | the component: drawing, mouse and keyboard, draft, save |
| `i3cm/ui/lib/` | loading a schedule through the API and the scheduling logic (date rules, moving successors along), free of DOM |
| `ui-tests/` | tests of the browser code on Node, see [building.md](building.md#testing) |

The chart talks to the server only through the frame's API module `@i3cm/ui`; every change is an
order that the server checks.

## Planned changes

> **Planned; details are open.** The chart is to keep archived projects read-only and offer
> *Reopen* to managers and administrators (`reopenProject` is built), and to repeat removals that
> work in sections (`removeStep`, built) until they answer `done: true`. Projects and steps are to get a tab for their `attachments`. After the kernel ships the
> features for it, the chart's colours move to the kernel's colour roles instead of fixed
> fallbacks, each type gets an icon, the zoom setting moves from the browser to the person's
> settings, and the tool page moves to the kernel's new page declaration.
