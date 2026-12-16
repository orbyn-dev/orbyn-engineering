# Orbyn Engineering app architecture

> Public product-line documentation lives at [orbyn-doc](https://github.com/orbyn-dev/orbyn-doc), and open-source design frames and briefs live at [orbyn-designs](https://github.com/orbyn-dev/orbyn-designs).

Orbyn Engineering is a local-first workbench that wraps coding-agent CLIs in
Orbyn skills and per-session governance. Desktop and web are both clients of one
core service. The product never proxies model traffic and never reads engine
credentials.

## Owners

| Owner | Path | Owns |
| --- | --- | --- |
| Wire contract | `crates/orbyn-contracts` | Serialized types shared with the UI; generated TS in `web/src/generated` |
| Shared utilities | `crates/orbyn-util` | `CoreError`, shared helpers, `util::swr` cache and test helpers |
| Host | `crates/orbyn-host` | Child processes, child-env scrubbing, confinement, blocks store, terminals, shell and IDE bridge |
| Store | `crates/orbyn-store` | SQLite durable state, migrations, runs, threads, crew, session plans and scoped settings |
| Code Mode sandbox | `crates/orbyn-code-sandbox` | QuickJS script executor and TypeScript type-stripper for Code Mode |
| Core | `crates/orbyn-core` | Run lifecycle, policy, audit, skills, engines, git, crew and computer gateway, in the capability groups its [README](../crates/orbyn-core/README.md#groups) lists; re-exports `store`, `host`, `util` |
| Service | `crates/orbynd` | HTTP/SSE/WebSocket transport, static UI, access control, CLI entry point |
| Workspace | `crates/orbyn-core` `project::workspace`, `project::projects` | Library checkout, target boundaries, library updates, project intake |
| UI | `web` | Task flows only; it holds no authority and no lifecycle rules |
| Desktop shell | `desktop/src-tauri` (and opt-in `desktop/src-gpui`) | Spawns `orbynd`, loads stable bundled UI assets, tray, app updates and what only the OS can do |

Dependency direction: `orbynd -> orbyn-core -> {orbyn-store, orbyn-host, orbyn-util, orbyn-code-sandbox, orbyn-contracts}`,
`{orbyn-store, orbyn-host} -> {orbyn-util, orbyn-contracts}`, and `orbyn-util -> orbyn-contracts`. The UI depends
only on generated types and the HTTP API. Nothing in `web` may import Tauri APIs.

## Hard product rules

1. Engines keep their own login by default: Orbyn runs the unmodified CLI, shows status
   and opens the vendor's own sign-in flow. A Connections entry may also explicitly choose a
   supported API key, cloud profile or compatible endpoint. A saved credential is bound to
   the endpoint and connection it was saved for and is never sent to a changed endpoint
   without explicit binding; the native login path never shows a credential prompt. Under
   Option B, Orbyn supports two opt-in per-instance auth mechanisms while keeping a strict
   zero-leak invariant — **zero secrets ever appear in responses, logs, traces, frames,
   SQLite, or plain `settings.json`**:
   - **OS-keychain secret storage** (`orbyn-core` `credentials`): API keys and per-instance
     secret environment variables the person explicitly saves for a provider instance. They
     live in the OS keychain alone, are write-only (never echoed back by any route), and
     leave the keychain only as the spawned engine process's environment. The person can
     remove them at any time. Legacy engine-level routes are
     `/api/settings/engine-credentials/{engine}` (status, `Local`, booleans only; opt-in
     `PUT`) and `.../{engine}/key` (`PUT` save, `DELETE` remove): all writes are `Person`
     routes and secrets travel in the request body only.
   - **Isolated `0700` per-instance sign-in homes**: for supported providers (`antigravity`,
     `claude`, `codex`, `cursor`, `acp`, and other multi-instance providers), an instance
     may keep its own `0700`-permissioned home directory so vendor CLI sign-in state stays
     isolated per instance without Orbyn reading, copying, or forwarding tokens.
   A second owner-approved keychain use is the **values of personal-library environment
   sets** (`docs/execution-profiles-and-library.md`, Part 2): `orbyn-core` `credentials::env_sets`, its own service
   name (`app.orbyn.engineering.env-sets`, `.dev` in an unsigned build), one item per key, written through
   `PUT /api/library/env-sets/{id}/keys/{key}` (`Person`) and read back only as the environment of a workflow run the
   person starts or when applied to a shell terminal via `POST /api/library/env-sets/{id}/apply` (`Person`, `#2979`), still never an engine spawn. They are in no SQLite row, log, audit row, answer or export, and a run's or applied terminal's
   output is masked for them by exact match. A third owner-approved keychain use is the **API token of an issue-tracker
   connection** (`docs/issues.md`, "Trackers and credentials"): `orbyn-core` `credentials::TRACKERS` gives each
   tracker its own keychain item (`tracker:<tracker>`), written through
   `POST /api/issues/trackers/{tracker}/connect` (`Person`) and removed through `.../disconnect`. It is never
   returned by any route (the GET trackers route reads it only to report whether one is saved): it is fetched for the
   reader that makes that tracker's own requests, leaves the keychain only as that tracker's authorization header to
   the connection's own host, and is in no SQLite row, frame, log, audit row, answer or error.
2. The Codex driver reads `account/read` for status and may call `account/login/*` only for
   an explicit, person-initiated in-app sign-in under Option B. Codex also accepts an
   explicitly chosen OpenAI API key or supported custom provider in Connections; the API
   key form is labelled, never submitted on open, and the key is sent only to its bound
   endpoint. Credentials and session tokens stay in Codex's own store (or the instance's
   `0700` sign-in home) and are never persisted in SQLite, logs, traces, frames, or plain
   `settings.json`.
3. Claude runs through the person's own installed `claude`. The default path is the engine host with the Claude Agent SDK
   (a dependency used as shipped, never copied or modified); the CLI driver stays a path the person can choose. Both
   run the unmodified `claude` binary, never collect, read or store Claude.ai credentials (the engine keeps its own
   login), and never use `--bare`, which ignores subscription login. A connection may
   explicitly choose an API key, cloud profile or compatible endpoint (with its own bound
   base URL and router token); that credential is never sent to a changed endpoint without
   explicit binding. The person's `claude_engine_path` setting (`sdk`,
   the default, or `cli`, a device-local preference) is read at the start of each run; `ORBYN_ENGINE_HOST_CLAUDE` is opt-out
   (only `0` turns the host off). The core default is on; the Settings › Providers › Claude Code page sets `claude_engine_path` (the engine picker rows are built), and a packaged turn on the SDK path is not yet observed
   (docs/sdk-default-plan.md). A person's choice is never switched silently: when the host is down the person sees why and may pick the CLI.
