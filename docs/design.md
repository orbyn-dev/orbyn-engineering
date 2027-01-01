# Design

Orbyn's own look. Every feature in `docs/parity.md` stays; the interface follows the
[Orbyn designs](https://github.com/orbyn-dev/orbyn-designs) (open-source design frames and briefs), not another product's appearance or layout. `docs/design-inventory.md`
maps every design screen and motion to this app; see the [public product-line docs hub](https://github.com/orbyn-dev/orbyn-doc) for cross-product documentation.

## Sources of truth

The design sets in [orbyn-designs](https://github.com/orbyn-dev/orbyn-designs), in order of authority:

1. Engineer Designs: the screens of Orbyn Engineering.
2. Components: the shared controls.
3. Motion Designs: timing, easing and reduced-motion forms.
4. Account Designs: the account and connected-app screens that Engineering shows.

Their HTML in [orbyn-designs](https://github.com/orbyn-dev/orbyn-designs) is the
source of values.

There is one token file, `web/src/styles/tokens.css`. Its values come only from the
design artifacts' HTML. Phase 1 fills it. Where this document and a design disagree
about a value, the design wins; fix this document.

## Principles

- The person's job is to keep control of agents: see what each one is doing and what
  is waiting on them. Whatever needs them is the most visible thing on screen.
- Quiet by default. Ink carries the interface; colour only marks state.
- Familiar where it helps: projects and threads on the left, the work in the middle,
  context on the right.

## Colour

At most three colours in the interface:

| Role | Tokens | Use |
| --- | --- | --- |
| Ink | `--color-text` … `--color-faint`, `--color-primary`, `--color-info`, `--color-success` | Everything, including working and done states |
| Amber | `--color-warn*` | The person must act: approvals, questions, limits |
| Red | `--color-danger*`, `--color-diffDel*` | Failures, errors and removed lines |

Working is a spinner and done is a check, both in ink. Added diff lines use an ink
tint. ANSI terminal colours, project colours and provider tints are content the person
or a program chose, and stay as they are. Code highlighting uses ink shades with amber
for strings and numbers.

## Themes

Light, Dark (pure black) and Dim (neutral `#101010` sidebar on a `#161616` sheet, a
built-in dark preset). Dim has its full token set in `tokens.css` under
`:root[data-theme="dark"][data-preset="dim"]`; `applyTheme` sets `data-preset` and writes
no inline colours for it, so only a custom colour overrides Dim. The other presets and
custom theme files keep working through `THEME_TOKENS`. Literal colours live only in
`web/src/styles/tokens.css`; `tokens.test.ts` enforces it.

Ink is alpha white or black over the surface (`--color-text` 92-94%, `--color-textSoft`
74-78%, `--color-muted` 58-64%, `--color-faint` 52-54%). Muted and faint sit a few points
above the reference mock-up so small text keeps at least 4.5:1 on its surface.

## Type

Geist for the interface and JetBrains Mono for code, commands and paths, both SIL OFL
and bundled through Fontsource so the desktop app works offline. Headings are medium
weight, never bold. Sizes stay on the scale in `tokens.css`.

## Frame

The window is a 44px title bar over two columns: the sidebar and the main sheet. Tokens:
`--titlebar-h` 44px, `--sidebar-w` 224px, `--context-w` 380px, `--rail-w` 300px (Ledger
details), `--drawer-w` 360px (Reading panel), `--lights-w` 64px. The sizes 13px
(`--text-nav`), 11.5px (`--text-label`) and 22px (`--text-page`) joined the type scale.

- Title bar (`app/TitleBar.tsx`): 13px muted text with the sidebar toggle, "Orbyn"
  (medium weight, ink) and the page label (the thread title on a thread, otherwise the page
  name or the settings section). It carries the build identity at the right and, in Ledger, "N waiting on you" in
  amber. In the desktop app on macOS it leaves `--lights-w` on the left for the traffic
  lights; the browser build shows no spacer.
- Sidebar, 6px 10px 10px padding: a 32px "Search or ask ⌘K" row that opens the command
  palette (which searches threads, commands and messages); labelled 30px nav rows with
  icons (`New thread`, `Pull requests`, `Issues` when the service reports trackers, `Crew` when `crew_preview` is on, `Usage`, `Scheduled tasks`, `Memory` `#2996`), a `Tools` group (`Review gate` `#3020`, `Skills`), a "Projects" label (11.5px,
  faint) with three small tools (search the list, filter by project, add project); then
  the thread list; Settings pinned at the bottom with the update, provider-update and
  undo notices above it. The selected row has the `--color-selected` fill.
- Project folders is the default arrangement ("Group threads by project" in Settings › Threads
  keeps working). A folder row shows the project badge, its name and an amber count of threads
  waiting on you. Its threads are nested rows (25px, 32px left padding, 13px) with the
  status at the right: spinner, amber dot, age or "Failed" in red. The flat arrangement
  still has pinned rows, the Working shelf, snoozed and settled groups, and drag and drop.
- Main sheet: `--color-background`, 12px top-left radius, 1px `--color-border` on the
  left and top. It has no border or radius when the sidebar is hidden.
- Page heading (`.topbar`, the shared `.ph`): 22px/28px padding, a 22px medium title with
  -0.015em tracking, a muted sub line (branch, run status) and actions at the right. The
  thread header, the new-thread header and the pages below use it (`product/ui/PageBar.tsx`). Page content pads 28px.
- Side panel: 380px (`--context-w`; a dragged width still wins), `--color-background`, 1px
  left border. Its tab strip is icon-only 32px slots with the open tab's name on the line under it;
  see [Side panel tabs](#side-panel-tabs). Several of a kind live one level down, as 24px pills above
  the content: the Browser's pages (each closable, plus New tab) over its address bar, and a thread's
  side chats (plus New side chat). The terminal is a drawer under the thread with its own tabs. The
  tab row is one tablist (arrow keys, Home, End) and folds its last tabs into a "..." menu when
  they do not fit.

## Thread

- Transcript: your message is a right-aligned `--color-message` bubble; the agent's text is
  soft ink. Tool calls read as a short trail (a 1px rule at the left, 26px rows, 13px
  muted text, ink icons). A failed call is the only red row: a red cross, the command, and
  "Output" at the end. A finished turn folds into one trail row.
- Needs you: an approval or question is an amber card (`--color-warnSoft`, 16px radius) with
  the label "Needs you · command" or "The agent asks". An approval shows the exact command
  in a mono box, then Why and Reaches or Runs in rows when the engine reports them, and
  ends with More (cancel the run), Deny, Always allow and Allow. A question lists numbered
  options (keys 1-9 pick one, Enter submits when every question has an answer and focus is
  not in a field) and keeps Dismiss and Submit answers.
- Subagents the engine reports show as chips above the composer while a turn runs; queued
  messages show as one quiet bar ("Queued · sends when this turn ends") that keeps Steer,
  Edit, Send now and Remove.
- Composer: one 20px-radius pill with `+`, the message field and send (and the context meter
  when usage is recorded). `+` opens a 14px-radius popover above the pill, anchored to its
  left edge and kept inside the composer width on narrow windows: Attach files; Model, Effort
  and Permissions with their current values; the Chief of Staff face and Reply scope Team |
  Solo; then Snap Shot, Talk to Chief of Staff, any Crew actions and Stashed prompts with its
  count. Escape or a click outside closes it and returns focus to `+`. Model and the other
  pickers open as the floating layer: 12px radius, 30px rows, mono shortcuts and hints.
- Banners: a usage limit is amber, a failure is red (a flat tint, no border), and context
  or reconnecting notices stay ink. A new worktree's card lists Path, Branch and Setup.
- Minimap: a 6px strip near the right edge, shown when the pointer reaches it. Ticks for
  your messages are ink and can be clicked; failures (red) and decisions waiting on you
  (amber) are marks.

## Pages

Pull requests, Issues, Crew, Usage, Scheduled tasks, Memory, Review gate, and Skills are pages in the main sheet, not overlays. Each
has the page heading and 28px content padding.

- Pull requests: filter pills (Open and Drafts, each with a count) beside search, Sort,
  Filters (state, draft, review, checks, author, label), the project filter and Refresh.
  Rows are a table: select box, title with its number, branch, project and author, Checks
  (Running, Failing, Passing or No checks), Reviewers (avatars, then Approved or Changes;
  Changes is amber only on your own pull request, ink on anyone else's), Updated, and row actions (Reopen, Ready for review, Merge, Close) that show on hover or
  focus. Selecting rows offers Close selected. A row opens the pull request as its own
  page with a back button and its title in the title bar; the list keeps its filters. The
  tabs are Summary, Guide, Timeline and Code. Summary has the description and conversation
  beside a side column: status card (status, branch, checks, changes), a merge method,
  Work on this, Close and Merge, then checks, reviewers and labels. On the other tabs and
  on a narrow window those actions move to the heading. Amber on a pull request page means
  you are waited on: a review asked of you, or changes requested on your own pull request.
  A conflict, and changes you requested yourself, stay ink. A thread's side panel keeps the
  compact detail.
- Usage: tabs Usage and Limits under the heading. Usage has period, provider and metric
  (Cost, Tokens) controls, tiles for tokens, estimated cost and cache hits, the daily bar
  chart (hover reads a day), the providers, and the breakdown by model or day, where a
  model name opens its price. Cost adds the split by token type and tier. Limits is its
  own tab, fetched only there: a card per window with its meter, amber once less than 15%
  is left, and Refresh in the heading. `c`, `t` and `l` switch the view.
- Scheduled tasks: a table of task (with its project), when (with the next run or
  Paused), last run (a failure in red) and an On switch, with Run, Webhook address,
  Deliveries, Edit and Delete on each row and New task in the heading. The editor asks
  for the prompt first, then the project, schedule and name. Settings keeps its own
  Scheduled tasks section, which task links from a thread still open.

## Surfaces

Borders belong to inputs, menus and dividers; cards and panels separate by fill.
Only floating layers (menus, popovers, tooltips) cast a shadow.

## Getting started

`features/onboarding/onboarding.css` holds these screens' styles; tokens only.

- Welcome steps sit above home, 720px wide, each with a 22px title: an overview of the
  three steps (agents, projects, how agents ask) with "Skip for now" and "Start", then
  Connect an agent (a row per engine with a Ready pill, and an ACP registry row that opens Settings › Providers; a missing engine says "Install
  <name>, then check again"; a signed-out one shows its command to copy), Add a project
  (with the history import) and how agents ask. The last step explains the modes and links to
  Settings › Threads, which owns the default. "Back" and "Continue" move between steps.
- With no project, once the welcome steps are finished or skipped, home is the Welcome page:
  Agents, trackers when the service has them, then Projects with New project, Clone a
  repository and Add a folder, and Recent projects. With projects home stays the draft flow;
  Welcome is in the command palette.
- Trust is a 480px card (16px radius, ring and shadow) titled "Trust <folder>?" with
  the full path below it, "Not now" and "Trust folder".
- A draft with a project docks its composer at the bottom (draft-scoped CSS); the heading
  and four suggestion chips centre above it. A chip fills the message and never sends it.
  Checkout, branch and permissions under the composer are 28px chips.
- Add project is views of the command palette: a source list, then a path field in mono
  with "Folders" rows that carry a Git or Folder hint at the right, then a divider and
  "Clone from GitHub".

## Layouts

Settings › Appearance › Layout picks one of three arrangements of the same components.
It is a device preference (`workspaceLayout`), set on `<html data-workspace>`, and it
changes arrangement and density only, never colour or behaviour.

- Console, the default: sidebar by project with its threads nested, the thread in the
  middle, the side panel as a 380px column on the right. The side panel opens only when asked, or for a diff, commit, file or page the person clicks, at every width; open or closed is one choice for all threads, and a wider window gives it more room, not an opening.
- Ledger: the sidebar lists Needs you (amber), Failed (red), Running and Done today, each
  with a count, instead of project folders; every row names its project. The nav moves to
  the bottom, above Settings. Rows give the title the room: no project column, and only a waiting or failed status word. Rows are denser and the 300px details rail opens at the
  right edge. Inside a thread, a "Needs you" strip stays pinned at the top of the
  transcript while a decision waits, with Show to jump to it; the decision itself stays on
  its card.
- Reading: the sidebar column folds away (the title bar toggle brings it back) and the details card
  stays closed unless asked for, the thread
  is one 680px column with roomier lines, and on a wide window the side panel floats over
  the thread as a 360px drawer with a shadow.

Layout rules live in `web/src/styles/layouts.css`; ordering lives in `attentionRank`.

Saved preferences carry a `prefsVersion`. Version 1 (the frame) moves a saved sidebar width
of exactly 208px to 224px and turns project folders on, once; a custom width stays. Someone
with saved preferences gets a one-time notice with Turn off; the option lives in Settings ›
Threads.

## Side panel tabs

The side panel starts with no tab in every thread. Its strip is the tabs, the + launcher and the
maximise and close buttons. The launcher lists the panel's surfaces (Changes, Browser, Activity, Side chat, Crew when `crew_preview` is on, Tools,
Linked threads, Review and comments, Devices (Beta) when the service reports devices, Library when the service offers one, and Review gate when the thread reports one),
then Crew views (a submenu of 5 live views — Background, Merge queue `#3012`, Dashboard, Capacity, and Coverage `#3018` — when `crew_preview` is on, which is on by default unless `ORBYN_CREW_PREVIEW=0` or `=false` opts out; drawn as Planned only when turned off) and Open file…, which opens the file picker; the empty panel says
"Add a tab with +, or open a file from the left bar." and offers Changes, Browser and Tools. Tabs are
browser-style: the ⋯ under the strip closes the tab, the others or all of them, a drag reorders (a line
shows where it lands, the other slots slide aside over `--m-fast`, Escape cancels) and "Reset tab order"
shows only once the order has changed. Which tabs are open, their order and the active one are
remembered per thread, and closing the panel does not forget them. An entry shows the key its command
already has (Changes ⌘D, Browser ⌘⇧J, Open file… ⌘P, Ctrl on Windows) and the rest show none; the tab
menu's Close tab follows the person's keymap for `rightPanel.close` and shows no key once they remove
it. Files is no tab: the left bar's Files view is the explorer, which opens a file as a tab, and a
Files id saved before it is dropped. Choosing a Crew view opens or focuses the Crew tab on that view (Background, Merge queue, Dashboard, Capacity, or Coverage) while `crew_preview` is on; Crew's Review tab is live.

## Settings

The [Settings frame](https://github.com/orbyn-dev/orbyn-designs/blob/main/artifacts/engineer-designs.html#eng2-settings)
keeps Settings in the main area of the app. Its side panel is 248px wide (224px on a small window): Back, the
search field, then every page under its group heading, so no page is behind a tab. Headings are 12px medium and muted;
rows are 29px with 14px text (`--text-panel`) and a 16px icon, and no two pages share an icon. Pages outside Settings
end their group with an arrow. The list scrolls on its own when the window is short.
At 640px and below, the six groups wrap into rows and the open group's pages sit above its settings.

| Group | Pages in order | Outside Settings |
| --- | --- | --- |
| General | Overview, Appearance, Keybindings, About | |
| Chat & Code | Chat, Threads, Diffs & pull requests | Archive |
| Projects | Projects, Source control, Worktrees | Skills, Memory |
| Crew & automation | Crew, Schedule defaults | Scheduled tasks |
| Connections & access | Providers, Connections, Tools and connectors, Browser, Secrets | Plugins |
| Account & usage | Account, Maintenance, Labs | Usage |

Account requires the sign-in gate. Crew requires Crew Preview. Search uses the same
gates and respects device and permission availability. An unavailable page opens
General with a notice. Connections reports local status. Tools and connectors
manages integrations.

In General, **Connected apps** follows **App & power** on the local desktop.
**Connect Orbyn Planner** shows the read-only scope, then a selectable code with
Copy and Done. Done or leaving General clears the code. The connected row shows
the creation date and asks for confirmation inline before replacing or removing
the code. Frames are `settings-connect-planner`, `settings-connect-planner-code`,
`settings-connect-planner-connected` and `settings-connect-planner-narrow` (400 px).

In [search and recovery](https://github.com/orbyn-dev/orbyn-designs/blob/main/artifacts/engineer-designs.html#eng2-settings-search),
“PR”, “shortcut” and “bot” lead to Diffs & pull requests, Keybindings and Crew.
A result shows its group and section. Selecting it closes the list and focuses
the highlighted row without editing it. Existing section addresses, row links
and the current project and checkout stay valid. Escape clears a search before
closing Settings.

The open page keeps its breadcrumb, title and applicable scope controls. A row
places its label and description on the left and its control on the right, wrapping
the control underneath when space runs out. Scoped preferences show the source
reported by the service, even when an override matches the default. The layer
button opens the full chain. **Use inherited value** removes a project override.
A save reports progress and success on its own row. A failed edit can be retried
against the original revision and membership. A conflict requires a reload.
Controls with their own dialogs keep their confirmation and recovery flows.

## Planned with the Orbyn platform

The Orbyn Engineer Designs draw four screens that need engine work that does not
exist yet (connected-app scopes and a remote-access relay): Sign in to Orbyn, Connect
Orbyn Planner, Remote access and pairing, and On a phone. The four frames stay preview
screens until the platform wiring lands. In `docs/design-inventory.md` the `preview-only`
rows are Connect Orbyn Planner, Remote access and pairing, On a phone and the phone
preview's "Paired machine offline" state; Sign in to Orbyn now counts as built because
Settings › Account implements it (`web/src/features/account`). They are built as real
components on sample data in `web/src/features/platform`, behind a development-only
build flag
(`__ORBYN_PREVIEWS__`, true outside `vite build`). Nothing in the app links to them;
they open by hash route only: `#/preview/account`, `#/preview/connect-planner`,
`#/preview/pair-phone` and `#/preview/phone`. In a production build the routes fall
through to the normal app and the code is not in the output (`npm run build` fails if it
is). Every control is disabled with the reason "Available with Orbyn accounts", and the
screens make no request. `docs/parity.md` records them as L52–L55, still excluded until
the platform wiring lands. The wiring's design and threat model are in [account.md](account.md) and
[account-threat-model.md](account-threat-model.md).