4. Orbyn writes nothing into target repositories or engine user config: no skills,
   instructions, excludes or context maps. The project file is read-only to Orbyn.
5. A folder must be trusted before an engine, project script or terminal runs in
   it, and a folder added by path starts untrusted. Claude starts in the checkout, so
   the project's own `CLAUDE.md`, hooks and `.mcp.json` are the primary ones and fire
   from the cwd; that is why trust stays the gate. The library comes in with
   `--add-dir`, which on 2.1.150 loads its skills but not its `.mcp.json` or hooks
   (both fired from the cwd and neither through `--add-dir`); its `CLAUDE.md` was not
   observed either way.
6. Audit rows are written before the effect they describe, and are append-only.
   Policy and audit are internal safety, not a user feature.
7. Anything unknown fails closed: an unreachable approver means deny.
8. An engine that cannot ask permission is labelled unmanaged in every surface.
9. Update only through the installer that provably owns the binary; otherwise
   show manual instructions. Never update during an active run. When no compatible CLI is
   on `PATH`, an optional SHA-512 verified managed runtime fallback may be used; it is
   verified by checksum and handshake before use and never replaces a person's own binary.
   The one built-in exception is DeepSeek: Orbyn ships its DeepSeek Harness runtime inside
   its own package, resolves it only from that package's `deepseek/` folder, verifies every
   file against the pinned sha256 manifest before use, and never searches `PATH`, runs an
   npm installer, honours a path override or falls back to a global CLI. A missing, altered
   or incompatible runtime is reported for **Repair Orbyn**; external installations and
   their data are left untouched.
10. A read that costs a process, a forge call or an engine answers from its last known
    value once it has one, and refreshes in the background ([Instant reads](#instant-reads)).
    A request never waits on a slow source it has already heard from.

## Run lifecycle

```text
admitted -> starting -> running <-> awaiting_approval
                           |              |
                           v              v
                 completed | failed | cancelled | interrupted
```

- `admitted` is durable before any process spawns. One active run per thread;
  a second admission returns `409 thread_busy`.
- `interrupted` is assigned only by startup recovery, for runs a dead process
  owned. Recovery also moves pending approvals to `expired`.
- A stop is saved before anything is signalled. Stop acceptance and terminal commit
  share the immediate database writer: an accepted stop wins over a later startup
  failure or engine completion and commits `cancelled` without a failure message.
  Already-terminal or foreign-owner runs cannot acquire a phantom stop. Terminal
  followups use the committed outcome: only completion clears matching-engine
  handoff, and only failure records sign-in or usage-limit/auto-resume state.
  Session-loss recovery also checks the saved stop inside its mutation transaction,
  so it cannot replace a stopped run's provider session or handoff. Rejected steer
  callbacks record their note and queued prompt atomically against the source run's
  epoch and thread. A stopped or terminal source keeps that prompt held without a
  preparation owner, so a later retry cannot release it or launch work implicitly.
  Recovery closes tools the dead process
  left open with a note. A run still `admitted` never reached an engine, so its message
  returns to the front of the held queue, without attachments, and is not resent on its
  own. A later state may have reached the engine and is never resent.
- A Claude Code workflow (the CLI's `Workflow` tool) runs in the background past the
  turn that launched it, and closing the CLI's input would end it. So a Claude run whose
  turn completes while a workflow it launched still runs stays `running`: it ends with
  the follow-up turn the CLI starts when the workflow finishes, or five seconds after the
  last one ends with no follow-up turn, as after a stop. A failed turn is not held. The
  workflow's handles are kept as a `workflow` item beside the call, and its states
  arrive as `CUSTOM workflow.state`. Stopping one sends the CLI's `stop_task` control
  request through the live run after a `workflow.stop` audit row, and a stop that never
  reaches the engine adds a `workflow.stop_failed` row; acceptance is not the end, which
  the CLI reports as `stopped`. Stopping the run still ends everything, and a workflow
  still running when its run ends is reported `stopped`. The delegated-run silence
  watchdog does not count a run waiting on a running workflow as stuck.
  The script view reads an inline script from the call, and otherwise only a `.js`
  regular file whose resolved path is inside the CLI's own `projects` or `workflows`
  folder or the thread's checkout, cut at 256 KiB. Nothing else in the CLI's config is
  read, so hard rule 1 holds.
- A forced stop (`POST /api/threads/:id/force-stop`) is for an engine that stopped
  answering, so it skips the wait for it: the stop is saved, the process tree and those
  of delegated threads are killed, and the run ends `cancelled` within seconds. If a stage
  around the engine is what hangs, the run is closed anyway after four seconds, and
  fencing keeps out whatever it does later. With nothing running it changes nothing.
- Terminal states never change. Every transition is a compare-and-set on the
  previous state, so a late engine event cannot revive a finished run.
- A run owner is fenced by `(run_id, owner_epoch)`. `owner_epoch` is a value
  chosen at process start; a stale owner's writes are rejected.
- A file lock gives each data directory one live `orbynd`, because a second
  process's recovery would fence runs that are still alive. The lock file names its
  owner: a live one refuses at once, and a dead one's lock gets a few seconds to clear,
  since a child caught mid-exec can hold it briefly after a crash.
- Pending approvals expire in the same transaction that ends a run.

While holding the data-directory owner lock, core startup settles each `running`
background run before any starter or listener can run, in one transaction with an
audit. A run whose task has a worker in `running`, `verifying` or `changed_approach`
is left to Crew task recovery (with Crew off at startup it stays `running`). Every
other run ends `needs_review`: with no task, with a `briefed`, `routed` or
worker-less `running` or `verifying` task, which moves to `needs_person` first, or
with a task that already ended. A worker-less `changed_approach` task, and a
`needs_person` or `failed` one, stay as they are; nothing is brought back, no engine
starts and no start is retried. Once the core exists, each held task gives up its
leases and gets one `NeedsPerson` result with the reason, unless it has one. The
lead thread and recorded budget and spend are kept; terminal runs stay unchanged. If
this transaction keeps failing, startup fails rather than run on.

A refused background start removes its run and lead thread
only while no Crew task exists, and does so in one transaction with the refusal
audit, so a crash leaves none of them behind. A start refused for low disk is the
one exception: its run stays as the crew's history, stopped with `reason_code`
`disk_low` and the disk sentence, waiting for nobody, and only its lead thread is
removed, in the same transaction. After task creation, refusal holds the
task for a person and ends the background run `needs_review`, retaining its lead;
the run is returned, not an error. The refusal audit, task hold and run end
share one transaction; a failed unwind transaction is returned to the caller. After the commit each held task gives up its leases and gets one `NeedsPerson` result, best effort and only logged; a task with no run row gets none and the run's `review_reason` carries the reason.

## Thread lifecycle

Settling removes a pin and ends a snooze; it needs no active run and closes the
thread's terminals. Un-settling returns a thread to the top and holds off automatic
settling until new activity. Archiving hides a thread and refuses new runs. Your
message, an approval request and a run ending all wake a snoozed thread; those
wakes share the transaction that caused them. Any wake but your own message or a
manual one leaves `woke_at` until dismissed. Thread activity never changes the
saved order. A running thread or descendant is never settled automatically or
deleted. Lifecycle changes are logged as `CUSTOM thread.updated`.

A run a dead process left mid-work continues on the first lifecycle pass after a restart,
with a continuation message, unless `continue_threads_after_update` is off. Each thread
gets three of those in a row; your own message resets the count. `visited_at` is the last
time you were reading a thread, and a thread with a watch counts as working.

The parent thread is the person's conversation with the Chief of Staff. A channel
post decides between the parent and setup. It never starts a turn. The composer
submits the original text once through the normal parent run, steer or queue path.
Mentions (including `@everyone`), legacy bot targets and task reply IDs cannot start,
resume or steer a specialist. The parent can still delegate a task, including
through its existing task API. Internal handoffs and verification retries enter
the worker queue separately from messages sent by the person.
Workers retain their faces, progress and result events. A worker context link opens
its read-only record, with a link back to the parent for follow-up.

For new project conversations, an enabled Chief in a Ready profile supplies the
engine, model and effort in both Solo and Team mode. The service refuses a stale
provider before creating a worktree. Options belong to the same model only. Chief
selection grants no permissions. Existing threads retain their selections. Scratch
and unconfigured threads use the chosen engine as standalone Chief. Team delegation
still requires a Ready profile. Ordinary standalone conversation works without one.

Issue and pull request conversations use the same Chief selection. Scheduled
tasks, webhook deliveries and review guide generation keep their own engine and
model through a service-only job path. Imported transcripts retain their history.

New side chats are closed to creation. Old `side`, `subagent` and `crew` records
remain readable and refuse direct user messages, steering and queued sends.
Bring back adds a legacy side chat's own messages to the idle parent's next handoff
once and leaves its engine session alone. Ordinary independent forks remain available.

Project folders in the thread sidebar use the same local project-scope catalog as
settings. The client sends its repository, repository-path or separate recipe and
any per-project overrides; the service reads sanitized Git identity, and the browser
performs no Git read. Checkouts of one folder keep their threads under its label.
Project and thread sort remain client preferences, as does the saved open state of
folders. A failed or partial catalog leaves an unobserved checkout in its own folder
instead of hiding it or widening a group, and grouping changes no registration,
trust or project file.

A run that fails on a usage or rate limit leaves a limit on its thread: the engine's
words, when it stopped and the reset if the engine gave one. Any new run, settle or
archive clears it. With a reset in the future, `auto_resume_limited_threads` schedules a
continuation and `snooze_limited_threads` snoozes until then; each can also be chosen on
the thread. Due continuations start from the lifecycle pass, so an overdue one starts on
the first pass after a restart, and a held queue stays held until that run ends.
Automatic continuations are bounded at three per thread, the budget restart recovery
shares: once they are spent, the schedule is dropped, the limit and its reset stay on
the thread, and a `limit.retry_exhausted` note records that the automatic continuation
stopped, so the thread waits for you until your own message or choosing the continuation
on the thread gives the budget back. A continuation that fails on anything but a limit
schedules nothing, so a failed run never retries itself.

## Composer

Above the message box, provider status follows the selected engine's service
report: missing installation, a reported problem, signed-out state, or an update
in progress. Unknown authentication alone produces no signed-out warning. The
banner follows status changes after the existing explicit provider refresh;
this adds no automatic engine polling or authenticated probe.

A queued message becomes a run in one transaction, so it cannot start twice or
vanish. A run ending in anything but success holds the queue until a resume, and
new messages join a held queue; recovery holds it too. `send-now` puts one message
first and stops the running turn, and only that message escapes the hold. Prompts
are capped at 120,000 characters. `/compact` and `/goal` reach Claude bare as its
own commands and Codex as `thread/compact/start` and `thread/goal/set`.

A goal is set with `/goal <text>` and ended with `/goal clear`. `/goal pause` and
`/goal resume` are refused with `422 unsupported` on an engine without
`goal_control`, which today is every engine but Codex, whose status changes go
through `thread/goal/set`. Claude's goal lives in its own session, so only
Codex's status is reported back; the rest show what was last asked for.

A thread's permission mode is `supervised`, `auto_edits`, `auto` or `full_access`,
settable per thread and per turn. Codex maps it natively: `full_access` is
`approvalPolicy: never` with the network on, and the writable root stays the checkout.
Claude stays on `--permission-mode default` and the gate accepts for it, because
`acceptEdits` trusts its cwd, which is the checkout, and `bypassPermissions` skips
`mcp__orbyn_engineering__approve`, so either would defeat the write scope. A rule
still wins, computer and browser actions still ask, and the write scope is checked
first. An agent device request is never answered by policy or the thread's permission
mode, even under Auto or Full Access. The `agent-device` shim routes take only the
per-run MCP token (a distinct header outside the service credential) and read the
switch and the install at use time; a stored grant never answers while either is
off. A grant names one thread and one device and keeps the live platform and name,
so a removed id reused by another device asks again. The Crew lead path is the only
non-person answerer and records `by: lead`; a person's thread answer stores one grant
for that one device; archiving, settling or deleting the thread drops it. Plan mode
refuses file changes, runs Claude in `plan` and Codex with both
the read-only sandbox and native `collaborationMode: plan`. Ordinary Codex turns
explicitly select native `default` mode, including when resuming a plan session.
Mode settings retain the selected model/effort or the effective settings returned
by `thread/start` or `thread/resume`; a missing required model is an error rather
than an invented default. Built-in mode instructions and Orbyn's separate thread
context are both retained. The collaboration mode does not widen permissions.

`response_streaming_mode` (a device choice, never per project) `turn` holds a reply's text until that message ends;
`paragraph` is the default and writes it as it comes, merged over 33 ms. Reasoning and
tools always go out as they happen. Steering answers `delivered` or `queued`: an engine
with no mid-turn input takes it on the next turn, and an engine that refuses one sends it
to the queue with a `steer.failed` note. The person's own `message_id` is used for the
logged message and always echoed in the answer; a queued steer also names its
`queued_message_id` and logs nothing on the timeline. Each transition logs
`CUSTOM steer.state` with the message id and `delivered`, `queued` or `failed`, and a
refusal's `steer.failed` names the message it moved to the queue. A typed decline carries
its words only on engines with `decline_feedback`, which today is Claude; elsewhere the
message queues. The web's Delivered, Queued and Not delivered marks live in the window's memory only (a design limit, decided 29 Nov 2026): after a reload or on another device the message shows plain Sent, and the log and queue still carry the events.

Attachments stay in app data, never in a target, and are removed with their thread.
The limits are 100 per thread, 10 MiB per image, 80 MiB of images and 50 MiB per other
file. A record exists only once its bytes are in place, and a message naming an
attachment that is not ready is refused before anything is admitted. Before its engine
starts, a run logs `CUSTOM user.attachments` with each record's id, name, media type
and size, so a transcript shows what the message carried without asking the engine.
`GET /api/attachments/:id/content` returns those bytes while the record lives. `PUT /api/attachments/:id/source` keeps a Snap Shot's app name, title, app id and accessible text beside an image before it is sent; it answers `404` for an unknown or already sent attachment, `422 unsupported_type` for a non-image and `413 source_too_large` past a character limit.

A photo can be converted before it is stored: `POST /api/threads/:id/attachments/convert?name=`
takes the photo as its body and answers `ConvertedPhoto`, the stored attachment the run
sends instead. A PNG, JPEG or WebP over 10 MiB is written smaller until it fits, and one
within the limit is written again at its own size, so the stored bytes never carry the
original's EXIF location. The input is capped at 50 MiB, refused from the declared length
before the body is read, and at 100 megapixels with a 512 MiB decoder allocation, checked
from the header before a decoder allocates. WebP is decoded by the pure-Rust `image-webp`
crate; a HEIC or HEIF is refused as `415 unsupported_type` until a decoder this build can
carry is chosen, and the route reads no path from the request.
At most two photo conversions decode and encode at once across the service; others wait.

The composer edits a fenced code block as plain text: Tab and Shift+Tab move the
selected block's lines by two spaces, Enter from the block's empty last line closes
the fence and puts the caret past it, any other Enter adds a line and only Mod+Enter
sends, and a picker on the opening line names or clears the language. Tab outside a
block keeps the list and focus rules.

Context can sit above the draft as a chip: a cited reply, a terminal selection, a
review comment on a diff line or range, a picked page element, the open file at
its revealed line, a thread picked from the @ menu, or a pull request picked from
the # menu. A chip is not engine protocol; when the message is sent, each chip
becomes a readable block at the top of the prompt and the typed draft follows. A
picked thread's block is the thread link itself,
`Thread: [title](orbyn://thread/<id>)`, which the timeline renders as a thread and
the agent reads on demand; a picked pull request's block is its link with the
number and title, `Pull request: [#77 title](<url>)`.
A terminal selection inside one command's output also carries that command line and
exit code when the shell marks its commands with OSC 133 or 633 shell-integration
sequences. Orbyn installs no shell integration, so a shell that emits no marks gives
the selection alone.
Copying one chip, or all of them, writes Orbyn's JSON inside an HTML form plus
plain prompt blocks, so a paste into a composer restores the chips and refetches a
file whose text was not carried. Ordinary text, broken JSON and half-known chips never become chips.

File source annotations use review chips with a captured line range, source excerpt
and comment. The chip opens its captured details for editing or removal; neither
action changes the file. A successful send, queue or steer consumes only chips whose
values still match the submitted snapshot, so editing a chip with the same ID while
the request is in flight preserves that edit. New chips and newer draft text stay.
Review comments, like terminal context, cannot be consumed by local commands,
compact/goal commands, side chats or approval replies that do not carry context.

A terminal selection also records the one-based buffer rows it covered, so its
chip and prompt block name those lines instead of the whole terminal. Chips count
as part of the message, not as text beside it: the 120,000-character limit covers
the complete prompt, a selection that would push it over is refused rather than
added, and while a terminal chip is attached the composer refuses every local
command, `/compact`, `/goal`, side chats and approval replies, keeping both the
draft and the chip instead of consuming either. Captured output is plain text and
is never reread from a running terminal.

After a Claude thread has sat idle past its prompt-cache window, returning to it
offers one compact action before the next turn. The window is the lifetime Claude's
last usage report says its cache write used: an hour when `cache_creation` counts
one-hour tokens, otherwise Anthropic's documented five minutes. It is not offered
while a run is active, and no other engine has that cache, so none is offered it.

## Models

`GET /api/engines/:id/models` comes from the engine itself. Claude answers the
`initialize` control request of a print-mode process that never gets a prompt, which
works logged out and spends no usage. That process runs in an empty temp folder with
`--strict-mcp-config`, an empty `--mcp-config`, `disableAllHooks` through `--settings`
and `--no-session-persistence`. The flags matter as much as the folder: on 2.1.150 a
user-level `SessionStart` hook and MCP server both fired from an empty folder without
them, and neither did with them. The reply's account block is never stored, logged or
returned. Commands and agents from it feed the `/` list, and output styles are listed
but not set. If the CLI cannot say, its documented aliases stand in with `fallback`
set and `error` saying why, and a stand-in list refuses nothing.

Codex reads `model/list`, every page, hidden models left out, on a short-lived
app-server, then `config/read` with no folder for a configured `service_tier`, which
becomes the default wherever a model offers it (config's `fast` is a catalog's
`priority`). An ACP agent's models, modes and config options come from a session opened
in a temp folder with no prompt sent. Some list what a model offers only once it is
chosen, so a probe chooses up to 24 in turn, within 15 seconds, and keeps what differs from
the session's own options. It then deletes that session where the agent offers
`session/delete`, or closes it with `session/close`, so it never shows among real work.

Claude's list is kept until its CLI version or login changes, which is compared at most
once a minute. Other lists are kept five minutes, a stand-in 30 seconds, and `?refresh=
true` always asks. The route answers from the last list at once and checks in the background
([Instant reads](#instant-reads)). A failure, a stand-in or an answer with no models never replaces a good list: the last
one stays, with `error` saying why, and a read of Claude stops at 4 MiB. With no list
yet, a failure is reported with the list empty rather than as an error.

The provider card offers Refresh models even when discovery returned no models.
It asks with `refresh=true`, keeps the available list while loading or after a
transport failure, and shows a retryable discovery error. A later refresh owns
its result: an older response or failure cannot overwrite it. These caches stay
in process memory; this does not add a hosted manifest or a cache across restarts.

A selection is a model, an effort and `options` by `ModelOption` id: `service_tier`
(`default` is Standard), `fast_mode` (`on`, `off`), `mode` and `config:<id>` for ACP.
It belongs to the thread, is set by `PATCH`, by a turn, or by a queued message when that
message starts, and an empty string goes back to the engine's default. A steer leaves
the running turn alone and applies from the next. A fork keeps the selection. An engine
switch takes what was asked for, then what was last chosen on that engine, and never
keeps the old engine's values. The last selection used on an engine is remembered and
reported as `remembered`. A new thread takes the request's model, then the project's
`default_model` (when `default_engine` is empty or matches), then the remembered one.
Effort and options carry only along with their model: the request's own, then the
project's `default_effort` and `default_model_options` when the thread's model is that
default model, then the remembered ones for the same model. `default_model_options`
holds option ids with one string value each and never `effort`, which has its own key.
The device's `default_permission_mode` also applies there; it is not set per project.

The new-thread draft resolves that physical project's effective model preferences
before sending an implicit selection. A model picked in the draft wins over a
late defaults response. A disabled or missing configured provider requires an
explicit replacement; it never silently selects another provider. Draft effort
and options remain attached to their project and model; when the draft's model is
the project's default model, its default effort wins over the remembered one, and
the service fills the default options. Settings opens over the
still-mounted draft, so every successful preference save bumps a session-only
revision that makes the draft read its defaults again; an explicit draft choice
stays.

Admission refuses a value the model does not offer with `422 unsupported_option`, and
stores nothing. A model the engine did not list may be custom, so only engine-wide
options are checked for it. `PATCH` does not check, because a model and its effort
change in two steps. A run's start checks again, which is what catches a queued message
that outlived a model; that run fails with the same message.

`fallback_model` covers a model that went away. It may be set per project, and a turn
reads it in its thread's project. When the engine's own list, not a stand-in,
no longer has the thread's model, the model is not a custom one and the list has the
fallback, that turn runs on it with no effort or options and logs `engine.warning`. The
thread keeps its choice, so the model is used again when it returns.

`effort` reaches Claude as `--effort`; native levels the model reports, including
`ultracode` (xhigh plus the ultracode toggle on current builds), are sent as reported and
never silently downgraded. Prompt-only modifiers such as `ultrathink` are prompt text:
they are not offered as effort settings, are never injected into a prompt from a saved
setting, and a legacy saved value is refused rather than remapped or turned into prompt
text. An ACP config option is applied once acknowledged in the order mode, model, options
before the prompt; only values the session advertises are sent, and an unadvertised
value fails the turn rather than being mapped to another level. Fast mode reaches Claude
as `fastMode` through `--settings`, the settings key its schema names, only on a model
reporting `supportsFastMode`. A logged-out 2.1.150 lists it for `default` once the child
environment is clean, but no live turn has run with it.
Codex keeps a turn's values for later turns, so every `turn/start` states model, effort
and tier, filled from the catalog when unset, and Standard is a `null` tier. A model's
default effort is the `defaultReasoningEffort` that `model/list` reports for it; Orbyn
never overrides a model's default. A new model
on a Codex thread goes through `thread/resume` and `turn/start`, keeping the same
thread. Each run logs what it went out with as `CUSTOM engine.selection`. A real
0.166.0 turn through `orbynd` wrote the chosen model and effort and a null tier to its
session record.

If Codex rejects `thread/resume` because the saved thread already has an active
writer, Orbyn retries that same resume after 250 ms, 500 ms and 1 s. This happens
before turn submission. If the writer remains active, Orbyn keeps the session and
reports `Codex session busy: ` before asking the user to wait and retry. Within
one Orbyn process, runs resuming the same saved session serialize through
the previous run's bounded shutdown wait. Different sessions proceed independently.
Cancelling a waiting run never starts its turn. External clients still own their
sessions independently, and Orbyn never takes their writer lease.

## Provider controls and readiness

A capability matrix declares, per engine, its reasoning control shape (`none`, `toggle`,
`enumeration`, `named_variant` or `numeric_budget`), its service tier as a separate
control, readback support, billing mode and the capabilities it lacks. A row names a
tested runtime version only from the signed tested manifest or a version recorded as run
on a real install; an engine without that evidence is unverified, and an unknown adapter
claims no controls. The matrix is generated from the live registry and the known engine
catalog and served at `GET /api/engines/capabilities`; one shared readiness record is
served at `GET /api/engines/{id}/readiness`, with `?refresh=true` asking for a fresh probe.

One readiness record is shared by Crew setup and every chat picker for an executable,
profile, account and host. It orders five stages: runtime installed, runtime reachable,
authenticated, model available and session startable. The first stage that is not ready is
the first failing step, with the recovery actions that apply there. Locate executable is
offered only for external runtimes; a bundled runtime offers Repair. Repair for a bundled
runtime is the app's own update or reinstall path: the signed Orbyn package carries the
runtime and replaces it, so Repair never runs an engine installer, looks on PATH or opens
a vendor page. The failing stage's detail keeps the backend's plain-language repair text
(missing, damaged or incompatible runtime). Session startable
stays Unknown until a real session probe ran: installation, a saved provider name or a
model list never claims it. Readiness reads the existing status and model list and sends
no prompt, so discovery spends no paid model traffic. A ledger keeps one probe in flight
per engine and discards an answer for an older account generation.

A Crew selection is stored as a versioned record (version 2) of opaque provider, model and
effort ids with the identity fields its controls are keyed by: runtime version, host,
profile, connection, backend, model and configuration generation. A legacy six-label
effort migrates only when the exact provider and model advertise exactly one matching
value; an unmatched or ambiguous label keeps its original and stores no effort, so the
person replaces it before a run instead of it being silently remapped. Default means no
explicit effort; Off and Minimal are never invented from a legacy label. The per-bot selection
route `GET /api/crew/projects/{project_id}/bots/{bot_id}/selection` (`Local`) returns the stored
record (or null while only legacy fields exist) and the resolved provider, model, effort, options,
`ambiguous` and `legacy_original`; `PUT` (`Person`, local only) requires version 2, a non-empty
provider and, when the engine's own model list is authoritative, a model, effort and options it
offers — refusals are `422 unsupported_option` naming the offered values — then mirrors the
legacy provider/model/effort beside the record (Off, Minimal and named variants mirror as
`Default`, and a record whose effort is not one of the six legacy labels treats that `Default`
as its placeholder while a legacy edit to any label still wins); `DELETE` clears only the record
so the legacy fields resolve again. A stored effort the model no longer offers is kept visible and
blocks a send instead of being dropped. The same three routes exist for the global default roster
at `/api/crew/settings/default-roster/bots/{bot_id}/selection` (the legacy mirror lives in
`default_roster`). All of them require Crew Preview and answer `404` for an unknown project or bot.

After a busy resume, only an explicit choice retries the failed run. The
local recovery route checks the latest failed run, saved session and event
sequence again at admission. It uses that run's stored prompt, attachments
and Crew flag, bypassing message routing. Retrying keeps the saved session.
Continuing fresh uses the same Orbyn thread with a bounded history handoff
that omits the rejected pending message and any trailing repeated copies of it.
The original Codex session is left alone. Cancel dismisses the offer without starting a run.

### Config ownership

Orbyn edits a supported harness profile's own file only where it can do so safely: Codex's
`$CODEX_HOME/config.toml` (or `~/.codex/config.toml`, TOML, with comments preserved through
`toml_edit`) and Claude Code's `$CLAUDE_CONFIG_DIR/settings.json` (or
`~/.claude/settings.json`, strict JSON). Orbyn manages only `model` and
`model_reasoning_effort` for Codex and `model` for Claude. Every other key, table and
comment is preserved and never returned by a read, so a secret in the profile cannot leak
through a view or a preview. `GET /api/engines/{id}/config` reports each managed value's
effective source (managed policy, Orbyn-only default, active named profile, base profile or
provider default), the shadowed layers as overrides, how many other fields are preserved,
the file's content hash as `generation`, and `applies: restart`. An active Codex
`profile = "name"` overrides base values from `[profiles.<name>]`: an edit goes to the layer
that currently takes effect, and removal or reset clears both the base and the active
profile's value. Claude's managed policy settings file, when present at its documented
platform path, locks the values it sets; an unreadable policy makes locks unknown and
edits are refused rather than guessed at.

Preview (`POST /api/engines/{id}/config/preview`, Local) validates and diffs without
writing. A write (`PUT /api/engines/{id}/config`) must present the `generation` it read.
Orbyn re-reads the file, refuses a changed one with `409 config_conflict` and writes
nothing (the error detail carries the current generation), validates the edit, writes a
private sibling temp file, syncs, renames it over the profile, verifies the written bytes,
and restores the prior version if verification fails. A symbolic-link profile is refused
rather than replaced. Reset (`POST /api/engines/{id}/config/reset`) removes the managed
keys from the profile, returning them to Orbyn-only or provider defaults while keeping
other fields and comments. Orbyn-only defaults live in Orbyn's own preferences
(`provider_account_defaults`) and are never written into the deliberately edited profile
file; the config view shows both layers. Unsupported providers are reported as not
editable: an external provider with its own native configuration reports `reopen_native`
with a hint so the UI offers to reopen it, and DeepSeek reports `reopen_native: false`
because its profile is Orbyn-owned by the bundled runtime. Writes and reset are Person,
local-only routes; reads and preview are Local.

### Connections and credential binding

A provider's named connections are its `provider_instances` records; the provider's
built-in account is the engine itself. Multiple accounts per provider, rename, disable and
remove stay on the existing instance preferences and secret routes. On top of those, three
routes make the endpoint binding explicit. `GET /api/settings/provider-instances/{id}/binding`
is a Local read of the saved binding and
credential aliases (env key names and `ANTHROPIC_AUTH_TOKEN` for a Claude router token;
never values). `POST /api/settings/provider-instances/{id}/test` is a Local probe: one
empty GET checks the connection's endpoint with no credential, then the shared readiness
probe checks the runtime, sign-in and model list; it sends no prompt and no credential, so
it spends no paid model traffic. `PUT /api/settings/provider-instances/{id}/endpoint`
(Person, local-only) changes the endpoint
(`base_url` for Claude, `server_url` otherwise; empty returns to the provider default) and
`POST /api/settings/provider-instances/{id}/rebind` (Person, local-only) binds the saved
credentials to the current endpoint. An endpoint change, or another credential save, with
saved credentials is refused with `409 endpoint_binding_required` unless every saved
credential alias is named explicitly; an unknown alias is `404 credential_not_found` and
an invalid endpoint is `422 invalid_endpoint`.

The binding (`endpoint`, `host`, `credential_aliases`, `bound_at`) is persisted in the OS
keychain under its own service (`app.orbyn.engineering.connection-binding`, `.dev` in an
unsigned build), beside the credentials. It is enforced where a credential is released to a
spawn: the Claude router token (`ANTHROPIC_AUTH_TOKEN`) on both the plain and SDK-host paths,
and per-instance keychain secret environment variables. A credential is released only while
the stored binding matches the connection's current endpoint and names that credential. A
credential saved before bindings existed has no binding: it is released at the provider's
default endpoint only, and withheld at a custom endpoint until the person explicitly rebinds
it. Moving `base_url` or `server_url` with a direct preferences write therefore cannot move a
saved key to the new endpoint; the old binding stays and the credential is withheld until a
rebind. Removing the last saved credential clears the binding; saving a credential binds all
saved aliases to the current endpoint. A named connection's non-secret `environment` and
bound keychain secret variables are passed to its engine process, for ACP connections and for
native Claude and Codex: the Claude CLI launch environment and SDK `sdk.env` (for example
`ANTHROPIC_API_KEY` and any other saved key) and the Codex CLI spawn environment (for example
`OPENAI_API_KEY`) receive them, added after the account's own settings. Only the selected
connection's driver receives them; a stale or missing binding withholds them at a custom
endpoint. Instance keychain secrets stay write-only and are never logged or returned, and the
base Claude or Codex engine receives no instance secrets.

The declared endpoint always wins: endpoint-setting variables (`ANTHROPIC_BASE_URL`,
`ANTHROPIC_API_URL`, `OPENAI_BASE_URL`, `OPENAI_API_BASE`, `OPENCODE_SERVER_URL`) are refused
in plain connection `environment` when a connection is saved, and any legacy occurrence is
stripped before a spawn, so an environment override cannot redirect a bound secret to another
endpoint. Codex connections that declare `server_url` receive it as `OPENAI_BASE_URL`; Claude
keeps its `base_url`. Confined runs (Crew workers) keep a connection's plain environment but
withhold every bound keychain secret, on the native CLI/SDK paths and on the Rust ACP path, by
the same rule that withholds the router token. One-shot and short-session spawns (titles,
commit messages, model and limit reads) carry the selected connection's environment and bound
secrets too; account-login and `login status` probes stay process-level and do not.

`server_url` is stored and bound as the declared endpoint of non-Claude connections. An
OpenCode connection whose `server_url` is set runs through the engine host's native OpenCode
family, which attaches each run to that server through `serverUrl` in the run's `open`
options. A bound `OPENCODE_SERVER_PASSWORD` (or `OPENCODE_PASSWORD`) reaches the host as
`serverPassword`; no other instance environment is forwarded to an external server, and no
password is sent without a declared URL. The base OpenCode engine and unbound connections keep
the ACP path (`opencode acp`, which starts its own private server) and send no `serverUrl`.
When the engine host is not active, a server-url OpenCode connection fails with a plain message
instead of silently using the local server. A server-url connection cannot run as a confined
Crew worker: admission refuses it with a plain explanation rather than failing inside the
host, and the host itself refuses that combination too. A stored `server_url` is re-validated
before a run (http/https only, no embedded credentials); a stored value that fails is reported
without echoing it and never reaches the host. That native path exists only for declared
server URLs: ACP-routed OpenCode (the base engine and unbound connections) still has no native
variant execution. For other providers `server_url` remains a declared binding endpoint only.
An endpoint written only inside environment variables is not detected as an endpoint change,
and is rejected or stripped as above.

### Behavior, account defaults and project role defaults

`GET /api/engines/{id}/behavior` (Local; optional `account`, `project_id` and `role`) reads a
connection's behavior: its saved Orbyn-only default selection, the controls the engine
offers, and for each control the `requested` (saved default), `sent` (what the last actual
turn received) and `confirmed` (readback or `unconfirmed`) values. `sent` and `confirmed`
come from the last `engine.selection` event on a thread for that connection and are absent
until a turn has run; a stand-in or failed model list is never treated as authoritative, so
it neither hides controls nor declares a saved choice unavailable. `POST
/api/engines/{id}/behavior/resolve` (Local) previews the selection chain without saving:
turn override, pinned assignment, project role default, account default, then the harness
default. Each explicit layer supplies its own model, effort and options; a higher layer
replaces all three, so a model switch never inherits an effort or option from another model
and an explicit `off` stays distinct from the absent `default`. A saved value the engine's
own list no longer offers is preserved in `selection` and reported in `saved_unavailable`
with `replacement_required: true`, instead of silently falling back to the harness default.

`PUT /api/engines/{id}/behavior` (Person, local-only) saves the Orbyn-only account default
for the built-in account or a named `account`; `DELETE` clears it. The write validates the
model, effort and options against the engine's own list when it is authoritative, drops the
old effort and options when the model changed and new ones were not stated, and requires
`expected_generation` when the caller read one; a stale generation is `409
model_generation_stale` and writes nothing. Account defaults live in Orbyn's preferences
(`provider_account_defaults`, service-owned). A new thread's model, effort and options use
the same order after the request and project default: the account default applies only
while its own model is the chosen one and the project did not set effort or options. Project
role defaults live in `provider_role_defaults` (project preference, service-owned): `GET
/api/projects/{project_id}/behavior/role-defaults` is Local and `PUT`/`DELETE` of
`/api/projects/{project_id}/behavior/role-defaults/{role}` are Person, local-only; role slugs
are bounded lowercase and a record is validated against its provider's list. Behavior writes
never edit a provider's own profile files.

### Executable location and override

`GET /api/engines/{id}/executable` (Local) reports the executable resolved for a base engine
or a named connection: the runtime source, path and version the probe saw, its `validation`
(`ok`, `missing`, `not_executable` or `incompatible`), a plain `explanation` when there is a
problem, and the saved `override_path` when one applies. `PUT /api/engines/{id}/executable`
(Person, local-only) saves an absolute path and answers with the resolved view; `DELETE`
clears it. The override lives in Orbyn's preferences (`provider_executable_overrides`,
service-owned), keyed by base engine or connection id, and a connection inherits its base
engine's override until it saves its own; clearing a connection override falls back to the
base, and clearing the base clears both. A relative or empty path is `422 invalid_executable`;
a changed `expected_current` is `409 executable_conflict`. A missing or non-executable file
is saved and reported with its validation and explanation, and the provider list's `problem`
names the chosen path, so a broken override explains itself instead of being ignored. DeepSeek
runs Orbyn's bundled runtime and is refused with `409 bundled_runtime`; an old instance
`program` field for DeepSeek continues to be ignored. The override applies to the engine
probe, model listing, readiness and runs: Claude and Codex native drivers, known ACP engines,
custom engines and named connections all resolve the chosen program (a connection's own
override wins over its instance `program`, then its base engine's override, then the product
default). An unknown engine id is `404 not_found`.

## Timeline rendering

Tool outcomes are distinct from execution exit codes. Drivers publish the existing
`CUSTOM` event `tool.outcome` with `{toolCallId, outcome: "success" | "failure"}`
only when the engine reports a supported outcome: Claude's `tool_result.is_error`,
ACP's terminal tool status or reported exit code, or Codex's explicit completed/failed status or exit
code. Command exit codes still use `tool.finished`; an actual nonzero code remains
a failure. No new exit code is synthesized. Older logs and unsupported outcomes
stay unknown. Group and finished-turn summaries count only reported successful
actions, list failures separately, and use neutral wording for missing results.
A call the run ends before the engine answered is closed with no result and no
`tool.outcome`, in every driver, so it is never reported as a failure the engine
did not send: its row takes the no-result wording, or the interrupted one, from
the run's own outcome.

A single call's row says what the engine reported in the place where a succeeded call
shows its duration: `Failed · exit code N` (the code only when the engine sent a
nonzero one), `No result reported · ended without one`, or `Outcome unknown · run
interrupted` (only when the run stopped the call before it answered; `Outcome
unknown` alone for an answered older log or a lost state). The red cross marks a
failure; the muted minus marks a call with no result or an unknown outcome. A
finished turn's count line counts every call it ran, then lists only the outcomes
present: `N tool calls · S succeeded · F failed · P no result reported · U outcome
unknown`; a call still running is counted in the total but not as missing, and a fold
reads running from its own run span, not from whether another run is live. The line
draws under the turn's trail even with one group; Expand all and Collapse all join it
once the turn has four or more groups.

Consecutive tool calls and reasoning form one work group with no size cap; a
message, approval, notice, plan, activity row or a different turn closes it, and a
failed call stays inside it. The live view retains whole recent groups within
thirty activities, preserving group keys and expanded state as calls arrive, and
always keeps the newest group whole even when it alone passes thirty. Older
groups are deferred in place, separated by messages and approvals; opening their
fold reveals them. Finished turns retain their searchable mounted content.

The surface add menu opens existing Browser, Files, Diff, linked pull requests and
side-chat surfaces. Terminal opens the existing drawer. Individual Pull request
