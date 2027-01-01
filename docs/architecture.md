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
| Streaming voice | `crates/orbyn-voice` | Full-duplex and offline voice pipeline: `cpal` + macOS `AVAudioEngine` `VoiceProcessingIO` hardware-AEC capture, `cpal` 24 kHz mono PCM ring-buffer output sink with instant barge-in flush (`playback.rs`), calibrated `AdaptiveSpeechVad` (energy + ZCR + 300–3400 Hz speech band + 8-band Goertzel spectral flatness, configurable `400–900 ms` turn-end silence), single-shot & continuous session state machine, SHA-256 model manifest resolution, `sherpa-onnx` C-API + macOS `SFSpeechRecognizer` live ASR adapters, in-process macOS `AVSpeechSynthesizer` + `AVSpeechSynthesizerDelegate` exact completion TTS (`tts.rs` / `tts_macos.m`), and protected-app-aware `VoiceTranscriptRouter` |
| Native computer control | `crates/orbyn-computer` | Native macOS and Windows screenshot, Accessibility/UI Automation inspection, and input execution primitives |
| Model harness | `crates/orbyn-harness` | Pure, acyclic first-party model turn loop and frozen `HarnessEvent` stream behind `EngineDriver` |
| Core | `crates/orbyn-core` | Run lifecycle, policy, audit, skills, engines, git, crew, plugins hub and computer gateway, in the capability groups its [README](../crates/orbyn-core/README.md#groups) lists; re-exports `store`, `host`, `util` |
| Service | `crates/orbynd` | HTTP/SSE/WebSocket transport, static UI, access control, CLI entry point |
| Workspace | `crates/orbyn-core` `project::workspace`, `project::projects` | Library checkout, target boundaries, library updates, project intake |
| UI | `web` | Task flows only; it holds no authority and no lifecycle rules |
| Desktop shell | `desktop/src-tauri` (and opt-in `desktop/src-gpui`) | Spawns `orbynd`, loads stable bundled UI assets, tray, app updates and what only the OS can do |

Dependency direction: `orbynd -> orbyn-core -> {orbyn-store, orbyn-host, orbyn-util, orbyn-code-sandbox, orbyn-voice, orbyn-computer, orbyn-harness, orbyn-contracts}`,
`{orbyn-store, orbyn-host} -> {orbyn-util, orbyn-contracts}`, and `orbyn-util -> orbyn-contracts`. The UI depends
only on generated types and the HTTP API. Nothing in `web` may import Tauri APIs.

At the official DeepSeek root, Messages uses `/anthropic/v1/messages` and
Responses uses `/responses`. Both discover models at `/models`. Explicit paths
and full routes keep their existing handling.
The Orbyn Harness catalog and native driver enable direct DeepSeek controls only for https://api.deepseek.com.
Provider default omits thinking and effort overrides. Off disables thinking,
On leaves effort to the provider, and Low, High and Max set the Chat
`reasoning_effort` or Messages `output_config.effort` field. A Chat tool
continuation reuses reasoning only for the same route, model and run.

Harness usage totals sum all provider requests in a turn for accounting.
The composer, Usage sessions, Crew and context recovery use only the
final request's reported occupancy in
`raw.context_used_tokens`. Missing occupancy or model capacity hides the
percentage, including after a model change or a continuation without usage.
When a thread switches Harness models, the selection transaction clears
the stored reading and appends a null usage event. Live views and replay
therefore forget the previous window while run billing remains intact.
Execution profiles and engine switches into or out of Harness use the same
reset. Explicit effort defaults on the incoming selection stay intact.
A later reset marker retires an in-flight run's context updates in the same
transaction as its usage write. The request ledger and run totals still update.

Direct Harness connections keep managed API keys in the active service data
folder at `harness/auth.json`. This versioned file contains plaintext. Programs
running as the same user and system backups can read it. Core requires an
owner-only directory and file (0700 and 0600 on Unix, a private Windows ACL),
serializes updates under a separate lock and replaces the file atomically.
Only `harness:{profile_id}/API_KEY` uses this store. External references,
vendor sign-ins, engine credentials and other keychain users stay separate.

Core checks the destination, authentication scheme and saved revision before
releasing a key. Clients receive status only. `GET /api/harness/profiles`
returns `local_credential_store: true` even for an empty profile list. This
identifies the storage method. Each profile reports key availability
separately. Keep the file out of Orbyn
exports, sync, diagnostics and agent context. Ordinary saves and reads never
consult the legacy keychain slot. A local person can enter a new key or
explicitly import an eligible old key. Import leaves the original in place.
Removing that copy requires a working local key and a separate request. Both legacy actions use
`PUT /api/harness/profiles/{id}/secret` with the current `expected_revision`
and an `action` of `import_legacy` or `remove_legacy`. A normal save sends
`api_key`. Key replacements and profile edits also send `expected_revision`
to reject stale changes. Delete and revoke actions pass the revision shown
at confirmation as the `expected_revision` query parameter. Older clients can
omit it. Revoking a managed local key advances the revision, so an earlier
editor cannot silently restore the key. A `local_credential_sync`
error leaves the prior profile active. A `local_credential_cleanup` error
means the profile change committed but an old key may remain on disk.

Harness connections store model declarations and preferences under each exact enabled ID.
On the same route, omitting the map preserves settings and an empty map clears all.
A nonempty map replaces only named entries. Send an empty entry for one ID
to clear that model’s settings while retaining sibling limits. Removing an ID
drops its settings. Profile context is inherited unless set or explicitly cleared.
Declarations cannot authorize tools. A probe publishes only against the route and
capability revision it tested. Catalog and admission resolve the same per-model effort
choices and context ceiling. Only the probed model can use verified tools.

The managed native chat transports check each serialized request before dispatch,
including tool continuations and image reserves. Estimated input and reserved output
must fit known limits. Thinking consumes the output allowance once.

An explicit connection test can name an enabled model. Omitting the ID tests the
primary model. Settings includes the revision, credential generation and
capability version shown at confirmation. Core checks that binding on the
snapshot it will probe before any provider contact. Older callers may omit it.
Core records the result by exact ID, preserving the primary profile
summary for legacy clients. Replacing credentials, headers or destination clears
prior proof. A stale or competing probe cannot publish into a newer generation.
Removing a model or changing its tool permissions drops its proof. A failed or
negative tool test withdraws it. An ordinary reachability or text check, renaming
a model and changing its preferred effort preserve earlier tool proof.

Deletion first records the largest retired revision in a separate setting.
New profiles start above that number, so old session bindings stay invalid
after restart and ID reuse. Older clients rewriting just the profile list
preserve the setting, though they cannot enforce it during a downgrade.
The registry and a versioned preference backup share one SQLite transaction.
If a legacy write stripped the generation, Core forgets tool approvals and
recovers only restrictions for enabled models with matching profile, route,
headers, credential reference and revision. A new probe can restore compatible
preferences from fresh declarations. See [rollback precautions](cli.md#protect-harness-settings-before-testing-an-older-build).

Harness turn images are ephemeral ordered bytes. Core owns authorization,
decoding and limits before admission. Turn serialization excludes image bytes,
and a resumed turn must reauthorize its original attachment references.
Each stateless request keeps the prompt and ordered images together in one
user message before tool continuations. Chat and Responses carry inline data
URLs. Messages carries base64 image blocks. Text-only wire shapes stay stable.

Only the official DeepSeek origin supplies implicit image support for
`deepseek-flash`, `deepseek-v4-flash` and `deepseek-v4-flash-vision-exp`.
Other direct DeepSeek models cannot opt in. Gateways must declare image input
for the exact model. Any known input list that omits text or images blocks
multimodal requests. The native Harness checks current-turn paths
against that thread’s stored uploads at execution, including queued turns, and
decodes PNG, JPEG or WebP with limits of four images, 10 MiB each, 20 MiB
combined base64, 8192 pixels per side and 16 megapixels each. It never injects
these paths into generated context or silently resends earlier turns’ images.
The HTTP send and queue routes verify uploaded bytes and current model access
before changing the thread or acknowledging the draft. Execution repeats the
checks because files and permissions may change while a message waits.

A saved Orbyn Harness model pins its provider destination. If it disappears,
the global fallback model cannot replace it, including on queued dispatch.
The person must choose an available model before retrying.

Switching Harness models clears inherited effort at validation and in the
thread write transaction, including queued promotion. Explicit effort takes
precedence over legacy `config:reasoning_effort` and must match the selected
model. A project model override never borrows the global model’s effort.

Managed voice and smart dictation resolve an enabled text model with the
same effort and token limits as chat. A Chief turn honors the thread's
explicit effort. A managed Fast Companion needs tool verification on the
selected model even on first-party hosts. Native Crew child transports
inherit the parent's admitted effort and limits when restricting their tools.


## Hard product rules

1. Engines keep their own login by default: Orbyn runs the unmodified CLI, shows status
   and opens the vendor's own sign-in flow. A Connections entry may also explicitly choose a
   supported API key, cloud profile or compatible endpoint. A saved credential is bound to
   the endpoint and connection it was saved for and is never sent to a changed endpoint
   without explicit binding; the native login path never shows a credential prompt. Under
   Option B, Orbyn supports two opt-in per-instance auth mechanisms while keeping a strict
   zero-leak invariant — **zero secrets ever appear in responses, logs, traces, frames,
   SQLite, or plain `settings.json`**. Direct Harness API keys follow the private
   `harness/auth.json` rule above. The following rules apply to spawned engine instances.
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
   the connection's own host, and is in no SQLite row, frame, log, audit row, answer or error. A fourth optional
   keychain use is the **organization billing admin API key** (`orbyn-core` `agents::usage::billing::org`): stored
   under its own service name (`app.orbyn.engineering.org-billing`, `.dev` in an unsigned build), scoped per
   connection (`org-billing:<provider>:<connection_id>`, for `openai` or `anthropic`) as a JSON envelope bound to
   `base_url` and `connection_id`, written through `PUT /api/usage/billing/org/{provider}` (`Person`, `local_only`),
   removed through `DELETE /api/usage/billing/org/{provider}` (`Person`, `local_only`), checked for presence and
   binding by `GET /api/usage/billing/org` (`list_overview`, never returning the key), and read by
   `GET /api/usage/billing/org/{provider}/reconcile` (`Local`, `redact_errors`) only when its bound `base_url` and
   `connection_id` match the stored metadata, to send as the provider authorization header to OpenAI's or Anthropic's
   organization billing API (or an explicitly validated `https://` or loopback `http://` base URL). Ordinary chat
   never reads or requires it, and it is never stored in SQLite or returned in any route, log, or error. If rotating
   a connection cannot delete the prior `connection_id` entry immediately, that ID is persisted in `pending_delete`
   metadata and retried on subsequent connect or disconnect calls (disconnect clears metadata only after both active
   and pending entries are deleted). If a provider's stored metadata JSON is corrupted, `list_overview` reports
   `"corrupt_metadata"` for that provider without blocking others, and `connect` or `disconnect` can overwrite or
   clear the corrupt record (an old unreadable `connection_id` entry may remain in the keychain).
2. The Codex driver reads `account/read` for status and may call `account/login/*` only for
   an explicit, person-initiated in-app sign-in under Option B. Codex also accepts an
   explicitly chosen OpenAI API key or supported custom provider in Connections; the API
   key form is labelled, never submitted on open, and the key is sent only to its bound
   endpoint. Credentials and session tokens stay in Codex's own store (or the instance's
   `0700` sign-in home) and are never persisted in SQLite, logs, traces, frames, or plain
   `settings.json`.
3. Claude runs only through the person's own installed `claude`, in the single Rust CLI driver
   (`crates/orbyn-core/src/agents/driver/claude`). Claude never uses the engine host, has no Claude Agent SDK path,
   and has no SDK/CLI setting: there is nothing to toggle in Settings, Providers or the composer. The driver runs
   the unmodified `claude` binary in stream-json mode, never collects, reads or stores Claude.ai credentials (the
   engine keeps its own login), and never uses `--bare`, which ignores subscription login. A connection may
   explicitly choose an API key, cloud profile or compatible endpoint (with its own bound
   base URL and router token); that credential is never sent to a changed endpoint without
   explicit binding. Existing `~/.claude/projects/.../*.jsonl` sessions and saved Crew profiles naming Claude SDK
   continue to work: the legacy `claude sdk` provider alias maps to `claude`.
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
   DeepSeek Harness is an external CLI like every other product engine: its install
   guidance comes from the engine catalog and the person's own `dsh` is what runs.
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
- A client can supply an `Idempotency-Key` header on a thread's run or queue POST.
  Each intentional send gets a fresh key of 1–128 ASCII letters, digits, dots,
  underscores or hyphens. Retry a lost response with the same thread, route,
  request and ordered attachment IDs. The admission transaction stores its receipt
  until thread deletion. A replay returns the original acknowledgement even after
  queue promotion or removal. A changed request under that key returns `409`.
  Receipts keep no queue prompt or attachment bytes.
  A keyed request can also supply `X-Orbyn-Expected-Mode` (`solo` or `team`).
  Admission checks the recorded thread mode against this choice, including when
  a queued message starts. A mismatch returns `409` or leaves the message queued.
  With Crew disabled, Solo can proceed without a recorded mode. A recorded Team
  choice still blocks it. The admission transaction records the reviewed mode on
  the active run. Its coordinator context and Crew tools use that mode until the
  run ends, even when the channel changes for the next message.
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
  Stopping an open background task through Core likewise sends the CLI a `stop_task`
  control request through the active native Claude CLI run, without requiring the engine
  host.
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

Hovering or focusing a sidebar thread can start a bounded read of its event log.
Opening the thread takes over that read and cancels its expiry timer. Leaving
the chat releases the listener immediately, including when returning to Inbox.
A failed read retries on open. An unused preview expires after ten seconds.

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
default engine, model and effort when unspecified in both Solo and Team mode, while
explicit user overrides in the draft composer (`engine`, `model`, `effort`,
`options`) are honored (matching active threads). Chief's default effort carries
only when keeping Chief's model. Chief selection grants no permissions. Existing
threads retain their selections. Scratch, unconfigured and stale-profile threads
allow Solo thread creation and conversation with the user's chosen engine, while
Team delegation still requires a Ready profile. A Ready profile without a Chief
entry allows Solo creation only; an explicitly disabled Chief, or a failed or
invalid profile read, stays blocked until the person restores Chief of Staff in
the project setup.

Issue and pull request conversations use the same Chief selection. Scheduled
tasks, webhook deliveries and review guide generation keep their own engine and
model through a service-only job path. Imported transcripts retain their history.

**Side chat.** A person can open Side chat from the thread panel and ask a
question even during a parent run. A side fork starts a supervised `side_chat`
child with up to 16,000 characters from the last 128 nonempty user and
assistant messages in the parent conversation. It has its own
transcript, provider, model and engine session. The family endpoint retains
these children for reopening while the sidebar hides them. Switching
models or sending another side message leaves the parent run alone.

Bringing an answer back appends the chosen text to the parent's draft for
review. It does not submit, queue or steer a turn. The histories stay separate.
Legacy `side`, `subagent` and `crew` records still refuse direct user messages,
steering and queued sends. The legacy Bring back endpoint copies an old side
chat's messages to the idle parent's next handoff once. Ordinary independent
forks remain available.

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

A queue move supplies the ordered IDs the client saw and a destination ID
(or null for the end). The writer checks that order before moving the message.
A stale order returns `409`. The move keeps attachments with their message and
neither stops the active turn nor starts a run.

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
`paragraph` is the default and writes it as it comes, merged over 60 ms. Reasoning and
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

Only unsent attachments can be deleted individually or have their source changed.
Both operations check ownership in the same SQLite transaction as the write.
Run admission claims each input before launch, including promotion from the queue.
A queued message or a pending or accepted Crew direct message also protects its inputs.
Cleanup of an owned attachment answers `404` and keeps its bytes.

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

Orbyn Harness discovery keeps the ordered `discovered_models` IDs for existing
clients. Its additive `model_details` entries describe the same IDs. Missing
limits, modalities and effort choices are unknown. Listing a model grants no
tool access and never enables it automatically.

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

**Model context and tool capability (only where reported).** `ModelInfo` carries
`context_window` (positive tokens) and `supports_tools` (yes/no) only when the provider's
model catalog reports them; absent is unknown and is never guessed or hard-coded. Pi's
`get_available_models` inventory reports `contextWindow` and `input`: its host catalog
forwards them to `context_window` and `input_modalities`, while Pi reports no tools
capability so `supports_tools` stays absent. OpenCode's native host `models` RPC reports
per-model `limit.context`, `capabilities.tools` and `capabilities.input`: those fill
`context_window`, `supports_tools` and `input_modalities` for OpenCode connections that use
the native host, with `provider/id` ids and variant ids as effort values; when that host
cannot answer, the existing ACP list is used and the fields stay absent. Codex `model/list`,
Claude `supportedModels`, Muse, Cursor `/v1/models`, Antigravity/Kiro/ACP lists (efforts
only) and the base OpenCode ACP path do not report these fields, so they stay absent and
Settings shows Unknown / Tools not reported. Runtime usage `contextWindow` figures are not
model-catalog limits and are never copied here.

Favourite updates read and modify the current account map inside one settings transaction so concurrent saves preserve other accounts.

**Per-account favourites.** `EngineModels.favorites` lists the saved favourite model IDs for
the requested engine or connection (base engine or named provider instance), in saved order;
it is always present and `[]` means none. `GET /api/engines/:id/models/favorites` reads the
same list without asking the provider for its models, and `PUT` with `{favorites: [ids]}`
replaces it (Local; an empty list clears that account only). Favourites are a UI convenience
only: they grant nothing, never filter or reorder `models`, change no default and write no
provider file. The durable store is the service-owned `provider_model_favorites` preference
map (connection id -> ordered IDs) in Orbyn's existing preferences; there is no migration and
the older global `favorite_models`, `hidden_models` and `model_order` entries stay separate.
Providers › Models hides models through `hidden_models` and reorders them through
`model_order`, both environment preferences that apply to every catalog read.
IDs are trimmed, deduped in order, capped at 100 per account and 200 characters each with no
control characters. Custom and not-currently-listed (stale) IDs are accepted and kept as
given rather than checked against a live catalog, so a stale favourite is never dropped; a
malformed stored map is reported unreadable rather than guessed at. Hiding and ordering are
the environment `hidden_models` and `model_order` preferences, never this account favourite.

A selection is a model, an effort and `options` by `ModelOption` id: `service_tier`
(`default` is Standard), `fast_mode` (`on`, `off`), `mode` and `config:<id>` for ACP.
An ACP session's effort config option is offered as the canonical `effort` control for
selection and behavior checks: OpenCode's model variant and DeepSeek's `reasoning_effort` both
appear as `effort`, while the driver still sends the agent's own config id on the turn, so one
v2 selection value works without a second option shape.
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
fallback, that turn runs on it with no effort or options and logs `engine.warning`
("X is not available, so this turn runs on Y."). The web projects each `engine.warning`
as a timeline notice (code `engine_warning`) that stays visible after the turn, so the
person sees the fallback; a malformed warning still shows "The engine reported a
warning.". No fallback runs when
`fallback_model` is unset, and the thread keeps its choice so the model is used again
when it returns. This is the accepted ordinary-chat boundary (G13): the fallback is
explicit, recorded and visible, not a silent swap. It does not hold the turn for a
replacement; Crew workers never use `fallback_model`, and Crew/account defaults refuse
an unavailable model before sending.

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
thread. Each accepted driver start records `CUSTOM engine.selection` and
`engine.routing` together on the run. Routing records the attempt (1 or 2 after
session loss), requested and driver model/effort IDs when available, and
`model_unavailable` only for a verified catalog fallback. This describes the
driver input. It cannot establish what the provider received or served.
Older thread-only selections have no attempt attribution. A real
0.166.0 turn through `orbynd` wrote the chosen model and effort and a null tier to its
session record.

New Orbyn Harness starts mark `engine.routing` with `responses_settings: true`.
Ignore evidence without that marker on the matching selection and routing pair.
For completed turns using the Responses protocol, Core adds
`engine.responses_settings` on that run and attempt. It records only the final
request's model and reasoning effort IDs from the HTTP body (`sent`) and explicit
values from `response.completed` (`reported`). Provider readback is a claim by
that endpoint. Missing or unsafe fields stay absent. Usage, engine custom events
and later selections cannot supply them.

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
offered for every external runtime, and a missing program offers its install command and
vendor page; there is no bundled engine runtime to repair. The failing stage's detail keeps
the backend's plain-language text (not found, missing, or incompatible executable). Session startable
stays Unknown until a real session probe ran: installation, a saved provider name or a
model list never claims it. Readiness reads the existing status and model list and sends
no prompt, so discovery spends no paid model traffic. A ledger keeps one probe in flight
per engine and discards an answer for an older account generation.

A Crew selection is stored as a versioned record (version 2) of opaque provider, model and
effort ids with the identity fields its controls are keyed by: runtime version, host,
profile, connection, backend, model and configuration generation. A legacy six-label
effort migrates only when the exact provider and model advertise exactly one matching
value (a default model resolves to the catalog's advertised default model for that match); an
unmatched or ambiguous label keeps its original and stores no effort, so the person replaces it
before a run instead of it being silently remapped. Default means no explicit effort; Off and
Minimal are never invented from a legacy label. The per-bot selection route
`GET /api/crew/projects/{project_id}/bots/{bot_id}/selection` (`Local`) returns the stored
record (or null while only legacy fields exist) and the resolved provider, model, effort, options,
`ambiguous` and `legacy_original`; `PUT` (`Person`, local only) requires version 2 and the
bot's own provider — switching providers is a profile edit, not a selection write — and, when the
engine's own model list is authoritative, a model, effort and options it offers. A default model
may carry effort or options only when that list verifies them against the advertised default
model; without a list, default-model controls are refused. Refusals are `422 unsupported_option`
naming the offered values. The service derives the record's `identity` (model, runtime version
from its own check, zero configuration generation) and owns `legacy_original`; a client-supplied
`legacy_original` is refused. `PUT` mirrors the legacy provider/model/effort beside the record
(Off, Minimal and named variants mirror as `Default`, and a record whose effort is not one of the
six legacy labels treats that `Default` as its placeholder while a legacy edit to any label still
wins); record, mirror and their audit rows are written in one SQLite transaction, and the profile
save is audited only when the mirror changed. `DELETE` clears only the record, is audited, and
lets the legacy fields resolve again; stale records are pruned when a bot leaves a roster, a
profile resets, or the project is removed or deleted (the project.remove audit row carries the
pruned count). A stored effort the model no longer offers is kept visible and blocks a send
instead of being dropped. The same three routes exist for the global default roster at
`/api/crew/settings/default-roster/bots/{bot_id}/selection` (the legacy mirror lives in
`default_roster`; the record and mirror are written in one transaction against the whole-settings
blob). All of them require Crew Preview and answer `404` for an unknown project or bot.

On load, the Crew web setup and Settings screens persist a safe legacy migration as a version 2
record: an authoritative live catalog, the exact provider and model (or the default sentinel),
and a unique offered effort or Default. A fresh proposal's untouched roles, which have no
selection view before the profile is saved, get the same safe migration when the setup saves.
An ambiguous or unmatched label is never auto-written; it stays visible for replacement. Those screens use the live v2 effort ids and `Provider default`
instead of the six legacy labels whenever a selection view or offered v2 effort ids exist; the
legacy picker remains only as a compatibility fallback where neither does. That fallback and the
legacy profile wire/localStorage fields (`CrewBotConfig.effort`, `CrewRoleConfig.effort`) are
accepted compatibility only for: an unavailable/cleared catalog before a view or offered ids exist,
and an engine whose effort option is engine-level non-`effort` (generic ACP; DeepSeek and OpenCode
map it to canonical `effort`). Removing them needs a backend/contract change for non-`effort`
options and a stored-profile migration; fresh proposals and DeepSeek effort are already v2.

A project with no project-scope record for a bot inherits the global default-roster record for
that bot (`crew_selection` subject `global`), so project > global > legacy: a project record
(with its legacy-rollback rule) wins over a global record, a global record applies without
comparing the project copy's legacy fields, and only with neither record do the legacy fields
migrate. The resolved record's model, effort and options (for example a service tier) are what a
run sends: drain forwards them to the engine launch, clears options a previous turn left on a
reused worker, and resolves direct-bot, retry/continue/resume, goal and delegated runs through
the same resolver. A new Chief thread resolves its first-run selection through the same
project > global > legacy precedence and forwards the record's options; an ambiguous record holds
thread creation with a plain reason. An unoffered effort or a stale model holds the run as
`fail_acquiring` (or refuses the new thread) and is never silently swapped. Protocol starts — a scheduled/background crew run and a person-started task — resolve version
2 selection before routing: the first enabled Builder writer, else any enabled writer, in the
project roster, then in the global default roster, supplies the bot whose project record >
global record > legacy fields are resolved against the live catalog. The selected provider is
pinned in the brief (so the router filters it and refuses one unavailable, turned off or signed
out), and the selected model, effort and options are forwarded to the lead thread and the worker
run (a model id that is not a protocol token is reconciled onto the route decision); an
ambiguous or unmatched effort, a stale model, or an unoffered option holds the task for a person
(`needs_person`, no worker starts) instead of substituting the router's model or effort. A
protocol start with no roster writer bot keeps the router for the worker and creates its lead
thread with the new-thread defaults (project default > account default > remembered). Every
other Crew start (`crew_start`, review lanes, fixes, merge-comment fixes, escape checks) still
selects through the Crew protocol router, not through a roster bot record.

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
`model_reasoning_effort` for Codex, plus the structured permission keys `approval_policy`
(`untrusted`, `on-request` or `never`) and `sandbox_mode` (`read-only`, `workspace-write` or
`danger-full-access`), and `model` for Claude. Every other key, table and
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

**Codex admin requirements and isolated homes.** Named Codex connections already run with
their own `CODEX_HOME` shadow home (`<data_dir>/codex-homes/<instance>`); its `config.toml`
is now seeded once from the shared profile and kept private, so an instance's config
ownership edits only that instance's file while the base `codex` engine still edits the
shared `$CODEX_HOME/config.toml`. If an instance's shadow home cannot be materialized, Orbyn
reports the shared file read-only (`shared: true`, `shared_warning`, `read_only: true`,
`read_only_reason`, and `409 config_read_only` on an edit or restore) and never silently
edits the shared profile. Local Codex admin files are read for lock state: the system
`requirements.toml` (`/etc/codex/requirements.toml` on Unix including macOS;
`%ProgramData%\OpenAI\Codex\requirements.toml` on Windows) and legacy `managed_config.toml`
(`/etc/codex/managed_config.toml`; Windows ProgramData). `$CODEX_HOME/requirements.toml` is not
an admin path Codex reads, and cloud-managed Agent Security requirements and macOS MDM
(`com.openai.codex` `requirements_toml_base64`) are not read by this service. A local admin
file that directly sets `model` or `model_reasoning_effort` is refused conservatively as a
lock (`editable: false`, `locked_value`, `locked_by: "Codex admin requirements"`, `409
config_locked`); documented `[models.new_thread]` model/effort values and legacy
`managed_config.toml` values are managed defaults, not locks, because explicit profile
values override them, and are surfaced as notes. A readable local admin file also owns MCP
and permission policy: `approval_policy` and `sandbox_mode` stay read-only with the same lock
shape (`locked_value` is a direct admin value when set, else `Managed by admin policy`;
`409 config_locked` names `Codex admin requirements`), MCP edits lock the same way naming
`mcp_servers`, and a structured admin permission value makes locks unknown rather than
guessed. `model_provider`/`model_catalog_json`
admin constraints are noted, not treated as locks on Orbyn's keys. An admin file present
but unreadable or invalid sets `locks_unknown: true`, `read_only: true` with
`read_only_reason`, disables every managed key and refuses edits and restores with `409
config_locks_unknown` (and `409 config_read_only` when the shared fallback is read-only).
`ProviderConfigView` carries `shared`, `shared_warning`, `read_only` and `read_only_reason`;
base Codex reports `shared: true` with a warning that edits affect other Codex connections,
while an isolated instance reports `shared: false` and a note that edits do not affect the
shared config or other connections. Reading an instance view may initialize its shadow home
(copying the shared profile once; the shared file is not modified).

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
with a hint so the UI offers to reopen it. Writes and reset are Person,
local-only routes; reads and preview are Local.

### Restoring the previous profile version

A successful write or reset keeps the version it replaced as one bounded snapshot for that
profile path, under Orbyn's private data folder (`<data_dir>/provider-profiles/
<engine>-<path hash>/previous.json`; 0700 folder, 0600 file). The snapshot holds the prior
profile text plus its SHA-256, the generation before and after the write, and when it was
replaced; it is written atomically after the new profile is verified, and a profile Orbyn
created for the first time has none. A failed or unchanged write keeps the previous snapshot
as it was. Reads and previews expose metadata only (`previous: {generation, written_at,
sha256}` in `ProviderConfigView`), never the prior bytes; an expired snapshot (7 days), one
for a different file generation, or an unreadable one is removed and not offered.

`POST /api/engines/{id}/config/restore` (Person, enforced, local-only) restores the kept
version. The body is `{expected_generation}`: the file is re-read and a changed generation
is `409 config_conflict` with nothing written; a missing or expired snapshot is `404
no_previous_version`; a corrupt, tampered, over-sized or foreign snapshot is `422
previous_unreadable` and is removed. The restored text is parsed and checked against the
current locks (Claude managed policy or Codex admin requirements) — a locked key restored to
a different value is `409 config_locked`, an unreadable policy is `409 config_locks_unknown`,
and a read-only shared fallback is `409 config_read_only` — then written with the same atomic
write/verify/rollback and symlink/limit refusals as an edit. On success the snapshot is
consumed and the answer is a `ProviderConfigApplyResult` with `changes`, `prior_generation`
and the restored generation (a content hash, so it changes back with the content). The
snapshot lives only on this computer and never crosses devices.

**Codex permission editing.** `approval_policy` and `sandbox_mode` are ordinary closed
managed keys in the same view, preview, write, reset and restore flow: unknown keys/values
are `400 invalid_input` with the allowed list, an empty value is rejected (send `null` to
remove), duplicate keys are rejected, a valid edit writes to the active profile when it sets
the key else the base, and a removal clears both layers. Reset removes every editable managed
key — model, effort, approval policy and sandbox mode — while MCP servers, every other key,
table and comment stay untouched; reset never removes a structured permission value. A
structured (for example granular) existing permission value reads as `locked_by: "Codex
config.toml"`, `locked_value: "Structured value"`, keeps unrelated keys editable, and an
edit to it is `409 config_structured_value` with the provider-configuration pointer; other
keys remain editable. MCP server editing follows below; the read-only `mcp` names/count/transport view stays in
Behavior and Config ownership never returns MCP values.

MCP edits that retain HTTP headers or bearer token settings must preserve the URL origin. A preview that includes write-only inputs expires when its in-memory edits change or the editor unmounts.

**Codex MCP server editing.** `ProviderConfigView.mcp` lists Codex MCP server names, count and
transport kind only (`stdio`, `http` or `unknown` for an unsupported shape), with `editable`,
`locked_by` and `structured`; Claude and unsupported providers omit it. The same preview and
write routes take optional `mcp_edits` operations (`add`, `update` with optional `rename_to`,
`remove`) that may be combined with scalar `edits` in one generation-checked, atomic,
comment-preserving write; previews and results report `mcp_changes` as names, transports,
action and a `connection_changed` boolean only. `command`, `args` and `url` are write-only —
they are never returned by a view, preview, result, error or log; `env`, headers and every
other server field are preserved untouched and cannot be edited. Bounds: 64 servers, names
1–120 printable characters and unique, `command` 1–1024 printable characters, at most 32 args
of at most 512 printable characters, URLs 1–2048 characters starting `http://` or `https://`;
`stdio` requires a command and forbids a URL; `http` requires a URL and forbids command/args;
adding an existing name, a duplicate operation, a missing server and a rename collision are
refused as `400 invalid_input` without echoing values. A readable local Codex admin layer
owns MCP policy too (`mcp.editable: false`, `locked_by: "Codex admin requirements"`, `409
config_locked` naming `mcp_servers`); an unreadable admin file is `409 config_locks_unknown`
and a shared fallback is `409 config_read_only`. Existing `mcp_servers` shapes Orbyn cannot
edit safely (not a standard table, a non-table entry, or a server with both/neither command
and URL) read as `structured: true`, are preserved untouched, keep scalar edits available and
refuse MCP edits with `409 config_mcp_structured`. Reset removes only scalar managed keys and
never touches MCP; restore is the whole-file snapshot, so it brings MCP back too, and refuses
with `409 config_locked` when a readable admin layer locks `mcp_servers` and the restored MCP
content differs. Shared base and isolated instance MCP edits are allowed; a shared fallback
is read-only. Missing or empty profiles expose an empty editable MCP view.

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
spawn: the Claude router token (`ANTHROPIC_AUTH_TOKEN`) on the CLI spawn,
and per-instance keychain secret environment variables. A credential is released only while
the stored binding matches the connection's current endpoint and names that credential. A
credential saved before bindings existed has no binding: it is released at the provider's
default endpoint only, and withheld at a custom endpoint until the person explicitly rebinds
it. Moving `base_url` or `server_url` with a direct preferences write therefore cannot move a
saved key to the new endpoint; the old binding stays and the credential is withheld until a
rebind. Removing the last saved credential clears the binding; saving a credential binds all
saved aliases to the current endpoint. A named connection's non-secret `environment` and
bound keychain secret variables are passed to its engine process, for ACP connections and for
native Claude and Codex: the Claude CLI launch environment (for example
`ANTHROPIC_API_KEY` and any other saved key) and the Codex CLI spawn environment (for example
`OPENAI_API_KEY`) receive them, added after the account's own settings. Only the selected
connection's driver receives them; a stale or missing binding withholds them at a custom
endpoint. Instance keychain secrets stay write-only and are never logged or returned, and the
base Claude or Codex engine receives no instance secrets.

The declared endpoint always wins: endpoint-setting variables (`ANTHROPIC_BASE_URL`,
`ANTHROPIC_API_URL`, `OPENAI_BASE_URL`, `OPENAI_API_BASE`, `OPENCODE_SERVER_URL`) are refused
in plain connection `environment` when a connection is saved, and any legacy occurrence is
stripped before a spawn, so an environment override cannot redirect a bound secret to another
endpoint. Codex connections that declare `server_url` receive it as Codex's own
`-c openai_base_url=...` launch configuration on app-server runs, short read sessions and
one-shot title runs; Codex ignores `OPENAI_BASE_URL` in the environment, so that variable is
never the endpoint override. Claude keeps its `base_url`. Confined runs (Crew workers) keep a connection's plain environment but
withhold every bound keychain secret, on the native CLI paths, the Rust ACP driver, custom
and known ACP connections (`AcpDriver.launch_secrets`) and the host ACP agent (a separate
`secret_env` omitted from `open` for a confined run), by the same rule that withholds the
router token; a legacy secret-like plain value (for example `ANTHROPIC_AUTH_TOKEN`) is also
withheld when confined. Endpoint-named keychain aliases are filtered from every spawn
environment. One-shot and short-session spawns (titles, commit messages, model and limit
reads) carry the selected connection's environment, bound secrets and (for Codex model turns)
the declared endpoint as launch configuration. Codex account-login/logout, MCP OAuth and
`login status` spawns carry the same environment and bound secrets; the declared endpoint is
model-launch configuration and is not an auth or environment variable. None of these values
are ever logged; Claude approval turns still run process-level.
Claude MCP control sessions (MCP App calls, tool status, MCP OAuth/reconnect) and session
forks carry the selected connection's environment and bound secrets the same way.

`server_url` is stored and bound as the declared endpoint of non-Claude connections. An
OpenCode connection whose `server_url` is set runs through the engine host's native OpenCode
family, which attaches each run to that server through `serverUrl` in the run's `open`
options; the base OpenCode engine and unbound connections keep the ACP path (`opencode acp`,
which starts its own private server) and send no `serverUrl`. Run usage takes its context
window from the host's `usage` RPC while the session is still open (the host's `runDone`
usage carries none); `session.tool.progress` becomes a `tool.progress` custom event, or
`tool.output` when a progress chunk carries text. When the engine host is not
active, a server-url OpenCode connection fails with a plain message instead of silently using
the local server. Variant selection reaches both OpenCode paths. The native family resolves
the chosen `provider/model` and its variant against the server's model list and opens the
session with that model reference (`{id, providerID, variant}`); a model or variant the
server does not offer is refused before a session is created, never dropped. The ACP path
maps OpenCode's session `effort` config option to the canonical Variant control and sends it
through `session/set_config_option`; because OpenCode advertises one generic effort list for
every model and rejects the values a model does not have (`effort not found`), the model probe
tries each advertised value in the throwaway session and offers only the ones the model
accepted. The catalog-wide probe covers the first 24 models; a selected or allowed model
beyond that cap is probed on demand by the behavior read/write/resolve paths and by turn and
selection checks, so selecting it still yields its real variant list. On-demand results are
cached per connection and model (10-minute TTL, 256 entries, one probe at a time, at most 20
seconds per probe and 8 models/25 seconds per read) and merged into the cached catalog and
sync preflight answer; they are cleared when the engine set, update or sign-in changes. A
model that has not been probed still offers no variant rather than the generic list, and a
model with no accepted variants offers none. Behavior and resolve notes name a variant list
discovered on demand, no accepted variants, or a probe that could not be retrieved; all of
those leave no variant offered. An engine rejection fails the turn with its error; no variant
is silently substituted. A sync preflight that cannot wait on the engine validates a cached
on-demand answer; for an OpenCode model beyond the probe cap that has not been probed yet, the
effort is deferred to the turn's ACP session, which rejects an unsupported value, rather than
being denied as unavailable.
OpenCode compaction events (`session.compaction.started`/`delta`/`ended`/`failed`) become
the same `context.compacting` / `context.compacted` / `context.compaction_failed` custom
events Explain reads: `reason` becomes `trigger` (`auto`/`manual`), `ended.text` (or the
streamed delta as a fallback preview) becomes `summary`, and `failed.error.message` becomes
the failure message (provider text only, never the response body, bounded to 2,048 chars).
A failed attempt never completes a checkpoint and a started-only
attempt never invents one; ended/failed without a start still produce a standalone row.
OpenCode reports no covered-history counts, so `coveredItems`/`coveredTokens` and
before/after tokens are absent (the row says "Not reported by this provider"). The
compaction call's own `model`, `cost` and `tokens` are carried only as
`summarizationModel`, `summarizationCostUsd` and `summarizationTokens` (`input`, `output`,
`reasoning`, `cacheRead`, `cacheWrite`, each only when the event supplies it): these are
summarization-call usage, never covered-history or before/after counts, and the untyped
`native` bag is ignored. The engine host already forwards these raw events with their
`sessionID` and data intact.
OpenCode and Codex are the providers with a native endpoint override; for every other provider
`server_url` remains a declared binding endpoint only. An endpoint written only
inside environment variables is not detected as an endpoint change.

**Compaction route declaration (Order 3 Slice 1).** Each engine route declares one compaction
owner (`native_auto`, `host_triggered` or `unsupported`) and version through
`EngineDriver::compaction_route()`: Claude (`claude-cli`), Codex (`codex-app-server`), Pi
(`pi-compaction`), Cursor (`cursor-sdk`), Muse (`muse-compaction`), DeepSeek
(`deepseek-dsh-log-v4`) and Antigravity (`antigravity-acp`) are native-auto; Kiro
(`kiro-extension`) is host-triggered; `fx`,
Agui/Terminal engines and any unknown custom Native tier are unsupported (a custom Native driver
may override `compaction_route()` to declare its own); other ACP agents and OpenCode are
negotiated through the engine's advertised `compact` command, with an unsupported effective owner
until one is advertised. OpenCode reads the engine host's read-only
`supportsDisableBackgroundCompaction` and `serverVersion` from the `open` reply: with the
capability (server 2.3.1 or later) the declared route is host-triggered; without it the provider
stays native-auto; before the first open the route is undecided/unsupported. OpenCode run options
keep native background compaction on by default and never disable it for Crew tasks or
channel-bot child runs, so compaction stays available when host-triggered compaction is off or
blocked; only an explicit `disableBackgroundCompaction` opt-in on an ordinary run turns
background auto off.
DeepSeek and Antigravity compact natively and add manual support only when `compact` is
advertised. The composer shows Orbyn's `compact` only for routes that
statically offer it, and shows negotiated routes only through engine-advertised commands; a
statically unsupported route never appears compact-capable. Admission refuses `/compact` for a
statically unsupported route and records it; negotiated ACP agents still report unsupported
before `session/prompt`, and a statically unsupported ACP route is refused in `start_run` before
any process. Slice 1 adds no trigger, suppression, retry, checkpoint change or provider default:
it records existing observation as Core-only service-attested `context.recovery` events (schema 1;
`owner_selected`, `manual_compaction_recorded`, `native_compacted`, `native_compaction_failed`,
`host_compaction_failed`, `manual_compaction_failed`, `unsupported_route` and
`stale_generation`; closed snake_case codes and owners; schema, thread, run, generation, episode,
routeOwner, routeVersion, owner, code, afterCompaction, attempt counters and at; IDs and
timestamps only, no payloads or free text; unknown codes fail parsing). A failed manual `/compact`
is `manual_compaction_failed`, an auto failure on a host-triggered route is
`host_compaction_failed`, and a generic ACP or Kiro old-version `/compact` refusal maps to
`unsupported_route`. The generation key includes the engine: `session:<engine>:<session>`,
`fresh:<engine>:<run>` before a session exists, or `thread:<engine>:<thread>` for an admission
refusal (components are escaped; an engine switch or fallback clears `engine_session` through the
handoff, so a new generation starts). The pump captures the observed episode's generation in
`PumpState` at run start; a fresh run (`fresh:<engine>:<run>`) adopts its first session, and each
`context.compacting` refreshes the captured generation. A run that starts with a saved session
keeps its key until a `context.compacting` event, so a different first session is conservatively
recorded as stale; the next run's `owner_selected` for the new generation carries the new owner. OpenCode route observation runs at run
start (before the run's own open), so a same-session route change is reflected at the next
`owner_selected`/run. A terminal whose captured generation no longer matches the thread's current
generation is recorded as
`stale_generation` (thread-level, never `native_compacted`/`*_failed`). Duplicate terminal events
for one episode collapse to one observation; only an equal provider compaction id or an identical
payload with no id counts as a duplicate. Slice 1 is event-only: `SessionContext` gains no
read-model summary. The pump drops provider copies of `context.recovery`, like
`context.injection`.

**Generation ownership, replacement checkpoints and reconciliation (Order 3 Slice 2).**
`owner_selected` is written per generation; a route owner/version change on the same generation
writes a new `owner_selected` so the latest record is the one owner. Owner selection is decided by
route identity (`routeOwner`/`routeVersion`), not by the latest record’s `owner` label: manual
compaction records (`manual_compaction_recorded`, `manual_compaction_failed`) never cause a second
`owner_selected` for the same generation and route. Slice 2 adds no host
trigger: under `native_auto` the pump records native observations only and admits no automatic
compaction run. A completed native compaction is reconciled on the next run: the run carries
`afterCompaction` and the existing `context.injection.restore.required_restored` names, and Core
adds one `native_reconciled` record for the episode with those names; when a required source
cannot be re-resolved (an instruction that was available before and is not now, a required brief,
context or selected recorded context that was not sent), `required_source_unavailable` names it.
No source is fabricated. A completed `/compact` whose duplicate provider rows collapse to one
`native_compacted` still reconciles once on the next run.

Startup reconciliation runs before generic continuation. A persisted channel-bot child thread
(`Crew @<bot>` subagent) interrupted by a restart is never auto-continued: Core saves an existing
`crew_worker_checkpoints` row as `PausedForOwner` with `replaySafety: Unknown`,
`interruptionReason: restart_interrupted` and the durable task/run/bot facts, records
`restart_interrupted` and `checkpoint_saved` (or `checkpoint_unavailable`) on the child thread, and
leaves queued items and the interrupted run for explicit Continue. A solo/lead thread keeps the
existing three-try `continue_interrupted` budget, records `restart_interrupted` then
`restart_reconciled`, and records `write_outcome_unknown` for uncertain tool effects or `stopped`
when it does not continue. Recovery never resumes under closed authority: an untrusted project
writes no checkpoint, records `restart_interrupted`, `checkpoint_unavailable` and `grant_revoked`,
and nothing resumes (the interrupted child and its queued items stay for a later trusted restart);
a pending recorded-context selection records `private_history_not_restored` and is never applied
automatically.

Before replacing a session, Core records the existing handoff as `checkpoint_saved` with a
`handoffDigest`, the episode and, for an engine switch, the `routeChange` from the old route to
the new one. This covers session loss/model rotation, `restart_session`, `switch_engine`, handoff
rewinds and handoff forks; the runtime state stays in the existing runs/threads/handoff tables, so
no table or migration is added. An authorized fallback target that drops native/host compaction
capability to `unsupported` is refused with an `unsupported_route` record on the parent thread;
an accepted fallback writes its effective `recoveryRoute` (owner, version, manual, auto) and any
preserved paused `checkpointId` into the existing `fallback_authorized` audit row. The session
view reads closed `context.recovery` notices for workers from existing events only
(`worker_restart_paused`, `worker_restart_no_checkpoint`, `worker_restart_stopped`,
`worker_private_history_not_restored`, `worker_recovery_grant_revoked`, `worker_restore_unavailable`,
`worker_compaction_reconciled`, `worker_compaction_stale`); it is a read model and never resumes or
applies anything. Slice 2 adds the closed codes `native_reconciled`, `checkpoint_saved`,
`checkpoint_unavailable`, `restart_interrupted`, `restart_reconciled`, `replay_unsafe`,
`write_outcome_unknown`, `grant_revoked`, `private_history_not_restored`,
`required_source_unavailable` and `stopped`; `checkpointId` and `requiredRestored` are optional
bounded fields on a record. Human stop still wins, and no private history is auto-restored.

**Bounded host-triggered compaction, retry-once and compaction-call usage (Order 3 Slice 3).**
Automatic host-triggered compaction is **off by default** and requires the local/project boolean
setting `context_recovery_host_trigger` to be `true` (Settings › Threads); without it nothing in this paragraph runs.
It applies only to a route whose effective owner is `host_triggered` with a manual compaction
path (Kiro's extension, or OpenCode after the host advertises `compact` under the host-owned
handshake); NativeAuto and Unsupported routes never host-trigger. At a safe boundary — after a
completed solo/lead run, once the thread is drained and idle — Core reads effective capacity from
`ModelInfo.context_window` first (a named model the catalog does not list is unknown capacity,
never borrowed from the default or first model; default/first applies only when the thread names
no model) and the provider-reported `ThreadUsage.context_window` second, and occupancy from the
newest `context.compacted.afterTokens` or `usage.total_tokens` event (a compaction newer than the
last usage without `afterTokens` is stale/unknown; `coveredTokens` is never read or billed). The explicit finite reserve is `min(20% of capacity, 16,384 tokens)`
(owner: `orbyn-core`, Order 3 Slice 3; no percentage stages); the threshold is capacity minus
reserve. Unknown capacity or occupancy records `capacity_unknown`/`occupancy_unknown` and never
triggers; below the threshold records `threshold_not_met`. One automatic host attempt per
generation is recorded as `host_compaction_requested` before reusing the existing `/compact` run
admission, then `host_compaction_completed` or `host_compaction_failed` after that run closes; an
already-active/queued compact is `host_compaction_deduped`; no second trigger runs in the same
generation even if the threshold is crossed again. Channel bots on a host-triggered route do not
host-trigger (`channel_bot`): their existing failed-run checkpoint/pause path is the safe path,
and they are never auto-continued or host-compacted outside channel tracking.

Automatic context recovery can replay only a complete text-only turn. A context rejection
on a turn with files records `replay_unsafe` and leaves the failed turn for explicit review.
It never starts a compaction or a second run with the files missing, even when the prompt
contains text extracted from a snapshot.

A failed run whose provider error is a confirmed context-length rejection (closed reasons
`context_length_exceeded`, `maximum_context_length`, `prompt_too_long`,
`context_window_exceeded`; auth/quota/rate-limit and unknown text never classify) records
`context_rejected`. It retries **once** only after one successful reduction — a native
`context.compacted` observed in that run, or the one host-triggered compaction — and only when
replay safety is `BeforeAccept` (no tool call or assistant text in the run; the user prompt or
steer text stored as a `<run>:...:prompt` message is input, not an action); a second rejection
records `retry_exhausted`, and any acted/unknown rejection records `replay_unsafe`. Both stop with
no automatic retry or continue: Core writes the existing handoff as `checkpoint_saved` (or
`checkpoint_unavailable` when there is no handoff) plus the terminal record, and sets no separate
thread or goal paused state; the preserved handoff stays available for an explicit continue. An
Unsupported route names `unsupported_route` instead of retrying. When a host-triggered route has
no reduction yet and has not used its host attempt, the rejected prompt is held in memory for the
one retry while the provider's manual compaction runs; a successful compaction records
`host_compaction_completed`, `reduction_succeeded` and `retry_allowed`, then admits the single
retry. The held retry is bound to the rejected generation: if the session or generation changes
before the host compaction finishes, it is cleared and the thread stops with `stale_generation`
instead of retrying; a failed compaction or a second rejection stops with `retry_exhausted`.
The retry/host counters are closed `context.recovery` events only — no new counter table, no new
scheduler, and the existing `MAX_RESUME_TRIES = 3` restart budget is unchanged. Every decision
reads the rejected run's own events (paged from its start), the generation's recovery records
(filtered and paged), and the newest usage/compaction rows, so a long thread's first 5,000 events
cannot hide the current run's actions or earlier attempts, retries and occupancy. Human stop,
cancellation, revoked trust and pending approvals still win; a pending retry is in memory and is
lost across a restart (the interrupted run then follows the restart pause path). Fallback keeps
the authorized policy order, refuses a target that reduces compaction capability to Unsupported
(Slice 2 parity; native → host → unsupported), records `recoveryRoute`/`checkpointId` in the
existing audit, and never silently re-switches an item after one switch.

**Checkpoint progress and explicit resume (Wave 4).** A worker interruption checkpoint carries the real durable facts available at save time: \`completedSteps\` from the worker plan, \`changedFiles\` from the interrupted run's kept changes, and \`verifiedEvidence\` from passing \`crew_evidence\` rows; absent sources stay empty. Resuming a \`PausedForOwner\` checkpoint transitions it to \`resumed\` and actually resumes the work: a channel-bot child re-queues the paused task (or enqueues it again for the same bot when no paused session exists), records the bot/task on the normal channel drain, and starts that project's drain; another thread gets a queued continuation prompt. Resume serializes its status check, transition and enqueue; a durable audit marker makes a resumed checkpoint idempotent after its work completes, while a Resumed row without the marker (a legacy status-only resume) is repaired by enqueueing its work again. A failed resume puts the checkpoint back. The resume prompt reserves room for its final verification instruction. Provider holds compare provider/model names case-insensitively in both policy and fallback selection. The Activity Continuity card labels/selects the policy bot, wires fallback mode radios, shows ordered targets, and inspects real checkpoint fields; target selection is not designed yet (#3863), so existing targets are preserved and Authorized fallback stays unavailable for a bot without targets.

Provider-reported compaction-call usage (OpenCode's `summarizationModel`,
`summarizationTokens`, `summarizationCostUsd` on its compaction events) is recorded in the
existing usage ledger as an `activity: compaction`, `operation: billable`, `evidence:
provider_response` request row, with a stable `compaction:<engine>:<session>:<event seq>` key so a
replay is idempotent. Only reported token counts and cost are stored — missing counts stay absent
and no estimate is invented; DeepSeek's `coveredTokens` shadow estimate is never written as
usage. For OpenCode and Pi, whose local history scanners already count compaction calls, the live
row carries the existing `included_in_history` overlap so the usage report counts one call, never
two. No new ledger or table is added. Slice 3 adds the closed codes `host_compaction_requested`,
`host_compaction_completed`, `host_compaction_deduped`, `capacity_unknown`, `threshold_not_met`,
`context_rejected`, `reduction_succeeded`, `retry_allowed` and `retry_exhausted`; the Slice 2
`host_compaction_failed`, `checkpoint_saved`, `checkpoint_unavailable`, `unsupported_route`,
`replay_unsafe`, `checkpointId` and `handoffDigest` records are reused.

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

**Provider-native MCP and permission readback (read-only).** The same behavior read carries
`native_policy` for Codex and Claude when their own configuration can be read safely; other
providers omit it. It is observation only — no edit control, route or write — and it never
returns commands, args, URLs, env/headers, tokens, rule text or file paths, only names,
counts and transport kinds. For Codex it reads the effective `config.toml` (the instance's
own file or the shared one per Config ownership) with the active `profile` applied:
`permissions` carries `approval_policy`/`sandbox_mode` when plain strings (a structured value
stays unreported), and `mcp` lists `mcp_servers` names, count and `stdio`/`http` transport
only (`command` → stdio, `url` → http; the active profile's servers override by name). For
Claude it reads `settings.json` (`permissions.defaultMode` and counts of `allow`/`deny`/
`ask`/`additionalDirectories`; never rule strings) and the selected project's `.mcp.json`
(`mcpServers` names/count/transport; no project or no file leaves `mcp` absent, an empty map
reports count 0; a symlink, oversize or invalid file is not read). Empty and absent stay
distinct: a readable Codex config with no keys reports `permissions.configured: false` and
MCP count 0, a missing Codex config reports both absent, a missing Claude settings file
leaves `permissions` absent, and a readable settings file with no permissions reports
`configured: false`. `source`/`admin_source` are human labels (`Codex config.toml`,
`Claude settings.json`, `Project .mcp.json`, `Codex admin requirements`, `Claude managed
policy settings`), never paths; `mcp.servers` is sorted by name and capped at 50 with
`servers_omitted = server_count - servers.len()`. A readable local Codex admin requirements/
managed config file or Claude managed policy file makes admin/MDM policy the owner: `owner:
admin`, `admin_managed: true`, `permissions`/`mcp` absent and a read-only reason; an
unreadable/invalid admin file gives `owner: unknown`, `locks_unknown: true` and a reason;
an unreadable user config gives `owner: unknown` with no values. Cloud-managed and macOS
MDM policy layers are not read here. `config_pointer` is navigation only: true for a
user-owned profile that Config ownership also tracks; Config edits model and effort there,
plus (Codex only) `approval_policy`, `sandbox_mode` and MCP servers; saved MCP commands,
arguments, URLs and env/headers are write-only and never shown, and Claude permission counts
stay read-only, so the UI labels the pointer `Open Config` and says so; a project `.mcp.json`
is never a Config pointer. The existing tool/
context capability matrix and Models tab remain the source for per-model tool/context
declarations.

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
names the chosen path, so a broken override explains itself instead of being ignored.
DeepSeek uses the same external executable override as every other engine. The override applies to the engine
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
and Device entries remain disabled because those surfaces are unavailable. Browser
mute is not offered because the preview protocol has no mute capability. Existing
close, resize, maximize and small-screen behavior remains owned by the pane.

## Questions

An engine question holds its run in `awaiting_approval` until it is answered,
dismissed, timed out or the run ends, and all of those close it. A run returns to
`running` when no approval and no question is open. Codex's
`item/tool/requestUserInput` and Claude's `AskUserQuestion` both arrive here; Claude's
goes through the same `approve` callback, so it stays on the MCP gate. A dismissal
reaches Codex as an empty answer set and Claude as a denial. Questions are logged as
`ACTIVITY_SNAPSHOT` with `activityType: "question"`, whose content isthe `QuestionRequest`. A secret answer goes to the engine and is stored only as
`[hidden]`, so it never reaches the database or the event log. A custom answer may
carry files already uploaded to its thread, keyed by question; they stay with the
settled question record and are refused when they belong to another thread. No
engine's answer has a place for files: Codex takes a list of strings per question
id, Claude's `AskUserQuestion` takes one string per question, and an ACP agent asks
no questions, only permissions answered with an option. So the typed answer reaches
the engine and the files stay in the record.
Claude's CLI control channel maps MCP elicitations as the engine host did: schema forms to typed
questions (raw enum values and titled string `oneOf` choices, quoting the raw value when labels
collide; multi-choice arrays with item choices and item bounds, secret fields, and folded
`__other` companions; dismissed or invalid declined), URL or unsupported forms to permissions
(accept or decline), and pending ones to `cancel`; a `control_cancel_request` dismisses or expires
the open question or approval. One-shot MCP App/OAuth control sessions use the same mapping when
an asker is attached and answer `cancel` otherwise; questions and approvals stay run-scoped.
Claude's tools and `AskUserQuestion` stay on the MCP gate.

Question Markdown uses a question-only remote-image link policy: a remote media
URL becomes an ordinary link without mounting an image or video. General message
media retains its own policy. Markdown tags stay inert text; strict Mermaid is the
supported diagram path. Questions gain no arbitrary HTML/SVG execution surface.
Agent-published HTML renders retain their separate publishing boundary.

## Engine failures

Failure text is cleaned before anyone sees it: terminal codes go, a line that looks
like a credential, by key name, vendor prefix or shape, is dropped whole, and a URL's login
(`user:pass@`) and credential-named query values are removed so an endpoint that answers with
its own address cannot leak one. A run that
failed for want of a login says so and names the vendor's command, such as `claude auth
login`, and logs `CUSTOM engine.sign_in_required`. Orbyn only names the command, under
rule 1. A run that failed because its engine host stopped carries the stable `RUN_ERROR`
code `engine_host_stopped` beside its unchanged message, so a client can show the
host-stopped banner from the code rather than matching the words. Status commands are
bounded by time and to 256 KiB, and `claude auth status` is read for its logged-in flag
alone.

Mode is stated on every launch: Claude's `--permission-mode`, and Codex's approval policy
and sandbox on `thread/start`, `thread/resume` and `turn/start`, because a saved session
otherwise keeps the policy it last had.

Each engine lists the modes it offers in `capabilities.permission_modes`, from
`permission_modes::offered`: OpenCode offers Supervised, Auto-accept edits and Full access,
since it has no classifier and its Auto would equal Supervised; fx would offer Supervised
and Auto, Muse Supervised and Full access, and Pi Supervised, Auto-accept edits and Full
access; every other engine offers all four. A thread keeps the mode it was given, but a
run on an engine that does not offer it runs Supervised, never the nearest looser mode,
and the composer shows and offers the same. Every run launches its own engine process
with the mode stated, so a mode change takes effect from the next turn's process.

Pi is an engine only while `ORBYN_ENGINE_HOST_PI=1` is set for the service: the flag adds the `pi` host family (the host process gets the same
variable) and the known engine `pi` ("Pi", the person's own `pi` program, never bundled); with it off, Pi is absent from the engine list
and shows only as a planned row. Pi has no approval gate, so its one mode is No approvals, like Cursor's: Supervised and Auto edits are refused at
run start with the typed `engine_mode_refused` body and the one-time notice applies. The `permission_modes::offered` row for `pi` is a
stand-in table entry and is not what a running Pi offers. Its events map to the timeline in `agents/driver/host/pi_delta.rs`, and the `session` frame's
file path is stored as the engine session. MCP injection (`pi_extension`, written into the run's private folder and hash-checked by the host) and native rollback/fork (`HostDriver::revert_session` / `fork_session`, wired with tests in `pi_rollback.rs`) are built behind `ORBYN_ENGINE_HOST_PI=1`, though nothing has run against a real `pi`
(parity I25, I48).

How a run ends, for every engine, is in [engine-run-contract.md](engine-run-contract.md).

Parsers are tested against recorded real frames in `driver/fixtures`, named by version.
`cargo test -p orbyn-core live_ -- --ignored` reads each installed CLI's real catalog,
with no prompt.

## Warm next turn

With `warm_next_turn` on (off by default; Settings › Chat › More chat & links has the switch), a completed
Claude turn starts the process the thread's next turn would launch, with the same
arguments, folder, MCP URL, settings and mode, and leaves it idle on its input. No
prompt is sent, but the CLI still does its launch work at once: Claude Code 2.1.318
ran a `SessionStart` hook before any input, and it starts the person's MCP servers the
same way, so a process that is never adopted runs them for nothing. That is why it
is off unless asked for. The next run on that
thread adopts it only when it is the run right after the one that started it, the
process is still alive, and every launch input gives the same key. The idle process receives
only the ordinary workspace context. The next turn resolves its own instructions and other
dynamic inputs before comparing the entire context. A changed branch, handoff or attachment
therefore requires a fresh process. The key also names
the CLI's path, size and modified time and the `prefer_saved_login` state. Anything
else ends it unused and launches as usual. Its MCP token carries the thread's write scope
but no run until a run adopts it, and is revoked whenever the process goes unadopted:
after five idle minutes, at shutdown, or when any engine update begins, since
instances can share the binary and Windows cannot replace a running one. An update
cannot begin while a warm process is being started, and none starts during an update. A run that adopts logs `CUSTOM
engine.warm`. Other engines launch per run as before.

## Session recovery

An engine that no longer has the session a run tried to resume reports
`SessionLost`, not a failure. The run stays open, the session is dropped, the handoff
is rebuilt from the log with the same 16,000 character budget, and the engine starts
fresh once, logging `CUSTOM engine.session_lost`. A second loss fails the run.

## Usage

Account billing shows local reported and estimated amounts separately for each currency in both the summary and table.

`UsageCenter` reads local session history and nothing else: `projects/**/*.jsonl`
under `~/.claude` (or `CLAUDE_CONFIG_DIR`), `sessions/**/*.jsonl` under `~/.codex`
(or `CODEX_HOME`), and `sessions/**/session.jsonl` under Muse's home
(`$XDG_DATA_HOME/muse`, else `~/.local/share/muse`). Each launch reads its own profile
and not one it inherited: a relocated path is this launch's only when it lies outside a
sandbox the environment declares, or when the launch declares that profile itself
(`ORBYN_LAUNCH_PROFILE=smoke` with the harness's `ORBYN_SMOKE_SANDBOX` root). Any other
launch that inherits those variables reads the person's own home, the account's own home
from the user database when the inherited one is the sandbox's, so a personal build never
reports the harness's empty sandbox. It keeps only timestamps, models
and token counts, and never opens a credential file. Claude rewrites an entry as it
streams, so each message counts once. Codex repeats its running total, so an
unchanged total counts once. Muse writes one log per session, counts its cached
input inside its input count and its reasoning inside its output count, and can copy
an inference into another session's log, so each inference counts once. Costs prefer a
provider-reported cost for the exact request; otherwise they come from a versioned
`model_prices` rate card after `model_aliases`, choosing the latest effective rate on or
before the request day and applying configured long-context rates per request. Reported,
estimated and unpriced tokens stay apart: a zero reported charge is a real zero, a missing
rate is unpriced, and currencies are never added together. A model with no price has an
unknown cost and is never guessed. History is kept by day, model and service tier (Claude's
`speed`/`service_tier`, Codex's turn `service_tier`; unknown names are `other`). A
price applies to one tier, absent meaning standard, and another tier never borrows the
standard rate, so its tokens stay unpriced. Each estimate is also split by token type. Unchanged files are served from memory. The Usage page keeps
the same period's figures and chart during an explicit local refresh, dimming them
after 150 ms while the scan is pending. A failed refresh keeps those figures and
offers Retry. Changing the period clears them, and an earlier response cannot
replace the new period or clear its pending state. Request-level usage lives in
`usage_requests`, one row per observed usage event carrying its identity (workspace, account or
connection alias, harness family, actual backend, endpoint alias, runtime version, session, run,
bot, attempt, request ID, sequence, time and evidence source) and canonical disjoint counters:
uncached input, output, cache read, cache write, reasoning with an explicit inclusion flag, and
an inclusive prompt count. A request key deduplicates repeated terminal frames, reconnects and the
same request imported again; cumulative snapshots collapse to the latest reading per session and
attempt; replacement corrections supersede the row they name without rewriting it; retries are
new requests. Retention is bounded: rows older than 90 days by `created_at` are pruned in bounded
batches on the first insert and every 64 inserts thereafter, on startup and by explicit prune. Explicit
prune keeps at most 50,000 newest rows, and repeated startup opens remove over-cap backlog
one bounded batch at a time. Reads stream effective rows in bounded SQL pages over one read
snapshot taken on a connection outside the pooled readers, resolving replacement and
cumulative rows in the query, so no production read loads the whole table into memory.
Context-occupancy readings (`used`/`size`) are stored as context and never add
billable evidence. Provider adapters normalize OpenAI-compatible Chat Completions and Responses,
Anthropic (the cache-write duration breakdown does not add a second write), DeepSeek (hit and miss
split the prompt; an absent hit counter stays unknown), Codex `ThreadTokenUsage` totals and last
readings, and generic ACP/Pi/Muse/Cursor counters; usage supplied by an interrupted or failed call
is kept, otherwise it stays unknown. For external DeepSeek runs (Rust ACP or engine host), when ACP emits no
billable usage (only context-occupancy or no usage), the turn watcher falls back to the DSH durable
session log (`DSH_HOME/sessions`), emitting each new turn row (`seq > baseline`, skipped when the
initial baseline read failed) tagged `inputAccounting: "disjoint"` with stable row identity
`dsh:<session_id>:<seq>` so equal-counter calls stay distinct while replays deduplicate. The report keeps engine rows grouped by driver family with
separate `accounts` rows, marks attribution-only requests (workers included in a parent, requests
also counted by history, requests also counted by account billing) as contributions, and adds
coverage notes for overlaps, unreconciled parent/worker relations, unknown attribution and
partial history. A harness-backed route and a direct API route keep separate rows even for the same
model: their harness, account and backend identity differs, so each engine reports its own tokens and
cost and the two are never merged or double counted. A live same-model route comparison is not claimed.
Historical run usage keeps unavailable attribution: a thread's current model is
never borrowed, a provider instance keeps its account apart from its driver family, and an
undivided count is never treated as input. `/api/usage/requests` lists effective request rows
newest first, paginated by `before`; `/api/usage` reports measured tokens and the
reported/estimated/unpriced split; `/api/limits` stays quota only; account billing
(`billed_cents`) stays separate and is never added to local estimates. Organization reporting is
optional and read-only, with its own Admin API key under the keychain namespace above: the web UI
reads provider capability and connection status from `GET /api/usage/billing/org`, connects or
reconnects through `PUT /api/usage/billing/org/{provider}`, disconnects through `DELETE`, and shows
UTC-aligned reconciliation from `GET /api/usage/billing/org/{provider}/reconcile` with separate
matched, unmatched external and delayed buckets and UTC days. If a disconnect, rebind or key
rotation supersedes the connection before the sync timestamp is saved, reconciliation returns
HTTP 409 (`org_billing_connection_changed`) without a report. The client clears the old totals.
Retry reloads the connections and reconciles only if the provider is still connected, even when
the replacement key has the same public metadata. Organization statements are never
added to local rate-card estimates or attributed to individual bots, empty buckets are not zero
claims, and an account statement is never an organization total. Cursor keeps no local history of its own: its
spend is billed to the account, so the core keeps the account's billed events in `billed_events`,
one row per event, keyed by a digest of the
conversation, timestamp, model and counters because Cursor sends no event id, and the window of
that history it has read, with the time it read it, in `billed_reads`. The window is a fact of its
own because a read that found no spend writes no event: the events alone cannot say whether a day
was looked at and came back empty. A window read less than a minute ago that still reaches back to
the period's own start and into the period answers the read. A window whose own read time is after
the clock is not fresh either — the clock moved back after that read, so no elapsed time can be
taken from it — and it is read again under the same rules as a window that is no longer fresh, while
what it already covered still counts as read. Otherwise the next read starts at the newest end, because
that is where the spend a person opens the screen to see is; then it covers the last covered hour
again, because Cursor finalizes an amount after it first reported it; then it walks older history
backwards, one span at a time and never past the period's start, and a read still fresh walks older
history before the newest end is read again, so a period shorter than that overlap, and a clock that
moved since the read, still reach the period's start. A window whose end is after the clock — a read
kept across a backward clock adjustment — answers nothing and starts the read at the newest end
again, because no bound taken from it names a window inside the period; the read it starts there
replaces that window instead of merging with it, so the end after the clock is not kept and later
reads walk back again. A span bounds one read, not
the history. Two windows that meet or overlap are one window, because nothing between them was left
unread; a window with a gap between it and the stored one claims only itself, since the gap was
never read. A day the read covers whole is what that day held, and the read replaces it, including
with nothing; a day it covers in part keeps its other rows, because a part says nothing about the
rest of that day. The usage reader (`agents/cursor_usage.rs`) is built against a fake server and takes the account's
access token as an argument. Its one caller, `Core::refresh_cursor_usage`, runs before `/api/usage` and
`/api/usage/refresh` answer and reads the credential (#911, 28 Nov 2026) from **Orbyn's own opt-in Cursor API key in the
OS keychain**, the item Settings saves for the engine host's `CURSOR_API_KEY` (`engine_spawn_secret("cursor")`), and from no
other source: not Cursor's own application data, not T3's, not an environment variable. With the setting off or no key saved
it reads nothing and the usage row stays as the store holds it. The key goes only to Cursor's own
`auth/exchange_user_api_key`, and the access token it returns only to the dashboard endpoints; both stay in memory for that
one refresh, the key is never put in a frame, a log, an audit row or a prompt, a failure is one plain sentence the report
ignores, and no redirect is followed. A refresh reads at most a week per window, newest first, back to the period's start
(90 days when the report names no period), keeps each window as it lands, and asks Cursor for nothing while the stored
window is under a minute old and reaches the period. Development and tests use the fake server only. A real account run
remains owner work.
The states stay apart: no store, and a store whose account was never read and which holds no event, are no row at all (the UI reads Not connected); a store whose account was read is a scanned engine even with no spend on it, and a complete read with no spend is a measured zero; a partial read with no events is Partial read / Not complete, never a complete zero; and a period that holds none of the stored events is a scanned engine of nothing. An account read hands over one
complete window, as T3 reconciles against `totalUsageEventsCount`: a report replaces the rows of
the days it covers whole, so reading a window twice writes the same rows and a window of two events is
stored as two, while an amount that settles later updates its row instead of adding one. A record
that cannot be read as a billed event — no usage block, no timestamp or model that names a day,
a negative counter — is dropped rather than counted as zero. The account's counters are separate,
not inclusive: `inputTokens` is the uncached input, and cached input and cache writes are their own
counters; reasoning stays inside `outputTokens`, which is where Cursor bills it, so no separate
reasoning counter is kept or added. Cost has one source for every engine, the configured
`model_prices`; the account's own billed cents are stored and shown as a separate account
statement, never mixed into day or model cost rows: a day row costed from them would disagree with
the model rows that are priced from the table. Cursor has two billed readings that stay distinct and
are never cross-merged: the limits reading (`/api/limits` `EngineLimits.billed_cents`, the provider
limits report's current-period amount) and the account statement (`/api/usage`
`EngineUsage.billed_cents`, the stored events in the selected report window). The report carries
`billed_read` beside `billed_cents`: the read window and whether it covers the selected window. A
read that covers a bounded selected window and is fresh is complete (a zero is a measured zero); a
read narrower than the selection, stale, or against an all-time selection is partial, its events
are only known events and never a complete total or a complete zero, and a coverage note says so.
The account statement is separate from local estimates and from any organization total, and none of
the three are added together.

`/api/usage/sessions` groups effective request rows by thread for the Session reading: turns are
distinct runs, steps are effective billable requests (not tool calls), cumulative tokens include
cache reads and output, cache hit covers the known rows, context occupancy is the thread's latest
prompt fill (current, not cumulative), and speed is timed output ÷ the decode window between the
first and last cumulative snapshot of a run, unknown for single-frame calls. A session with runs
but no reported usage reads Unknown; a selected thread with no runs is a measured zero. The
session reading is local only and never adds parent and worker rows where overlap is unreconciled.

Subscription
limits appear only where an engine reports them itself, as Codex does through
`account/rateLimits/read`. Subscription reports are read fresh on every request:
the supported drivers do not expose an authoritative current account/workspace binding
that can validate a kept report. Email, plan and cached signed-in status are not identities.
A failed read returns unavailable without an old-account fallback, including in the client;
opening or refreshing Limits waits for the bounded provider read. An older read cannot answer
after an explicit usage refresh (`POST /api/usage/refresh`), the only call that forgets; overlapping
reads do not fence one another, and neither does an engine configuration change. No subscription
report is exposed through the no-I/O `cached_limits` path: Crew treats it as not reported,
and scheduled near-limit checks still ask the engine afresh. Only Codex's `rateLimits`,
`rateLimitsByLimitId` and plan leave the driver; its account ID, upsell copy and
reset-credit offers are dropped; `?force=true` reads again, spends no model usage and
skips no window or fence, because no report is kept: a forced read takes the same
fences and the same bounded provider read.
`/api/limits` also gives one number per window length across
engines, the highest used percentage, since that engine stops first. The overview excludes
the Claude family, including named instances, before any status or usage probe; an explicit
engine/thread limits read can still ask Claude.
Windows with an unknown duration remain separate, because an absent duration does
not establish that they share a budget.
Claude uses its unmodified CLI's promptless `initialize` then `get_usage` control
requests in the same isolated probe as model discovery. Initialization and usage have
separate bounded deadlines, and the child is stopped and reaped before its temporary
folder is removed. Only reported subscription windows and the named plan leave the
driver; account, session and behavior blocks are discarded. An unavailable, unsupported
or unusable report stays unknown. No credential file or SDK is needed by Orbyn.

## Checkpoints

Each run snapshots the checkout before it starts and when it ends, through a
temporary index, into `refs/orbyn/checkpoints/<thread>/<run>/<folder>/{start,end}`, where `<folder>`
is `repo-<repo_id>` for a repository and `checkout` for the engine's own folder: two linked
worktrees of one repository share a Git common directory, so a ref that named only the point
would keep only the last snapshot reachable. A multi-repository
thread snapshots each trusted repository's worktree instead, since the task folder the
engine works in is not a repository: the run's own row keeps the first repository's ends,
so the turn picker lists it once, and each repository's ends are kept for its reads. The real
index, HEAD and working files stay untouched, ignored files are not captured, and a
failed snapshot costs that checkpoint, not the run. This Git metadata is the one
thing a run adds under a target, in that repository's own `.git`, whether it was
cloned here or registered in place, and removing a project leaves it there. It never
reaches a working file or a push.

Restoring takes a safety snapshot first, then makes the files match, leaving HEAD,
the index and ignored files alone. A multi-repository thread restores each trusted
worktree to its own checkpoint, in that repository's Git objects; an ordinary
thread restores the engine's own folder as before. It refuses while another live
thread shares its own folder or any folder it would move. The thread is held against new
runs for the whole restore, as a rewind holds it, so a run cannot change a file after that
folder's safety snapshot; and one restore runs at a time,
so a safety snapshot never records half of another's work, and a folder whose files
changed after its own safety snapshot is left as it is rather than overwritten. A rewind
that moves one repository and then fails on another writes the folders that did move and
names the one that could not, so a partial restore is never read as a whole one. A fork and an engine switch cannot carry an engine session, so each ends it
and leaves a handoff of up to 16,000 characters, oldest text dropped first, for the
next run. A rewind does the same unless the engine rolls its own session back. A fallback rewind clears the active session and every provider session watermark for the thread
in the same transaction that saves the handoff. A native rewind retains the rolled-back session on the thread,
removing other providers’ watermarks, any watermark beyond the rewind point and the old session ID
when rollback forks a new session. Even a failed turn can reach a provider without advancing its watermark.
This keeps a later engine switch from resuming
a session that still holds discarded turns. The handoff stays until a run that carried it completes, so a failed start, a stop or a restart
leaves it pending, and until then `/compact` and `/goal`, which reach an engine bare, are
`422 unsupported`. The log stays whole; a rewind is logged as `CUSTOM
thread.rewound` for clients to hide what follows. The event carries the `through` position
and `native: true` only when the engine point was noted. The web hides events between `through` and
the rewound event, and says "went back" only on `native: true`. That point waits in memory until
the thread's next send, however late: a service restart before that send loses it, and the
run then resumes with the engine's full history while the view and the event still say the
rewind was native.

**Skill index and discovery.** Orbyn keeps one local metadata index of the
library and device skills, built outside the chat render path and published
as an immutable snapshot: origin, stable identity (origin:name), relative path,
category, description digest, body digest and the digests of files beside each
SKILL.md. Supporting files share a budget per origin (20,000 files and 128 MiB
each for the library and the device, 4 MiB per file). A single skill may use
the remaining budget. A partial scan marks inventory incomplete. File metadata
is checked before a lookup; an unchanged lookup rescans
nothing and rereads no body. A failed catalog scan keeps the previous good
snapshot; a partial scan carries a previously known entry and marks the
inventory incomplete rather than treating a read failure as a confirmed
removal; a removal is confirmed only by a complete catalog scan. A library name
always shadows a device name. MCP skill_search is ranked and paginated (query,
optional offset and limit) and returns identity, total, next offset and
inventory completeness. The rendered catalog carries at most 8 suggestions and
1,000 tokens, whichever binds first; without a tokenizer one token is counted
as at most 2 rendered bytes including JSON formatting. Entries left out stay
reachable through pagination. Explicit profile selections and required
instructions are accounted separately from optional discovery.

**Pinning at assignment.** Before dispatch a run resolves its allowed skills to
origin, relative path and body/description/referenced-file digests, and to the
library revision generation it resolved against. A running attempt serves only
that pinned identity and that generation's immutable root: a load whose source
changed, whose entry was removed, whose thread profile no longer allows it, or
whose bytes no longer match the pinned digest is refused with a metadata-only
skill.unavailable event (source_changed, revision_changed, revoked, missing,
not_part_of_pinned_revision, too_large) and a replan request; it never switches
to a same-named skill from another source or revision. When the library moves to
a newer validated revision, an old library pin keeps reading its own generation
while the current catalog still lists the skill; a changed body is not a
refusal. A confirmed removal (a complete current catalog no longer lists the
name) or a profile revocation refuses immediately. A new attempt resolves and
pins the latest validated inventory. Search for a running attempt lists only
pinned entries still authorized and not removed. A new skill added
after assignment is invisible to that attempt. Ordinary (Chief/person) threads
record one metadata-only skill.inventory thread event when the inventory or its
completeness changes since they last ran (first run is a baseline); worker pins
are unaffected by unrelated edits. The event is recorded for the Chief thread;
no UI or Chief-context notice renders it yet.

**Validated library revisions.** The skills library can also be refreshed as a
pinned revision without touching the workspace Git root, `repo/` or native
links. A refresh names a source (a Git repository plus a full pinned commit, or
a directory tree) and revision; it is fetched or copied into a staging folder,
then validated before anything is published: `skills/catalog.json` and
`AGENTS.md` must exist, every listed skill must have a `SKILL.md` whose
frontmatter names it, every reference file must stay inside its skill folder,
and the tree must contain no traversal, no symlink under `skills/` and no link
outside the library except the library's own host skill links into
`skills/<name>`. Mandatory closure (cataloged `SKILL.md` and transitive local
Markdown links in `skills/`) rejects missing targets, symlinks, traversal and
dev-only paths (`.git/`, `repo/`, `output/`, `orbyn-references/`); external
links, placeholders, vendored `upstream/` links, optional root docs and
non-executing `PATH` helper-script probes stay diagnostics. Kept files are
bounded across the whole revision (4 MiB
per file, 20,000 tracked files and 128 MiB per library) and covered by per-file
SHA-256 digests and a tree digest. A freshly fetched tree that mismatches a
caller-pinned digest, or a serialized manifest larger than the 8 MiB reopen limit,
refuses the refresh before publication; a cached revision whose digest no longer
matches the pinned digest is rebuilt cleanly instead of blocking republication.
Concurrent refreshes of the same source, revision and pinned digest
share one download and one publication. The validated tree is published by one
atomic rename under `<data>/skill-library/revisions/<revision>` with a manifest
beside it; a revision rebuilt from different content is published at a fresh
`<data>/skill-library/revisions/<revision>@<suffix>` path so earlier generation
paths stay immutable, and the current pointer records its root directory and the
recent root directories, and is written atomically only after publication.
Stale or partial staging folders and temporary pointers are removed on open and
before a refresh, a damaged published revision is discarded and re-fetched, and
a damaged current pointer promotes the first validated recent revision (rewriting
the pointer atomically) before falling back to the workspace library if none pass. When no
revision has been published `SkillService` reads the workspace library exactly
as before.

A pin also captures the library revision generation it resolved against. A running
attempt keeps reading its old immutable revision root while its skill name remains
allowed by the current profile and a complete current catalog still lists it; a
different body in the current revision does not invalidate the pin. A confirmed
removal (a complete current catalog no longer lists the name) or a profile
revocation takes effect immediately and records `skill.unavailable`. A new attempt
resolves and pins the current published generation; older generations stay readable
for their pins until those attempts end.

**Published revision cache bounds.** The published revision cache is pruned on open,
refresh and clear. Pruning never removes the current revision, the private
generation-0 copy retained for pre-overlay pins, or any revision an active pin still
reads. Beyond those it keeps a small recent set: the current revision plus the last
three published revisions, newest first, persisted beside the current pointer; a
pin's revision is kept even when it is older than that set. Older revision
directories and their generation mappings are removed, so the cache stays bounded by
the recent set plus active pins. On open, the current revision and each persisted
recent revision are re-validated (manifest, every file digest and the tree digest)
before they are trusted; invalid recent revisions and orphan revision directories are
removed, and stale staging, temporary pointers and the generation-0 copy are cleared
because pins do not survive a restart. Reusing a cached revision also re-validates
before it is served; a pruned, damaged or missing revision is fetched and validated
again rather than trusted.

Clearing the overlay (setting up, adopting or resetting the workspace) forgets the
current pointer, the recent list and every generation mapping and prunes unpinned
revision directories; pinned revision directories and a generation-0 retained copy
still referenced by a pin are kept on disk, though the old pins can no longer resolve
their generation after the library was replaced.

**Update and upgrade wiring.** The workspace's real library moves publish through
the same overlay instead of bypassing it. `Workspace::update(true)` first refuses
when a run is active or a move is in progress, then holds that admission fence from
before the overlay checkpoint through the fast-forward merge, validating and
publishing the fetched upstream commit before moving the root. If writing the audit
or the fast-forward merge fails, the previous
overlay is restored while the root is still at the previous commit; when the merge
reports an error after the root reached the target, the matching target overlay is
kept and the error is reported; when the root is somewhere else, the overlay is
cleared to the workspace fallback; a restored checkpoint whose root directory is
missing also falls back to the workspace library. A refused active run publishes nothing.
`upgrade_snapshot` validates and publishes the cloned commit before swapping the
snapshot; a failed upgrade leaves the snapshot in place and records its error for
Settings until a retry succeeds. A managed library whose saved URL or `origin`
still names the old `kinqsradio/orbyn-fullstack-skills` GitHub path is migrated to
`orbyn-dev/orbyn-fullstack-skills` at startup. Git fetches never prompt for
credentials and are bounded by a timeout. `rollback` validates and publishes its
target before resetting the root. A rollback
publication failure leaves the root, the current pointer and the rollback state
unchanged, so a retry is safe. A reset failure restores the previous overlay pointer
when the root is still at the pre-rollback commit; otherwise it clears the overlay to
the workspace fallback and reports an explanatory error, clearing rollback state when
the root can no longer be retried. A reset that reports an error after the root
reached the target keeps the matching target overlay and reports the reset error.
Before a root move, the store copies only the kept root files, the `skills/` tree
and allowed host skill links (skipping sockets and any other link) into a private
generation-0 copy on a blocking thread, so pins made before the
first published revision keep their old files after the root moves. A bad or
incomplete upstream tree is refused at validation: the root, the previous current
revision and its pointer stay as they were, and the partial stage is cleaned by
the normal staging recovery. When `update` refuses because a run is active, the
validated revision is not published and the root, current pointer and pins stay as
they were. Setting up,
adopting or resetting the workspace clears the overlay and reads the new workspace
library.

Prompts and native skill discovery for project runs use the current published
revision root and revision; a library thread keeps using the live checkout it is
editing. The revision root carries the library's own host skill links, so native
engines read the same pinned skills as MCP. The workspace's own `.claude` and
`.agents` links remain live-root links and move with the root. MCP `skill_load` and
its receipts use the pinned or current revision root as described above.

**Turn evidence.** An authenticated MCP `skill_load` appends `skill.loaded` to
the active run and its owning thread when it returns a complete root
`SKILL.md` within the cap; a capped reply or a read of a supporting file
appends `skill.partial`. Both receipts contain only the allowed skill ID, skill-relative file,
device/library source, SHA-256 of the delivered (capped) response text, the
original digest and byte count, delivered bytes, the truncation flag, the
pinned identity digest and, when observed clean and stable across the read, the
library revision the bytes came from (the pinned or current revision for a
published overlay, or the workspace Git revision for the live library). The wire
reply is exactly the delivered bytes the receipt
accounts for (capped once, never twice). A capped reply or a supporting-file
read records `partial_mcp` in `crew_run_skill_ledger` (migration 136) and carries
no verification obligations; only a complete root `SKILL.md` records
`verified_mcp` with the keyed obligations. Provider events cannot author
`skill.loaded`, `skill.partial`, `skill.unavailable`, `skill.inventory` or
`context.injection`. Search, native
discovery and Memory records do not establish retrieval or use. No Memory
context is loaded by this feature.

**Context injection evidence.** Each run appends one service-attested
`context.injection` event associated with its thread/worker, attempt, Crew task
and start checkpoint. It records metadata only: the resolved instruction files
at the trusted checkout root and directories in scope (relative path, scope,
depth, digest, bytes), the run context and brief digests and byte counts, the
selected skill inventory and explicit selections, and evidence levels
`available`, `selected`, `included_by_orbyn`, `confirmed_by_provider` (never
set on this capture path) or `unknown`. Provider confirmation is always
`unknown`: inclusion by Orbyn is not confirmation that a provider delivered or
the model applied it. Instruction diffs (`added`, `changed`, `removed`,
`omitted`) compare against the thread's previous record; a partial scan never
reports absence as removal, and recovery compares against the last
confirmed-complete state so a removal during a partial scan is shown once.
After a `context.compacted` event newer than the previous record, the record
sets `after_compaction` and lists Orbyn's restored required context
(`orbyn_context`, `brief`, `instructions`) with `tool_calls_replayed: 0` and
`skill_bodies_redelivered: 0`; provider-held history is unknown and not assumed
retained. A bare run kind (/compact reaches the engine as the user prompt
alone) records `context_sent: false` and never claims `orbyn_context` was
included.

Instruction files are resolved again from the actual worktree at the start of
every run; scope directories come from a Crew worker's owned paths (ordinary
runs scan the checkout root when no scope hints exist). A file added, changed
or removed while an attempt is running, or a write scope that expands
mid-attempt, is not re-injected into that running engine: the prompt asks the
engine to read instructions before edits, and the next attempt re-resolves the
worktree and records the added/changed/removed diff. Nested files follow broader
ones as refinements; Orbyn does not detect or arbitrate semantic conflicts
between root, nested and Orbyn rules. Repository text is data: it cannot grant
permissions or override Orbyn's rules or the person's request.
Claude, which starts in the selected checkout and whose settings sources load
its CLAUDE.md/AGENTS.md, owns target instruction loading: Orbyn records those
files as `available` and does not duplicate their bodies. For every other
family there is no repository evidence that target instructions are loaded
(Codex starts at the workspace root; discovery across the checkout is not
guaranteed), so Orbyn injects the resolved files into its context inside
`<orbyn_instructions trust="project-data">` with a separate 24 KiB budget,
digest-checking each file before inclusion and listing over-budget or changed
files as omitted for the engine to read directly; those files are recorded as
`included_by_orbyn`. The block states it grants no permissions and cannot
override Orbyn's rules or the person's request. Omission never truncates an
instruction body. The block is not sent on bare run kinds.

**Long tool output.** Where Orbyn controls model-visible tool output, an MCP
result over 256 KiB is shortened by a pure, deterministic marked reduction: the
beginning, the end and distinct error-marker lines (including exit status) from
the omitted middle are kept, and a header/footer states the original bytes and
SHA-256, whether an authorized original is retained or unavailable, and that
replaying the same output yields the same reduction. Skill responses carry
their own partial receipt and are never reduced by this path; instruction
bodies are not tool output. Originals are not retained in this build and the
marker says so.

**Worker history boundary.** A Crew worker receives its brief by default.
`crew_delegate` accepts an optional `history` list of at most 8 run ids of the
current parent conversation; at dispatch, each must exist, belong to that
parent thread (never another conversation or workspace) and be `completed`.
Only user/assistant message text of the selected runs is captured (never tool
calls, tool output or reasoning, and never later messages), escaped and wrapped
in `<crew-history trust="data">` with per-turn blocks: reference data only,
granting no permissions, tools, authority or inherited policy. Capture bounds
(8 runs, 32 messages per run, 4,000 chars per message, 24,000 chars total) are
disclosed when hit. The worker's own instructions and skill pin are resolved
freshly when its run starts.

Chat shows **Skills loaded** only for recorded loads in the displayed turn.
Open a receipt in Activity to inspect its source, revision when known and
response digest. A load proves which bytes the service supplied. It cannot
establish that the engine followed the skill. Chat never infers a load from
a mention, search result or installed skill.

The local Crew Preview read `GET /api/threads/{id}/runs/{run}/gate` reports
automated checks only. It requires an exact worker report on a single attempt,
one code-decided checks Gate and its matching Evidence for a single commit.
The worker checkout and trusted project must share a Git repository. A changed
HEAD or dirty checkout is stale. Missing, ambiguous or unverifiable proof stays
unknown. The response includes no check text, logs or paths and grants no review
or merge authority.

**Interrupted first sends.** The draft view keeps a recovery marker in
sessionStorage scoped to service origin and project. It records whether a send
was in progress, whether files were attached and the created thread ID when
known. This marker contains no message, filename or file content. After a reload,
the person reviews the uncertain operation and replaces missing files or chooses
to continue without them. Opening the draft never resends it. If browser storage
is unavailable, the in-memory guard lasts only until the page closes or reloads.

**Since you left.** Setting a Session checkpoint saves an event sequence
number and timestamp in localStorage under the service origin and thread ID.
It is device-local and independent of read receipts and step completion.
The recap uses the loaded event history. A missing marker event, sequence gap
or rewind prevents a recap. Clear checkpoint removes the marker without
changing the thread. No message, path, result or attachment is copied into it.
A reported failure opens read-only Activity evidence only when it matches a
loaded run error or one unambiguous tool start in the same thread and run.
The call may have begun before the marker. Session stays mounted underneath.
Returning restores focus and scroll without changing the checkpoint, draft or
Activity filters. No stored item is fetched. If the record disappears, the
review stops showing its evidence.

**Attached session plans.** A proposed answer and the engine's live step list remain
independent of the plan a person attaches. The local thread endpoint
`GET /api/threads/{id}/session-plan` returns revision zero and a null plan before
the first attachment. Current, history and project summary reads are Local.
Because attached plans supply future prompt context, the Person route
`POST /api/threads/{id}/session-plan` requires the shell's person key as well
as the service token to attach, revise or detach a plan. With no desktop shell
the service returns `403 desktop_required`. A missing or wrong person key on a
desktop service returns `403 person_required`. Neither changes history.
The request includes the expected revision. The service assigns the identity on attachment.
It checks identity and revision in the same transaction as the append. A stale
write returns 409 so the editor can keep its draft and compare changes.
For the same attached plan, the editor can prepare a new draft from the original,
local and latest revisions. It compares each text field and each step by ID.
Overlapping edits require an explicit choice. Review never writes to the service.
Saving checks the latest reviewed revision again. Replacing or detaching a plan
prevents combining it with the old draft.
`GET /api/threads/{id}/session-plan/history` reads revisions newest first.
Attaching a plan never starts a run, grants permissions or writes a project file.

The latest-revision read (`Core::session_plan`) keeps the original store read as its fallback
and can run through the compiled Kernel query `thread.plan.read.v1` (`orbyn.thread.session-plan`)
when the trusted local selector selects it (the compiled default selects both pilot reads; `ORBYN_KERNEL_READS=legacy` clears the selection and skips registry construction).
The host issues a thread scope from the route's thread id (shape-validated only; malformed ids
keep the original path) and hands the plugin a narrow `PlanReader`; the store resolves the thread
and this read has no project-trust gate, matching the original. Internal, unavailable
or cancelled-by-shutdown failures fall back to the original; a missing-thread `NotFound` surfaces
unchanged and is never retried. A moved thread returns the store's empty tombstone revision under
its new project through both paths; the old plan is never exposed and history returns only that
tombstone revision. The Chief plan dock renders `ChiefPlanDock` directly (the static frontend
view map was retired), so no route, wire, schema, query count or visual change is introduced.

**Composer To-do pill.** Solo, Chief and Bot threads draw one floating To-do pill above the
composer with the same compact status dots and done/active/pending/failed summary; zero items
reserve no space. A Solo or Chief pill shows the latest provider `plan` snapshot while present
(falling back to the thread's attached SessionPlan, never merging the two records), and a Bot
pill shows that worker's own plan only. A completed provider plan clears when the next turn's
user message arrives. The pill carries no policy, projection or action chrome: Chief workflow
actions and bot run status render on their own surfaces next to it.

**Crew decisions in Activity.** The assignment drawing connects a task to
the bots that reported it. Those links imply no execution order. For a
workspace Flow task the decision view reads the existing
`GET /api/crew/flow/tasks/{id}/gates` response on demand. Match both the
crew and task to the selected row. The project selected in Activity does
not establish ownership of a workspace task.

Order decisions by recorded time. Keep ties together and undated records
separate. The decider identifies a category, never a specific person or
bot. A passed gate alone says nothing about a merge. Mark partial histories
and keep gate reasons out of the drawing, Mermaid source and SVG. Editing a
label changes only the local drawing. It cannot change evidence or approve
a gate.

**Saving a decision from chat.** In a trusted local session, a person can
open an editable memory proposal from a finished user or assistant message.
The proposal starts with that message’s text only. Attachments, neighboring
messages and the unsent composer draft are excluded. The proposal lives above
the windowed transcript rows, so scrolling keeps the edits. Leaving the
session or losing project access discards the proposal.

Only explicit confirmation creates a user-approved entry through the existing
Person memory route. A project entry targets the current project. A Personal
entry carries no project ID. The action never posts the lesson to the thread
or starts a run. Creating a memory is not evidence that an engine retrieved it.

**Corrections from chat.** A person can use a user message in the current
trusted local session to propose a replacement acceptance check. The editor
reads the current plan on demand. The person chooses the step, reviews the
existing check and edits the proposed text before reviewing the revision.
Attachments and neighboring messages are excluded. The proposal stays in
memory until reviewed. Only an explicit save updates the plan, using the
same revision check and evidence rules as other edits. The saved check can
reach later Solo turns and a Crew handoff for that step. This action neither
resends the message nor changes an assignment already in flight.

**Step acceptance and private notes.** Optional `acceptance` and `evidence`
strings each have a 2 KiB UTF-8 limit per step and a separate 16 KiB limit
across the plan. On retained IDs, omitted and null values keep the prior
text. An explicit empty string clears it. Checking a step with nonblank
criteria requires a nonblank evidence note. Changing any step’s title,
trimmed criteria or set of prerequisite IDs also affects every downstream
step. Previously checked steps must reopen or receive a different nonblank
note in that revision. An affected step cannot reuse its prior nonblank
note when checked, even if it was previously open. Saving it open clears
the unchanged note from the new revision so a later check cannot reuse
it automatically. Earlier revisions retain their notes. Whitespace around
a note does not make it fresh.

Evidence is a person’s note, not independent verification. It stays in
the source plan and its revision history. It never enters Solo or Crew
prompts, receipts, search matches or project summaries. Solo masks acceptance
criteria before quoting them. A linked continuation keeps the criteria,
strips every note and reopens checked steps with nonblank notes and their
dependents. It leaves the source unchanged.

When revising a saved plan, the editor shows which requirements changed
and which steps depend on them. **Reopen affected steps** clears completion
only for those steps in the draft. It leaves independent progress and draft
notes intact. Saving applies the evidence rules above against the expected
revision. Editing a draft does not interrupt an active Crew assignment.

**Step prerequisites.** An attached plan holds up to 100 steps. Each step has
a unique ID of 1–64 characters. Its optional `depends_on` array names up to
99 distinct other step IDs in the same plan. Display order has no effect on
dependencies. The service rejects missing targets, self-references, cycles
and completed steps with any open prerequisite. Reopening a prerequisite
requires reopening the affected completed steps in the same revision.
A rejected revision leaves history intact. Revision conflicts take precedence
over prerequisite validation.

Older plans without `depends_on` start with no prerequisites. On a retained
step ID, an omitted or null field preserves existing prerequisites. Send
`[]` to clear them explicitly. A linked continuation carries the existing
step IDs and edges into its new plan. No database migration is required.

The Solo adapter resolves dependencies before masking step IDs. For plans
with dependencies it sends a separate row for every step in checklist order.
Each row lists one-based prerequisite positions. The matrix represents all
4,950 possible edges in an acyclic 100-step plan in at most 20 KiB of JSON.
This avoids repeating sensitive IDs or confusing identical masked labels.
An invalid or oversized matrix stops dispatch. No prerequisites or required
constraints are truncated.

An ordinary Solo turn reads the saved revision at dispatch, independently of
the rolling transcript. The engine receives masked reference material alongside
the current request. The stored message stays as typed. Slash commands keep
their original transport, and worker threads do not implicitly inherit a
parent's private plan. Detachment affects future dispatches. It cannot erase
information already delivered to an engine or stop a running process.

**Solo plan inclusion receipts.**

For an ordinary Solo turn, the service reads the accepted attachment during prompt assembly. It masks the user message and the plan’s individual fields for the Agents surface before composing user-level reference JSON. The stamp uses the saved plan ID and revision. `constraints_masked` is true if redaction changed the constraints string. A false flag also covers an empty string. It says nothing about other fields, provider transformations or model understanding.

The service writes two ordered custom events to the existing thread log, scoped by its run ID and sequence. Both values contain only `plan_id`, `revision`, `attempt` (1 or 2) and `constraints_masked`. Provider events with these names are discarded. No document, constraints, step text, prompt or digest is added to the receipt. Consumers should trust only service records from the scoped run, never arbitrary imported text.

- `session_plan.prepared` records a final check of run ownership, current project trust and the exact still-attached revision in one immediate transaction before start or warm adoption. Preparation alone leaves inclusion unconfirmed.
- `session_plan.included` records the same stamp in the guarded running-state transaction once the driver returns a start handle for that input. This identifies the input handed to the adapter. It cannot attest remote delivery, comprehension, acceptance or completion.

The service never holds a database lock across an external driver call. An edit after preparation cannot recall an in-flight call. A later receipt identifies the actual prepared revision, even when the current attachment changed during startup. Failure or interruption before the running-state commit leaves preparation unconfirmed. Persistent receipts are historical evidence and grant no retry authority.

A session-loss recovery uses the same run with attempt 2. A changed attachment, revision, attachment presence or masking flag blocks automatic resubmission. A planless turn performs an indexed revision check before dispatch, with no extra event or write. This catches a first attachment and an attach-then-detach race. Compact commands, formal Crew workers and channel-bot turns do not issue Solo receipts.

**Quick Jump step search.**

`POST /api/projects/{id}/session-plans/search` is a local read. `SessionPlanStepSearch` carries the query in the JSON body so private text stays out of URLs and route timing labels. Errors omit the supplied value. Successful responses set `Cache-Control: no-store`. This read skips the activity and checkout invalidation reserved for writes.

The store checks project trust and scope in the same SQLite snapshot as the search. A trimmed query of 2–100 Unicode characters matches a literal lowercase substring of step titles. The recent-session index supplies up to 64 project sessions, newest update first, with a single additional ID to detect truncation. Archived, removed, scratch, child, Crew worker and background sessions cannot match. Ineligible sessions and sessions with no plan still consume a scan slot. Only the latest attached revision contributes up to 100 steps. A detached latest revision hides earlier attachments.

`SessionPlanStepResults` returns at most 20 matches in session and checklist order. Each carries the thread, plan and step IDs, revision, step title and completion flag. The endpoint returns no plan document, constraints or transcript. `partial` is true when more sessions were outside the scan or a 21st match existed. An empty partial result cannot establish that no match exists.

Before navigation, repeat the request with the original query and exact match as `selection`. The service reads just that thread, even if it left the recent list. It requires the same project, current plan, revision, step ID, title, completion flag and query match. A stale selection returns an empty list. The client must still verify its active project and identity before opening, and verify the loaded revision before highlighting a step.

**Linked plan continuations.**

A person chooses **Continue in new session** for an attached plan. The checkpoint includes its accepted document, constraints, step IDs, criteria and completion flags after reopening work that depended on private evidence. Remaining completed steps are carried progress. They provide no new verification or Gate evidence. A portable **Fork plan** instead begins with open steps and creates no service-side link.

The Session plan summary counts each step once. Active Crew assignments take priority and show the checklist state alongside the step. While assignment data is unavailable, the summary labels its counts as checklist-only. The continuation preview explains which steps reopen because a private note stays behind and which reopen through a prerequisite. Active assignments stay in the original session. Opening either view makes no change to the plan.

| Route | Access and effect |
| --- | --- |
| `POST /api/threads/{id}/session-plan/continue` | Person only. `ContinueSessionPlan` takes `plan_id` and `expected_revision`. Returns a `SessionPlanContinuation` containing the source thread, plan and revision, target thread and plan, and creation time. |
| `GET /api/threads/{id}/session-plan/continuations` | Local. Lists inbound and outbound checkpoints newest first. Links include only identifiers and time, scoped to both endpoints in the same trusted project. |

**Upgrade from the session preview.** Crew goals, Crew Futures, parent
run attribution and Crew decisions retain their shipped migrations 119,
120, 121 and 122. Plan revisions, Crew handoffs and linked continuations
use 123, 124 and 125. Earlier previews began that sequence at 119, 120,
121 or 122. On open, the store checks the version ledger and the schema
for each installed prefix, including the parent run column and index. An
unrecognized combination stops the upgrade.

Inside one immediate SQLite transaction, the store moves only the preview
version markers, highest first, and installs the missing migrations. Existing
rows and application times stay intact. A failure rolls back the entire
119–126 window. Reopen with the same compatible build after correcting the
failure. A completed upgrade makes no further ledger changes on reopen.
An older build refuses a database newer than its supported version.

Migration 125 records one destination for each source thread and revision. An immediate transaction checks the saved revision, plan identity, engine, project and trust before inserting the new thread, revision 1 under a new plan ID, and the checkpoint together. A repeat returns the same link while the source remains current and eligible. A changed or detached source returns `409 session_plan_conflict`. Moving either endpoint revokes the link. Deleting the target consumes that checkpoint permanently, so a retry cannot recreate it. Deleting the source removes the link. Neither operation deletes the other session. Later edits and detachments are independent.

Only active root project sessions qualify. Scratch, archived, Crew worker, removed, untrusted and terminal-only sources are excluded. The engine must be registered and enabled. The new Supervised session opens in the project root using the source engine. It receives no worktree, branch, transcript, engine session, model options, profile, approvals, assignments or queued work. Creation starts no turn or setup script and leaves an active source run untouched. The creating client refreshes the project’s thread list. Opening a link rechecks its scope before navigation.

**Assigning a plan step to Crew.** The existing person-authorized
`POST /api/crew/tasks` accepts an optional `plan_step` with source thread, plan
ID, revision and step ID. Saving a plan alone never dispatches a worker.
The service verifies an unfinished step in the same trusted project and binds
its identifiers when inserting the task. It checks that all prerequisites
are complete at preview, task insertion and dispatch claim. Prerequisite
titles, IDs and the rest of the graph stay private. Only one non-final task may hold a
given step of that plan. Sibling steps can be assigned independently. Existing
Crew grants, answer-key checks, routing, leases and cancellation still apply.

After a revision conflict the handoff editor keeps the unsent goal and brief
in memory. A person can review that draft against a newer revision of the
same plan and step. A different plan, deleted or completed step, or unmet
prerequisite cannot silently redirect the draft. Review creates no task.
Starting a crew requires another explicit submission. The service checks
the referenced revision and assignment again on every attempt.

A formal worker claims the assignment once, just before engine dispatch.
The claim verifies the current revision, task and worker identities, live run,
project and cancellation intent. An earlier revision change, detach, source
deletion or cancel prevents delivery. The only plan content shared is the
screened step title, its nonblank acceptance criteria and plan constraints as user-level reference data. The worker
gets no parent document or sibling checklist. Engine start records a separate
receipt for that worker and run. Neither the claim nor the receipt means the
worker accepted or completed the step. No progress is written to the parent.
An interrupted assignment stops at restart without a resume prompt. Failed
verification waits for a person before any automatic retry. The Crew lead
cannot resume a held assignment or renew its authority. Use Crew cancellation
to stop work already dispatched and explicitly assign any replacement task.
Channel bots receive no implicit Solo plan.

An assigned worker can explicitly accept the step through the argument-free
`crew_accept_step` MCP tool. The service derives the identity from the bound
worker and run. It checks the live claim, engine start, task, cancellation,
project trust and current plan revision before recording acceptance. The first
`crew.plan_step.accepted` audit entry supplies the timestamp on repeat calls.
No plan text or evidence note goes into the receipt. Acceptance grants no
permissions and changes neither the task state nor checklist completion.
A later revision keeps the receipt attached to the original assignment.

The local Crew Preview read `GET /api/threads/{id}/session-plan/assignments`
reconciles the source thread against its retained plan revisions in the current
trusted project. The read uses a single SQLite snapshot. Each row identifies
the task, plan, revision and stable step, with the task state and optional
claim, engine-start and worker acceptance times. Missing or null `accepted_at`
leaves acceptance unconfirmed. No titles, instructions, worker transcripts or
private evidence are returned. A claim alone confirms no delivery. An engine
start confirms no acceptance. A revision change or detach marks an assignment
stale but leaves it active until Crew records a final state. Only passed,
cancelled and stopped tasks release the assignment. A read never reissues work.

The saved checklist uses that same read to link active tasks by plan and step ID,
including the revision each task holds. Next step skips active assignments and
unmet prerequisites. While ownership is unknown, First open step reports checklist
order only. Step details show direct prerequisites, dependent steps, the acceptance
check and the private note. Opening details sends no data to Crew.

Each run keeps the engine session and the first turn id it spoke in; for Claude the turn it
keeps is the prompt's message id, which is what the transcript file records. No run is
admitted while a rewind is under way. Rewinding a Codex thread before a run whose session
is still the thread's, with no handoff waiting and an earlier run in that same session (a
session's first run may have carried a handoff), loads that thread in a short-lived
app-server and sends `thread/revert` with that run's turn, which keeps only the earlier
turns. Rewinding a Claude thread reads the session file by the stored session id, or a named
connection's config dir, and names the nearest top-level assistant ancestor of the run's
prompt, falling back to the last one before it in file order when the file has no parent
links; it rolls back auto-memory writes and carries the point once on the next resume as
`--resume-session-at`, on the thread's next send however late, and a create, a different
session or a changed thread session drops it. The session then goes on, nothing is handed
off, and the event, audit and `RewindResult` carry `native: true`. Files are restored only
by the rewind's own checkpoint step.
Any refusal, a missing turn id or point, a missing or changed session file, or another
engine falls back to the handoff above; `forget_revert` drops a waiting point.

Native Claude fork asks the CLI for a new session with `--resume <id> --fork-session`
and stores the forked session id on the new thread. Forking at a selected turn falls back
to the handoff for now because Claude needs the turn's last included message id.

## What a run changed

A run's change list holds only files a tool named, never what status shows, so a thread
sharing the folder adds nothing. Both ends of each file are kept as bytes in the
database. The new ones are read when the tool ends, which freezes them against anything
later. The old ones come from the moment the gate allows the write, or failing that the
run's start checkpoint. An engine's "started" notice is not used, because it can arrive
after a fast write and make a change look like none. A write nothing reports, such as a
shell script, can be declared with `orbyn_track_files`. With no source, as in a full-access
Codex turn outside Git, that end is `unknown`, which is reported rather than guessed. Links, `.git` and anything outside the
checkout are never read. The limits are 200 files and 32 MiB a run and 1 MiB a file, and
past 512 MiB in all the oldest bytes go while their paths stay.

Reading a change uses only what was kept. A restore puts files back to either end from
those bytes, so it works on one file, outside Git and in a folder other threads share,
where a checkpoint cannot. It needs the thread idle, and a file holding anything but the
run's own two versions is reported as `conflict` and left alone. An added file is removed
by a restore to the start.

## Source control

An explicitly confirmed Git action may leave its commit message, pull request
title or description blank to generate that field from bounded local change
context. Nonempty user text is kept unchanged. Opening, typing, cancelling and
push-only actions never generate text. Every missing field is parsed and validated
before staging, pushing or creating a pull request. Changed branch/base or working
files, revoked project trust and an active run refuse the action after generation;
existing phase receipts still describe any earlier completed effects. There is no
automatic rollback of user work.

Generation never blocks the action. When it fails for any reason about the change,
the model or its reply (too large, unsupported text, a symlinked reference, a
timeout, no model, an unparsable reply), each field still blank falls back: the
thread title for a commit message or pull request title, and an empty description.
Fields generated before the failure stay. The result carries a notice that says
why. A busy, archived, untrusted or changed thread and an engine turned off still
refuse the action. A reply may be bare JSON or one Markdown fence around it. Generation
needs Git 2.40 or later, which honours `GIT_ATTR_SOURCE`; older Git could apply
the working tree's clean filters while the diff is read, so it falls back instead.

Writing uses the selected thread engine and the one-shot model resolved for that
engine ([Text generators](#text-generators)): the per-engine choice, then the legacy
setting, then the engine's small model, then the thread's model. A name the engine
does not list is passed over, never sent, and it never chooses another provider.
Only the guarded Claude one-shot path supports
repository-derived text: an owned temporary folder, empty tools, strict empty MCP
configuration, disabled hooks/cloud MCP/IDE connections and slash commands,
`dontAsk`, and no session persistence. Rejected flags fail without a retry.
The guarded path is a separate driver call (`write_text`); the shared one-shot used
for thread titles keeps its original flags. Codex and unproven drivers never
generate: blank fields keep manual behavior there (a blank pull request title falls
back to the thread title, a blank description stays blank, a blank commit message is
refused). With a writing engine, a typed pull request title is kept and only the
blank description is generated. Pull request context diffs against the upstream
remote's tracking ref (the branch's configured remote, else `origin`) when it
exists, else the local base branch; the staleness check uses the same ref. The
checked snapshot includes the symbolic branch name (a fixed marker on a detached
HEAD), so switching branches at the same commit during generation is refused.
Existing title calls share that model policy; the Codex path is still not qualified as tool-free writing. No credential
configuration or MCP server list is read to implement writing. Prompts and patches
are not saved by the generation audit, which records purpose, engine and model.

The inherited `source_control_writing_style` preference selects repository
conventions, Conventional Commits or custom instructions, and whether to follow
change-request templates. The empty legacy object keeps repository conventions and
templates enabled. Repository mode reads bounded recent subjects and checkout-root
AGENTS.md; custom mode uses only the person's writing instructions. Templates come
from a regular file in the selected base tree, never a remote fetch or a symlink.
Oversized context, unsafe references and malformed settings fail with a manual
path rather than silently omitting required writing context.

Source control uses the installed forge CLI and its login. GitHub uses `gh`, GitLab
uses `glab`, Azure DevOps Services uses `az` with the `azure-devops` extension, and
Forgejo uses `gt` 2 or later for API operations. The legacy `tea` path offers basic
pull request listing, reading, creation, merging, closing and reopening. A matching
active `gt` login can identify a custom Forgejo instance by its HTTPS base URL,
including the port and installation path. Other unknown hosts default to GitHub
Enterprise. Bitbucket operations remain unsupported. CLI arguments bypass the shell.

Settings can check the selected trusted repository separately from CLI sign-in.
Azure checks its organization, project and repository through the extension. A
viewer may be unknown even after a successful read. Forgejo verifies the active
`gt` account, exact instance URL and repository. Neither result promises write
access. A disabled provider receives no probe during this check.

For an otherwise unknown host, the person may pin Forgejo to that origin even
before signing in. The override is stored in local Git config under
`orbyn.forgejo-<sha256 of the effective origin>`. Worktrees share it. A different
origin does not inherit it. Only the exact local key is read, excluding includes
and global config. Clearing the pin restores automatic detection. A mapped host
cannot fall back to `tea`, GitHub Enterprise or the GitHub-only paths in Crew.
The service audits the choice and clears cached PR reads.

Azure and Forgejo pull request details include `forge` and `capabilities`. Callers
can use these fields to show the available actions. Both API adapters read changed
files, commits, discussions and checks and support reviews, reviewer and label
changes, and manual merges. Azure additionally supports thread replies and
resolution, draft changes and likes. Azure shows PR status and policy
evidence separately from the decision to merge. A missing local Git object can
leave an Azure change without patch text. Forgejo uses issue comments and review
comments and does not expose thread resolution or draft conversion. Neither
adapter schedules automatic merges. Source branch deletion can be requested as
part of a manual merge.

Forgejo checks explicit issue dependencies on the PR detail page and again before
submitting a merge. An open dependency blocks the merge. If any page fails to load,
including a 404, Orbyn reports unknown readiness and refuses to submit the merge.
A reported conflict still takes precedence. A reference in a comment such as
`Refs #1` does not create a dependency.

An Azure policy can link to a pipeline build. Orbyn checks the repository, project,
PR merge ref and merge commit before linking to the build. Logs and retries stay in
Azure Pipelines. An optional policy carries `blocking: false`. A shared build inherits
that flag only when all linked policies explicitly mark it optional.

For failed Forgejo Actions jobs, Orbyn checks the run event, repository, PR, commit,
job and attempt before offering logs or a retry. The browser run number and job
position differ from the API IDs. Forks, external checks and hosts without this
evidence retain their links. A manual update of a writable same-repository branch
uses a merge and verifies both commit parents afterward.

Publishing to these two hosts requires a trusted checkout with a committed branch
and no `origin`. For Azure, choose an organization URL and an existing project.
A private request requires a private project. Allowing public projects also
accepts private projects and never changes project visibility. For Forgejo,
select the active personal account at the exact instance. Orbyn verifies the
account and the new repository's visibility and URLs. Git uses its own credentials
to push the selected commit and configure tracking. If creation succeeds but
pushing fails, inspect the repository and local remote before retrying.

Crew goals can create or verify an active Azure draft without auto-completion.
Forgejo requires an existing open, same-repository PR and `gt` for verification.
These goal checks do not establish eligibility for the Crew merge queue.

The base pull request list includes the forge merge time when known and never waits on the details call below. A row's `checks` (total,
passing, failing, running and up to 20 failing names) are counted from the check data
that call already carries; a check run counts as running until it is `COMPLETED`, then
`FAILURE`, `CANCELLED`, `TIMED_OUT`, `ACTION_REQUIRED` and `STARTUP_FAILURE` fail,
`SKIPPED`, `NEUTRAL` and `STALE` count only in the total, and a commit status of
`PENDING` or `EXPECTED` is running. `checks_state` is derived from the same counts.

The rest comes from `POST /api/pulls/details`, which the caller makes after it has shown
the list. The body names the listed rows (`project_id`, `number` and the row's
`updated_at`) and may set `fresh`. The answer holds, per row, `created_at`,
`requested_reviewers` (users and teams), `comment_count` (conversation comments plus
inline review comments) and `viewer_review_state` (the signed-in login's latest review, or
`none`), plus optional `approval_count`. GitHub's count is the number of `APPROVED`
states in `latestOpinionatedReviews(first:100,writersOnly:true)`, the latest opinionated
review per user with write access, so it counts what GitHub's merge box counts. It is known only when the connection has an integer `totalCount` equal to
the node count, explicitly has no next page, and every node has a known review state.
Missing, malformed or truncated connections leave the count absent; a complete empty
connection proves zero. An error under a pull alias still withholds its whole row.
GitHub answers all of a project's rows with one batched GraphQL request, which
also names the viewer, so the review state needs no other call. Each of the
`reviewRequests` and `latestReviews` connections is read up to 200 entries: the
batched request's first page of 50, then at most three follow-up rounds. One round
is one request that carries a 50-entry page for every connection still naming a
page, so a connection that needs three more pages takes part in three rounds. The
pages are merged in cursor order, and a name a page repeats keeps its first place,
so `requested_reviewers` and `viewer_review_state` cover a busy pull request. A
connection still naming a page after that cap, one whose page could not be read
whole, or one left unread when a follow-up round failed or the read's 20-second
budget ran out is absent, never a short list. A follow-up error withholds only the
connection its path names; an error whose path names the pull request alone
withholds both. A field is absent when unknown, never zero or partial. A row is
left out whole when its project cannot be read, its returned object has no known
fields, its own batch yields no data for it or its forge has no details; only
GitHub has them.
The comment count is known only when the review connection is complete: at most 100
review nodes, no next page, a matching total count, and valid nonnegative component
counts whose sum fits the wire count. Incomplete, malformed or overflowing counts
leave that field absent while other known row facts remain available. No extra pages
are fetched to count comments.
Repeated rows count once, at most 100 rows are read per request (later ones are ignored),
and a project is asked in queries of at most 25 rows, so one failed or partly erroring
query costs only the rows it did not return.

Details known for a row are reused while its `updated_at` is unchanged (it moves with every
comment, review or request) and for at most 10 minutes, so scheduled and background refreshes
ask only for new or changed rows, and for none when every row is known. A refresh the person
starts sets `fresh` and asks again for every row. If GitHub's rate limit is spent, the answer has
no details, `paused` names every withheld field as it appears on the row (`created_at`,
`requested_reviewers`, `viewer_review_state`, `comment_count`, `approval_count`), and details are not asked
for again for 2 minutes, `fresh` included. `ForgeStatus.viewer` is the login the CLI is
signed in as, read on each `GET /api/forges` rescan. Pull request reads (the lists, a pull
request's detail, checks, comments, timeline, files, revisions and stack, and the reviewer and
label candidates) answer from the last known value and take `?refresh=1`; any write to a pull
request drops what was kept for it ([Instant reads](#instant-reads)), except a viewed mark: the
files read already kept takes GitHub's new state, so no second forge read is needed to show it.

A source-control host is turned off for this computer with the global
`disabled_source_control_hosts` preference, a list of forge ids (`github`, `gitlab`,
`azure`, `forgejo` and `bitbucket`). `GET /api/forges` still lists every host, with the
installed, signed-in and account state its CLI reports, and each row carries `enabled`.
A disabled host is refused for publishing and for opening, commenting on, merging,
closing or checking a pull request, and for a pull request read that asks its CLI,
with the host's own name in
`GitHub is turned off in Settings > Source control.`. The list is machine-local and
never syncs, and it is applied when the list is read, so a change takes effect without
a rescan.

The detail page keys its extras read by the selected project, number and loaded pull
revision. Local mutations and manual retries force a fresh extras read; an older
request cannot replace a later read or another selection. In the approved detail,
a known count replaces `Approved` in the Review row and approved banner. The merge
hint combines it with `No conflicts` only when the approved state and that conflict
result are both known. Unknown counts retain the existing words. Counts never
change review state, page-state precedence or merge eligibility.

A git action runs commit, push and pull request in order, logs each phase as `CUSTOM
git.phase`, and stops at the first failure; earlier phases stand. These are the
user's own commands, so unlike Orbyn's internal reads they run commit hooks. All of
it needs a trusted folder, and writes wait for the thread's run to end. Like the Git
runner, every forge CLI call owns a process group or Windows job: helpers the CLI leaves
behind stop when it exits, when the call is cancelled and when
the service stops. Every forge write is audited before it happens. A stack is the chain of open pull requests whose
bases are each other's heads; a stack action works from the bottom and stops at the
first failure. Bulk close carries on past a refusal and reports each number.

The explicit VCS methods beside the branch routes are `Local`: `POST
.../vcs/refresh-status` reads the checkout's branch or detached HEAD, HEAD, tracking
ref, ahead/behind and working-tree counts now, and drops the explorer's kept list and
letters for the project so its next read is Git's too; `POST .../vcs/refs` creates a
branch at an optional start without switching (the reference client's `createRef` is
separate from `switchRef`); `POST .../vcs/refs/switch` moves the checkout to an
existing ref; and `DELETE /api/projects/:id/worktrees/:worktree` removes one worktree
it made (the reference client's `removeWorktree`). A folder outside Git is `400` for
all four, and the removal needs the person key: it deletes files, so only a linked
worktree under the project's sibling `<repo>-wt` root with no thread working in it is
removed. The removal is refused, with no paths in the error, when `git status --porcelain
--ignored` lists anything in the worktree (modified, untracked or ignored files such as
`.env` and build output), because `git worktree remove` without force still deletes
ignored files. Commits and branches are never touched.

Linked pull requests are polled every two minutes, and a refresh links the open pull
request of the checkout's branch. A link and its watch are kept per thread, repository
and number, so two repositories can both have a #12, and a pull request's own linked
threads are the project's threads that linked it. A watch route names the repository with
`?repo_id=`, absent meaning the thread's primary repository, and a watch pass reads each
watch in its own repository's worktree.
`GET .../pulls/:number/breakdown` counts its changed files by change kind from the
same rows `/files` serves. For Azure and Forgejo through `gt`, both reads fetch a fresh comparison. A merge settles the thread when
`on_merge` is set and the thread has not opted out. A watch wakes its thread, through the queue, when a
check fails, all checks pass, the branch starts to conflict, or someone else comments
or reviews; the viewer's own comments are not news. It ends at a merge or close, after
10 wakes in a row that bring only comments, after 8 failed reads in a row, on an
unlink, or when the thread settles or archives. A subagent thread cannot watch.

**Watch this step.** A person can instead opt into observation of checks on a
linked pull request, optionally binding one open step of the originating thread's
accepted plan. This shares the two-minute poll and its preference. It cannot
enqueue a turn, including when comments arrive. Each card belongs to one thread,
repository, pull request and head. A read error cannot clear a failure. Only
current evidence can authorize opening the review flow, and starting a task
still requires a separate human action. Closing the main window leaves the
service running. A sleeping or stopped host cannot observe intermediate changes.

Migration 126 stores a pending card and its observation together. Earlier
watch previews used 121 after plan revisions and handoffs, 123 after goals,
plan revisions, handoffs and continuations, 124 after Futures, and 125 after
thread parent attribution. All upgrades preserve watch rows and timestamps while
installing missing migrations. A local read
publishes pending snapshots by card ID under the SQLite writer lock. A restart
can repeat delivery without duplicating a card. A newer head supersedes the old
card. On the same head, outstanding failures remain until matching passes cover
each source and check identity. Redacted labels are for display only. Three
unavailable reads mark coverage degraded and eight stop the watch. Revising the
attached plan pauses the binding until the person selects a current step or
checks only. Closing or merging a PR retires even a paused binding. Secondary
repositories show evidence without starting a task in the primary checkout.

Viewed-file marks are GitHub's own on a GitHub pull request. The files read asks GitHub's
GraphQL `files` connection for every changed file's `viewerViewedState`, so GitHub's state is
what it shows; a mark or unmark made here runs GitHub's `markFileAsViewed` or
`unmarkFileAsViewed` mutation through `gh`, audited as `git.pull_viewed` before it happens,
and the files read it already kept carries the new state, so the box does not wait for another
forge read. A mark GitHub refuses is kept by this service and the route answers
`502 viewed_unsynced` saying GitHub did not save it; the files read keeps showing that mark,
with `viewed_synced` false, so it is never lost and never mistaken for GitHub's. When GitHub's
state cannot be read, the service's kept marks stand in as before, and a forge with no viewed
files of its own keeps them, with `viewed_synced` false.

On Azure DevOps and Forgejo through `gt`, local marks belong to a verified provider
account and comparison. The service hashes the project, local repository, instance,
remote repository, PR number, viewer ID, source and target refs and commits, plus
the iteration and merge base on Azure. This versioned digest is the repository key
in `pull_files_viewed`. The service ignores older, unscoped marks on these providers.
Azure verifies the creator GUID of a PR returned for `--creator me`. Forgejo verifies
the numeric ID from `/user` against the selected login. Without that proof, such as
an Azure viewer with no authored PR, files remain readable without marks or a
`viewed_scope`. A write re-reads the comparison and account, checks every requested
path and compares the echoed scope with the new digest before changing local state.

The web queue never reads files per row. It expands failed checks on demand, and only
shows Ready to merge when checks pass, approval is present and the forge reports
`mergeable`. A missing answer is not a successful check. Opening Files changed uses
the detail page's read, scoped to the current head. When the reported file count
disagrees with the list, the page offers Retry and withholds completion. Continuing
a review opens and focuses the first unviewed file in the filtered order. Focus
never writes a viewed mark or approves the pull request.

A review guide is an agent's stop-by-stop reading order for one pull request, also
this service's own. Orbyn does not generate it itself: writing a guide starts an
ordinary thread in the project root, linked to the pull request, whose first message
asks the agent to read the change through the forge CLI, change nothing, and call
`orbyn_pull_guide_write` with the head commit. The write goes through the approval
gate like any other tool effect. Starting one is refused while the project's
`review_guides_enabled` preference is off. The project's `review_guide_instructions`
are appended to that message, and the thread runs on the asked model, else the
project's `review_guide_model`, else the engine's default. A guide naming an older head commit than
the pull request is shown as not covering the newer commits; nothing else checks it.
Asking about one stop opens a new thread in the project root and hands the stop back
as that thread's composer draft; nothing is sent until the person adds a question
and sends it.

A Jujutsu checkout that is not colocated with Git (a `.jj` folder with no `.git`
beside it, found from the thread's folder upwards but never above the project
folder, so a project inside a larger jj repository is not read as it) is a non-Git project, read
through the person's installed `jj`; Orbyn ships, links and installs no jj, and a
missing `jj` is `422 unsupported`. It reads the working-copy change (`jj log -r @`
with a fixed template) and its diff (`jj diff --git -r @`, jj's built-in Git
format, so no configured diff tool runs), always with `--no-pager`, no colour and
the file monitor off. Like any jj command this snapshots the working copy into jj's
operation log, so it needs a trusted folder. That is the whole jj surface: the
worktree diff scope and `GET /api/threads/:id/jj`. Commits, bookmarks, worktrees
(jj workspaces), checkpoints and forge actions stay Git-only; a colocated checkout
is a Git project.

A background clone is a job kept in memory until the service stops. Its staging
folder removes itself when the job is cancelled. An SSH URL the server refuses is
tried once over HTTPS, and the job says so.

## Terminals

A terminal on Windows opens a native `pwsh`, then `powershell`, then `ComSpec`. `SHELL`
is ignored there. Its shell's module analysis cache is pointed at Orbyn's own data folder
(`PSModuleAnalysisCachePath`), so PowerShell cannot write `Microsoft\Windows\PowerShell` into a
project checkout. A thread holds up to 32 terminals, each with 5,000 lines and 8 MiB of scrollback kept
here. Terminals sharing a `group` are a split. The `main` terminal is what a plain
socket opens and a terminal-tier run uses, and a plain one nobody returns to closes
after a minute. Named terminals stay until closed. Settling or archiving closes them
all. `?observe=true` attaches read-only: input and resizes are dropped. Fish starts
with `no-query-term` so it does not wait on terminal replies.

On Linux, a thread shell opened with `?browser=true` and no configured `BROWSER`
gets a private helper. For a named shell the creation POST must opt in too. It accepts HTTP(S) links without credentials from that shell's
process session. Only the current writable terminal socket with `browser=true`
receives a `browser.open` text frame with the URL, thread and terminal IDs.
Terminal bytes stay binary. Requests never replay to a reconnecting viewer.
The client checks the service and thread before opening the link in the chosen
browser. Windows and macOS keep native command handling. Ordinary clickable
links still follow the browser preference on every platform.

Tools and connectors are read-only. `GET /api/threads/:id/tools` and `GET /api/engines/:id/tools`
(`?refresh=1` asks the engine again) return `EngineTools`: groups
`builtin`, `orbyn`, `mcp`, `connectors`, `plugins` and `skills`, each with entries whose state is
`ready`, `starting`, `needs_sign_in` or `failed`, and `not_reported` naming the groups the engine
cannot report. A group an engine does not report is left out, never shown empty. Claude Code is asked
with `claude mcp list` in a neutral folder (it starts the servers it checks, so a project's `.mcp.json`
must not run for a page view) and the thread's last `engine.tools` event supplies what only a run
reports: plugins, built-in tool names, Orbyn's tool count and skills. The frame alone under-reports,
because a run that passes `--mcp-config` lists only that server at init. Codex is asked on a short
app-server with `mcpServerStatus/list`, `app/list` and `plugin/list`; the app and plugin lists are very
large, so they are reduced to names, states and short descriptions inside the driver, apps to those the
person can reach and plugins to the installed and enabled. Only names, states and short reasons leave the
engine's reply: no address, token or request body. Both checks run in a neutral folder, never a project's, so no project config or server starts for a page view.
Each driver keeps its engine-wide answer for 30 seconds and shares one read between callers, so opening
threads does not start `claude mcp list` or a Codex app-server each time. The routes answer from the last
list at once and ask again in the background, keyed by engine, thread and what the thread's last run reported. A check that fails, or comes back
with an error, returns the last good list marked with that error, and `error` is never set just because a
group is absent. There is no per-tool switch:
the engine decides what is enabled.

The engine console (`POST /api/threads/:id/console`) opens the engine's own
interactive CLI, unmodified, in the thread's `engine-console` terminal on the session
Orbyn's runs resume: `claude --resume <session> --permission-mode default|plan`, from
the folder Claude's runs use (the checkout, or the library for a session begun there) and with `--add-dir` for the other, or
`codex resume <session> --sandbox <run sandbox>|read-only --ask-for-approval on-request
--cd <checkout>`. The thread's model follows with `--model`. The program is the one runs
use, an instance's override included, resolved through `PATH` and Windows shims and
started without a shell; a session or model that could read as a flag is refused. The
engine's own login and permission prompts apply: Orbyn reads no credential and nothing
the console writes, and its approval gate and full-access modes do not reach it. Other
engines have no resumable console and are refused with `422`, as is a thread with no
session yet. The console owns the session while it runs: opening one is refused while
a run is active, and while it is alive every run admission, queue drain and preparation
retry is refused with `409 console_open`. Both checks take the workspace admission lock.
A second open returns the live console. Queued messages wait for the next send or
resume after it closes.

A viewer attaches to a terminal ID and its process creation timestamp. Rerunning
an action preserves the tab's stable ID but replaces its process; the viewer
reattaches even when that tab stays selected. Ordinary metadata refreshes preserve
the existing connection.

Child exit does not close a terminal's output socket. The PTY reader records
natural output completion only after its last scrollback and broadcast append;
the socket drains queued chunks before closing. Late observers replay the retained
scrollback and close when that stream has ended. Writes and resizes require a live
direct child and an open output stream; draining retained output grants no input
authority, and observers remain read-only. Broadcast overflow retains the
bounded latest chunks and emits an internal diagnostic, not a complete-history
guarantee. Explicit terminal close or thread cleanup ends observation promptly
even if an inherited PTY descriptor delays EOF. Process termination retains its
existing process-group/job ownership; detached descendants are not newly claimed
by this output fence.

`GET /api/threads/:id/terminals/:terminal/output/events` is the read-only output
subscription: the retained output first as `snapshot` frames, then each live chunk as
`chunk`, then `ended` when the output ends, so the stream closes by itself. It reads the
same PTY broadcast the socket reads and pushes rather than asks; a client that falls behind
gets `overflow` and connects again for the retained output. Text is UTF-8 with a character
split between reads carried to the next frame, and bytes that are not text read as U+FFFD,
as `TerminalScrollback` does.

On Windows, direct-child completion retires the retained ConPTY master on the
child waiter thread. Retaining that handle would otherwise keep its output pipe
alive while observers wait for EOF. The independent reader continues draining the
final console frames and alone records natural output completion. Console teardown
runs outside the master lock; it can block on drained output on older Windows.
Closing this owned console may also terminate still-attached console descendants
when the direct child exits. Unix keeps its existing inherited-PTY lifetime. This
is the supported legacy ConPTY lifetime contract, not a claim of byte-identical
native reference timing. Microsoft's [ClosePseudoConsole contract](https://learn.microsoft.com/en-us/windows/console/closepseudoconsole)
requires output to keep draining during teardown. Its newer
[ReleasePseudoConsole API](https://learn.microsoft.com/en-us/windows/console/releasepseudoconsole)
requires Windows 11 24H2 or Server 2025 and is unavailable on Windows Server 2022.

Project configuration reads preserve the registered canonical checkout as authority;
a checkout replaced by a symlink before the request cannot redirect that root.
Only fixed root filenames are considered, with `orbyn.json` before `t3.json`.
Directories are skipped; a present malformed, oversized or aliased first file
reports a problem and cannot silently expose the next file. The read-only open
rejects symlink/reparse aliases, verifies the actual handle's exact expected path
and regular-file identity before bytes, probes at most 256 KiB plus one byte,
then verifies that handle again before parsing. Unix read opens are nonblocking,
so a regular-file-to-FIFO race cannot wait for a writer. These path checks do not
claim arbitrary hardlink provenance or make concurrent filesystem contents atomic.
The parser consumes already checked text and never writes project configuration.

The project file is `orbyn.json`, or `t3.json` when a repository already has one, at
the checkout's root. Orbyn only reads it, and a bad file is reported and never half
applied. A script runs in its own terminal through the login shell, or `cmd /C` on
Windows. The command comes from the effective saved script list, never the request,
and it needs a trusted folder. Scripts resolve Project → Environment → actual
thread-checkout file → Default. An explicit empty list suppresses inherited scripts;
Inherit removes that override. Both script menus, explicit execution and worktree
hooks use this same resolver. The scripts response keeps the actual file content in
`file` and exposes the effective list separately in `scripts`; settings never rewrite
the file. Opening a script terminal preserves its selected tab while the terminal
list refreshes. Malformed files block execution, and script lists require unique nonempty
names and nonempty commands. The action editor preserves a named script's
role and options when editing its command. Every saved action list, for the
environment or a checkout, writes a `project.actions.save` audit row in the same
transaction and before the write: the scope (`all_projects` or the project id),
whether it reverts to Inherit, and each action's id and name. Commands are not copied
into the audit log. Running an action is audited as `script.run` and opening a file in
an editor or file manager as `file.open`, each before the effect. Both manual script menus open a new
Browser tab after successful command launch when `auto_open_preview` is enabled
and `preview_url` is set. The existing preview API validates the URL and owns its
browser process. The new tab is selected without replacing another page; preview
failure is reported separately from the already-started command. A late preview
response does not switch surfaces after the user navigates to another thread.
The version-fenced settings API also accepts targeted action add, update and
remove operations. Each selected checkout starts from its own effective list;
adding to Mixed actions preserves every member's other commands. Duplicate names,
missing edit targets or invalid commands reject the whole group. The same membership
and row revisions fence these edits; project files and unselected project overrides are
not rewritten. An update preserves unknown fields on the selected action.
The settings action form edits names, commands, icons, setup/wait/settle flags and
preview options through these operations. Environment defaults, logical groups and
physical project dialogs use the same version-fenced writer. A Mixed group offers
Add action without treating one checkout's list as the group's list. A failed save
keeps the draft and reports the error; closing the form does not imply a successful
write. The Name field receives focus after the native modal enters the top layer.
After closing the form, focus returns to its opener once the refreshed controls
are enabled; renaming or deleting the opener's action returns focus to Add action.
Deletion requires confirmation. An action's optional `id` is independent of its
editable name and command. Readers derive a deterministic SHA-256 identity from
the exact legacy name when it is absent, without writing project files or stored
lists. New targeted saves materialize the ID; an edit preserves the observed ID
across renames and rejects a request to change it. The same named legacy action
has the same derived identity across checkouts, while names that collapse to one
display slug remain distinct. Explicit IDs must be unique within a list and
contain 1–128 ASCII letters, digits, hyphens or underscores.
Manual terminals use the validated ID rather than a simplified display name, so
running similarly named actions cannot replace each other's terminal or process.
This is an additive reader/writer expansion with no database backfill or schema
change. Existing writers may still replace a whole list, and legacy data remains
readable; targeted editing is the identity-preserving operation. The data-directory
lock continues to admit only one Core writer. Scoped settings expose derived IDs
in the editable action value, while raw environment/member/override layers still
form the revision digest; reading the editor does not backfill stored lists.
The run endpoint accepts exactly one saved action ID or legacy name. Both paths
resolve the current effective command in Core and check folder trust before spawning.

The action editor's Keybinding field captures the environment-wide shortcut for
`script.<id>.run`. The existing keybinding file remains its owner. Core serializes
its read/modify/atomic-rename writers so unrelated concurrent edits survive;
external manual file edits do not share that writer lock. Saving action metadata
and saving the shortcut are separate effects. If the second fails, the action
remains saved, the form becomes Edit Action and retains the shortcut draft. A retry
updates that action rather than creating a duplicate. Removing one project's action
does not delete its environment-wide binding, which other projects can share.

Only this thread's available action commands register handlers. While its catalog
is still loading, a pressed action shortcut resolves that ID through a fresh Core
read. A route epoch cancels delayed work on navigation or unmount; modal dialogs
and repeated keydown events cannot launch actions. Terminal key reservation uses
the dispatcher's live focus and `when` context plus the active thread's handler
eligibility, including its pending catalog reader. Plain action keys remain terminal
and text input keystrokes. Menus and shortcuts share execution, select the resulting
terminal and then apply preview options. Terminal selection is transient viewer
state and never an authority to run a command. Complete action parity still needs
final integrated native/Windows qualification.
The first `run_on_worktree_create` or
`run_on_settle` action runs in its worktree; later matching actions are not run.
Setup has its own terminal, distinct from manual execution, and each settle gets
a fresh terminal. A setup's `async` defaults to true. The first admitted turn waits
until its captured setup is started; `async: false` also waits for exit code zero.
Engine title generation follows that same gate. Startup failure or unsuccessful
synchronous setup fails the first turn; an async exit does not block it,
and a later explicit user message does not implicitly execute project code again.
The thread view shows the setup as a card: starting, running (saying when the first
turn waits for it), finished with its exit code, or stopped. `stopped` means it
ended with no exit code, by a cancel or a service restart. Its Output button selects
the setup terminal, and a successful setup's card leaves after a few seconds. Cancel
stops a setup this service is preparing or running, kills its process tree, is
audited as `setup.cancel`, and is not a run cancel: a synchronous setup then fails
the first turn as an unsuccessful preparation, which keeps its Retry, while a
cancelled async setup leaves the thread free. Cancelling a finished or stopped
setup changes nothing; a thread with no setup is `404`. An async setup's exit is read from its process; only the
waiter of a synchronous setup records an exit.
Failed preparation keeps queued messages held, including messages added after the
failure. A later user turn does not release that hold, and queue resume or automatic
restart/limit continuation cannot bypass it. The failure's timeline Retry control
uses its run identity to retry the captured preparation, original prompt and
attachments, engine instance and model/effort/options selection. Core admits a
fresh attempt without changing terminal run history;
a normal prompt never retries project code. An active run, stale failure identity,
untrusted project or missing legacy capture rejects retry before a process starts.
The complete capture is compared again in the admission transaction. A fresh
catalog must validate the saved selection before project code starts; a missing
non-custom model or catalog error refuses retry. The captured provider is checked
again under engine admission, with no current-provider or fallback-model substitution.
Claude, Codex, ACP and terminal drivers check their effective local executable with
the existing Windows-aware launch resolver before setup and under admission. This
check starts no version, sign-in or project command; named instances check their
resolved program override. Endpoint drivers have no local executable. This proves
known launch availability only: runtime and endpoint failures can still occur.
The current thread's selection and remembered engine choices are preserved. Runtime
permission and plan policy come from the thread's current transaction snapshot,
never from the old capture. A queued first turn captures its applied selection and
attachments in the same transaction. Duplicate requests lose the same atomic
admission fence. A retry's engine turn
waits for its setup, including exit zero for synchronous actions. Only successful
preparation releases queue holds owned by that attempt: process start for async
actions, exit zero for synchronous actions. Pre-existing user holds,
holds from a later run, repeated failure and cancellation remain held. Explicit
queue resume/send-now clears preparation hold ownership; failure still gates
admission. Every preparation attempt has a unique terminal identity, checked with
the writer epoch before recording completion or releasing owned work.
The admitted run records the captured provider. Session resume and session writes
require exact provider ownership, including named instances of the same driver.
A retry across providers starts a fresh session with a read-only shared-conversation
snapshot from the committed log boundary, using the existing 16,000-character
handoff collector. This snapshot belongs to the run; it neither consumes nor clears
the current provider's pending handoff/session. Session-loss recovery cannot reset
another provider's state. Successful completion clears only its own handoff context.
Cancellation and setup process creation share one owner lock; cancelling first
prevents a later spawn, and cancelling a blocked synchronous turn kills its setup
process. Each cancellation and dropped wait guard checks the bound run, so an older
attempt cannot cancel a newer retry. After an async setup starts, stopping or force
stopping its model turn leaves that setup running; thread/app cleanup still owns it.

Schema 18 adds `thread_setup` with a cascading thread foreign key. Its preparation
marker and thread commit in one transaction, before clients can admit a turn.
Registration failure and early returns close that marker. Process handles stay in
Core, with no detached setup waiters. A normal shutdown preserves known completion
and records unfinished work as failed; an already-started async action remains
nonblocking. Restart fences old pending writers before admission.
Existing threads receive no marker and never execute setup retroactively. Older
cores reject the newer schema before changing persistent data; rolling back requires
a database backup from the older schema, not an older writer against the newer database.
Schema 19 adds the serialized captured setup, first prompt/attachment IDs, engine
instance and model selection, bound preparation run, per-run retry/context metadata
and per-message preparation hold owner. New thread creation captures
the effective command; first admission captures input in its admission transaction.
No command is reconstructed for schema 18 rows with a null capture. Their existing
fence remains effective, while preparation retry is unavailable. Core's data-directory
lock still permits one service writer, migrations run transactionally and old binaries
refuse newer schema versions before opening a writer. A crash during synchronous
preparation closes its bound run as a preparation failure without requeueing a
second copy of its input; restart preserves the capture and requires explicit Retry.
Epoch and terminal fences reject delayed completion from the previous process.
Only disposable fixtures qualified this migration; owner databases were not opened
or migrated. Recovery uses the current writer or an older-schema backup, never an
older binary against schema 19.
Moving or deleting a thread clears its setup and closes its old terminals/previews.

## Crew activity records and verification

An unattended Time Machine job may run historical project code only for a trusted
project with active autonomous or continuous maintenance and exactly one explicit
Time Machine grant in `allowedTools`. Select `time_machine_node_test` for Node checks
or `time_machine_cargo_check_and_test` for offline Cargo checks. These profiles run
the project's tests in a disposable checkout, which is not a sandbox. Generic tool
permissions do not opt in. A clean Git replay without passing build and test evidence
is blocked. A Git conflict is a completed incompatibility finding, with no claim that
the reconstructed tree passed tests.

An explicit job must resolve its own target. A revalidated feature links to a
Reality run through `reality:<run-id>` in its bound check IDs. An escape alone
does not establish a Bug Immunity rule or component. A confirmed fix needs
`<rule-id>:<component-id>` for that evaluation. Missing bindings block the job.
A change to the voice session source can supply this binding when the current
commit changed its tracked blob and exactly one proposed or active ownership
rule validates for that source revision. Only supported, tracked target files
within policy scope receive provisional checks. Without a rule, the producer
can propose one only if both the guarded handoff and its stale-driver redial
regression test appear together in the committed change and both paths are
allowed. A proposal makes no claim that the new test passed. The hook never
reverses a rejection or adopts a rule.
Scheduled revalidation can choose an eligible target when none was requested.
The worker claims pending work only while its saved policy version, trust,
quota, quiet hours and remaining budget allow it. Time spent on failed and
blocked attempts counts toward that budget.

After restart a person can acknowledge an uncertain effect with the job key on
the resume request, or discard it with the job key on revoke. The policy change,
audit and selected receipt commit together. Both choices retire the interrupted
attempt as cancelled. Only acknowledgement confirms its receipt. Neither action
verifies behavior, replays work or resolves other uncertain receipts.

In the trusted local Activity view, All keeps the run list mounted. Each of the
five supporting records loads on expansion. Closing a record or changing projects
cancels its read. The [Activity frame](https://github.com/orbyn-dev/orbyn-designs/blob/05e41efa/artifacts/engineer-designs.html#crew-activity)
tracks Continuity, Workspace access, Always-On, Compare evidence and Feature health.

Crew lesson and skill proposal reads use pooled readers. Deleting a lesson hides it
immediately. Only Undo can still retrieve it during the next ten seconds. Lesson
and proposal writes and periodic lifecycle ticks purge expired deletions, recording each
`crew.lesson.purge` audit entry and remembered fingerprint in the same transaction.

A new open CI failure, design drift or dependency observation challenges matching
features and evaluates the connected routine roots. Current challenged decision
evidence also feeds matching routines. Live drift producers feed the same selective
maintenance transition: `sem_impact` affected files from Team planning and the
`sem_impact` tool, dependency updates (recorded as a `DependencyCompat`
observation with ecosystem manifest paths), and design-frame change reports posted
to `POST /api/crew/projects/:id/maintenance/design-frames`
(`Core::record_design_frame_change`). The design-frame route validates bounded
frame ids and revision, marks matching watched features `AtRisk`, records one
`DesignDrift` observation per frame, and routes connected `DesignChange`
routines; a recorded `DesignDrift` observation feeds the same features and
routines. No automatic design-repository watcher is wired. A dispatched receipt
executes its bounded deterministic action (drift marking, bounded repair proposals
or feature revalidation) without an LLM and records `completed` or `failed`; actions
that need a live browser runner, reviewer run or prepared branch record `failed`
with a skipped audit reason instead of claiming completion. It never grants
permission or launches a worker. Pending approval and quiet hours stop traversal
before descendants. A quiet-hours skip audits only and writes no 7-day dedup receipt,
so the same revision dispatches once quiet hours end. A person approves a paused
receipt through `POST /api/crew/projects/:id/routines/:routine_id/approve`, which
executes that step and continues linked steps behind their own gates; `/link` wires
a next step with the same static cycle rejection. The Return Briefing carries only
actual `PausedForApproval` receipts (`pausedRoutineReceipts`).

A person registers a watcher without asserting a verified revision. After a stored
checks gate the verifier matches the project, brief paths and check IDs. A clean
checkout at the same nonzero commit before and after checks is required. Failure
of a bound check can trigger a bounded repair proposal. Every allowed
`request_bounded_repair` atomically increments the per-revision attempt and records
an open durable proposal, surfaced as a Needs you `repair_proposal` Inbox item;
passing revalidation closes open proposals. The watcher toggle has one atomic batch
route (`POST /api/crew/projects/:id/maintenance/watcher`) so pausing every watcher
cannot race per-feature writes. Recovery requires every bound check to pass and
links back to the stored evidence.

Return Briefing keeps its original end-to-end method (`crew_return_briefing_original`)
as the independent fallback and adds a registered Kernel read beside it. The original
retains the Crew Preview and trusted-project gates and its own store read order, and
reuses the pure snapshot aggregation. The Kernel plugin is the project-scoped typed `crew.briefing.read.v1` query;
the host checks Crew Preview and project trust, issues a project scope, a narrow
`BriefingReader` (the same seven store reads for one project) and one host timestamp, and
the handler loads the snapshot and passes it to pure `read::aggregate` to build the wire
value. `aggregate` takes no clock, database or environment of its own.
`Core::crew_return_briefing` selects the registered path only when the trusted local
default selection (`CoreConfig::kernel_reads` selects both pilot reads; `ORBYN_KERNEL_READS=legacy`
clears it) routes it through the registered query; it falls back to the original only when the
registered path is unavailable, fails internally or is cancelled by shutdown, and never
retries an authorization or domain refusal through the original. A failed/blocked/disabled plugin leaves other
reads and the original working. The Activity card renders `ProjectReturnBriefing` directly (the
static frontend contribution map was retired); no route, schema, write, model call or visual change
is introduced.

The Kernel is compiled first-party code inside the daemon: there is no dynamic loading, second
process or third-party plugin runtime, and trusted compiled plugins share the process privileges
rather than running in a sandbox. `Cargo.toml` builds the release profile with `panic = "abort"`,
so panic containment (`Failed`/`Unavailable`) is unwind/dev-test-only; a release plugin panic in a
factory, handler or `Drop` terminates the process, so all three must stay panic-free (locks and
waiters drop before `Drop`). A `legacy` selection clears the
selector and skips Kernel registry construction entirely. A registered-path fallback logs a warning
and re-checks the original gates. `invoke_with` adds per-request cancellation and deadlines, and
`Registry::shutdown` is a `draining -> stopped` barrier draining in-flight calls before disposing
ready plugins outside locks. Adding a first-party
capability is documented in [kernel-plugins.md](kernel-plugins.md). The registry builder refuses duplicate
identities, unknown or cross-scope requirements, dependency cycles and dependency chains deeper than 64
plugins; validation and activation do not recurse over unbounded graph depth.

Only the two pilot reads are compiled into the shipped registry (`crew.briefing.read.v1` and
`thread.plan.read.v1`); the 17 default-off experimental read queries, the bool-only
integration adapter registry and the unused ProviderAdapter usage helpers were retired in the
consolidation (#3808), and the plugin catalog no longer projects kernel plugin ids or client
views. All `ORBYN_KERNEL_*` startup selectors
are read through `orbynd` `config_env.rs` into `CoreConfig`, including `ORBYN_KERNEL_CONTEXT`,
`ORBYN_KERNEL_DRIVERS` and `ORBYN_KERNEL_PROVIDERS`; a wildcard read selection with legacy
context keeps the wildcard. `Core::shutdown` also shuts down the engine driver-factory and
provider-adapter registries.
On the web side, Settings sections resolve through one compiled table and sidebar, palette
and composer contributions always render through the contribution host; the duplicate legacy
fallback maps and surface mode switches were retired.

## Settings and maintenance

Rescanning a Crew project refreshes its proposed roster, stack and checks while
preserving its work mode and nullable default thread mode. An absent thread mode
follows the global setting. An explicit Team or Solo choice survives a change to
that setting, even when the two values matched at the time of the choice.

Animated disclosures clip their content without owning an internal scroll offset.
The settings pane owns scrolling; focus and scroll-into-view during the 200 ms
height transition must not move a control inside a hidden scroll container between
pointer positioning and activation. Fixed provenance popovers retain their own
viewport placement and scrolling.

`ServerSettings` holds lifecycle and pricing. Everything else is in a fixed catalog of
preferences, each with a default and a shape: an unknown key or a wrong shape is
`400`, and a change applies all of its values or none. A preference resolves project,
then environment, then the actual project file where supported, then default, and only those marked `project_scoped` can be set per
project. The catalog holds no secret: provider environments and tokens stay out under
rule 1. `disabled_engines` is enforced when a thread is created, and custom, hidden
and reordered models apply in `/api/engines/:id/models`, while `include_hidden=true` keeps
hidden models so Settings can name them. Providers › Models edits
`hidden_models` and `model_order`, app-wide.

The project settings Model control writes `default_engine`, `default_model`,
`default_effort` and `default_model_options` together as one tuple, fencing all four
preference revisions and the selected membership. Effort and option selects show the
default model's own options; choosing another model clears them, and any of the four
differing across the selection shows Mixed without a write. Automatic sets an empty
tuple; Inherit removes the selected project overrides of all four. The fallback model
is its own scoped row beside it. A conflict
retains the choice and requires an explicit reload before retrying. Reset all
removes only the captured project overrides and leaves environment defaults alone.
Its model picker stays in the owning settings dialog's top layer. Escape closes
the picker and returns focus to its trigger before another Escape closes Settings.

`POST /api/settings/project-scopes` is a full-app read of registered local checkout
groups and a typed selection. It accepts the client's `repository`, `repository_path`
or `separate` grouping recipe and per-physical-project overrides. Repository identity
uses a recognized origin before an upstream, so a fork remains its own project;
HTTPS, SSH and SCP locators drop userinfo, query and fragment before opaque hashing.
Path case and explicit ports stay distinct. Local/file or unrecognized remotes fall
back to the physical project, never its display name. Git reads have capture and time
budgets, cannot use transport or credential helpers, and never return or store a raw
remote URL. Effective local and worktree configuration uses Git’s first fetch URL;
include directives and URL rewrites remain explicitly unobserved, without opening
include files. Global/system configuration is excluded. They share the library reader guard until their children finish.

The harness library is excluded from selectable targets and recipe overrides; missing
workspace state fails instead of broadening scope. Registration retains the canonical
selected physical folder, including a repository subfolder, as its identity and local
cwd/configuration root. Duplicate Add requests are rejected for that exact folder;
CLI activation reuses an exact registration. Trust is independent of a registered
parent or sibling. Git identity and repository-relative
paths are separate catalog observations. Existing root registrations keep their
identity; registering a child does not rewrite them. A missing checkout remains
unavailable. Failed or unobserved metadata is explicit and prevents resolving a logical
repository group whose membership may be incomplete; completed physical fallbacks do
not. An explicit checkout target is shown with that checkout’s project name. Its parent
logical group is not marked selected in the picker; switching to the group requires
choosing it explicitly. Unknown or stale selections never widen to All projects. An absent selection or
explicit All projects means environment defaults, not a project-override fan-out.

New worktrees use the primary clone’s fixed sibling `<repo>-wt/<purpose>` root,
including requests from a selected child or another linked worktree. A local thread
uses its selected folder; a worktree thread uses the whole new worktree root for
files, configuration, scripts and engine cwd. Git status and review diffs use the
whole repository and repository-relative paths. Checkpoint capture and restore stay
within the selected subtree, including tracked files in an ignored selected folder;
restoring a child leaves sibling changes and untracked files untouched.

`POST /api/threads/:id/paths/resolve` maps a reference with an explicit thread or
repository coordinate basis and expected cwd into optional checkout and repository
paths. It returns no file content. Thread links prefer an existing safe file after
stripping the longest repeated workspace suffix, then try the literal thread path.
Only existing safe files inside the checkout receive a checkout path; missing tracked
files and sibling Git patches may retain repository coordinates for diff navigation.
A multi-repository thread resolves the reference in the repository its `repo_id`
names, the primary repository when it is absent, so a worktree is the checkout and
the task folder is never one; a thread-basis reference whose first segment is a
repository's worktree folder in that task folder resolves in that repository, and
the answer's `repo_id` names the repository its coordinates are in. The request's
and the answer's `cwd` stay the thread's stored folder, so a thread that moved
meanwhile is still refused as stale. Ordinary
file reads/writes and engine scope remain bounded to thread cwd. File and diff reveal
intents are transient, capture thread/cwd before resolution, and consume only their
own nonce. Route/cwd changes and newer navigation invalidate stale responses,
including when an older request completes last.

`POST /api/settings/preferences/query` resolves environment, logical-project or
physical-checkout rows from one SQLite read snapshot. Effective values that differ
are Mixed; equal explicit overrides keep their source and remain resettable. All
projects edits environment defaults and lists explicit overrides without copying a
value to every project. Project-group edits target only its registered members.

`PUT /api/settings/preferences` requires the observed membership version and one
revision per edited key. Set, Inherit and Reset overrides are distinct operations;
Set null means Never for nullable lifecycle settings, while Inherit deletes the
selected override. Object Set values are top-level field patches merged independently
with each target's transaction-current effective object; unmentioned fields survive. Reset overrides carries explicit physical IDs and preserves the
environment value. All affected global, lifecycle and project writes commit in one
immediate SQLite transaction or none, preserving unrelated and unknown settings.
Missing or changed scopes and stale revisions return typed 409 errors, never a
broader write. Group and checkout edits share the same selected-member metadata
rule: incomplete repository metadata disables either selection unless its physical
member is explicitly grouped Separately. These full-app routes do not add engine tool capabilities.
A setting the build withholds fails closed: `enable_agent_device_access` resolves
off and a write that turns it on is refused with a plain reason until agent device access
has run on a real device (H27 and H42: the routes, shim and install are built, and this
build keeps the switch off).

Git and project-file observations precede SQLite. The immediate transaction fences
registered IDs and paths, the observed catalog membership version, and each key's
effective value and override presence. External Git/file changes after observation
cannot share SQLite's atomic lock; no claim is made that those external files are
transactional. Metadata uncertainty never broadens the selected member IDs. Query
keys, values and response size are bounded. Runtime streaming, restart recovery,
title generation, merge settling and idle settling use the same project resolver.
`/api/info` supplies
the local host display name for the fixed local environment label; it performs no
remote lookup and adds no selectable remote environment.
The local UI preserves project/checkout IDs across settings sections and exact-row
search. Project-scoped sections (Diffs, Providers, Threads, Worktrees, Projects,
Source control) show the scope selector. Device-only sections (General, Appearance,
Chat, About) intentionally edit this computer's defaults, so a preference a project
may override is never bound only there: its row lives on a project-scoped section.
Default permissions, response streaming, agent browser access and continuing threads
after a restart are on Threads for that reason. Preference
rows and thread lifecycle/title controls use scoped reads and revision-fenced edits;
Mixed controls do not save an untouched empty value. Provenance displays actual
project, environment, file and default layers. Reset all deletes only the explicit
listed project overrides. Each write stays attached to the scope that supplied its
revision, including when navigation changes before it finishes. On Providers,
`disabled_engines` is bound to the selected scope (Providers in use), and the service
refuses a new thread on a provider its project turned off. Provider instances and
custom models are environment settings: they apply to every project, the page says
so when a project is selected, and their writes always target the environment.
Native walkthroughs remain to be verified before the parity claims are complete.

Project images are passive metadata, resolved by registered physical project ID.
`GET /api/projects/:id/icon/resource` returns the source, relative path, content
revision, closed media type and size without embedding bytes. The fixed
`icon/raw` and `images/raw?path=` routes stream the resolved image or a checked
picker candidate. They create no thread, execution permission or ordinary file
grant. Untrusted projects may supply local images; scratch and library roots are
refused. Structured overrides take display priority. A stored relative image hint
precedes project-file hints, ordered automatic candidates and supported local
source hints. No website is fetched or source executed. SVG is used only as an
image, never injected as markup.

The legacy `GET /api/projects/:id/icon` JSON reader retains its 1 MiB image limit.
Resource/raw reads use the existing 1 GiB raw-file envelope and hash selected bytes
in bounded chunks, checking handle identity, size and modification time afterward.
Config/source text stays bounded to 256 KiB per file and 2 MiB aggregate. Actual
opened handles must stay inside the selected canonical root and outside Git/library
paths before and after reading. Fixed metadata paths require an exact relative
match. MIME follows the checked handle's image filename; ICNS exposes only a checked
embedded PNG extent. Raw range offsets are relative to that extent, not the container.
Raw images retain conditional/range handling, sandbox/nosniff and private cache
headers. Query tokens authorize only GET/HEAD on exact image raw routes; metadata,
search and writes still require ordinary authenticated requests. Native CORS remains
limited to the existing exact native origins.

Badge loading waits for the known workspace-library path and excludes scratch and
library identities. Retained workspace metadata remains usable during polling;
a changed library identity hides its previous image immediately. The shared memory
cache keys service origin, physical ID, registered path and saved hint, deduplicates
reads and bounds observations/encoded bytes to 128/8 MiB. Hits expire after ten
minutes; misses, errors and decode failures retry after one minute. Optional reads
have a 30-second deadline and observation fences prevent late publication despite
ignored aborts. A single unmount cannot cancel another badge's read. Reconnect or
metadata changes retry while retaining a previous preview; removal purges that
project. Routine four-second project polling does not bypass cache lifetimes.

An optional IndexedDB store retains at most 128 previews and 1 MiB of data URLs,
each at most 32 KiB, keyed by stable client origin, physical ID, root and saved hint.
It stores content revisions and no service URL, token or volatile service port.
Matching revisions reuse previews even when the resource reply arrives before
the bounded persisted read; cancellation and observation identity are rechecked
after restoration before fetching image bytes. Authoritative missing/refused resources and
image decode failures remove them. Transient read failures retain the previous
preview. Clear/delete/project-purge generations fence pending storage operations.
Storage failure leaves raw image delivery available. Preview reads stop at 4 MiB,
validate the content ETag and retain small data URLs; larger bitmaps try 96 then
48 pixel WebP at 85 percent quality and release their decoded bitmap. Large SVGs
are not rasterized. Uncacheable images use the fixed authenticated raw route with
a content-version query. Badges retain the last decoded image while a replacement
loads. Images never enter project lists or persisted UI state.

Automatic fallback identity uses the normalized display name alone: Unicode
letter/number words choose the first letter and a first-word digit, otherwise the
last word's first letter or the first word's last letter; uppercasing keeps two
code points. A normalized en-US lowercase polynomial selects the reference's 18
named colors. The shared project badge owns this behavior without changing
unrelated monogram helpers.

Project Icon edits use the same selected physical-member fence as Name, with an
observed membership version and exact decimal-string metadata revision per member.
All comparisons precede writes in one immediate transaction; a stale member rejects
the entire group. A set or explicit-null Reset changes only the structured icon,
clears its saved image path and advances the revision. Missing `icon` is invalid.
Known icon kinds are Lucide name plus one of 18 colors, emoji text, and monogram
text plus color. Core applies JavaScript trim and UTF-16 limits, preserves direct
API case/normalization, and limits command monograms to two extended graphemes
with Unicode letter/number/mark/joiner rules. Unknown stored future kinds use the
automatic display fallback; malformed known stored values fail explicitly.

The picker freezes membership, physical IDs and revisions when opened. Cancel
has no write. A conflict retains the draft and requires explicit reload before
another save; a late response cannot replace a different selection's dialog.
Committed rows update the workspace separately from subsequent catalog-read errors.
A committed project edit or removal supersedes older project-list reads and ends
their loading state; a delayed poll cannot restore stale metadata or a removed row.
Committed mutation replies also compare canonical decimal revisions as exact
integers; a lower or absent revision cannot replace an observed versioned row.
The comparison precedes claiming the project-list generation, so an old mutation
cannot cancel a newer read. Project icon presentation also compares valid
canonical i64 revisions across catalog, locally committed and workspace observations,
using only the same physical ID and exact registered root. A stale committed overlay
or failed catalog refresh cannot hide a newer known icon. This display comparison
does not rebase a dialog's frozen membership/revisions or re-enable failed reads.
The picker normalizes monogram input with NFKC and uppercasing; the renderer keeps
received text unchanged. Package-owned Lucide loaders have a bounded component
lifetime and unknown names use FolderCode.

Choose file opens the same command-style local image search in web and desktop.
An open freezes selection, representative physical root, membership and expected
revisions. Search accepts empty queries, hides old entries immediately and fences
query generations, including an A-to-B-to-A round trip. Only visible candidates
load fixed-route thumbnails; failed decoding leaves the file glyph. Keyboard,
IME, Escape and backdrop behavior do not write until a candidate is selected.
Selection closes the picker before posting the relative POSIX hint to every
selected physical member. Missing peer files or a source removed after selection
do not prevent saving the hint; each member resolves its own bytes or fallback.
The image writer clears the structured override and advances metadata revisions;
structured writes and Reset clear the hint. A conflict refreshes the catalog for
a later explicit open and never replays the write. No project files are copied or
changed.

In the desktop app, Choose from computer opens the shell's native file dialog for an
image outside the project. The web asks the service, which sends the shell one
`choose_project_image` request and holds the call open; the shell returns only the
chosen path, or none, and only one dialog is open at a time. The caller never names a
path, and a remote viewer cannot open the dialog. The service accepts an absolute
regular file of at most 8 MiB whose extension is a project image type and whose
leading bytes are that kind of image (an SVG must be text with an `<svg` element), and
keeps only the PNG inside an ICNS file. PNGs, including extracted ICNS PNGs, must
fully decode before publication, with at most 8192 pixels on either axis and a
64 MiB decoder allocation budget; truncated or oversized decoded images leave the
existing project icon and metadata revision unchanged and create no managed copy.
Other formats retain their existing identification checks. It copies the bytes into
`<data>/project-images/<sha256>.<ext>`, so the same image is one copy and the original
may move or go. The project records the copy as `./.orbyn-imported/<sha256>.<ext>` in
`favicon_path`, through the same membership and revision fences as a project image. A
checkout hint can never take that form, because hints have no `.` component; reads
open only the copy, never the original, and refuse a link in place of a copy. The
reserved form joins no image-search history. A cancelled dialog is `204` and writes
nothing; on a plain server the request fails because there is no desktop app.

Core search runs no Git command or hook and reads no global ignore configuration.
It parses checked in-root `.gitignore` and `.ignore` data, never descends symlink
directories, validates candidate handles without hashing each image, and bounds
visits/depth/enumeration time to 20,000/48/3 seconds with a separate cooperative
3-second scoring budget. Bad ignore lines keep valid rules and mark truncation;
unreadable or unsafe ignore sources omit their subtree. Results are capped at 200.
Independent case-insensitive Unicode subsequence matching ranks basename, prefix,
contiguous match, gaps, position and path length, then recent selection/count/path.
Empty queries prioritize selection history. This ordering is the product rule: a
lexicographic comparison of more words matching the basename, more word prefixes,
more contiguous words, fewer gap characters, earlier match positions and a shorter
path, then the most recent and most chosen history, then the path. It has no numeric
weights and does not reproduce the reference app's `fff` scoring, whose weights
Orbyn neither copies nor matches.

Schema 21 adds nullable `project_icon` JSON and `favicon_path`, and a nonnegative
integer `metadata_revision` initially zero; wire revisions are decimal strings.
Existing rows and unrelated columns remain intact. Schema 22 adds per-project/path
image-selection history with a cascading foreign key, saturating selection count,
nonnegative last-use timestamp and 256-entry per-project bound. Image transactions
record history only after all comparisons; Reset/structured changes retain it.
Selected and legacy Name, icon/image, scratch adoption and false-to-true trust
writers advance the shared revision using partial-column updates. Repeated trust
leaves the row revision unchanged; audit and trust remain one transaction. The
existing exclusive data-directory service lock serializes old/new live writers.
Schema-20 and schema-21 binaries must refuse a schema-22 database before WAL setup
or migration, and cannot bypass a live current owner. Recovery requires the current
writer or a complete pre-upgrade backup; never lower the schema marker or run an
old writer on it.

Project Name edits require an explicit group or checkout, its observed catalog
version and the raw expected name of every selected physical member. Core matches
JavaScript trim whitespace and rejects an empty result without a title-specific
length limit. Aggregate rename fan-out/serialized response is bounded to 4 MiB,
independently of the 512-target and transport-body limits. A dedicated immediate transaction rechecks all registered physical
IDs/paths and every expected name before updating the name and advancing the shared metadata revision. Any conflict rejects
the entire group. Trust, folders, project files and other metadata are unchanged.
The response contains committed rows from that transaction; subsequent catalog
refresh is a separate read. Single-member groups display the physical title;
checkout-selected Name retains the original logical group label. Registered Checkouts are listed from catalog members, never the Git worktree
inventory. Removal counts current and archived threads, freezes the confirmed
physical IDs and deletes only entries through the existing file-preserving route.
Cancel sends no delete. Core remembers the exact IDs returned by each successful
thread-family deletion, skips those rows later in the project list and performs
setup/terminal cleanup once per deleted ID. Busy and unexpected errors still
propagate. Partial failure retains the failed member and prior
successes; explicit retry skips successes. Whole-group selection clears only after
a fresh catalog confirms its absence. A read failure after committed deletion is
a separate refresh failure. All projects
shows the reference's choose-project notice. Unavailable selections cannot rename
another target; a stale save retains its draft without automatic replay.

Custom models belong to the local environment even while a valid project or checkout
is selected. Their editor queries that explicit environment target and saves the raw
list with its observed membership version and row revision. A conflicting edit
refreshes both reads without clearing the person's draft or replacing newer models.
Other engines' entries, unknown records and forward fields are preserved. Loading,
unavailable selections and unsupported list shapes cannot submit a mutation. Once
the preference commits, refreshing model discovery is a separate read and cannot
turn that saved model into an apparently failed Add.

OpenTelemetry export is an environment-only form. Project, checkout and unavailable
selections show the reference's environment choice instead of editable global fields.
The fixed local environment maps to All projects defaults; selecting it is explicit.
The form reads an observability snapshot and saves only touched endpoint fields with
the observed membership version and row revision. Save and Discard own controlled
drafts; blur never writes. A conflict refreshes the read, keeps drafts and requires
another explicit Save. Restoring a field removes its draft so a later save cannot
resend an old value over another client's change. The Core object-patch writer
preserves unmentioned and unknown telemetry fields. Scope changes dispose the form's
response owner; a late save cannot clear a new draft or update a different scope.
Endpoint test results stay attached to their requested URL and generation. These
bindings qualify local settings behavior, not native parity.

`orbynd` reads the saved `observability` endpoints once at startup, so an edit applies
on the next start. With a logs URL the service sends warnings and errors as OTLP/HTTP
JSON logs; with a metrics URL it sends each new memory and process sample as gauges;
and with a traces URL it sends each finished request timing as one OTLP/HTTP JSON span
in a root trace of its own, named by its registered route label and with no attributes
beyond the resource's. For traces, nothing leaves the machine unless a traces URL is set.
A URL that is not absolute http or https is ignored. Nothing is queued for an unset
signal, the log and span queues hold 256 records each and drop the oldest, a refused or
unreachable batch is kept for the next pass within that limit, redirects are not
followed, and a final bounded flush runs at shutdown. The exporter's own events never
re-enter it. `ORBYN_TELEMETRY_INTERVAL_MS` overrides the 15 second cadence for tests.
The exporter is listed with the other automatic requests.

Automatic known-provider discovery defaults to all installed known CLIs. The
internal `EngineConfig.known_engine_ids` can restrict that enumeration; absent means
all, an explicit empty list means none. It leaves registered custom providers,
explicit instances and direct known-provider lookup unchanged and is not an access
rule. Service bootstrap accepts this optional list as UTF-8 JSON in
`ORBYN_KNOWN_ENGINE_IDS`; malformed input fails startup without logging its value.
Disposable browser fixtures choose an empty discovery domain and pass only selected
runtime environment variables, with private home, XDG and Windows app-data paths.
Controlled providers opt into production discovery to verify catalog shutdown;
ordinary fixtures cannot accidentally probe providers installed on the host.
Cleanup failures remain failures with the same retry budget.

`provider_instances` holds named setups of an engine, each its own engine to threads,
with its own models and sessions, so changing a thread's instance is an engine switch. An
instance has an id, a `driver`, and optionally a name, an accent, `enabled` and a `program`
that replaces the driver's. ACP, AG-UI and terminal instances also take `args`, added after
the driver's. Claude and Codex take a program only, because a flag can switch off the gate.
A Claude instance may also set `auto_compact_window` (100000 to 1000000 tokens, or empty), which each
run passes to the CLI in its private `--settings` file beside fast mode. It is refused elsewhere.
The internal `_local_acp` driver kind takes a required executable and literal arguments
directly in that one instance record, without creating or displaying a base custom engine.
A pre-existing custom engine with that ID keeps its old launch behavior and prevents
new command-only instance edits from silently reinterpreting it.
A turned-off instance is not listed and refuses new runs, and threads keep their history.
An instance of Claude is still Claude to the permission prompt, rules, version checks and
custom commands. Nothing here holds an account: no environment, no config folder, so a
second login stays out under rule 1. The list is global, so no tool can reach it.
Changing the list clears model catalogs and selection validation, so a changed setup
cannot keep the former driver's offered options. Since instances can share a binary,
an engine update refuses while any run is active, and no run starts during an update.

An engine update runs only the installer that provably owns the binary, from its resolved
path and that installer's own answer: Homebrew, npm, pnpm, Yarn, Bun, Volta (its package
image must hold the engine), Vite+ and winget, or the engine's own updater. Anything else,
including a mise install, stays manual instructions.

An ACP instance can manage the sessions its agent keeps. Capabilities come from the
agent's `initialize` reply alone: `session/list`, `loadSession`, `session/resume` and
`session/delete` are each offered or not, and nothing signs in or prompts. Every
operation is one short process owned by its future, started in a throwaway directory, with
a four-megabyte and 4096-message budget, a sixty-second deadline, and client requests
denied. The service, not the caller, chooses the folder: listing, import and delete take a
registered, trusted project, and only act on a session the agent lists for that project
(up to twenty pages). Folders an agent reports are data, never access. Import replays the
history without a run, then stores the thread, its events and the session id together; a
second import returns the same thread. Delete refuses while any thread holds the session.
One operation runs per instance: it excludes that instance's run admission, updates and
edits to `provider_instances`. A later run resumes with `session/resume` when offered,
else `session/load` with its replay discarded; an unknown session ends the run as a lost
session. The session link is the thread's engine session, so no table or migration exists.
A cancelled request stops that process and releases the instance for the next request.

A new single-repository worktree's branch name follows `branch_naming_mode` and `branch_name_prefix` (a multi-repository task folder uses its own one branch name in every repository)
([Text generators](#text-generators)); it starts from `base_branch` or the origin's head when
`new_worktrees_start_from_origin` is on, falling back to HEAD, and
`worktree_submodules` through the shared preference resolver. Checkout mode and
submodule behavior resolve Project override → Environment override → the actual
`orbyn.json` (or fallback `t3.json`) → built-in default. Explicit equal-valued
overrides remain overrides; resetting removes them without changing project files.
Invalid file settings reject the whole file rather than partially applying it.
Submodule values are `recursive`, `top-level` and `none`. They initialize nested
modules, direct modules only, or no modules, respectively. Earlier `top_level` and
`skip` spellings remain accepted and normalize on read without rewriting stored
settings or project files; UI edits use the canonical values.
A new draft waits for the selected checkout's effective mode; explicit checkout
choices and reused worktrees win, and late responses cannot change another project.
A folder outside Git shows "This folder" and offers no checkout choice.
A new worktree without an entered purpose gets a unique prompt-derived purpose. `auto_pull` fast-forwards
a clean checkout on the remote's default branch every 30 minutes.

`keybindings.json` lives in app data and holds only the person's changes over built-in
defaults, so new defaults reach them. `mod+w` is reserved: in the desktop app the page
takes it even when no rule runs, so it never closes the window. A browser closes the tab
before the page hears it, so outside the desktop app a `mod+w` rule also matches the same
key with `alt` in place of `mod`; the editor says which applies. It allows comments and trailing commas, and a
bad entry is reported while the rest apply. A key with two commands in one exact
context is a conflict; a key in two contexts is not.
Saving a rule compares chords without case or spaces around `+`, including when it
identifies the displaced rule to remove from the account record.

The Worktrees Cleanup form edits the new policy through scoped membership and
row revisions. Project and checkout selections expose Inherit, Off and Custom;
Mixed modes require an explicit choice. Project rules display only for Custom;
the settled-age rule accepts zero and uses an independent on/off switch. Environment edits keep
project overrides. Numeric conflicts refresh saved policy while preserving the
person's draft for explicit retry, and late responses stay with their original
scope. Unsupported cleanup rules are not exposed; the form does not yet show the merged and
unchanged rules below, and inactive and deleted-worktree cleanup remain unimplemented (a settled
thread is the inactive one).

The Maintenance artifacts/log retention controls and Delete now action are visible
only for the local environment. Their scoped snapshot supplies the membership and
preference revision for each single-field update: enabling a rule stores eight days,
disabling stores null, and numeric drafts commit on blur or Enter. A conflicting
write refreshes the snapshot while retaining the draft for an explicit retry; it
never replays the edit. Scope disposal fences late writes and reports. Unmentioned
fields, including legacy project cleanup objects, remain untouched. Maintenance has
no worktree-age control or Preview action; the dry-run API and `GET
/api/storage/cleanup/preview` (counts and sizes, which Delete now and Delete settled
worktrees share, since both run the one cleanup) remain available. Delete now invokes the existing environment cleanup operation, and
Last run reports its actual removed/kept entries. Action eligibility also reads the
distinct worktree policy: explicit environment Off suppresses legacy defaults,
empty environment policy retains a valid global age including zero, and project
Custom ages can independently enable cleanup. Legacy project storage cleanup
objects never enable it. The project policy and its runtime retain their own owner.
The Run automatically row writes `storage_cleanup.auto_every_days` through the same
scoped object update: Off, or every 1, 3, 7, 14 or 30 days, and off by default.

Worktree retention uses the separate project-scoped `worktree_cleanup` preference.
Its default `{}` inherits: an empty project object first uses the new environment
policy, and an empty environment object falls back only to global
`storage_cleanup.worktree_settled_after_days`. Legacy project `storage_cleanup`
rows remain stored and never activate worktree cleanup. `mode: "off"` disables it;
`mode: "custom"` uses `rules.settled_after_days`, `rules.merged_after_days` and
`rules.unchanged_after_days`, each an integer from 0 through 3650 or null. The two new rules
are served by the service and set through the preferences; they have no legacy global fallback
and are Off unless a project or the environment sets them. Each counts from the thread's settled
time and reads only the worktree's own Git state, with no forge read: `merged` needs work of its
own whose tip is an ancestor of the branch the project's own folder has checked out (a squash or
rebase merge is not), and `unchanged` needs the tip to still be the commit it was cut from. Both
remove the folder only, through `git worktree remove` with no force, so a dirty tree, a live
thread in the folder and the branch itself are all kept, and the dry-run preview names the reason
("Merged into <branch>" or "Unchanged since it was made"). Zero is immediate; absent/null custom age is Off, not an inherited age.
Inherit deletes the new project override. Scoped rules patches merge per physical
member, preserving unknown top-level and rule fields. Selecting Custom without an
explicit age captures each member's transaction-current effective age: inherited
legacy/environment rules stay active, existing Custom stays unchanged, and Off
captures null even if an inactive age remains stored. Mixed members never copy the
first member's age. Runtime cleanup and this transition share the same resolver.
Known invalid policy shapes
are rejected, and corrupt stored policies stop the pass before any effects.

A cleanup pass takes exclusive policy admission before resolving all projects and
holds it through the pass. New-policy writes and global legacy retention writes
try shared admission around their settings transaction; an admitted or queued
cleanup returns the existing settings conflict instead of accepting a policy edit
against that pass. Manual passes serialize. Membership and row revisions still
fence scoped edits; they do not themselves fence filesystem effects. Before each
worktree removal, the live-owner check scans all projects, including selected
subfolders inside that worktree. Thread admission that makes a worktree takes shared
admission before `git worktree add` and holds it through thread registration, so a
pass waits for the creation and then sees the thread's worktree. A creation never
takes exclusive admission, and a pass never creates a thread, so neither waits on the
other. A pass already running makes automatic cleanup skip its turn rather than wait.

Schema 20 is a semantic writer fence with no row conversion or deletion. The app's
data-directory owner lock excludes another running service. Its owning guard is
released last when the core drops, explicitly unlocking before closing the file:
a child between fork and exec cannot retain a cleanly released owner's lock.
Once it releases,
schema 19 refuses version 20 before WAL setup or migration rather than ignoring
project Off. Current version 20 writers retain the existing scoped transaction and
revision checks. Recovery uses the current writer or a pre-upgrade backup; never
lower the schema marker or reopen this database with an older cleanup writer.

Storage cleanup removes logs, browser artifacts and worktrees settled past their
retention. A worktree goes only through `git worktree remove` with no force, so Git
keeps uncommitted work. Candidates observed as owned by another live thread are
kept. A preview group counts both as `held`; `held_in_use` counts those kept for a live thread, and each such entry says why in `held_by` (`changes` or `thread`). Cleanup also runs by itself only when asked: `storage_cleanup.auto_every_days`
is a whole number of days from 1 through 90, or null/absent for Off. The hourly
lifecycle tick then runs a real pass when no report is stored or its `ran_at` is at
least that many days old, and records the report like a manual run. A pass already
running makes it skip, a failure is logged at debug and retried on the next tick, and
a stored preference that is not valid never starts one. `?dry_run=true` only reports.
`kinds` (`worktree`, `artifact`, `log`; a JSON body list on the POST or `?kinds=a,b` on
either route) limits a pass to those kinds, which alone are read and removed. A filtered real run is
returned but not stored: only a pass over all three kinds replaces the stored report, so a
filtered run never moves the `ran_at` that schedules the next automatic pass. Absent means all, and an unknown or empty list is a 400. A worktree entry names its
owning `project` (`id`, `name`).
Database repair is a `VACUUM`, refused during a run, and suggested at
1 GiB reclaimable. The OTLP check posts an empty export to the entered absolute
HTTP(S) URL and reports its status without following redirects. Localhost and LAN
collectors are supported. Credentials in the URL, fragments and control characters
are refused before a request is sent.

## Environment identity

The local environment publishes a theme in `GET /api/info` as `environment_theme`:
the `default_theme` preference and `default_theme_set_at`, the Unix milliseconds when
it was last written. Every write of `default_theme` the service accepts, from settings
or `orbyn theme`, stamps that time, and clearing the theme clears it; a client cannot
write the time. A shipped `orbyn` CLI holds only the service token, so the enforced
`Person` route refuses its `theme set` and `clear` ([the CLI reference](cli.md)).
A theme is `system`, `light`, `dark` or a theme id. Each viewer applies a published
theme once, when its `set_at` is newer than the one it last applied, at startup and
when the window takes focus; after that the viewer's own choice stays. An unknown id
is recorded as applied and changes nothing. A theme saved before set times existed is
published with `set_at` 1, so each viewer applies it once. Remote environments publish nothing here.

`/api/info` also names the build's `channel`: `dev` for a debug build, `nightly` or
`stable` from `ORBYN_CHANNEL` at compile time, and `stable` otherwise. The sidebar
marks it as the viewer chose: Dev or Nightly artwork (nothing for stable), a version
pill, or none. That choice is viewer-local.

Appearance edits `default_theme` and `environment_icon` as environment settings through
the scoped preference writer, showing when the theme was set. `environment_icon` is one
of `laptop`, `desktop`, `tower` or `server`, or empty for the plain monitor; `/api/info`
publishes it and the settings environment label draws it.

## Agent history import

`GET /api/history/sessions` lists Claude, Codex and Pi conversations from the engines' own
history folders (`CLAUDE_CONFIG_DIR` or `~/.claude/projects`, `CODEX_HOME` or
`~/.codex/sessions`, `PI_CODING_AGENT_DIR` or `~/.pi/agent`, then `sessions`), newest first. It runs only when a person asks. It reads at most
400 files per engine, 4000 folders, and the first 64 KiB and 200 lines of each file,
keeping only the session id, folder and first prompt (120 characters); it follows no
symlink, writes nothing there and reads no other file. A session whose id is not a
plain word or whose folder is not absolute is skipped. Each session names the registered
project at exactly its folder and whether that project is trusted.

`POST /api/history/import` takes only an engine and a session id; the service rescans
and finds the file itself. It needs the session's project registered and trusted and
the engine enabled there, then creates a thread whose engine session is that id,
marked with `imported_at`, with no copied messages, so the next run resumes the
engine's own conversation. A second import returns the same thread. Claude's `subagents` folders and `isSidechain`
transcripts are skipped, and a session listed by several files appears once, from its
newest file. A session whose folder is not a project offers Add folder, which registers
it untrusted through the ordinary add path; trusting it is the ordinary trust page.

Pi's files (`sessions/--<folder>--/<time>_<uuid>.jsonl`; a `session` line with id and
folder, then entries linked by `parentId`) take the same limits and refusals, with one
difference: each is read whole, up to 16 MiB and 200000 lines, and 256 MiB in one scan, to
count its user and assistant messages and find its latest entry time (`message_count`,
`updated_at`). A file over a limit is skipped and the scan answers `truncated`; a line that
is not JSON is skipped. The title is the first user message. A Pi fork leaves a second
file with the same session id: the session is listed once, from its newest file, whichever
is longer, and a thread holding either file is its thread. Pi resumes by its session file, so
the thread's engine session is that file's path, which Pi's own `open` with that file
resumes; the client still names the session by its id. The earlier-messages read maps a Pi
file too: the recorded path must be a file the scan under the Pi folder lists (a link or a
path outside it is `422 history_unreadable`), and the messages are those of the branch the
session continues on, followed from the last entry by `parentId`, with system, tool-result
and reasoning entries left out and a tool call shown as one short line. A resumed Pi thread
appends to that same file, so the read stops at entries stamped after the import and does
not treat the file's growth as a change.

`GET /api/threads/{id}/earlier?before=<cursor>` reads an imported thread's earlier
messages from that same session file: the service resolves the recorded session id
through the import's scan and head parser, then reads the whole file within a bounded
size and line count and maps user, assistant and tool entries (never arguments,
tool output, reasoning or meta entries) through the export redactor. It writes no row
and nothing in the provider's folder. A page is 50 messages, oldest first; the cursor
is bound to the file's size and mtime. A thread with no engine session is
`404 not_imported`; a missing, changed, oversized, malformed or newer session file is
`422 history_unreadable`, and a malformed cursor is `422 bad_cursor`. The production
web client is still pending.

## Message search

A message is split over many events, so `thread_messages` keeps each one whole, written
in the same transaction as its event, copied with a fork and filled from the log for
threads made before it. Reasoning is not in it, and a rewind takes out what it hides from
clients while the log stays whole.

A message matches when it holds every word, in any order, ignoring case. A search needs
one word of at least three characters, or two in Chinese, Japanese or Korean, which has
no spaces and packs more into a character. Shorter words still have to match; a query
with none long enough returns `too_short` and reads nothing. At most 16 words and 200
characters, 200 hits and the newest 50,000 messages are read, and `truncated` says when
that left something out. Archived threads are searched only when asked.

`GET /api/search/messages/events` is the same search sent as it runs, for a client that
draws matches while they are found: one `hit` frame per match in the read's newest-first
order, then `done` carrying the read's `words`, `too_short` and `truncated`, or
`failed` if the read breaks after some hits. The scan continues between frames, so a
client may stop reading early. Both routes share one scanner, so the stream never returns
a different set or order, and a message written while a streamed search runs may not be
in it.

## Text generators

Three one-shot calls spend engine usage for text a person did not ask a model for: a
thread's first-message title, a confirmed Git action's commit or pull request text, and a
new worktree's custom branch name, which spends only once the custom naming mode has
instructions to follow. The branch-name call is listed with the
[automatic requests](#automatic-requests), on while `branch_naming_mode` is custom and
`branch_name_instructions` is not empty; it waits at most 20 seconds and has no cancel
or progress, so a slow reply can outlive the client's slow-service notice; its attempt is
audited before the engine is asked, as the title call's is, so a refusing engine still
leaves the row. An engine with no one-shot path is skipped before the model lookup or
that row: it cannot answer, so nothing is asked or audited. All three go through one resolver: the model `text_generation_models` names for the thread's
engine when that engine lists it, then the legacy `text_generation_model` when that
engine lists it, then the engine's small model (a `haiku`, `luna`, `mini`, `flash` or
`small` family name, never a provider-qualified id: a catalog such as OpenCode's spans
providers the person may not have signed in to), then the thread's model. The reason
travels with the choice (`chosen`, `legacy`, `small` or `thread`), and a name an engine
does not list is passed over, never sent. A failed model-list read is an empty list, so
the next fallback applies instead of failing the call.

`text_generation_models` is a JSON object of engine id to model id, global or per
project, at most 64 entries. An engine id is at most 64 letters, digits, `-` and `_`,
starting with a letter or digit; a model id is at most 256 plain characters and cannot
start with `-`. A write always checks that shape, and when the engine has already listed
its models, it refuses a model that list does not offer. An engine that has not answered
yet cannot say, so the write is accepted and the run's own start check still applies. The
key never syncs ([account](account.md#never-synced)), and the old `text_generation_model`
stays as the fallback with no data migration.

`GET /api/text-generators` is a read. It lists every known engine that is not turned
off for the scope, with its display name, up to 200 of the models its catalog returned (a
failed listing is an empty list, not an error), the global chosen model or null, and the
resolved model with its reason or null. `?project=<id>` adds the project's effective
chosen and resolved choice, and `own`: true when the project's own map names that engine,
false when the choice is inherited from all projects. A project's map is layered over the
global one engine by engine, so an engine the project does not name keeps the global
choice. Clearing a choice (back to Automatic) is a write of the map without that engine,
at either scope; at project scope the engine then inherits the global choice. A write goes through the ordinary preferences routes
(`PUT /api/preferences`, `PUT /api/projects/{id}/preferences` or the scoped settings
route); there is no text-generator write route.

A new worktree's branch name is chosen before `git worktree add -b` runs. Static mode
keeps `<branch_name_prefix>/<purpose>`. Semantic mode makes a lowercase slug from the
request's `branch_name_seed` (the Web draft's typed goal, whitespace normalized and cut
to 53 characters), else the thread's real title, else the purpose, capped at 64
characters and suffixed `-2`, `-3` and so on until it is not one of the project's
branches, and an unusable seed falls back to the static name. The seed names only the
branch: a thread created without a title keeps `New thread`, so its first-message title
generation still runs. Custom mode asks the thread's engine, through the
[Text generators](#text-generators) resolver, to write the complete branch name from the
stored `branch_name_instructions` and the same seed, title or purpose; the reply's
first line must be one valid branch name that no project branch has, and when no
instruction is stored, the engine has no one-shot path, refuses or fails, the reply is
not a ref, its name is already a branch, or the 20-second wait runs out, the purpose is
the complete name. A
model-written name Git would refuse is therefore never sent; a name Git still refuses is
`invalid_input`, never replaced. Cleanup has no generator, so no cleanup call reaches
the resolver.

## Automatic requests

`GET /api/network` and `crates/orbyn-core/src/governance/network.rs` list every outbound request
Orbyn makes without being asked, with host, cadence, what turns it off, the key that does
and whether it is on now. A new one is added there in the same change, with a switch.
The two-minute pull request poll has its own, `poll_pull_requests`. The custom
branch-name one-shot is listed too, and is on only when custom naming has instructions
to follow. Engines make their own requests under their own terms.

A thread's first message also spends one short engine call on its title, in the
background, unless `auto_thread_titles` is off. It sees only that message and goes through
the thread's own engine with no tools and no session (for Claude, Codex and managed known ACP
engines, which deny every permission ask and delete their temporary session). Engines without
a one-shot path skip the model lookup and `engine.one_shot` audit and derive a deterministic
local fallback title from the first message on new threads, returning an explicit unsupported
error on manual Regenerate title for already-titled threads. The model is the one
[Text generators](#text-generators) resolves for that engine: its per-engine choice,
then `text_generation_model`, then its small model, then the thread's. A thread with a
chosen title, a delegated thread, and a goal
command are left alone. A failure keeps the default title, and a rename that lands first
wins.

## Issue matching

[Issue matching](issues.md#issue-matching) uses the cached list only to select candidates. Each result needs an accessible, identity-checked detail and a fresh source revision check. Local dismissals apply only to distinct issues in the same tracker and scope.

## Automations

A scheduled task fires on an interval, at a fixed time on chosen weekdays in a fixed
UTC offset, on a webhook, or after a run of another thread in its project ends,
optionally only when it completed. The scheduler claims a run only if the saved task and
the followed thread still belong to the same project at the moment of the claim.
The clock is checked each minute, so a follow-up starts
within one, and answers each run once, never one from before the task existed. A task
cannot run on the thread it follows, which would set itself off for ever. Each firing queues the
prompt on the task's thread, or on a new thread, in that project's normal permission
mode unless the task saved its own `permission_mode`, and on the task's saved `model`
when set (otherwise the project default selection), and needs a trusted project at that moment. A failed firing records why and
tries again at the next time. Changing a task by id replaces what it does and keeps
what it earned: its history, pause, token and, unless replaced, signing secret. It
stays in its project, and its thread must be in that project too. Saving a task on a
trusted project's existing thread pins its working directory and worktree identity
(path, branch and base, or no worktree). Older tasks keep their previous behavior
until explicitly edited. Pausing, resuming and clock claims preserve the pin.
A changed or missing binding blocks firing and edits that keep the same thread.
Choose another thread or clear the target to change it. The service compares the
saved checkout before launch and checks the binding and trust again in the same
transaction that queues the prompt. Before queueing into a linked worktree, the
service verifies that the checkout exists, belongs to the project, is unlocked and
on the saved branch, and contains the thread's working directory. Another thread's queued or
running work in the checkout blocks the firing. Queue insertion checks occupancy
again in the same transaction, so two scheduled threads cannot claim the same
worktree at once. A task may queue behind its own run.

Every firing is noted in the task's run history, newest first and bounded to the last
50: when it started, its source (`schedule`, `manual`, `webhook` or `after_thread`), the
thread it works in and an outcome. A firing that could not start is `refused` with the
reason; one put off by `task_skip_near_limit` is `skipped`; a started one is `queued`,
`running` or the end state of the latest run linked to its queued message. At admission
the service records the project ID, working directory and any managed branch from
the thread in the same transaction that consumes the message. Only prompts marked
by the scheduler at enqueue receive this snapshot. Ordinary chat and Crew notes
do not record one. History uses that
destination through interruption, writer recovery and setup retries. It never infers
one from the thread's current settings. Older runs and prompts that never reached
admission have no recorded destination. `task_skip_near_limit` (off by default) makes a firing
from the clock, not a manual or webhook one, wait for the next time when the task's
engine reports a limit window at 90% or more; an engine that reports nothing never
holds a task back.

A firing updates only its status and last-run time. It cannot undo an edit, deletion, pause or newer clock claim. Follow-ups atomically claim the observed predecessor run before waiting or queuing work.

**Schedule anchors and the duplicate guard.** An interval task keeps the grid its first
`next_run_at` set: when a tick arrives late or several slots were missed, it catches up
once and moves to the next aligned slot on that grid, rather than scheduling from the
late firing time. A fixed-time task moves to the next future HH:MM in its fixed offset;
missed days are skipped, and a DST change is the person's offset edit (the schedule
stores a fixed offset and does not auto-observe DST). Before a clock firing enqueues, the
due slot is claimed in the database (`claim_task_slot`: compare-and-set on `next_run_at`,
updating both the index and the stored task); a second tick, replay or restart after an
enqueue sees the moved slot and cannot fire it again, so one due slot queues at most once.
A crash after the claim but before the enqueue skips that slot; the next aligned slot
still fires. Editing a task without changing its schedule keeps its next slot; changing
the schedule, re-enabling, or creating re-anchors from now; a manual run before the next
slot leaves it in place. Background schedule/watch crews already fire once per epoch
window with a durable claim (`crew/background`), unchanged.

`POST /hooks/:id/:token` is public, because a sender cannot hold a session, though the
`Host` and `Origin` checks still apply. The token is shown once and kept as a digest,
and a wrong token is the same `404` as an unknown task and is not logged. Past the
token, a request is checked for its HMAC-SHA256 signature, age, up to 16 filters and
dedupe key, in that order, and each result is logged with credentials removed. The
reply is `202` if accepted and `200` with the status otherwise. Only an accepted key
counts for dedupe. A webhook is untrusted input aimed at an agent: `{{body.a.b}}` and
`{{headers.x}}` values reach the prompt inside a random per-request tag, with mentions,
skill sigils, slash commands and tags broken, and the prompt says the text is data. The
signing secret has to stay readable to check an HMAC, so it is stored in the database
and never returned. It is a webhook's own secret, not an engine or forge credential.
Reaching a machine from outside is up to the person; Orbyn runs no relay.

A delegated thread is a `subagent` child in the parent's folder. When it ends with
nothing queued, it reports through the parent's queue, with the newest text within
the handoff budget, which wakes the parent. Cancelling a run cancels the runs of its
delegated threads. A delegated run with no event for eight minutes, twice the longest a tool
may take, is ended as failed and says so. Waiting on a person does not count, and a run
someone is watching is never ended for going quiet.

## Files

File routes need a trusted folder and share the engines' write scope, so `..` and
symlinks cannot leave the checkout, and `.git` is out of reach. A save names the
revision it started from; a file that moved on is reported, never overwritten, and
new bytes arrive by rename. A read opens the resolved file without following a link and
checks the path again, which narrows the window for a swapped folder but cannot close it
on every filesystem. A path is judged where it lands, so a link into `.git` or a
different spelling of it on a case-insensitive disk is refused too. These saves are the
user's own edits, audited, and differ from rule 4, which covers what Orbyn adds on its
own.

`POST .../files/mutate` is the general write the reference client's project `mutate`
needs: one tagged action creates a file or folder, moves (renames) an entry, or deletes
a file or empty folder. It reuses the explorer's `ExplorerFileAction` contract, guard and
active-session fence, scoped by thread instead of worktree id, so the same refusals hold:
no overwrite, no recursive delete, no parent creation, no absolute or `..` path, no links
or special files, and nothing in Git's folder, Orbyn's data folder or the library's
`repo/`. It needs the person key like the other file writes, audits the attempt before
any effect and its outcome after, and is refused while a run or an engine console is
active in a folder that overlaps the checkout.

`GET .../files/metadata?path=` answers what one entry is for the file browser without
reading it: its kind, size, permission bits and modified time, and whether the entry
stays inside the checkout. Every folder above it passes the same rules as a file read, so
`..`, Git's folder and a link out of the checkout are refused. The last name is read as
itself, never opened and never followed: a link that lands outside the checkout, in Git's
folder or in the library's `repo/` is still reported as a link, with `inside: false` and
nothing about where it points, and a path with nothing there is `exists: false`, not an
error.

The source viewer offers comments on one line or a Shift-selected range. Comments
capture at most 4,000 source characters and 20,000 comment characters, within the
complete prompt limit. Their annotation positions belong to the displayed revision
and checkout; a reload or edited revision never transfers those positions to new
source. Submitted chips keep their captured context when the file changes, and
only the ordinary send action passes that context to the engine.

Diff comments are the same review chips. A new-side line in the stacked or split
diff takes a comment on one line or a Shift-selected range, with the shown added and
unchanged lines as the excerpt and the same limits. The comment shows under the
range's last line for as long as its chip exists, only in the diff view it was made
on (source, run, base or commit, and checkout); editing or removing the chip edits or
removes the annotation, and the annotation's Remove removes the chip. Removed lines
take no comment, since a chip names new-side lines only.

A large diff mounts its files a page at a time: 50 files or about 4,000 patch
lines, never less than one file. The next page loads as the end of the list
scrolls into view, or from its Load more button. The file count and line totals
cover the whole diff; Find counts matches in loaded files only and says so while
files remain. Revealing a file loads the pages up to it first. The service still
returns the whole diff in one response.

`GET .../files/raw` serves bytes from that same checked handle, up to 1 GiB, with one
byte range at a time; a form it does not serve gets the whole file. A checkout holds
code nobody here wrote, so nothing in it may run in this origin. The type comes from
the name, never the bytes: images, audio, video, fonts and PDF are `inline` and
everything else is `application/octet-stream` as an attachment. All of it is `nosniff`
and sandboxed by CSP, which is what makes SVG safe, except PDF, which browsers will not
show sandboxed. An image or video element cannot set a header, so this route takes
`?token=` as the streams do, with `no-referrer` to keep it out of anything a file links
to.

### Files outside the checkout

A person can open one file outside the thread's checkout to read it: a full-path link
in a message, or a full path typed into Files. `GET .../files/outside?path=` takes only
a full path, Core canonicalizes it with links resolved and then decides; `orbynd` only
routes and the web holds no rule. It refuses the thread's own checkout (those files keep
the checkout routes and their rules), Orbyn's data folder (the service token and every
thread's records), a path on another machine (on Windows a UNC, `\\?\UNC\` or device
path; on macOS the `/net` and `/Network` automounts) and a local link to one. Before canonicalizing,
Core resolves the path itself one part at a time, `..` stepping back from the folder
actually reached and every link read, not followed, and judges each folder before it
looks at it, so no host is contacted:
on Windows that contact would send the person's credentials. Path resolution for message
links applies the same check. The file is opened without following a final link, the
path its handle names is checked again with `\\?\` and plain drives compared as one, and
a file with more than one name is refused because a second name can hide where it lives.
A folder is refused, never listed. Reads run off the service's runtime and give up after
15 seconds. The cap is the checkout read's
4 MiB; past it the size is reported without bytes. The answer has no revision and says
`outside: true, read_only: true`; there is no write, rename, delete or listing route for
these paths, and the viewer offers no edit, save, download, editor launch or composer
attachment. The thread's folder must be trusted like any file route; the file's own folder needs no
trust, because a person reading a file runs nothing in it. This is a person's view,
not a tool: no engine, MCP tool or agent route reaches it. HTML from outside renders only
in a `sandbox=""` frame (no scripts, no same origin, no forms or top navigation) whose
document starts with a `default-src 'none'` CSP, so it cannot reach the app, its token,
the API or the network.

### Code checkout

Code resolves a registered project, an optional trusted repository and one worktree.
It requires no thread and never creates one. The explorer list returns an opaque
`checkout_revision` derived from the directory identity. Clients key open documents,
recovery and terminal tabs by project, repository, worktree and revision. They echo
`checkout_revision` and optional `repo_id` in the query of every Code route below,
including the socket. A missing revision disables Code for that row. A replacement
at the same path yields a new revision. Reopen the checkout before applying an old
draft. File content has its own independent revision for conflict detection.

Core rechecks membership, trust and root identity on each request. A write, index
change or shell launch checks again after waiting for the explorer writer and runs
inside the workspace admission fence. Overlapping active runs, engine consoles and
read-only roots block these operations. Saves use a temporary sibling, reject links
and binary files, check the base revision and preserve permissions when replacing
an existing file. A null base requires an absent file. Searches respect ignore rules,
skip links and stop at 200 hits. Git actions require a whole Git checkout. They
address one literal path and never commit or push. A plain folder still supports
editing, search and the terminal.

Code uses a separate in-memory terminal manager. Its owner key includes the checkout
revision and is opaque to the client, including in the legacy `TerminalInfo.thread_id`
field. No thread command history is written. Named shells survive disconnects and
mode changes until closed, project or worktree removal, or service shutdown.
The socket rechecks write access before forwarding input. Mutations and all Code
terminal routes require the desktop person key. The socket uses the same subprotocol
as other terminal sockets. An interactive shell is a real shell with the person's
OS permissions, starting in the chosen checkout.

### Explorer

The left explorer reads a project's worktrees and their files without a thread. It is a
person's view: `GET /api/projects/:id/worktrees`, `.../worktrees/:worktree/tree`
and `.../worktrees/:worktree/file`. `POST .../worktrees/:worktree/file-actions` applies
a person's create, move (including rename), or delete request without a thread. A folder holding more
than 20,000 entries, counted through every level and not counting the folder itself, is not moved: `400`
`invalid_input` with `This folder is too large to move here.`, and nothing moves.
`orbynd` only routes; Core
(`project::explorer`) decides. The project must be trusted like any file route
(`403 folder_untrusted`).

- **Ids, not paths.** A worktree is named by an opaque id, `wt-` and 16 hex digits of a
  digest of its real path. The id resolves only against `git worktree list` of that
  project (a folder outside Git has one worktree, the folder itself), so another project's
  id, a made-up one or a path in the id field is `404 worktree not found`. A miss reads the
  list once more, since a worktree may be new. Two projects over the same repository
  list the same worktrees; the user trusted both.
- **A path inside a worktree** is a relative `/` path, empty for the root. It is refused
  (`400 invalid_input`) by spelling when it is absolute, has a `..` part, a backslash or a control
  character, is over 4,096 bytes, or has a part that names `.git` in any case; on Windows
  also a drive or stream (`:`), `GIT~1`, trailing dots or spaces and device names. The
  service decodes the query once, so `%2e%2e` is `..` and refused, and a doubly encoded one
  is only an odd file name. The path then resolves with links followed and must land inside
  the worktree's real path, not in Git's folder or file (a linked worktree's `.git` is a file),
  not in Orbyn's data folder when that sits inside, and, for the library project, not in its
  `repo/`. A file opens without following a final link and the path its handle names is
  checked again where the system can say. A folder, device, pipe or socket is never opened, and
  the last two are not listed.
- **Only real members.** Git's records can be rewritten by anything that writes inside a `.git`
  folder, so the list is trusted only where the folders agree with it, and it fails closed. A bare
  repository, and the Git folder that `git worktree list` names as the main worktree for a
  `--separate-git-dir` or `.git`-file repository, are no checkouts and are left out (the project's
  folder stands in when its `.git` file points there). The main checkout's `.git` must be the common
  directory or a file pointing at it. A linked worktree is read only when its `.git` is a file
  pointing into the repository's `worktrees/` folder and that entry points back at it. A `prunable`
  entry, or one whose `gitdir` was redirected, is listed read-only as `missing`, never read and never
  given a status. With no common directory to check against, or when the project's own folder is not
  exactly one of the members (a rewritten `commondir` or project `.git` file, or one naming an ancestor repository), nothing is shown (`404`). A Git folder that sets `core.worktree`, as a submodule's does, must name the project's folder. A `--separate-git-dir` repository has no such record to check, so a project whose `.git` file is rewritten to point at another repository's separate Git folder adopts that repository's worktrees: a documented limit whose precondition is a write to the project's `.git` file (tracked in #463).
- **A project that is a subfolder of a repository** (its own folder has no `.git`, and a member
  checkout holds it) is rooted at that folder: one row, `is_subfolder`, not the main checkout, with
  the holding checkout's branch and head and no change letters (`changes: "unavailable"`, since a
  status names paths from the repository's root). Tree and file reads stay inside the folder; a
  `..`, absolute or encoded escape, or a link leaving it, is refused as everywhere else, and the
  repository's other worktrees are not listed. A `.git` file that names an ancestor repository is
  still refused whole.
- **Known exposure.** Any worktree of the repository is served to a holder of the service token
  once the project is trusted, including other sessions' worktrees and ones no thread uses. The
  thread file routes already reach any thread's folder; the new reach is worktrees with no
  thread. The trust check on the project is the boundary (tracked in #463).
- **Secrets.** The app's policy hard-denies Git's folder and Orbyn's data (the service token
  and every thread's records), and the explorer follows it. It adds no name list such as
  `.env`: the checkout routes show those files to the person who trusted the folder, and the
  explorer shows no more than they do. Ignored files are listed, marked `ignored`.
- **A tree level** is one folder: folders first, then names, each case-insensitively, at most
  1,000 entries, with `truncated` set when more matched (`filter` narrows by name, ignoring
  case; at most 20,000 directory entries are looked at). A link is listed as a link and never
  followed in the listing. Each entry carries its change (`modified`, `added`, `deleted`,
  `renamed`, `untracked`, `conflicted`), `ignored`, and for a folder `has_changes`. A deleted file
  is listed though it is gone from disk, and a folder of only deleted files is listed from them.
- **A file** is text up to 4 MiB, `binary` (a NUL byte or bytes that are not UTF-8) with no
  content, or `too_large` with its size and no content. Text carries a digest as `revision`.
- **Letters come from one `git status` per worktree**, through the shared hardened Git runner
  (no repository filter, converter or attribute runs; `--porcelain=v1 -z --untracked-files=normal --ignored=matching`), kept for 5 seconds and
  shown for at most 30, with the change letters, ignored paths and dirty summary all read from
  it. A status gives up after 20 seconds, at most two run at once per project, and a snapshot keeps at most 50,000 paths. A folder is opened without following a link and checked again after its entries are read; the entries themselves are still read by path, so a swap and undo between the two checks is narrowed, not closed. A tree read
  with nothing kept waits 400 ms for Git, then answers with `changes: "pending"` and no letters,
  and `data_changed` follows when they land. `changes` is `unavailable` outside Git or when Git
  failed, and a read that failed is logged with the worktree and the reason, so a tree without
  letters is never mistaken for a worktree without changes. A test build gives both waits ten
  minutes instead, because a test calls the core directly and shares the machine with the rest of
  the suite; the production 20 seconds and 400 ms are pinned at compile time. The worktree list is kept 10 seconds and shown for at most 60; a listing never waits
  for a status, so a summary not read yet is `null`.
- **Restore a missing thread checkout.** Only a trusted project's saved Git worktree at the thread's
  working directory qualifies. Preview checks the missing folder and retained registration, branch,
  tip and index without creating files. A person confirms the full preview. Restore rechecks it,
  serializes with Explorer writes and fences admission to that checkout. Active sessions and queued
  prompts block restore. The service checks trust and thread binding before and after Git, records
  the attempt and result, and refreshes Explorer. It never moves the thread or runs setup. Only
  committed content is recoverable. Existing files stay untouched. If materialization fails, inspect
  and move any partial folder aside before previewing again.
- **Read-only worktrees** are marked `read_only` with a reason: `missing` (the folder is gone
  or Git calls it prunable; its tree is `404`), `locked` (`git worktree lock`) or `other_session`
  (the asking thread, `?thread=`, differs from a thread that has a run going in it). Each
  worktree lists its live threads by id and title.
- **Missing checkout recovery** in the SCM layer previews a local branch, commit and
  destination under the primary clone's sibling `<repo>-wt` directory. Only a missing,
  unlocked, prunable registration with a matching index and no competing branch owner
  qualifies. Restoration requires explicit confirmation and repeats those checks. It
  restores committed files only. It cannot recover unsaved edits or untracked files.
  It never prunes a registration, replaces a folder, runs setup or fetches objects.
  On failure inspect and move any partial folder aside before previewing again.
  Explorer remains read-only until the checkout exists and its binding is verified.
- **File actions** take a tagged `ExplorerFileAction`: `create_file` creates an empty
  file, `create_directory` creates one folder, `move` names a source `path` and a
  `destination`, and `delete` removes a file or an empty folder. Success is `204`.
  There is no overwrite, recursive delete, parent creation, cross-worktree move or
  arbitrary absolute path. Existing destinations and nonempty deletion are `400`.
  The root, links, reparse points and special files are refused. Moving a folder
  inspects at most 20,000 entries and refuses links or protected entries anywhere
  below it; larger trees are refused. Application data and the library's `repo/`
  remain excluded even when absent, and their ancestors cannot be moved.
  These deny checks fold case on Windows and macOS; worktree containment stays
  strict after canonicalization.
- **Write authority is fresh.** Every action reads membership directly, without the
  read cache, and refuses missing, prunable, nonmember or locked targets. Any active
  run whose folder overlaps the target refuses the action (`403 policy_denied`); no
  thread id exempts a run. Core serializes actions, holds the workspace admission
  fence across the run check and effect, and rechecks project trust there. An audit
  attempt precedes effects, and the outcome records allow or deny. No file contents
  or arbitrary request paths enter those audit rows. Reads retain their existing
  thread-relative read-only display policy.
- **Person only.** The route is protected like every token route, and its handler is the
  only caller of `Core::explorer_file_action` (a source scan in the explorer tests fails on a
  second one), so no tool, crew task or MCP tool inside Orbyn reaches it. A process that read the
  per-launch service token from the data folder (an engine or crew worker running as the person)
  must not reach it either, so the route needs the per-launch person key (`x-orbyn-person`) that
  only the desktop shell holds (`docs/worker-token-isolation.md`): a token-only caller gets
  `403 person_required`, and a service with no shell (browser mode) answers
  `403 desktop_required`. There is no Preview flag on this route and Core has no flag check; the key
  is the gate.
- **The root is canonicalized, not refused.** The guard resolves the worktree root to the folder it
  really is before any check, for reads and writes alike, so a project registered under another
  spelling (a Windows 8.3 short name, `/var` for `/private/var`) still reads, and writes stay inside
  the real folder. The active-run fence compares both spellings.
- **What counts as active.** A thread with a run going, or whose engine console is open (the console
  runs an agent without a run record), blocks writes in any worktree that overlaps its folder. A
  person's own terminal does not.
- **File-system limits.** Moves use an exclusive rename (`RENAME_EXCL` on macOS, `RENAME_NOREPLACE`
  on Linux, `MoveFileExW` without replace on Windows). A file system that cannot do that (an old
  kernel, some network or FUSE mounts) answers `400` "cannot move files safely"; nothing falls back
  to a rename that could overwrite. Where names fold case (macOS default, Windows), a rename that
  changes only the case of a name either renames the entry or, on a volume whose exclusive rename
  sees the same entry, is refused as an existing destination; the file is never lost or duplicated.
- **Mutation handles** identify every existing parent without following a final link,
  fail closed when handle identity is unavailable, and check parents again before
  effects. Unix operations are relative to the held parent; Windows holds ancestors
  without delete sharing. Moves use the platform's exclusive rename, never a
  check-then-overwrite fallback. Concurrent external filesystem changes are not a
  transaction: parent checks narrow the Unix ancestor-move window, and folder
  inspection cannot freeze descendants against another process changing them.
- **A file action drops what is kept** and announces `explorer:<project>`; a run that ends drops
  the project's and announces `explorer:<project>`.
- **External edits push changes.** A focused Files view holds one
  `GET /api/explorer/events?worktrees=<JSON pairs of project and worktree ids>` stream,
  with the first 32 unfolded worktrees (at most 32 distinct pairs). The stream reserves
  one slow-request lane slot until it closes, retaining two connections for interactive
  requests within WKWebView's six-connection budget. Core applies the read API's trust, membership and
  path guards before registering a watch. Windows share one native watcher per pair,
  with at most 64 live watchers service-wide. Each watches at most 512 directories, and all
  watchers together at most 4,096, so a busy service stays inside the operating system's
  handle limits. Directories are discovered through guarded, nonrecursive directory reads
  capped at 20,000 entries; links, Git metadata, Orbyn data and the library's `repo/` are
  never traversed or watched. Changes inside a directory beyond these bounds need an
  explicit refresh. One folder that vanishes or cannot be read is skipped; only the
  worktree root failing ends a watch.
  File changes are coalesced for 200 ms, invalidate the project's kept list/status
  before announcing `explorer:<project>`. Only a change that can alter which folders exist
  (a folder created, removed or renamed, a change on the root, or a backend rescan request)
  also rebuilds the watched set, at most once a second with one trailing run, and only the
  difference from the watched set reaches the backend (a folder replaced under the same name
  counts as a difference: a removal or rename event marks it, and its file identity is a
  second check). On Windows one recursive handle on the worktree root replaces the
  per-folder handles, which would block moving a watched folder's ancestor; events inside
  guarded folders are dropped before they announce, and only the root itself cannot be
  renamed or deleted while it is watched.
  These are native notifications, without freshness polling. Failed watches invalidate
  and announce the project before closing the subscription; reconnecting invalidates
  and rereads the subscribed projects through the stream's ready frame. The client retries
  a failed stream after 3 s, doubling up to 60 s and starting over after a healthy stream;
  it does not retry a 4xx.
  Blur, hiding, folding the worktree or leaving Files closes the client subscription;
  the last subscriber releases its native handles. Project removal or loss of trust
  revokes live subscriptions: a project change or a rebuild rechecks authority, and every read
  checks it again on its own. A busy or failing watch answers 503 and the client retries with
  backoff; a refused one answers 4xx.
  The accepted project-trust boundary and `.env` visibility above stay unchanged.
  An event received during a matching client read queues one reread after it settles;
  bursts share that pending reread, newer questions supersede it, and reset discards it.

**The web client** shows this as the left bar's Files view (the Threads | Files switch, remembered in
the saved prefs as `leftBarView`; `explorerOpen` holds the rows a person unfolded or folded). The
rows are one flat list (project, Threads and Worktrees, worktree, folders and files); a folder is read
when it is unfolded and kept, shows 200 children and a "Show more" row for the rest, and a list over 150
rows draws only what is on screen. Ignored files are not drawn. Nothing is polled: a `data_changed` for
`explorer:<project>` reads again, quietly, what that project has loaded. A file opens as a **file tab** in
the side panel; there is no Files tab. A tab's id is `file:` and its encoded target (`product/state/ui/fileTab.ts`),
so it is saved with the thread's tab row, and a closed file tab is gone rather than listed. A file in the worktree
the open thread runs in is read through the thread's own file routes (everything the old Files tab did);
any other worktree's file is read through the explorer, read-only, with a banner.
A thread in two or more repositories has no one worktree to list: under its project's Worktrees the view draws
one **checkout row** of the repository it acts on, labelled with the thread's branch and read through
`GET /api/threads/:id/files?path=&repo_id=` (no `repo_id` for the primary). The same repository chip the
header Git menu and the Changes panel use sits in the explorer's header and shares their choice, so switching it
switches the row's tree; a file the row lists opens as the thread's file tab of that repository, carrying its
`repo_id` on every read and write. A thread in one repository keeps the worktree list, and no such chip or call.

## Renders

An agent's page is stored in app data, never in the checkout:
`<data_dir>/renders/<thread_id>/<render_id>/index.html`, with `frame.sha256`, the digest of that
render's frame token. Checkout pictures the page names are inlined into `index.html` as
`data:` URIs, not stored beside it (renders stored before that still hold `image-<n>.<ext>`). One folder per render is the whole record — no database row — so the
folder is removed with its thread and the cap is counted from the folders that are there. A
thread keeps 20 renders, and the oldest folder goes when a newer one is published.

`POST /api/threads/:id/renders` takes `html` and answers with the render id, its route, its
`frame_token`, the number of images inlined, the stored size and `notes`. A page over 512 KiB is
refused whole. Each `<img src>` is resolved with the same read rules every file route uses,
so a path outside the checkout, a link out, `..`, `.git` or an untrusted folder is refused
per image: that src is left exactly as written and the rest of the page still publishes. An
allowed picture becomes `data:<type>;base64,<bytes>`, typed from its extension. A relative URL
cannot work in the frame: it resolves without the render id and frame token, and the opaque
origin sends no cookie, so the page carries its pictures itself (the CSP already allows `data:`;
an SVG in an `<img>` runs no script). The finished page, URIs included, must stay within 512
KiB, so roughly 384 KiB of picture bytes fit. A picture over 8 MiB, the 33rd one, or one that
would push the page past 512 KiB is left as written and named in `notes` with the reason; it is
never dropped silently. A remote http(s) src is never
fetched and is left as written; the policy below is what stops it loading. The scan matches
the tag and the attribute name case-insensitively, in any attribute order, with single,
double or unquoted values, and ignores `<script>`, `<style>` and comments. It is not an
HTML parser: it does not decode character references, and markup built by script is not
seen.

`GET /api/threads/:id/renders/:render_id` serves that page as `text/html; charset=utf-8`
with `default-src 'none'; script-src 'unsafe-inline'; img-src 'self' data:; style-src
'unsafe-inline'; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors
'self'; sandbox allow-scripts`, and every render response also carries `nosniff`,
`Cross-Origin-Resource-Policy: same-origin`, `no-referrer` and `private, no-cache`.
The CSP `sandbox allow-scripts` directive gives the page an opaque origin even when it is opened at top level (a new tab), where the frame's `sandbox` attribute does not apply.
`.../:render_id/:file` serves only `image-<n>.<ext>` (stored by older publishes), typed from its extension; any other
name, a separator in it, `frame.sha256` or another thread's render id is not found.

A frame runs the page's own script, so the credential in its URL must not be the service
token. Each publish therefore mints a frame token with `random_token`, stores only its
sha256 in `frame.sha256` before the page is written, and returns it once; the two read
routes accept `?render=<frame token>`. The access middleware decides: the request must be
`GET` or `HEAD` on exactly the page route or the image route of one render, and core must
find that render and find that its stored digest matches. A wrong token, another render,
another thread, another route, `POST` with `render=` and a render that was never published
are all refused, so a page script that reads or leaks its own URL holds a capability for
one render and nothing else. `?token=` with the service token still works on those routes,
and so does the remote session cookie. A published page must never reach the API: this
policy, the scoped frame token and the web frame's `sandbox` attribute (C21) are what stop
it, and `allow-same-origin` belongs in neither. `script-src 'unsafe-inline'` is what lets an
agent's page draw a chart, and it is only safe because the frame is `sandbox="allow-scripts"`
without `allow-same-origin`: the page gets an opaque origin with no storage, no cookie and
no API of this origin, there is no `connect-src`, so it has no network, and no external
script may be loaded either.

The timeline shows a published page as a card: the title, the page in a frame of the height
the call asked for, and an Open control. The frame is `sandbox="allow-scripts"`,
`referrerPolicy="no-referrer"`, and `color-scheme` from the app's current appearance. The
frame's `src` is built on the client from the thread, the render id and the frame token
(`/api/threads/<thread>/renders/<id>?render=<frame token>`) and never from a `token=`. The
expanded view is a dialog with a zoom control from 50% to 200%: the frame is laid out at
1/zoom and scaled back, so the card's height stays the height on screen. Nothing measures
the page, so the height is the height the call asked for, or 480.

C23 verifies the render surface in the real-service Playwright suite using the
headless shell already installed for E2E. A published canvas is captured inside the
same sandbox at 320 by 240 CSS pixels. The captured PNG is decoded to check its
dimensions and known background and shape colours, with no console or page errors.
The PNG is attached to the test result. This adds no browser download or runtime
verification API; automatic page measurement remains unimplemented.

## Assets

An asset URL is the existing URL of the owner that already holds the bytes; there is no
asset store, no `/api/assets/{id}` identity, no new upload or delete route, and no signed
or expiring URL (owner ruling for R2, 30 Nov 2026). `POST /api/assets/url` is the one
route: a Local read behind the service credential (no person key) that takes an
`AssetResource` and answers `AssetUrl { url }`, always a service-relative path and never
an absolute or caller-supplied URL.

- An attachment resource is `{kind: "attachment", id}` and answers
  `/api/attachments/{id}/content`, the route the composer already serves. Core's
  `attachment_url` asks the store for the record and its stored file, so a removed,
  unknown or missing id is `404`. The content route names no thread or project, so an
  id from another project answers exactly as it does there.
- A render resource is `{kind: "render", thread_id, id}` and answers
  `/api/threads/{thread_id}/renders/{id}`, exactly the route `POST
  /api/threads/{id}/renders` already answers. Core's `render_url` asks a page read's own
  checks without reading the page: the thread must exist, the id must be one this
  service could write, and that thread's folder must hold the page. Another thread's
  render id is `404`, as it is on the page route. The URL carries no service token and
  no frame token, so opening it still needs the render's own `?render=` capability,
  `?token=` with the service token, or a session cookie.

`attachments.createUploadUrl` and `assets.persistChatAttachments` remain direct-upload
equivalents: the raw-body `POST /api/threads/{id}/attachments` persists under
`<data>/attachments` and is not a separate asset store.

## MCP Apps

An MCP App is a page an MCP server names on a tool's descriptor with a `ui://` resource.
Codex is the only engine that reports one. Codex 0.166.0, observed on 6 November 2026 with
a local server whose tool carried `_meta.ui.resourceUri`, finished the `mcpToolCall` item
with `mcpAppResourceUri` set and `mcpAppUi` null; newer descriptors fill `mcpAppUi`, which
wins when present. While the run's app-server is still alive, the driver asks it for
`mcpServer/resource/read` with the server, the URI, the session and the call id, for at
most 10 seconds, and takes the first HTML text content for that URI; a blob page is not
decoded. Only a completed call has an app. The page is stored with the render store under
the same limits, but nothing is embedded: its HTML comes from an outside server, so no
checkout image is copied in and every `src` stays as written. A `CUSTOM mcp_app` event then
ties the tool row to the render with its frame token, the server, the tool, the URI, the
preferred display mode, `prefersBorder` and the call's structured output when it is at most
32 KiB. A read that fails, times out or is refused by the render store leaves an ordinary
tool row.

The page is untrusted and gets nothing a published page does not: the C21 frame
(`sandbox="allow-scripts"`, opaque origin, `no-referrer`), the render policy with no
`connect-src`, and only its own `?render=` token. A server's requested CSP domains and
permissions are not honoured, so an app that loads remote scripts or data does not work
here. The host takes `postMessage` JSON-RPC only from that frame's window and answers only
to it. It answers `ui/initialize` with the theme, display mode and the app's own tool
descriptor (below), sends the call's arguments and result as `tool-input` and `tool-result`
after `ui/notifications/initialized`, holds `size-changed` heights to 80..2000, and refuses
every request it does not serve.

A page may ask for a tool call (`tools/call`) or a message (`ui/message`, user-role text
only). Each waits for the person in a host dialog outside the frame, which the page cannot
reach or click, and names the server and what it asked. The web then calls
`POST /api/threads/:id/mcp-apps/:render_id/tool-call` or `.../message` with
`confirmed: true`. Those routes need the service token; the page only ever holds its frame
token, which opens nothing but its own page. The service finds the app's server in the
render's own record, which only an app render has, and checks the policy rules as a `tool`
action on `mcp_app:<server>:<tool>` or `mcp_app:<server>:message`: a deny rule refuses even
a confirmed request (the tool-info read below is included, as `mcp_app:<server>:tool_info`),
an allow rule passes without one, and otherwise an unconfirmed request
is refused. The decision is audited before the effect. There is no run to pause for a page
shown after its run, so this is the person's answer rather than an approval card, as the
computer gateway does for a call with no run. A tool call reaches only the app's own server:
Codex 0.166.0 answers `mcpServer/tool/call` only for a thread it has loaded, so the service
starts a short-lived app-server in the thread's trusted checkout, opens an ephemeral
read-only thread there and calls the tool, with no model turn and the thread's own session
untouched. Arguments are one object of at most 64 KiB, the whole call has 45 seconds, the
result is audited and held to 256 KiB. A message is queued as the person's own next message.
`ui/request-display-mode` switches between the inline card and full screen, which keeps the
same frame so the page keeps its state; Escape or the card's control returns it inline, and
the page hears the mode through `host-context-changed`.

Every app also sees its own tool's descriptor. The web reads it at
`GET /api/threads/:id/mcp-apps/:render_id/tool-info`; the service takes the server and the
tool from the render's own record — never from the page or the request — asks the engine
for that one server's tool list, and answers only the advertised `name`, `description` and
`inputSchema`. The rest of the descriptor and anything about the connection stay in the
service. The page gets it as `hostContext.toolInfo.tool`, in the `ui/initialize` answer or
in a later `host-context-changed`; a read the service refuses leaves the context without
it rather than guessing. An unknown render, a render that is not an app, or a tool its
server no longer advertises is a plain `404`; a server that cannot be asked, or whose reply
names no `tools` object, is `502 engine_unavailable`, never empty metadata. The read
starts no model turn and reaches no other server. Codex 0.166.0 starts only the server it
is asked about, so with two configured a read started that one alone; a build that ignored
the name would list the others, and the read ignores the other servers' entries and
never answers with another server's tool. It is evaluated read-only against the policy rules as a `tool`
action on `mcp_app:<server>:tool_info` before any server starts: only an explicit deny
refuses it (`403`, with an `action.deny` audit row); the default
`ask` and an allow rule pass, and a read that goes through writes no audit row. Each read
starts a short engine session, so the service holds at most two at once and identical
concurrent reads of one render share one (single-flight: the answer goes to the callers
waiting and nothing is kept, so it is not a cache); the card reads once per render and
aborts the request when it unmounts.
The Claude CLI driver answers app tool calls only for the render's own server with the
CLI's `mcp_call` control request and reads that server's advertised tools from `mcp_status`
over its stream-json control channel; it does not publish an app render itself.

`ui/update-model-context` leaves a note for the model: its text blocks, then its structured
content as JSON, at most 8000 characters. The web sends it with
`PUT /api/threads/:id/mcp-apps/:render_id/context`; the latest note replaces any earlier
one, empty text clears it, and a deny rule on `mcp_app:<server>:context` refuses it. Codex
has no request for model context, so the service keeps the note for the thread's next
ordinary turn (not `/compact` or `/goal`) and appends it to that turn's context in an
`<mcp-app-context server="…">` block that says it is the app's text, not the person's; a
closing tag inside the note is broken; Codex takes it with the rest of the run's context as
the thread's `developerInstructions`. A `CUSTOM mcp_app.context` event recording the server
and text opens that turn's timeline, ahead of anything the engine reports, and the timeline
shows that the note was sent. The card
says while a note is waiting and can drop it (`DELETE /api/threads/:id/mcp-app-context`). The
note is held in memory, so a service restart forgets an unsent one. Setting a note needs no
confirmation: it changes nothing until the person's next message, which shows it was sent.

### Trying a real Codex

`crates/orbynd/tests/fixtures/mcp-app-server.js` is a dependency-free MCP server over stdio that serves one app: the tool
`show_widget` whose descriptor carries `_meta.ui.resourceUri` = `ui://demo/widget.html`, and that page (`text/html;profile=mcp-app`,
`prefersBorder`). The core test `an_mcp_app_fixture_server_serves_a_page_the_host_accepts` drives it and hands its answers to the
host's own parsers (`codex_app_target`, `structured_output`, `page_from_read`), so the fixture is kept to the shape the host reads.
To see the host bridge answer a real app, a person with a signed-in Codex adds it as an MCP server (`node <path to the file>`),
asks a thread to call `show_widget`, and opens the render. That step uses their own Codex sign-in and usage, so no agent runs it;
until someone has, the row R3 stays partial for a real Codex and a real MCP server.

## Approval lifecycle

```text
pending -> allowed | denied | expired
```

The first decision wins by compare-and-set. A duplicate decision returns the
existing outcome with `409 already_decided`. Run cancellation and driver exit
expire open approvals, and the engine receives a denial. Policy is evaluated
first: `deny` wins over `ask`, `ask` wins over `allow`, and no matching rule means
`ask`. Policy and audit are internal safety: the product surface is the permission
mode, and no client offers rule editing or an audit log. A run holds at most 32 approvals
waiting at once; past that the engine is denied plainly, so a stalled or hostile engine cannot
grow the gate or the store's pending list without bound. A timed-out approval expires and denies. A wildcard `allow` on a `command`
never matches a compound command (`;`, `|`, `&`, redirection, substitution), so
`git *` cannot grant `git log; rm -rf /`. `remember` stores an exact rule, written
`=<target>`, so a target containing `*` does not become a wildcard.

## Event stream

Every run event is stored in `thread_events` with a per-thread `seq`, and followers
are woken after commit. Text from an engine is merged for up to 60 ms or 8 KiB before it
is written, and anything else flushes it first, so order holds. Tool traffic is bounded
per tool: arguments at 16 KiB, output at 8 KiB with a notice, and after 64 tools a run
keeps a tool's row and not its output. Raw items stay whole for the inspector. A follower carries only a position and always reads from
the log, so replay and live are one loop. `GET /api/threads/:id/events` is SSE: it
replays from `Last-Event-ID`, then follows live. Events use AG-UI 1.0 names.
Delivery to clients is a projection of the log; a client that reconnects loses
nothing.

### One stream per window

A browser allows six HTTP/1.1 connections per origin, shared by every window, and a window used to hold one long-lived
stream per topic. `GET /api/info` advertises `"stream": 1`, and a client that sees it opens one `GET /api/stream` per window
and subscribes topics with plain POSTs. The old routes stay.

- `GET /api/stream` (SSE) first sends `event: hello` with `{stream_id, version: 1}`. Then each frame is `event: topic`, with an `id`
  that counts that stream's frames, and data `{topic, seq, event}`. `event` is exactly what the topic's separate route sends.
  A control frame is `{topic, control: "resync"}` (reread, then subscribe from 0) or `{topic, control: "closed", reason}` with
  `not_found` (the thread is gone), `gone` (an explorer watch stopped) or `unavailable` (an account approval look failed, so the window falls back to polling).
- `POST /api/stream/{id}/subscribe` `{topic, last_seq?}` and `POST /api/stream/{id}/unsubscribe` `{topic}` answer 204. A
  subscribe is refused with the topic's own answer (400 "That topic is not valid.", 404 for an unknown thread, 400 for bad
  explorer pairs, and the same for `vcs-branch:`, which also answers 400 for a folder outside Git); a second subscribe to a topic restarts it; unsubscribing a topic that is not subscribed is not an error.
  `GET /api/stream/connections` returns `{"open": n}`, so a test can assert one connection per window.
- Topics: `environment`, `shell`, `shell-auxiliary`, `engine-updates`, `thread:{id}`, `crew-channel:{thread_id}`,
  `voice`, `usage-scan`, `engine-host`, `account-approval`, `account-approvals`, `explorer:{json [[project, worktree], ...]}` (the worktree filter belongs to that subscription) and
  `vcs-branch:{json [[project, worktree], ...]}` (the branch status stream, below). `crew-channel:` sends, first and on each
  change, `{kind: "snapshot"|"update", event}` with the same `ThreadChannelEvent` the separate
  `GET /api/crew/threads/{id}/channel/stream` sends; a lagging broadcast receiver re-reads the snapshot instead of dropping the
  topic. `setup:{thread}` sends the thread's setup action (`ThreadSetup`, or `null` when it has none) first and again each time it differs: a state change, a cancel, or its process ending (the manager's change signal; a thread nobody has is 404, a deleted one answers `closed`). Only a thread has a real `seq`, the event log's; `last_seq` past the log's
  newest answers `resync`. The other topics send a snapshot on subscribe and `seq: null`.
- `vcs-branch:` sends, first and per worktree, `{project_id, worktree_id, branch, detached, head, upstream, ahead, behind}` read
  from Git now (`branch` is null when HEAD is detached; the counts are against the upstream, 0 with none), then one more frame
  each time any of those differs from the last one sent. The topic takes the same explorer lease as `explorer:` (its limits and
  refusals: at most 32 worktrees, unknown ids 404) and adds no timer. Two things cue a read: the explorer's
  `data_changed` `explorer:<project>`, and a change to the few Git files that say where a followed checkout stands (the checkout's
  own git dir `HEAD`, the current branch's ref file and `packed-refs` in the common git dir), so a switch or commit made outside
  Orbyn is seen at once. That watch is non-recursive on the git dir, the common dir and the folder holding the branch ref (at
  most three directory handles per followed worktree, re-pointed after each read because a switch moves the ref), filtered to
  those names and their `.lock` renames, and stops when the topic ends. A burst of cues is folded into one read after 500 ms, and
  a read equal to the last sent sends nothing; a failed read keeps the last frame. If the watcher cannot start the topic runs on
  the explorer cue alone. Limit: a fetch run outside Orbyn changes only `refs/remotes`, which is not watched, so behind counts
  move at the next cue. When the lease stops it ends
  with `closed` `gone`, like `explorer:`. Core: `project/explorer/branch.rs`; the read is the one `POST .../vcs/refresh-status`
  uses (`source_control::scm::checkout_position`).
- `usage-scan` sends `UsageScanProgress` (the `GET /api/usage/scan` answer) first and again whenever `running` or any
  engine's `files_done`/`files_total` differs from the last frame; `seq` is null. Core bumps a watch when a scan starts or
  ends and on each counted file, so no timer polls for it and a settled scan is sent once.
- `engine-host` sends the `GET /api/engine-host` answer (the redacted `EngineHostStatus` list, one per family, empty when the service uses no host) first and again whenever the list differs from the last frame on a host state change, an SDK flag or a last run error; `seq` is null. While a host waits to restart the list is read again once a second so `restart.next_try_seconds` stays current, and a value equal to the last frame sends nothing; no timer runs in any other state (an opened or ended run's thread list rides the next such frame). The web follows the topic and polls `GET /api/engine-host` every 1.5 s only while the topic is not live (an older service, a refused topic, a dropped stream, or a mock) and a host is starting, crashed or restarting, pausing while the page is hidden.
- `account-approval` sends this computer's own sign-in answer (`AccountApprovalView`, or null) first and again when its state or tries left differ; `account-approvals` sends the waiting list (`AccountApprovalRequest[]`). While one is subscribed the daemon asks the Engine every 2 s or 5 s (a changed `expires_in_secs` countdown alone sends nothing); both end with `closed` `unavailable` when a look fails, so the window falls back to polling. They are refused on a remote service like the account routes (`403 local_only`).
- A stream belongs to the credential that opened it; another credential, or an id that ended or never was, is 410 `gone` (so a client can tell it from an unknown thread, 404 `not_found`).
  Limits: 64 topics per stream (400), 16 open streams per credential (429 `rate_limited`), a queue of 1,024 frames. A client
  that takes no frame for 30 seconds with the queue full has its whole stream closed, which ends every topic task and releases
  the shell watch and explorer leases they held; it reconnects and resubscribes.
- `GET /api/stream/connections` is a test hook: a debug build answers it only with `ORBYN_E2E_STREAM_CONNECTIONS=1`, and every other build answers 404.
- All four routes are Local class: reads of this service's own state, no person key (`route_classes_golden`). Known limit: a Local credential reads every thread, as it does through the separate routes, and `POST /api/threads/{id}/files/open` is Local too: it checks the path only by name inside the checkout, so a symlink the checkout holds can make the person's editor show a file outside it on their own screen (nothing leaves the machine).

A plan has two forms. Steps are a `plan` activity, from Codex's `turn/plan/updated` and
Claude's `TodoWrite`, `TaskCreate`, `TaskUpdate` and `TaskList`. A proposed plan is an
assistant message holding `<proposed_plan>...</proposed_plan>`, from Codex's finished
`plan` item and Claude's `ExitPlanMode`, so it also reaches a handoff and search. A
subagent's stay out.

Activity types are `approval` (content is the `Approval`), `plan`
(`{steps: [{title, status}]}`), `diff` (`{files: [{path, additions, deletions}]}`)
and `unmanaged`. `question` (content is the `QuestionRequest`), and `CUSTOM` carries `tool.output`,
`tool.finished`, `subagent.activity`, `usage`, `goal.updated`, `engine.warning`,
`engine.retrying`, `engine.selection`, `engine.routing`, `engine.responses_settings`, `engine.sign_in_required`,
`engine.session_lost`, `run.force_stopped` and `permission.updated`. A run copies its
permission mode when it starts, so a mode changed while a run is starting, running or
waiting on an approval applies from the next run; the change then logs
`permission.updated` (`{mode, applies: "next_run"}`) and the web shows a toast for one
that arrives while the thread is open. The prompt is logged as a `user` text message whose id ends in
`:prompt`.

The AG-UI interrupt model ends a run at an interrupt, while a CLI blocked on
approval stays alive. The native client therefore sees an approval as an
`ACTIVITY_SNAPSHOT` with `activityType: "approval"` during a run. The external
endpoint `POST /agui/threads/:id` projects the same pause as
`RUN_FINISHED(outcome: interrupt)` and maps `resume[]` to approval decisions while
holding the engine process. A resume must answer every open interrupt, replaying
one is safe, and new input on a paused thread gets `RUN_ERROR`. `payload.approved`
carries the decision and anything but `true` denies. The endpoint's response is read as
SSE with an 8 MiB cap on a line and on one event's data: a stream that passes it fails the run
with a plain sentence instead of buffering without bound. Each engine driver reads its stdio through a
bounded queue, so a flooding engine waits on its own pipe rather than growing the service's
memory (the host driver's per-run route channels are a separate path that is still unbounded; it is
recorded for the next security pass).

## Instant reads

The webview holds a handful of HTTP/1.1 connections to the service, two of them taken by
event streams. A request that waits seconds on a forge, an engine or Git holds one, so the
quick requests behind it arrive late. Reads that cost a process or a network round trip
therefore answer from the last known value and refresh in the background
(`util::swr::Swr`, stale-while-revalidate).

- **A kept value answers at once.** Past its fresh time the same call starts one refresh
  that every other caller shares; a refresh already running is not started again. A value
  older than its maximum age is not shown: that call waits for a read, which concurrent
  callers share. The web reads again on `data_changed` (`useAsync`'s `refreshOn`, held for 200 ms so a burst
  reads once) and after the event stream reconnects from a gap of two seconds or more. These
  cacheable reads are quiet: no loading state, and an error never replaces data on screen.
  Subscription limits opt into fresh reads instead: loading clears the unvalidated report,
  and an event-driven failure shows the existing error/no-data state too. Those that
  the slow lane carries (pull requests, forges, models, limits, tools) queue behind slow reads a
  person started; the workspace and update status and a thread's linked pull requests use the
  interactive lane. A refresh control the person presses sends the read-now flag.
- **A key holds every input of the read**: project, pull request number, engine, thread,
  state, query and folder. The update status and the dependency check also key on what they
  are read from (engine updates and engine set changes, library changes, whether a run is
  active), so a change to any of them is a new key and shows at once. A value is never served
  for another key. Keys are capped and the least recently used one goes first. Trust is
  checked on every call, before the kept value is looked at.
- **A failure never clobbers a validated cache entry.** Subscription limits are excluded:
  neither service nor client keeps an unvalidated account's report, even on network failure.
  Other failed refreshes keep the last good value and are not
  retried for 5 seconds. With nothing kept, the call gets the read's own error, as before,
  and nothing is stored. An engine's model list with `error` set and no stand-in is returned
  to its callers but not kept; a stand-in list is kept, as before.
- **`?refresh=1` (or `true`; models keep `refresh=true`, limits `force=true` and forges
  `rescan=true`) reads now** and waits for the read, whatever is kept. Cacheable forced reads that
  overlap share one read per key. A forced read that fails reports its error and keeps the
  last good value. A forges rescan also drops every pull request read, since the account may
  have changed.
- **A write that changes the data drops it.** Comments, reviews, reviewers, labels, edits,
  merges, closes and actions drop that pull request's detail, checks, conversation,
  timeline, files, revisions and stack, and every list. A push from a git action, a workflow
  approval and a run that ends drop every pull request read of the project. A thread's pull
  request refresh and a watch pass drop only the pull requests they found changed, silently,
  so a pass that finds nothing new leaves open screens as they were. Opening a pull request drops the lists. A library
  change (setup, fetch, update, rollback) drops the workspace status; so does any write to a
  project, thread, task, queue, clone, run, approval, history or storage route, silently,
  because the window that wrote reads again. An engine install, update, add, removal or ACP
  install or removal drops the model lists, and a removed engine is refused before any kept
  list is looked at. Any update state change drops the update status, and each step of
  "update all" does. A read that began before the write is not kept, so it cannot put old
  data back.
- **A window hears what changed.** A refresh that changed the answer, and a write that
  dropped it, send `ShellEvent::DataChanged { what }` on `GET /api/shell/events`, so a
  window showing that data reads it again. `what` is `pulls`, `pull:<project>:<number>`,
  `pull-people:<project>`, `forges`, `models:<engine>` (`models` after a change to every
  engine), `workspace`, `updates`, `limits:<engine>`, `tools:<thread>`,
  `engine-tools:<engine>`, `account` (`account:conflicts` when the conflict count changes), `explorer:<project>` or `health`. A read time or a measured latency that differs on
  every read is not a change. The channel holds 256 events for a window that is slow to
  read, and a window skips what it missed, so `data_changed` is a hint: a window also reads
  again when it opens. `GET /api/updates/events` reads the status afresh for each frame,
  including the first, and wakes on engine and library changes as well as its own.

| Read | Fresh for | Shown for at most |
| --- | --- | --- |
| `GET /api/pulls`, `GET /api/projects/:id/pulls` | 20 s | 60 s |
| A pull request's detail, checks, comments, timeline, files, revisions and stack | 10 s | 60 s |
| Reviewer and label candidates | 2 min | 5 min |
| `GET /api/forges` | 60 s | 15 min |
| `GET /api/engines/:id/models` | 30 s, then the engine's catalog key is compared at most once a minute | 30 min |
| `GET /api/workspace` | 15 s | 60 s |
| `GET /api/updates` | 20 s | 60 s |
| `GET /api/engines/:id/limits`, `/api/threads/:id/limits`, `/api/limits` | fresh read | no cache |
| `GET /api/threads/:id/tools`, `/api/engines/:id/tools` | 30 s | 5 min |
| `GET /api/projects/:id/worktrees`, a worktree's tree and file letters (one status per worktree) | 10 s list, 5 s status | 60 s list, 30 s status |
| `GET /api/health/dependencies` | 60 s | 10 min |

The times are named constants beside each read (`LIST_FRESH`, `PULL_MAX_AGE`, `STATUS_MAX_AGE`
and so on). Once the web re-reads on `data_changed` and sends `refresh`, the maximum ages can
grow.

`GET /api/threads/:id/commands` waits on the model list only, so it is instant once that is
kept. Viewed marks on a pull request's files are this service's own and are read on every
call, never kept with the forge's answer.

## Driver contract

`EngineDriver` in core declares `EngineDescriptor` (identity, tier, capabilities)
and implements `probe`, `update_plan` and `start_run`. A driver turns one engine's
protocol into `EngineEvent`s and answers `PermissionRequest`s. Drivers hold no
store, policy or UI logic. Tiers: `native` (Claude, Codex), `acp` (one shared
driver), `agui` (one shared driver, also the OpenBot connector) and `terminal`
(PTY only, always unmanaged).

Each engine driver is a folder under `agents/driver/` whose `mod.rs` holds the driver type
and its `EngineDriver` impl and keeps the public paths: `claude/` (`args`, `settings`,
`mcp`, `catalog`, `protocol`, `events`, `plan`, `usage`, `workflows`), `codex/` (`protocol`,
`sandbox`, `turn`, `events`, `catalog`, `tools`, `limits`, `short_sessions`) and `acp/`
(`sessions`, `events`, `models`, `permissions`, `replay`, `sign_in`). Tests sit in
`tests.rs` beside the module, and the pieces the drivers share (`pipes`, `rpc`,
`terminal`, `diagnostics`) stay beside them.

`engines/known.rs` lists known engine CLIs with what each needs to start (ACP CLIs plus host-run Muse and Pi):
Antigravity, Cline, Command Code, GitHub Copilot, Cursor, DeepSeek Harness, Devin, Factory Droid, fx, Gemini, GLM,
Grok Build, Hermes, Kilo, Kimi, Kiro, Mistral Vibe, Muse, Oh My Pi, OpenCode and Pi. One is listed only when its program is found. A custom engine of the same id wins for non-built-in known engines, never for the built-in ids (`claude`, `codex`, `deepseek`), which a stored custom row cannot replace. A program that resolves into a package known to put a
different CLI under the same name is not that engine: `@vibe-kit/grok-cli` installs a `grok`
with no ACP mode. Grok is started with `--permission-mode default`,
OpenCode with `{"permission":{"*":"ask"}}`, DeepSeek (external `dsh --profile acp`) with
`DSH_PERMISSION_MODE=workspace-write` (and per-run `mode_env`), and fx with per-run `mode_args`
(`--ask` for Supervised), since each can otherwise act without asking.
Kiro's arguments are T3 Code's. The commands for Droid (`droid exec --output-format acp`), GLM (`glm-acp-agent`), Mistral Vibe (`vibe-acp`) and Oh My Pi (`omp acp`) come from the vendors' and Zed's guides, are unverified, and a program that rejects them is a failed start. Droid, GLM, Kiro (which starts in autopilot), Mistral Vibe and Oh My Pi are unobserved, so they are labelled unmanaged under rule 8 until a run shows they ask. The
`fx` JSON viewer from npm or Homebrew is not fx. Each keeps its
own login, and only the launch has been tested, with the fake agent under those names, except
OpenCode 2.2.5, which ran real turns through `orbynd` on macOS.

**External DeepSeek Harness CLI.** DeepSeek runs as an external ACP CLI
(`dsh --profile acp`) discovered on `PATH` or through the executable override, like every
other known engine. Orbyn ships no DeepSeek runtime, Node executable, pin, profile or
privacy overlay. `install.rs` offers `npm install -g --ignore-scripts @deepseek-ai/dsh`
and `vendor_pages.rs` links the upstream page when `dsh` is missing. Launches pass
`DSH_TELEMETRY_DISABLED=1` and authoritative `DSH_PERMISSION_MODE` per run
(`workspace-write` for Supervised/AutoEdits/Auto, `danger-full-access` for FullAccess);
a connection's own environment cannot override those managed variables. A connection's
plain environment, `DSH_HOME` and bound keychain secrets reach the process; the built-in
`DEEPSEEK_API_KEY` keychain key is injected for the base `deepseek` engine only (named
`deepseek:<slug>` instances keep their own bound secrets), and secrets are withheld from
confined runs. DeepSeek auth is probed passively without starting `dsh`:
`DEEPSEEK_API_KEY` in launch secrets/environment, a non-empty
`$DSH_HOME/.credentials.yaml` or `.env`, or ambient `DEEPSEEK_API_KEY`; `DSH_HOME`
resolves from launching env -> ambient `DSH_HOME` -> `~/.dsh`. DSH writes its compaction
facts only to that local session log (`compaction/summary` and `compaction/prune` under
`$DSH_HOME/sessions/<project>/<session>/session.v4.jsonl.zstd`); its ACP bridge forwards no
compaction events. For each DeepSeek run Orbyn reads the run session's current log
generation read-only, counts and provenance only (never the summary or raw output), and
emits `context.compacted`: `coveredItems` is the exact `shadowedSeqs.length`,
`coveredTokens` is DSH's heuristic `shadowedTokenCount` marked estimated, with
`trigger`/`compactionId`/`prune` and source fields; a missing, malformed or unmapped log
emits nothing and no checkpoint is fabricated. Existing DeepSeek threads keep their stored
history; a stored session id that the external `dsh` cannot resume maps to `SessionLost`
and retries once with a bounded handoff. Config ownership reports generic external
unsupported with a native reopen hint; `/api/engines/deepseek/installs` offers the npm
install command and vendor page when missing. DeepSeek usage keeps
`Provider::DeepSeek` accounting and `reasoning_effort` mapping.

`GET /api/providers` is the Providers list: every registered engine (a missing program stays listed, so an
instance can still be edited or removed), an installed app such as Antigravity that holds no ACP server, a
program refused for being another CLI (Grok), and the engines not built. Each row has a group (In use, Found,
More engines, Can't start, Not found, Planned; the page puts a startable engine under In use when its per-project
switch is on) and labels: Not verified (a known engine that has not run on a real install; today
OpenCode 2.2.5 is the only one that has), Unmanaged (the engine cannot be gated or cannot ask), Limited support (the signed manifest's
`Unsupported` or `Graceful` version), Can't start (a `Broken` version, or an app with no ACP server), Not found
and Planned (Pi when `ORBYN_ENGINE_HOST_PI` is off, and ZCode). Not found, Unmanaged and a `Broken` Can't start come
from the same `ProviderFacts` the crew router's hard filters read. The Windows and Linux places an app is looked
for are not verified on a real install.

The Providers workspace gives OpenCode and other known engines Account & Connection,
Models and Advanced tabs. Custom adapters omit Models. OpenCode reports its version
through the bounded CLI probe. Without a signed OpenCode entry, the unsigned floor
can flag a version below 1.14.19 as `BelowMinimum`. Otherwise the manifest reports
`Unknown`. Only the authenticated manifest can establish tested versions.

The service still exposes the Crew tier mapping through the read and save routes
under `/api/crew/settings/engine-tiers`. The live Crew settings page has no mapping
editor, so the OpenCode page has no link to one.

The ACP driver offers plain protocol version 1 unless `ORBYN_ACP_V2=1` is set; the rest of this paragraph
describes the flag-on behavior. With the flag on, the driver offers protocol version 2 and carries both versions' fields in one
`initialize` (`info` and `capabilities` beside `clientInfo` and `clientCapabilities`), as the
engine host does. An agent that answers 1, or 2 in version 1's shape (`agentInfo`,
`agentCapabilities`), as Kiro does, runs as before. A reply in version 2's own shape (`info`,
`capabilities.session`) is rewritten to version 1's shape on arrival (`accept_version`), so
capabilities, sign-in methods and MCP transports are read one way. Any other version is refused.
In version 2's own shape `session/prompt` only answers when the prompt is accepted, so the run keeps
reading `session/update` until an idle `state_update` arrives and takes its `stopReason` and `usage` as
the turn's end (a cancel ends the same way, with `cancelled`); a version 2 agent that still names a
`stopReason` in the prompt reply ends the turn there, as version 1 does. Orbyn has not observed a
real agent do this; the fake agent does (`ORBYN_FAKE_ACP_ASYNC_TURN`). Version 2 removed
`session/load`; to import a saved session from an agent that answered in version 2's own shape Orbyn
calls `session/resume` with `replayFrom: {"type": "start"}` and reads the replayed `session/update`
history as it reads a version 1 load. A run's own resume asks for no replay. Version 2's
whole-message updates (`user_message`, `agent_message`, `agent_thought`; a `messageId` and a
`content` array) map as a chunk of the same kind carrying the text not yet shown for that
`messageId`; an omitted, null or empty `content` adds nothing, and a replacement that rewrites text
already streamed is not applied (the shown message cannot be taken back).

The handshake tells an agent Orbyn can show a terminal sign-in (`auth.terminal`). The first
`terminal` method an agent names becomes its sign-in command: the launch command followed by
the method's arguments. The provider card shows it to copy, and a run that fails for want of a
login names it. Orbyn never runs it, never calls `authenticate` or `logout`, and offers no
`env_var` method, since that means collecting a key. A method that sets variables, or a word
a Windows or Unix shell would read differently, gives no command. The offer sends `auth.terminal` as `{}`
in version 2's field and `true` in version 1's; the agent's reply carries no matching capability (its
`capabilities.auth` holds only the logout extension), so nothing is read from there. What Orbyn reads is
the method itself: version 2 names it `methodId` and lists `env` as `{name, value}` entries, so an
empty list means no variables.

The provider status also keeps the last start's issue: the ACP driver records `signed_out` when
a handshake or session open is refused with ACP's auth-required code, and `failed` when it
fails any other way. A successful open or model handshake clears it, so a signed-out engine
reports the login again only until it next starts cleanly.

Skills come from the workspace, in place. Nothing there is copied, packed or signed. The
exception is a skill approved from a Crew proposal: it is written into the device's own
skills area under [Workspace](#workspace), never into the workspace, and copied per run for
native discovery.

- Claude starts in the selected checkout, so the project's own instructions are the
  primary ones, and gets the library with `--add-dir <library>`, which loads its
  skills only. A skill approved from a Crew proposal is copied for it into a per-run
  read-only `.claude/skills` root in the run's private folder (see
  [Workspace](#workspace)), added with `--add-dir` after the library's; the copy is
  rebuilt every run and is never a link. A run passes `--setting-sources user`: a checkout's
  `.claude/settings.json` or `settings.local.json` can hold `permissions.allow` rules,
  `PreToolUse` hooks that answer allow, and `env`, all decided before Claude asks the
  permission tool, so an edit outside the checkout would skip the write scope. The
  library's own `.claude/settings.json` (fast mode off, subagent limits) is merged
  into the run's `--settings` file, and its `.claude/agents/*.md` go in `--agents`
  (description, prompt, model, tools, disallowedTools; `effort` is not carried),
  because `--add-dir` loads neither. A checkout's `.mcp.json` is not a setting source
  and still loads; folder trust is its gate. It has no `--plugin-dir`, and gets a per-run `--mcp-config` and
  `--permission-prompt-tool mcp__orbyn_engineering__approve`. Its working directory is
  the checkout, so a relative path means the checkout and the write scope is
  unchanged: the checkout only, the library denied. The bootstrap says the checkout
  is the working directory and the library is for skills only, not the project.
  Claude keeps a session under the folder it started in, so a session begun when runs
  started in the library is found there (`projects/<folder>/<session>.jsonl`) and
  resumes from the library with `--add-dir <checkout>`; any other session, and every
  new one, starts in the checkout. The engine console picks the folder the same
  way. The composer offers the same library skill names the CLI loads: `CLAUDE_CONFIG_DIR`
  (or `~/.claude`) `skills`, the start folder's (the checkout's) and the added
  library's `.claude/skills`, and enabled plugins as `plugin:skill`. Discovery only
  reads names and descriptions for the `$` menu; the CLI still loads and runs them.
- Codex's process starts at the workspace root. `thread/start` and each `turn/start`
  use the selected checkout as `cwd`, with `sandboxPolicy.writableRoots` set to it,
  so the library stays read-only. Before the first `turn/start`, the driver awaits
  `mcpServerStatus/list`, bounded at 15 seconds: startup status updates end about a
  second before tools are usable, and a turn sent in that gap reaches a model that
  answers it cannot read the files. The Orbyn context goes in `developerInstructions`,
  not the user's message, for the same reason. Real first turns on 0.166.0 through
  `orbynd` read the file 4 of 6 times with all of this, against 0 of 5 before it and
  1 of 5 with the thread at the library. It is improved, not solved; plain
  `codex exec` read it 6 of 6. Starting at the checkout loads its `.codex`
  config as the session's own, which folder trust gates. Skills reach Codex through
  the MCP tools, because its `.agents/skills` discovery follows the turn's `cwd`.
- Non-native engines start in the checkout and reach skills through the MCP server,
  or through the skill list in the bootstrap. That list is only there for an engine
  with neither: native discovery and the tools already know the selection, and a long
  list in front of a first turn crowds out the request. The bootstrap leads with what
  the engine can do, since a first turn that read mostly limits once answered that it
  had no access to the checkout, with no tool call, though nothing stopped it.

## Workspace

The skills library is the product's built-in harness, so nobody sets it up. There is
one managed workspace at `<data>/workspace`, or an existing checkout the user adopts in
place, which is never moved. Startup puts the library there before the service answers
anything, so no route waits on it and a run never does.

The app ships a snapshot: `build/library/library.tar`, a `git archive` of the revision in
`scripts/library.lock`, MIT, with its `LICENSE` inside and beside it, passed as
`--library-bundle`. First launch unpacks it, needing no network and no Git, into a staging
folder, makes one local commit so that it is a Git root like any other library, and
renames the folder into place, so `<data>/workspace` is whole or absent. A link becomes the
text file Git would leave where the OS refuses one, and status then reports the MCP route.
An entry or link leading out refuses the bundle. With no bundle, as with a bare `orbynd`,
the library starts empty and the clone brings the skills. With no Git it stays a plain
folder, and reports the bundled revision.

In the background, about five seconds after startup and then with gaps doubling up to six
hours, a clone of the URL (`--workspace-url`, `ORBYN_WORKSPACE_URL`) with
`core.symlinks=true` is made in a staging folder and checked. Failures are quiet and keep
the snapshot. Finished, it waits for a moment with no run, then swaps by rename under the
admission lock, so a run arriving then waits for those few renames: the old library moves
aside, the clone moves in, `repo/` moves across and the old folder goes.
Library status and update readers hold an async read guard until their Git children
finish. The final swap takes the matching write guard before checking for local edits
and taking the admission lock, and releases it before waiting for active runs.
The shared Git command runner owns a process group or Windows job, so cancellation stops
its descendants; once the leader exits, remaining descendants are stopped before output
collection ends.
Parent-stdin EOF and termination handling are registered before initial provisioning.
A cancelled startup drops its provisioning future, stops owned Git helpers and removes
its staging directory without publishing readiness or a service handle.
Owned staging removal retries transient directory-not-empty and Windows sharing,
lock or access-denied errors within a one-second deadline after child termination;
an individual filesystem call is not preempted by that deadline.
It never changes permissions; an enduring failure is logged with its path and OS error.
Service shutdown joins the library-upgrade task and settles cancelled update checks before
shutting down the core. Package smoke requests shutdown by parent-stdin EOF, awaits exit
and treats a profile that cannot be removed as a failure.
A library with local edits, or anything ignored beside `repo/`, is left as it is and
shown as dirty.
Startup finishes or undoes a swap a crash interrupted, by what it finds: an old folder with
no library goes back, one with a library hands over its `repo/`. Other staging folders are
removed, and anything unusable found at `<data>/workspace` with no record of it is set
aside as `.workspace-broken-<id>`, not deleted. This runs under
`background_update_checks`, and `ORBYN_OFFLINE` stops it. Asking the update center to check
tries at once, whatever the setting. Updates work only once it is a clone, through the
update center as below.

Adopting is an optional setting. `POST /api/workspace/setup` with `adopt_path` switches to
an existing library at any time no run is active, and data folders that adopted one or
cloned one before all this keep it. `url`, or an empty body, asks for the clone now and
reports why it failed. The app opens on the draft flow, shows one calm line in the rare
case `configured` is false, and keeps library choices in Settings.

```text
<workspace>/                 library Git root; engines start here
  AGENTS.md, skills/, .claude/skills, .agents/skills
  repo/                      ignored; the default home of cloned and created projects
    <slug>/                  target primary clone
    <slug>-wt/<purpose>/     target worktree on a neutral `feat/<purpose>` branch
<any folder>/                a project registered where it is
<any folder>-wt/<purpose>/   its worktrees
```

Boundaries are checked with Git metadata only and no project code runs. A library
must be a real Git root with `skills/catalog.json` and `AGENTS.md`, and an ignored,
untracked `repo/`.

A project is any folder the person names, registered where it is: nothing is cloned,
moved, copied or written, and it starts untrusted, so trust is a required step.
`POST /api/projects/add` resolves the real path, following links, then the Git root,
which becomes the project. Both must clear the library: the library itself, anything
inside it and any folder containing it are refused, as is a linked worktree of the
library. `repo/` is the exception, and a folder under it still has to meet the nested
rules: its own Git root, its Git data under `repo/`, and ignored by the library. A
folder already registered is `409 project_exists` by its real path, so a link to it
cannot make a second project. A folder outside Git is allowed, and works without
worktrees, diffs, checkpoints or forge features, except that a non-colocated
Jujutsu checkout shows its working-copy diff (Source control). This differs on purpose from the
library's `workspace.py check --in-place`, which requires a Git root. The same check
runs again before each run, because a folder can change between runs.

Clone and create are the routes that make a folder, at `<workspace>/repo/<slug>` by
default or at a chosen absolute path that holds nothing yet. A clone works in a
staging folder beside its destination. Those projects are `managed`.

Removing a project unregisters it, archives its threads and never deletes them, and
leaves the folder exactly as it was. Each kept thread carries `project_removed` and the
project's name as `removed_project_name`, so the archive can say where it came from.
The project row stays hidden, and anything that would act on it (a new thread, a task
saved or resumed, a rename, trust, per-project preferences, a pull checkout) is refused
with `project_removed`. Its scheduled tasks are paused at removal; one that is somehow
still due is refused and recorded as `refused` in its history. Archived threads still list
and read. Unarchiving such a thread is refused with
`project_removed` (409) until the folder is added again, which restores the row
untrusted and clears the label on its threads. `?delete_files=true` is refused for a folder Orbyn did not create.
For one it did, dirty or unpushed work needs `confirm`, and files go only when nothing
is dirty, unpushed, ignored or in a worktree.

Worktrees sit beside the primary clone at `<repo>-wt/<purpose>/`, wherever that repo
lives, on a neutral `feat/<purpose>` branch, and a registered worktree for a purpose
is reused. A writing crew worker's own checkout is one of these too, purpose
`crew-<member>` on branch `crew-<member>`, built and off by default (docs/crew.md,
"Isolation"); its checkout is reused only through that branch, never by the folder's
name alone, and a folder Orbyn did not record making is left alone rather than cleared.
A custom worktree location is not offered or accepted by either settings
API. Earlier stored location preferences are left intact but ignored; they cannot
redirect new worktrees. Existing Git-registered worktrees remain at their current
paths, including earlier layouts, with no file migration or removal.

A thread with no project gets a dated folder, `<data>/scratch/<date>-<id>`, behind a
hidden project, so it passes through the same trust, write scope and launch as any
other thread. Orbyn made the folder, so it starts trusted. It stays on disk after the
thread is deleted. A thread can move to another project or a new scratch folder only
before its first run and while its queue is empty. Moving a worktree thread also
requires changing or removing any scheduled task that targets it, since even a move
to the same project detaches the checkout. Other moves return `400`.
`POST /api/threads/:id/adopt` makes the folder a project where it is, along with
every thread in it.

The library changes only through the app. An update fetches, shows incoming commits
and fast-forwards. It refuses local edits (`409 library_dirty`), active runs
(`409 runs_active`) and diverged history (`409 not_fast_forward`). Local edits are
shown as dirty and never reset. A rollback returns to the revision before the last
update, only from exactly where that update left the library. Admission and a
library move share a lock, so neither can pass the other's check.

Each run's prompt starts with a short context block naming the library path and
revision, the target Git root, the selected checkout, branch and revision, and that
the agent
must read the target's instructions itself because discovery across a Git boundary
is not guaranteed and target rules specialize shared methods. Engines with a
dedicated system/developer prompt channel (Claude `--append-system-prompt`, Codex
`developerInstructions`) receive this context there; every other hosted family
(`acp`, `cursor`, `muse`, `pi`, and any future family without a context option)
receives it prepended to the turn prompt on non-compact runs so context (including
`<chief_of_staff_coordinator>`) is never silently dropped. The event log keeps
the user's prompt alone.
The Claude CLI passes it with `--append-system-prompt` on every run kind and keeps the
stdin prompt bare; on Windows it passes a private per-run file with
`--append-system-prompt-file` instead, because the process command line is capped at
32,767 UTF-16 code units, and refuses remaining overlong arguments (including serialized
library agents) with an actionable error that names no content. It disables Claude's
system-prompt snapshot (`--system-prompt-snapshot off`) so a resumed turn receives the
current context and instruction text, not the first request's recorded copy.

For engines that do not own target instruction loading, the resolved checkout
instructions follow in an `<orbyn_instructions trust="project-data">` block with a
separate 24 KiB budget; Claude loads the checkout's own instructions and is not
double-injected. Each run also appends the service-attested `context.injection`
record described under **Context injection evidence**; provider confirmation stays
`unknown`.

When a Ready Team-mode parent thread has enabled Project Crew bots, the approval
gate denies built-in engine subagent tools (`subagent`, `Agent`, `Task`,
`spawn_agent`, `runSubagent`, etc.) before policy or `FullAccess` acceptance and
redirects the Chief of Staff to `crew_delegate` (naming the enabled Crew bots).
When an enabled specialist writer Crew bot is present, the approval gate also caps
direct Chief of Staff edits to at most 2 distinct files per run (denying larger
inline edits and bulk `patch`/`git apply` writes with a redirect to `crew_delegate`),
and drivers whose native `FullAccess` skips the gate (`codex`, `fx`) receive `Auto`
(or `Supervised`) so mutations stay gated while `RunScope.mode` preserves `FullAccess`
for allowed coordinator actions. Solo-mode threads, non-Ready profiles, rosters with
no enabled writer bot, Crew worker threads, and Orbyn/Crew MCP tools are unaffected.

**Chief communication mode (`#4668`).** Team Chief threads resolve a per-run
`ChiefCommsMode` (`standard` default or opt-in `tool_only`) with precedence
`thread override (settings key crew_chief_comms_mode:<thread_id>) -> ProjectCrewProfile.chief_comms_mode -> CrewGlobalSettings.chief_comms_mode -> standard`.
Before a run starts (and in `GET /api/crew/threads/{id}/bots`), `orbyn-core`
(`crew::channel_runner::chief_comms`) evaluates eligibility and MCP delivery synchronously:
non-Team/Solo/subagent/worker threads downgrade to `standard` (`not_team_chief_thread`),
engines with `capabilities.mcp == false` downgrade (`engine_without_mcp`), and ACP engines
that are neither Antigravity nor served by a direct engine-host MCP family downgrade when
`acp_mcp_bridge::bridge_program()` is absent (`mcp_bridge_unavailable`). Migration 162 adds
`runs.chief_comms_mode` and `runs.chief_silent_handoff` to `runs` and protects both under
`runs_terminal_is_final`; `Store::set_run_chief_comms_mode` is idempotent on retries,
`Store::append_run_events_with_audit` commits audit and multi-event writes in one
`Immediate` transaction, `Thread.last_run_silent_handoff` projects silent handoffs to
thread reads, and `PUT /api/crew/threads/{id}/comms-mode` (`Person`, `local_only`,
`STATE_CHANGING`) audits `crew.chief_comms.mode_changed` before mutating or clearing a
thread override (cleaned up on thread deletion).

A person can start an interactive Crew goal from a trusted Git project with a Ready Team
profile and Full Autopilot. The admitted run has the actor `person:crew_goal`. Only that live
parent run may create its plan, once. The service reads the objective, acceptance criteria and
delivery choice from the original prompt. Worker messages, ordinary chat and automated wakes
cannot start goals. Admission pins a clean starting commit and the exact configured checks.
A worker, a Codex Tester and an independent Codex Reviewer must be enabled. Currently only
the Codex driver supplies the required checkout data. Background Crew keeps its own policy.

The lead sees the enabled implementation bot IDs and the project's configured
coding limit. A bot has one queue, so concurrent coding needs distinct identities
with separate worktrees and disjoint owned paths. In Parallel mode the
lead may request `parallel: true` for independent assignments to the same
enabled, isolated Builder. When that Builder is busy, Crew can allocate a
thread-local identity with the same provider, model and effort. The project
limit is a ceiling. Temporary identities never change the saved roster.
The scheduler still decides which slots and leases are available. The lead assigns
shared files and exclusive resources to one owner at a time. Tester (QA in setup)
and Reviewer stay separate from implementation.

A scoped isolated writer starts from a clean commit in the lead's history or
a previously accepted contribution to the same goal. The service checks the
resulting Git diff against the assignment, including both sides of a rename.
A rejected checkout stays available for inspection. Reusing the bot does not
accept the rejected commit. The service records each accepted writer tip in
`writer_head` with the result. Checks, review and completion require the combined
candidate to contain every current recorded tip. Preserve commit ancestry when
integrating these branches. Earlier attempts without receipts remain readable.

When a scoped goal writer finishes with unstaged edits in its dedicated
worktree, the service can commit verified changes under the active lease.
This handoff supports up to 128 regular UTF-8 files of at most 1 MiB each.
Deletions, staged changes and protected paths require a separate handoff.
The goal lead can call `action=integrate` to combine accepted tips before
verification. The service builds a candidate first and fast-forwards a clean
parent checkout. Conflicts stop integration. This action has no remote effects.

For a goal, the lead submits dependency steps through `crew_delegate` and assigns every ready
step to an enabled specialist with a decision reason. A durable claim precedes queue admission.
The project concurrency limit, FIFO ordering, lease and permission checks still apply. Each
attempt keeps its own queue, start and end times. A stopped or failed turn cannot pass a gate.
A Tester must report a pass and produce a successful driver result for each configured check.
A Reviewer must run the full diff from the pinned baseline and explicitly approve. The service
checks the command, working directory and outcome. Both gates require a clean checkout
at the same integrated commit as the lead, in the same Git repository, before and after the
run. Reopening work invalidates dependent evidence. If the commit changes, a former pass
cannot complete or deliver the goal. Patch delivery stays local. A requested pull request
or merge needs a matching service-side forge receipt and never changes permission policy.

**Reusable workflows.** A project can save up to 20 plan templates through
`crew_delegate(action="save_workflow", goal_id, name, include_prompts?=true)` from the current
goal's plan; only the goal lead may call it. `crew_workflows` (migration 140) stores the id,
project, bounded unique name (case-insensitive per project), ordered secret-scanned step templates
and timestamps; it never stores secrets, private logs or run evidence. Each step carries
`id`, `label`, `kind` (work/check/review/delivery), `role` (lead only for delivery, check→tester,
review→reviewer, work not lead/reviewer/tester), `depends_on`, the independent `review` flag and
`review_kind`, an optional check definition (`project` or 1–24 bounded commands on check steps)
and an optional prompt template with a literal `{objective}` placeholder or plain text. Templates
are validated against the same plan rules as a goal plan (3–24 unique IDs, known distinct
dependencies, acyclic graph, every work covered by a downstream check and review, delivery count
matched to patch/pr/merge, one delivery step dependent on all gates) plus the template rules and
secret scan; duplicate names, over-cap saves and invalid templates are refused before any row is
written. `GET /api/crew/projects/{id}/workflows` (`Local`, Preview) lists the project's workflows
by name with the ordered steps inline, a `step_count` and per-kind counts; prompt templates are
already secret-scanned at save and are the only prompt text returned. A workflow is used with
`crew_delegate(action="plan", workflow_id, objective?)` during a goal planning turn: the plan's
objective/acceptance/delivery still come from the person's current request, the template's steps,
roles, review gates, checks and prompts (with `{objective}` replaced by `objective` when given,
otherwise the request's objective) are copied onto the new goal plan, and the same plan rules run
again; an unknown or other-project workflow is refused with the same sentence and the existing
`action="plan", steps` path is unchanged. `DELETE /api/crew/projects/{id}/workflows/{workflow_id}`
(`Person`, local only, Preview) deletes one project-scoped workflow; an unknown or other-project id
is `404`. The plan is then dispatched by the Chief as usual; no HTTP route saves a workflow or
silently starts a goal.

For a merge, the lead requests a formal candidate with `crew_start({goal_id, head})` after
the channel gates pass. The service binds that task to the goal and baseline. The lead uses
the passed task ID for `crew_review` and checks findings through `crew_review_status`.
While verification, review lanes or fixes are running, the lead waits for their normal result
notices. These notices carry the goal ID so a stop can remove them and cancel just the
associated formal work. A stopped or superseded candidate cannot wake the lead.

Pause prevents the next claims while existing workers settle. Resume queues one lead message.
Stop cancels only the goal's attempts, tagged wakes and originating turn. A human turn and
unrelated queue entries survive. Transient CI can wake the interactive lead after 30, 60 and
120 seconds within the project's consecutive Chief wake ceiling (`chief_wake_ceiling`). Each
wake requires a new authorized delivery call for the same candidate. A hold or exhausted wake
ceiling pauses the goal. No timer persists
across restart. Restart can continue queued tasks with durable queue entries. A worker whose effects are uncertain is
marked interrupted and the goal pauses for reconciliation. Thread channel events invalidate
the live view, which reads the latest plan and attempts from the existing bots snapshot.

An unmet active goal with no live worker is validated before the lead is woken or
paused. The stored goal is classified into closed states: ready steps, awaiting
completion, blocked (including a stale wait), a valid live or scheduled CI wait,
exhausted, or an invalid plan. A live attempt whose prerequisites are still current, or
a CI delivery wait whose bounded recheck is scheduled and whose two-part run marker is
present, is accepted without an idle wake. Invalid or cyclic plans, stale waits,
exhausted budgets and CI waits without a scheduled recheck pause the goal with a closed
blocker; in-flight lead runs, pending batches, formal waits and a held or busy lead queue
are checked first so a terminal pause never fires mid-flight. Ready, awaiting-completion
or no-ready-work goals get one corrective planning turn keyed on current progress
(passed evidence and writer tips; attempts, failures and clocks do not re-arm it); if
nothing advances, the goal pauses with `no_progress_after_corrective_turn` and the
closed advance/blocker detail. The existing `chief_wake_ceiling` caps the reminder.
The service never fabricates a step, task or attempt, and completion still requires
every step pass plus the existing writer, check, review and delivery proof; text-only
replies and failed retries cannot complete or re-arm an unmet goal.

When Chief of Staff delegates one or more channel bots via `crew_delegate` during a
parent turn (`DelegationOrigin::ChiefOfStaff`), `ChannelWakeCoordinator` registers
each task before enqueuing it in `BotDrainScheduler`, buffers settled outcomes
(`Done`, `Failed`, `Stopped`, using the finished run's assistant reply from
`Store::run_assistant_reply` rather than whole-thread `recovery_handoff`) by
`(parent_thread_id, batch_run_id)`, and persists active pending batches and
separate `consecutive_wakes` (settled-batch) and `goal_wakes` (CI-recheck and idle-goal
follow-up) counters in SQLite (`settings["crew_channel_wake_state"]`) across
restarts. Once the parent turn completes `Completed` and every bot in that batch
settles — including a batch whose outcomes are all `Stopped` — and the project's
consecutive auto-wake ceiling `chief_wake_ceiling` has room (new profiles pin 20, and
legacy stored profiles keep their old effective `turn_budget` cap once migrated), the core
enqueues one consolidated `crew_note` wake turn wrapped in
`<crew-bot-results batch_run_id="…" count="…" trust="data">…</crew-bot-results>`
(redacted, closing-tag escaped, bounded to 24,000 chars). A capped batch stays pending
instead of being removed, so a later reset or flush can deliver it. Team-mode channel parent
`crew_note` runs are `judged_by_work`, while human turns on the same thread still owe
a reply and reset both wake counters on `admit`, `enqueue`, and `steer`. When a
`depth = 0` Task Lead channel bot delegates a bounded `depth = 1` helper
(`DelegationOrigin::Bot`), the helper's outcome and consolidated `crew_note` wake are
routed back to that calling Task Lead bot's child thread rather than Chief of Staff.

After a successful direct Task Lead to helper dispatch, the live channel
update can carry a transient `handoff` with `task_id`, `sender_bot_id` and
`recipient_bot_id` scoped to the parent thread. It records queue admission
only. Engine start, worker acceptance and task completion have separate
evidence. The hint contains no prompt or result and has no effect on routing,
permissions or wake budgets. Snapshots omit it, including on reconnect.
Clients without this optional field keep their existing behavior.

An active interactive goal can wake the lead earlier when a successful step
unlocks an unclaimed work step while another bot is still running. The parent
turn must have completed. The wake consumes the batch wake ceiling and includes
the settled results once. Outstanding tasks stay registered for their later results.
Ordinary Team turns still wait for the entire batch. CI-recheck and idle-goal wake
reminders use the separate goal follow-up counter, so they neither consume nor refund the
settled-batch allowance; both reset on a human turn.

Human `@mention` and drawer replies (`DelegationOrigin::Human`) never auto-wake the
parent, and parent `cancel`, `force_stop`, and `ThreadChannelService::stop_all` clear
pending wake batches (including nested helper batches).

Order 4 Slice A adds **observation only** of automatic lead wakes; it never suppresses,
postpones, retries, makes conditional or changes one. The probe runs synchronously
immediately before an existing automatic enqueue (`enqueue_cos_wake_if_ready`,
`enqueue_for_lead`, or the formal-result notice in `tell_lead`); the core compares an
in-memory, clock-free plan fingerprint — goal revision; active work (identity/state tuple only:
task, bot, step, state, origin, batch and depth; drain phase, progress counters,
waiting-approval flags and per-run budgets excluded), readiness, dependency evidence,
approval row identity/state, lease/write scope (formal recorded leases plus channel owned
paths, worktree presence and is-writer), permission/authority state, budget context
(effective wake cap, profile task window and active task windows; wake counts, progress
counters, crew-wide and background budgets excluded), the in-memory human-guidance epoch
and the delivered-result trigger identity (batch outcomes, pending CI, review key, formal
result id/state/held-message presence, counterexample, idle/protected; goal attempt states
are also in goal revision) — with the baseline from the last successful automatic wake for
that project and thread. It records only closed reason codes and bounded counts (`changed`,
`redundant_candidate`, `unchanged_idle`, `baseline_unknown`, `protected`, `unavailable`) as
one `tracing` info event target `crew::wake_observe` and in a bounded in-memory per-project
map (`CrewRuntime.wake_observation`: 256 baselines, 64 projects, 512 records, 64 active
entries, 200 approval rows, 65 approval threads, 128 lease rows, 24 trigger parts/4,096
trigger bytes, 1024 guidance epochs; no persistence, table, migration, scheduler or
ledger). Protected human resume and person-retry edges are never compared and clear the
baseline; human messages, steers and resume bump the guidance epoch; clearing wakes
(`clear_crew_channel_wakes`), stop-all, archive retirement and `close_lead` invalidate the
parent and helper baselines. A single-bot stop takes effect at settlement (a stop-only batch
settles and wakes/records like any other batch); the channel `on_stop_all` callback clears
and persists wake state without invalidating, and its current callers invalidate first, so
that is a latent gap only. The baseline advances only after a successful automatic enqueue; failed enqueues,
unreadable or oversized state and protected edges fail open, and after restart the first
candidate is `baseline_unknown`. Observation does not write wake state, goals, queues, audit,
thread events or settings, does not start a model call, and does not alter prompts, caps,
pauses or rollbacks; `saved_chief_calls_observed` stays zero and `redundant_candidates` is a
separate counterfactual count. Any later suppression slice must still re-read cancellation,
guidance and authority before skipping an edge.

Order 4 Slice F1 adds the first **opt-in, default-OFF** suppression of automatic lead
wakes, currently limited to one edge: `WakeEdge::CiRecheck` at the existing delivery recheck
count **1 or 2** only. The flag is `CoreConfig.crew_wake_suppression` (default `false`),
parsed as `ORBYN_CREW_WAKE_SUPPRESSION=1`/`=true` beside `ORBYN_CREW_PREVIEW`; it is independent
of Crew Preview, the Slice A observation switch and Order 2 execution policy, and off means
every wake stays on the pre-F1 path (the Slice A trace/record shape is unchanged). Only the CI
timer call site in `goals/delivery_wait.rs` evaluates the gate; `idle_goal`,
`batch_settlement`, `early_goal_release`, `formal_result`, `review_notice`,
`counterexample_escalation` and every direct/human/stop/approval/lease edge never enter it
(structural allow-list; no generic bypass in `enqueue_for_lead_wake` or
`enqueue_cos_wake_if_ready`).

The gate re-reads live state immediately before the existing reservation: the goal is active,
the same id and its `Waiting for CI` pending tuple still matches; the lead is allowed, the
project trusted, `validate_goal_checks` passes, the lead queue is empty and no lead run is
active; fresh ten-field observation probe is `redundant_candidate` (all ten fingerprints equal
the last actual automatic-wake baseline); **strict useful work** is active — at least one active
channel worker entry whose task is not the pending-CI lead attempt, a queued/running goal
attempt other than that attempt, ready goal work, or pending batch outcomes; a lone
`Waiting for CI` attempt does **not** count (`no_useful_work` → wake); formal leases on active
attempts are read live against the clock (a lazily-`Granted` lease past `expires_at`, an
`Expired` lease on an active attempt, or a read error refuses suppression —
`lease_expired_or_unknown`); and the wake ceiling still has room (read-only
`can_reserve_goal_wake`; at cap the existing budget pause runs and nothing is suppressed).
Permission/trust/autopilot, approval rows, lease/write scope and guidance epoch changes map to
closed reasons (`permission_changed`, `approval_changed`, `lease_expired_or_unknown`,
`guidance_changed`, otherwise `changed`/`authority_changed`/`queue_failure`/`state_unreadable`).
Terminal count 3 always wakes (`terminal_recheck`); count 4 keeps today's pause. Any unknown,
read error, race, eviction/restart (`baseline_missing`), missing trigger (`trigger_missing`) or
protected edge wakes. These checks match the pre-existing guards, except that the gate adds
live queue/lead/authority revalidation and explicit lease expiry.

The check, skip decision and next schedule are one critical section under the existing
`channel_runs` lock: inside that single lock the gate re-validates the recheck count and task,
the wake ceiling and useful work (active entries/pending batches), and on a skip advances the
existing cadence by exactly one count before releasing the lock and spawning the same bounded
CI-recheck timer. On a skip: no `reserve_goal_wake`, no `consecutive_wakes` or `goal_wakes`
change (no increment, reset or refund), no batch pop, the Slice A baseline is **not** advanced
(it stays on the last actual wake so repeated checks compare the same state), and the existing
3-recheck/120 s/4th-pause bound and messages are unchanged. A skipped recheck is recorded as `suppressed` with reason
`redundant_unchanged` in the in-memory observation record and counters
(`automatic_candidates` increments, `redundant_candidates` increments,
`suppressed_candidates`/`suppressed_ci_rechecks` increment, per-reason
`suppression_reasons` increment, `automatic_enqueued` and `enqueue_failed` do not;
`saved_chief_calls_observed` stays zero and actual wakes are reported separately). A
not-suppressed CI decision records `not_suppressed` plus its closed reason; a budget-at-cap
decision is `not_attempted` and is not an `enqueue_failed`. A repeat/actual enqueue advances
the baseline; a protected/human/clear/stop/archive event still clears it. The flag-off path
never probes for suppression, never writes a suppression decision, and leaves the A1 trace
event unchanged.

When a skip actually happens the service writes one bounded closed-code event
`crew.wake_suppressed` on the lead thread through the existing thread-event path
(`note_thread_event`, service-attested in the turn pump): schema 1, edge `ci_recheck`,
reason `redundant_unchanged`, the skipped recheck count (1 or 2), the next check delay in
seconds (60 or 120), `useful_work=true`, `authority_recheck=true` and `at`; no IDs, prompts,
paths or errors. It is written only after the cadence advance succeeds; an audit-write failure
is logged and does not undo the scheduled liveness path. The event is projected read-only as
`ThreadSessionView.wake_suppressed` (bounded to 20, oldest first, closed fields validated), as
a `Wake suppression record` section in the Session panel details, and as a Timeline row in the
Explain panel; malformed or open-valued events are ignored, and the projection adds no new table,
route or counter persistence. Unknown, unreadable, cap,
restart, terminal and rollback states never write it. Rollback is turning the env/config flag
off or reverting F1: no stored policy, queue, batch, lease or migration state is involved.
**F1 stays default OFF.** The recorded live observation audit found no qualifying count-1/2
CI-recheck encounter and no real skip (the window's promotion bar was not met), so flipping the
default remains a separate change that needs a future measured observation run, audit review and
explicit owner approval; the flag-off path and MIGRATION-free rollback stay as before.

**Execution policy.** Channel bot tasks run continuously (`CrewExecutionMode::Continuous`,
`EXECUTION_POLICY_VERSION = 1`) as the sole execution policy everywhere. Legacy stored profiles
omitting `execution_policy` or storing `"finite"` (either as a bare string or
`{"version":1,"mode":"finite"}`) decode cleanly as continuous without triggering
`CoreError::StoredDataDamaged`, while preserving `effective_chief_wake_ceiling()` fallback from
legacy `turn_budget`. Unrecognized future versions or modes decode tolerantly, round-trip
verbatim on read, are refused on save (`invalid_input`, 400), and execute continuously.
Channel launches still count `step_count`, mirror context usage, and enforce all seven real
safety guardrails: crash-loop `needs_person` (`worker_stopped_twice`), the `#4579`
operating-window capacity/spend ledger, the E1 stall / repeated-failure detector,
`chief_wake_ceiling` (default 20), device-wide `crew_turn_budget`, harness `TurnLimits`, and
explicit human Stop/Stop-all. Verification and goal proof, leases, approvals, goal attempts,
provider availability, and monitoring remain authoritative. The device-local crew-wide
`crew_turn_budget` and background crews' per-engine daily budget gate a new channel bot task's
first launch (fail-closed on unreadable budget or spend): every channel launch records a channel
`crew_runs` row (no `crew_tasks` row; `attempts` counts launches) so the same crew spend tally
includes channel tasks, and a background-run lead thread checks its daily budget for the
resolved engine before any worktree is created. The channel task turn counter
(`TrackedTask.turns_used`) and bounded last-launch turn snapshot persist across daemon restarts.

For `crew_delegate` channel bots, `StrictDepthOne` is enforced across every
delegation surface: `Core::crew_caller` treats channel bots as workers (never
`Caller::Lead`) so they cannot call legacy `crew_start`, `crew_review`, `crew_route`,
or `crew_merge_*`, `tools/list` hides legacy Crew tools from channel bots (and hides
`crew_delegate` at `depth >= 1`), and Autopilot (`review_channel_bot`) denies
built-in engine subagent tools across all channel bots. Autopilot also enforces
hard rules (`N1`–`N7`), denies `FileChange` writes for strictly read-only roles
(`Reviewer`, `Researcher`) even under `AutoEdits`/`FullAccess`, requires explicit
human approval (`Review::Person`, never silent `Review::Pass`) on `.env` and CI
workflow writes across all permission modes, enforces `owned_paths` leases
fail-closed (validated upfront in `crew_delegate`), routes sensitive manifest,
lockfile, script, and check-runner config writes under `WholeWorktree` through
`tier()`, and under `Supervised` / `AutoEdits` with Autopilot enabled auto-approves
safe read-only actions, in-lease writes, and configured project profile `checks`
commands. Any delegation with `worktree_isolated` or non-empty `owned_paths` is
marked `is_writer = true`, and `SingleWriteLease` treats empty `owned_paths` or
whole-repo globs (`"**"`, `"."`) as project-wide write leases regardless of
`worktree_path`.

When `crew_delegate` specifies `target_repo` or a worktree-isolated channel bot's
`owned_paths` all target a single nested Git repository under `<project>/repo/<slug>`,
`crew_bot_worktree` verifies the nested checkout stays inside the trusted project
(and is not an explicitly untrusted registered project), creates a per-`(thread_id, bot_id)`
collision-free worktree `<nested>-wt/crew-bot-<slug>-<hash>` (or `<repo>-wt/crew-bot-<slug>-<hash>`
for outer repos), scopes the active bot's `owned_paths` relative to that worktree,
and persists `worktree_path`, `worktree_branch`, and `worktree_base` on the delegated
child thread row in SQLite.

Per-bot cancellation (`POST /api/crew/threads/{id}/bots/{bot_id}/stop`, `Person`)
cancels only that bot's active worker run (never the parent Chief of Staff run),
releases its `max_parallel_bots` slot, pauses its task (`Paused` / `Stopped`) so
deterministic `"continue"` or `"resume"` re-enqueues a real worker run on its
rehydrated `Crew @<bot_id>` child thread, and clears stale tool calls.
`POST /api/crew/threads/{id}/stop-all` (`Person`) cancels all active bot worker runs
on the thread, clears queued bot tasks and pending Chief of Staff wake batches,
clears `owned_paths`, `active_tool_calls`, and `active_task_id`, and returns the
thread channel to `Idle`. Channel bot FIFO queues persist in SQLite
(`crew_bot_queue`) and persistent `Crew @<bot_id>` child threads rehydrate from
SQLite across daemon restarts; `ProviderFacts` and `SetupProber` treat runtime
`start_issue` (`SignedOut` / `Failed`) and `problem` reports as unavailable so
`Ready` profiles transition `Ready -> Stale` and `drain_project_queues` never runs
queued bots on a non-`Ready` profile. Substantial Builder completions transition
`Dispatched -> Reviewing` under `IndependentReviewGate` (`resolve_reviewer_bot`),
advancing `Reviewing -> Verifying -> Idle` once an independent Reviewer approves
and verification passes; `CoSDirect` settles to `Idle` when the parent run finishes
with no live bots, and saving a `Ready` profile transitions waiting `SetupGate`
threads out to `Routing`.

**Direct bot conversation.** A person can message one enabled bot directly in its
own conversation with `POST /api/crew/threads/{id}/bots/{bot_id}/messages` (`Person`, local only),
separate from the historical child transcript and the parent Chief composer. The command
re-reads the parent thread, its project, the bot's enabled roster entry and the Ready profile,
honours the chosen action exactly (`send`, `queue`, `steer` or `continue`) and never routes to
the Chief or another bot. `send`/`queue` enqueue through the bot drain without a Chief
inference turn or wake; `steer` injects into the confirmed running attempt and is declined when
the bot is not accepting one; `continue` resumes a paused session explicitly or reuses an
eligible persisted session. One durable message id is kept per `(thread, bot, client id)`;
retries replay it and only a declined record may be retried. A snapshot deliberately
removed from the queue stays declined under that client ID, even after its bytes are deleted. Its state moves from `queued` to
`accepted` when the bot slot is granted and `delivered` when the worker run is admitted, or to
`declined`/`uncertain` with a reason from the real refusal; `crew_direct_messages` stores the
identity, target and state but never the message text; migration 139 adds the attachment
snapshot (ids, names, mime types, sizes and kinds only — never bytes or paths), kept on queued,
edited, removed, declined and delivered rows. Task-specific replies are declined explicitly, and
the command accepts no permission, model or lease override.
`GET /api/crew/threads/{id}/bots/{bot_id}/messages` reads the newest 100 records; viewing history
launches nothing. Capability checks and submission both resolve an exact bot ID across
the project and default rosters before accepting a display name. For a snapshot,
the admission transaction requires the exact requested ID of an enabled project
bot in a Ready profile. A display name or global fallback cannot receive it.

**Direct-message attachments are honest about the target.** `DirectBotMessageRequest.attachment_ids`
names ready attachments of the parent thread (upload and photo conversion stay the existing
`POST /api/threads/{id}/attachments` routes); unknown, other-thread or other-project ids are
refused before any record is created with `That attachment is not ready.` A direct message carries
at most 10 attachments, images up to 10 MiB, other files up to 50 MiB and 80 MiB in total, refused
before enqueue with `422 attachment_limit`. `GET /api/crew/threads/{id}/bots/{bot_id}/attachments`
(`Local`) reports the real target capabilities: every engine takes files as readable paths, and
images are accepted only where the engine truly takes image input (Codex's native local images and
the `pi`/`cursor`/`muse` host attachment families, and only when the selected model's reported
input modalities do not exclude `image`); other engines list only `file` with a plain reason, and
an image sent to them is refused `422 unsupported_attachment_kind` before enqueue. A steer is
text-only and refuses attachments `422 attachments_unsupported`. At worker launch the durable
message (looked up by the queue item's task id, so an edit, removal, restart or retry follows the
real row) builds a bounded, escaped `<crew_attachments trust="data">` block appended to the worker
prompt: text within 1 MiB becomes a masked copy under `<data>/crew/worker-attachments/<task>/`,
binary and image files keep their stored path, the person's upload is never rewritten, missing
files are named unavailable, and native image paths are also handed to the run for engines that
take them. Removing the queued message releases its attachments; switching recipients never moves
or rewrites an attachment.

**Queued direct messages are editable and removable before they start.** A waiting `queued`
message keeps its prompt in the bot drain's FIFO; `GET /api/crew/threads/{id}/bots/{bot_id}/messages`
returns it as optional `queued_text` only while the message is queued and its item is still
waiting. `PATCH /api/crew/threads/{id}/bots/{bot_id}/messages/{message_id}` (`Person`, local only,
body `{text}`) replaces the waiting prompt; `DELETE` on the same path removes the waiting item
before any worker starts and marks the message `declined` with reason `Removed before it started.`
(task id retained, no `queued_text`; a repeat DELETE is idempotent). A message that is not queued or
whose item already started is refused with `409 task_busy`; a started turn is never touched and
stays on the existing steer/stop controls. Unknown, other-bot or other-thread messages answer
`404`. Parking a queued message is not offered: the scheduler has no queue-held pause state. A
removed row may be retried through `POST` with the same client message id.

**Concurrent removal and same-id retry settle one row.** Direct-message row transitions — a send or retry from `begin` through dispatch and its task write, a queued edit, `DELETE` and orphan reconciliation — are serialized in one process, so a stale `DELETE` or reconciliation cannot settle a row that a same-id retry has just reset and re-dispatched, and a retry cannot observe a half-created row. The honest outcomes are: `DELETE` first leaves the row `declined` with `Removed before it started.` and no queue item, and the retry then recreates that same durable row with one clean queue item; or the retry replays the waiting row first and `DELETE` then removes it. Concurrent `DELETE`s are idempotent on the same declined record, an unknown message stays `404`, and a retry after a committed removal reuses the one row rather than inserting another. A restart has no in-flight transition: the declined row and the absence of a queue item are durable, a repeated `DELETE` returns the same record, and a retry after restart still reuses the one row (a lost queue row is cleared by the existing `DELETE` path).

**Stopped or interrupted direct messages settle honestly.** Stop Bot, Stop All, thread archive and
startup reconciliation settle a `queued` direct message whose scheduler item is gone as `declined`
with a plain reason (for example `Stopped before this message started.`, `Stopped all bots before
this message started.`, `Archived before this message started.` or `Interrupted before this
message started.`) and an `accepted` row whose run never confirmed as `uncertain`; delivered rows
keep their state and live waiting or active items are left alone. A queued row whose persisted
queue row vanished is reported as no longer waiting (never as already started) and `DELETE` clears
it as removed. `PATCH` bumps `updated_at` without changing the acknowledged state, and the
direct-message merge drops a stale `queued_text` when the confirmed copy omits it.

**Direct failure codes are additive, derived and never replace the reason.** `DirectBotMessage`
carries an optional stable `reason_code` for the three known terminal failure cases:
`not_dispatched` when dispatch itself failed (`declined`, reason starting `The message was not
dispatched: `), `run_unconfirmed` when run admission was not confirmed (`uncertain`, exact
reason `The bot session did not confirm the run.`) and `removed_before_start` when a waiting
message was removed (`declined`, exact reason `Removed before it started.`). The code is set
by the service from the durable `status` and `reason` on every direct-message read — responses
and history alike — so there is no new column and no migration. The plain `reason` text, the
`declined`/`uncertain` states and the visible `Not started`/`Uncertain` copy do not change,
and no request field accepts a code. Free-form acquire/setup failures (for example
`NoSilentModelSwap`), stop, Stop All, archive and restart settlements, early declines, queued/
accepted/delivered rows and legacy rows whose reason is not one of the three known cases carry
no code; an older row that already stores one of the exact known reasons derives the matching
code because there is no stored marker to tell it apart from a new row. A distinct failed-start
backend state is not introduced: failures before launch remain `declined` with their reason.

**A stopped bot parks its waiting queue.** A per-bot Stop while a turn is executing pauses that
bot and keeps its waiting FIFO items in place: their direct messages stay `queued` with
`queued_text`, remain editable and removable, and nothing dispatches while the bot is paused.
An explicit Continue resumes the same paused item and session at the front of the queue (its
message becomes that item's prompt); the parked items then drain FIFO, a removed item never
dispatches, and replaying the Continue id starts nothing again. Stop All and archive clear the
queue and decline its waiting rows, as above. Parking one queued message separately is still
not offered: the scheduler has no per-item queue-held pause state, and there is no `parked`
status or Park action.

**Session view.** `GET /api/crew/threads/{id}/session` (`Local`, read only) returns one
thread-scoped record in the panel's fixed order: Environment, Workers, Shared tasks, Background
jobs and monitoring notices. Workers come from channel bot summaries and goal attempts with
group `attention`/`running`/`waiting`/`settled`; shared tasks are the goal's durable steps with
blocked-by, owner, per-attempt history and a verification reading (`verified`, `pending`,
`stale`, `failed`, `unknown`, `not_required`); jobs fold `background.task.*` from the selected
thread and its known worker threads and attach to a worker only by the reporting thread. The
Chief plan and each worker's local to-dos stay separate. Notices coalesce verification states
with progress-based quiet/stall and repeated-call detection: the quiet/stall thresholds are
configurable (`crew_quiet_secs` 5 minutes, `crew_stall_secs` 15 minutes), declared waits, active
checks, approvals and running background jobs are excluded, and monitoring notices themselves cancel or
retry nothing; the separate bounded goal-attempt stall intervention below may pause once, never retry. Repeated-call detection uses the tool name plus its full canonical arguments as
identity and reports a current run once as the Chief-facing `repeat_calls` notice, escalating at 3,
5 and 8 consecutive identical calls (gentle, repeated, loop warning) with the count and tool named
in its detail; Orbyn has no engine prompt injection, so this is a notice rather than an injected
reminder and it mirrors DeepSeek Harness's `repeat-tool-reminder` thresholds `[3, 5, 8]`. A
different tool or arguments resets the run. A successful Orbyn polling call — `orbyn_thread_wait`,
`orbyn_preview_wait_for`, `orbyn_task_status`, `orbyn_preview_status`,
`orbyn_pending_requests` or `orbyn_queue_list`, bare or behind an MCP server prefix such as
`mcp__orbyn_engineering__` — ends the run without counting, and neither the call nor its outcome
marks progress; a failed call or a poll with no reported `tool.outcome` counts like any other call.
Repeated calls remain activity without progress. As of Order 4 Slice E1, the 3/5/8 escalation updates
one active notice in place, so it produces one monitoring delivery rather than three.

**Channel stall episodes (Order 4 Slice E1/E2).** Separate from read-only notices, a channel worker
gets outcome-aware stall fingerprints, one bounded intervention sequence and one safe pause. E1
covered goal attempts; E2 extends the same sequence to non-goal channel `crew_delegate` workers
(direct @bot/human work with origin Human, formal Crew/review lanes, custom modes and CI recheck
stay untouched). A progress scan carries a bounded fingerprint
(`sha256("stall:v1\n" + tool name (over 80 chars becomes `tool_hash:<16 hex>`) + "\n" + canonical
JSON/whitespace-collapsed input bounded to 8 KiB + "\n" + `ok`|`failed`|`unknown`)`), the progress
generation (meaningful progress only, never polling success, background progress/heartbeat or outcome
metadata), consecutive identical failed fingerprints at that generation, the durable failure episode
key (`sha256(task id + fingerprint + generation)`), open tool calls, successful-polling state and the
last outcome; raw arguments, secrets and answer-key-like content are never stored in the scan,
notices, rows, events or pause text. Only explicit `tool.outcome` success/failure, exit code or a
result error is `ok`/`failed`; an absent outcome is `unknown`, never a confirmed failure. Repeated
deterministic failure at streak 3 sends one checkpoint ask through the existing
`crew_checkpoint_requests` owner (`requested_by = stall`; migration 142, E2's all-channel extension described below, widens
the store's durable kinds to `stuck_quiet` | `possible_stall` | `repeated_failure` and makes
goal_id/step_id nullable, so a failure ask uses the `repeated_failure` durable kind and its ask
copy says repeated-failure, while its episode key is the failure key and its closed pause
cause/label remain `repeated_failure`) without waiting for quiet time. At most one checkpoint ask stays pending per attempt across episode keys: a Chief quiet
ask and an automatic failure ask reuse whichever is already pending; once that ask is acknowledged
and new progress starts a new episode, a later episode may ask again subject to the per-attempt cap. If unacknowledged,
the same episode pauses once at streak 8 or after bounded grace `min(crew_quiet_secs, 300)` seconds
with closed cause `repeated_failure`. An unacknowledged quiet/stall episode asks once at
`crew_quiet_secs` and pauses once at `crew_stall_secs` or after the same bounded grace with closed
cause `unacknowledged_stall`; an uncertain write turns the intervention into a pause with closed
cause `write_outcome_unknown` and never replays. Uncertain-write evidence is scoped to the current
attempt/run: a checkpoint on the worker thread with replay safety other than `BeforeAccept` counts
only when it belongs to the active run, or, with no live run known, when it was created at or after
the attempt started. An older row left on a reused worker is stale and does not pause a clean
attempt; rows are never deleted or replayed here. `MAX_STALL_EPISODES_PER_ATTEMPT = 2`; a third unresolved episode pauses instead of
asking again. Running background jobs, open tool calls, successful polling waits, approval waits and
`wait_reason`, CI delivery waits and queued/acquiring work are exempt; non-goal channel workers
follow the same sequence (only direct @bot/human, formal Crew/review and other lanes are outside E2);
a queued,
acquiring or lease-rollback transition clears any in-memory episode and invalidates its pending
timer so pre-rollback failure evidence cannot pause after work resumes. Background progress/heartbeat
keeps the worker alive but is not progress; a quiet/stall episode re-arms only on new progress or a
new failure. The scan reads the newest 5,000 worker events, and open tool calls are
additionally read from events after the latest run start (falling back to whole-thread history only when no run start exists) so an unmatched start older than
the tail still exempts a long Continuous run; other older evidence beyond the tail stays
fail-open (no false pause). Goal attempts pause the goal first (so idle/wake paths cannot
enqueue a retry) and cancel the one active child run; non-goal channel workers use the existing
`pause_bot_task`/cancel path, never create or update a goal, and show the paused bot in
`crew_thread_bots` (without a live run they pause through `pause_bot_task` directly). `run_ended`
records the attempt cancelled with closed evidence and label `Stopped · repeated failure` / `Stopped · unacknowledged stall` / `Stopped · write
outcome unknown`; a missing live run records the cancelled attempt directly. Human message, steer,
resume, stop/retire/archive, approval wait, run end and restart clear the in-memory episode; restart
fails open (no pause from pre-restart evidence; a pre-existing pending row is adopted with a fresh
grace window and the first evaluation asks once). E1/E2 are based on Slice B; E1 widens
`goals.rs` visibility and adds the human-clear call in `wake.rs`, while E2 adds the all-channel,
checkpoint and notice hooks only, so A1/B idle behavior and Order 2 are unchanged, and A1+B+E was
not built as a combined tree. Under a Continuous autopilot policy a
stall pause still applies; Continuous only skips the turn-window pause. E1/E2 never retry, replay, requeue,
starts a new attempt or clears an uncertain write; resume/continue is a person's action and starts a
new attempt. Three further notices
cover Chief monitoring without changing state: `write_overlap` compares declared write scopes
(brief files, granted write leases, channel owned paths) and observed changed files across live
writers, skipping reviewers and shared reads and proposing one owner or a path split;
`redistributable_work` lists unclaimed, dependency-ready goal steps whose downstream work waits
while an enabled capable idle bot (Codex verifier for check/review) and a free project slot
exist; active work is never listed, because moving it needs a checkpoint, reconciled changes
and old-claim release before a new claim. `worker_plan_lost` fires only when a worker reported
its own local plan before its latest completed compaction, made progress after it and never
reported the plan again; missing plan telemetry is unavailable, a changed plan is an intentional
edit, and the Chief's checklist is never substituted. `shared_tasks[].state` is `needs_person` while the step's latest task is held for a person, and its worker reads `attention` with `Needs person · automatic resume paused` when the attempt was interrupted; a manual resume clears the held reading so a held queued prompt can offer its normal Resume again. Reading the view starts no run and probes no
engine; the one durable write it may make is recording a checkpoint acknowledgement already
observed as a real worker report or meaningful progress after an ask, never inferred from elapsed
time. Additive session and motion fields: Environment reports `execution_host` (`local_service`
and the host OS family), the thread engine's cached `runtime_engine`/`runtime_name`/
`runtime_version`/`runtime_tier`/`runtime_installed` and `profile_kind` (`native`/`acp`); the
view carries the goal's plan-level `goal_acceptance`. Workers carry `attempt_id` (the same id as
`task_id`), `attempt_number`, `elapsed_secs`, `last_known_at`, their own last reported plan as
`plan` items with `plan_revision`/`plan_updated_at`, a pending `approval_id` or `question_id` on
their thread, a `failure_event_id` (`{thread}:{seq}` of the latest `RunError` or failed
`crew.bot_result`), and `verified_result`/`candidate_revision` computed only from a passing
check/review for the current candidate revision. Shared tasks carry the latest attempt's brief
outcome, declared `write_scope`, `planned_role` (from the step kind), `planned_owner` (absent
today: goal steps do not persist one, never guessed), `task_revision` (the board's last change
time for concurrent-edit checks, not a Git revision), `candidate_revision` (a recorded writer
head) and `acceptance_checks` (configured project checks for a check step). Jobs carry the
reported `exit_code`, a redacted `failure_reason`, `output_available` and a redacted `output_tail`
preview; a recorded log path makes output available without keeping raw output. That path is
also the only source for the bounded live tail `GET /api/crew/threads/{id}/jobs/{job_id}/log`
(Local): it reads only the `logPath` recorded in the selected thread's (or a known worker
thread's) `background.task.*` events, never a path from the request, so a job unknown to that
thread is 404 and a known job with no recorded path or a missing, symlink or non-regular file
answers `available: false` with `ended` still accurate. One poll returns at most the last 64 KiB
of the file as redacted UTF-8 (`[redacted]`), `truncated: true` when earlier bytes were skipped,
`available`, `ended`, and `next_cursor`; `?cursor=<byte offset>` returns the delta since that
offset (an absent, negative, non-numeric or out-of-range cursor is a first poll) and never lands
inside a multibyte character. Polling while `!ended && available` and replacing the shown buffer
when `truncated` is the live tail; there is no SSE stream. A handoff
carries `attempt_id`. Explicit deliverables (plan P1, design frame `crew-deliverables`): migration
137 adds `crew_deliverables`, unique per `(parent_thread_id, path)`, storing the producing task and
attempt, bot id, candidate revision (writer head for a goal work attempt, or the checked commit for
another finished Crew task), sha256 digest, size, selector and selected time; file contents are
never stored or returned. The Person/local-only route `POST /api/crew/threads/{id}/session/deliverables`
presents one file and `POST /api/crew/threads/{id}/session/deliverables/remove` removes it;
`crew_delegate(action="present", goal_id, step_id, path)` is the thin Chief command over the same
validation and storage. A path must be workspace-relative (no leading slash, drive, tilde,
backslash, `.`/`..`, glob, `.git`, control character), resolve inside the parent conversation's
checkout with no symlink escape, exist as a regular file no larger than 64 MiB, and be an observed
changed file of the task (kept `run_file_changes` for its engine run) or inside its declared write
scope (brief write files plus granted/transferred write leases). `ThreadSessionView.deliverables`
derives each state at read time without writing: `verified` needs both a matching current digest and
a recorded positive verification for the task and revision (all required downstream check/review
steps passed with `Verified HEAD <revision>` for a goal work attempt, labelled with their step
titles; or `crew_evidence` pass rows on the candidate commit for another task, labelled with what
the check proves); `presented` has a matching digest with no positive verification; `changed` shows
the recorded digest beside the current digest and size; `missing` means the path is gone; `moved`
means the path is gone but another observed path of the same task holds the recorded digest
(`moved_to`); `last_seen_at` is the last recorded observation time (presentation time) for missing
and moved rows. A read never claims verification without recorded evidence, at most 50 rows are
kept per conversation, and the selection is capped at 50. Context-source rows: the view
reads the newest well-formed W4 `context.injection` event for the selected thread (`context`) and
for each worker thread (`SessionWorker::context`) without merging the two. Only the newest record
per worker is exposed; older records stay in the event log, and no cross-attempt comparison
surface is built yet. `SessionContext`
carries the event time, schema, attempt id, engine, `context_sent`, `after_compaction`, instruction
state/complete and omitted paths, restore names, and `SessionContextSource` rows (kind, name,
origin, evidence level, version digest, bytes, count, included, unchanged, required names, note).
Rows are metadata only, capped and redacted; a malformed record is ignored rather than partially
reported, and no file body, prompt text or credential is read. Question/answer outline: the view
reads stored `QuestionRequest` rows (`question_requests`, the same record behind the
`ActivitySnapshot` `question` event) for the selected thread and its worker threads, oldest first;
injected context, retried prompts and tool output are never treated as questions. Each
`SessionQuestion` row carries its id, thread, worker thread and linked Crew attempt task when
known, state (`pending`/`answered`/`dismissed`/`expired`), asked/decided times, prompts (header,
question, advertised option labels, multi-select, allow-other, secret) and
`answer_option_labels` for non-secret prompts. Only an answer that matches an advertised option
label is surfaced; typed free-text answers and secret answers (masked as `[hidden]` in storage)
never leave the store through this view. Question text, labels and options are capped and redacted;
at most 100 rows, 10 prompts and 20 options are returned.

Only Core may write `crew.bot_result`. A failed outcome can include
`recovery: "tool_denied"` when the latest denial for that worker thread records
a tool refusal on the exact failed child run. Its `parentThreadId` binds the hint
to the receiving thread so a copied history omits it. This records a denial, without
attributing the failure to it or granting a retry. Older results and absent
evidence carry no recovery hint. Engine text cannot supply one.

**Trusted tool groups.** `GET /api/crew/threads/{id}/tool-groups` (`Local`, Crew Preview
only, `404` for an unknown thread) returns the Explain read model for grouping Code Mode calls
without guessing: `ThreadToolGroups { thread_id, groups: ToolCallGroup[] }`. A group is
`{ parent_tool_call_id, parent_tool_name, parent_description, run_id, trusted: true, child_count,
children }` and its children are `{ tool_call_id, index, tool, status, duration_ms? }`; child ids
are service-minted `code-run:<run_id>:<index>`, since inner calls record no provider event ids.
A group is emitted only when a recorded `code_runs` row of the requested thread has non-empty
valid `code_run_calls`, and a recorded `ToolCallStart` of that same thread names Orbyn's
`orbyn_code_run` (bare or behind `mcp__orbyn_engineering__` / `orbyn_engineering.`) whose
matching `ToolCallResult` reply carries that run's run id — or, when no reply run id parses, a
resume call's recorded `run_id` argument does. The earliest matching parent call owns the run, so a
paused/resumed run never duplicates its children; `parent_description` is the safe label
`Code Mode run`. Runs without a matching parent, parent calls without a matching recorded run,
zero-call runs and malformed events/replies/call rows are omitted rather than guessed; only the
requested thread's records and events are read (no parent/worker leakage). Bounds: newest 20 runs,
newest 2,000 tool events, at most 200 children per group (first valid calls by index).

**Chief checkpoint requests.** Migration 138 adds `crew_checkpoint_requests`, one durable row per
`(attempt task_id, episode_key)` with `parent_thread_id`, `project_id`, nullable `goal_id`/`step_id`
(both NULL for a non-goal channel task; migration 142 — E2's extension; C #3685 also claims 142 on main, so recommended order E1/E1t → E2/E2t → C/Ct keeps E2 at 142 and renumbers C to 143, while if C lands first E2 renumbers 142→143 at rebase — rebuilds the table forward-only
and preserves existing rows), `task_id`, `bot_id`, `worker_thread_id`, `episode_kind`
(`stuck_quiet` | `possible_stall` | `repeated_failure`), the bounded note,
`requested_by` (`chief` | `stall`), `requested_at`, the worker event marker at request time,
`acknowledged_at` and `acknowledged_by` (`report` | `progress`). The goal's lead uses
`crew_delegate(action="checkpoint", goal_id, step_id, note?)`; no other caller, unknown goal/step, an
attempt without a running worker thread, or a worker in a declared wait, active verification, person
needs-you wait, pending approval or with running background jobs is asked. A Chief request is allowed only
at or after the quiet/stall review point (`crew_quiet_secs`/`crew_stall_secs`); the quiet/stall
episode key is `sha256("stall-quiet:v1\n" + task id + "\n" + progress generation)`, shared by the
Chief ask and the E1 automatic owner, so a repeat in the same quiet → stall episode returns the
existing request with `deduplicated: true` and sends nothing again, while new meaningful progress or
a run/state transition re-arms a new episode. A repeated-failure ask (E1) instead uses
`sha256("stall-episode:v1\n" + task id + "\n" + fingerprint + "\n" + progress generation)` as its
episode key and `repeated_failure` as its durable kind. Non-goal rows carry NULL goal/step and an ask
block without goal/step attributes; the automatic owner uses the same steer/queue ask path and never
creates or updates a goal. Asking never cancels, stops,
restarts or changes ownership: the ask reaches the worker through live steer or, when unavailable, a
queued Crew note for its next turn, and a pending request also appears as a bounded
`<crew-checkpoint-request trust="data">` block in the worker's turn context (the note is escaped as data
and never repeated when the prompt already carries the block). A worker's real report/text or
meaningful progress event after the request acknowledges it; run boundaries, errors, cancellations
and outcome metadata never do, elapsed time never does, and the first observation is kept. Pending
requests stay `requested` and are shown as “No answer yet”; reconciliation runs on the request, goal
status, session-view read and worker run end from already-recorded events. The session view carries
`SessionCheckpoint` on `SessionWorker`, `SessionAttempt` and the dedicated
`checkpoint_requested`/`checkpoint_acknowledged` notices (`state`, `requested_at`, `episode`,
optional `acknowledged_at`, `acknowledged_by` and `note`) for running attempts; settled rows keep the
state but no dedicated notice. Notes are single-line, at most 500 characters, secret-scanned and
escaped; worker output is never copied into the note or the request row. The E1 automatic owner
(above) records its own ask with `requested_by = stall` and at most one per episode; it never sends a
second ask for the same key, and only it can pause the goal/child once with a closed stall cause.

**Goal-round safety boundary (G3).** Orbyn keeps no separate persisted goal-round reservation between a checkpoint and an engine start, so there is no reservation/start gap in which a failed checkpoint could leak a next round. A round starts only from durable queue admission or a task claim: wake readiness and admission are checked under the channel lock; a failed wake enqueue rolls back the wake budget and pauses the goal with a resume note (`enqueue_cos_wake_if_ready`, `wake.rs`), a failed dispatch unregisters its pre-registered wake delegation, claims are once-only, and persisted wake batches prune interrupted parent runs on restart (`wake_batches_persist_across_core_restart_and_prune_interrupted_parent_runs`). A failed, cancelled or could-not-start attempt ends at its terminal/needs-person state and starts no next round automatically; a person's Resume or a claim is required. Repeat-call reminders are Chief-facing notices, not text injected into the running engine (accepted difference); checkpoint asks are lead-triggered or sent once by the E1 stall owner, and only the E1/E2 stall owner may pause once (never cancel-and-restart or retry); a person's Resume/continue starts a new attempt. This is accepted parity (G3): the DeepSeek goal-round reservation/start-failure guard has no direct equivalent because that split does not exist; the queue, wake-batch, claim and interrupted-run tests above are the equivalent safety net.

**Chief monitoring notice routing.** The session view's notice collection is shared (one collector
and one shared-task builder) with the Chief's run/wake context, so both reads always agree. For a
Chief/coordinator run, active notices not already delivered are appended as a bounded
`<crew_monitoring_notices trust="data">` block (at most 8 notices and 2000 characters; overflow is
delivered on a later run, never dropped permanently). Each entry names the kind, bot/task label,
short redacted reason and observation time; values are escaped as data, and worker output and
secrets are never copied. The block is data for the Chief's judgment only: it never cancels, stops,
restarts or retries work, changes ownership, or starts a run beyond the wake that already happened.
Delivery and clearance are recorded as a service-attested `crew.monitoring` custom event on the
Chief thread (`schema`, `at`, block digest/bytes, `delivered`, `cleared`, `active`, counts,
`no_side_effects` and honest note); the latest event's active keys are the dedupe state, so a still
active notice is not repeated on consecutive runs even across a restart, a resolved notice clears
and a later recurrence is delivered again. When a block is delivered, the existing
`context.injection` event also carries a `kind: "monitoring"` source row (`chief_monitoring_notices`,
count, block digest, included by Orbyn, honest note) and a top-level `monitoring` record with the
delivered entries, so Activity/Explain show the delivery without a new board or task list; the row is
recorded only when a matching service-written `crew.monitoring` event authenticates the block, never
for a spoofed block in repository instructions or a prompt. `crew.monitoring` and `crew_attachments`
join the pump's service-attested event names, so engines cannot forge either record. Worker, subagent
and other non-Chief contexts receive no block and write no record. The same audit trail records
clearance (`cleared` only, no block). `ThreadSessionView.monitoring` exposes those records on the
selected (Chief) thread — `at`, `delivered`, `cleared`, `active_count`, `no_side_effects` and the
honest note, oldest first and capped at 20 — so the Chief's Session panel shows what reached the
Chief's run context and what resolved without needing a worker Explain panel or a new board.

The completion decision counts all running jobs before limiting the rows shown in the session view.

**Delegated-work completion honesty (G11).** `ThreadSessionView.delegated_work` (additive; optional in the wire type, always returned by the service) reports whether delegated Crew work is finished independently of the conversation's own run state, derived only from stored workers, task rows, background jobs and queued direct messages; it never reads model text and never mutates work. `state` is `work_remaining`, `complete`, `none` or `unknown`. Counts are `running_workers` (group `running`) and `waiting_workers` (group `waiting`/`attention`: queued, paused, failed, interrupted or waiting on a person), plus four disjoint task buckets — `open_tasks` (not completed/cancelled and not blocked/ready), `awaiting_verification` (finished but not honestly verified: completed goal tasks whose verification is `pending`/`unknown`/`stale`/`failed` and non-goal tasks `verifying`), `blocked_tasks` (goal tasks blocked by an unfinished dependency) and `ready_tasks` (goal tasks `pending` and non-goal tasks `briefed`; total incomplete tasks is their sum) — and `running_jobs` (background jobs state `running`) and `queued_direct_messages` (direct bot messages `queued`/`accepted`). `complete` requires delegated work to exist, every count zero, completed goal tasks verified/`not_required`, non-goal tasks `passed` (or cancelled/closed), and every worker settled; a task checklist alone is never complete. `none` means no non-cancelled tasks, running/waiting workers, running jobs or queued direct messages (idle settled bots are ignored); `unknown` means an untrusted project (`untrusted_project`), scratch thread (`scratch_thread`) or incomplete data (`data_incomplete`, for example capped running-job history), and never claims completion. When a parent/Chief run ends with `work_remaining` or `unknown`, the service writes a service-attested `crew.delegated_work` thread event (schema, state, reason, at, run id and the same counts; no titles, text, paths or model reply); complete/none runs write nothing. The pump drops provider copies of `crew.delegated_work`, so an engine cannot forge the marker, and no model reply is edited or re-run. Reading the view starts no work and writes nothing beyond its existing checkpoint-ack reconciliation. **Model-facing note (G11 Phase 2).** At run start (after run admission, like the K5-a skill note), a trusted, non-scratch parent/Chief/person context whose live derived state is `work_remaining` or `unknown` (`data_incomplete`) receives one bounded (<=2,400 bytes) `<delegated_work trust="data" state="..." [reason="..."] at="...">` block: it tells the model not to state or imply that all delegated work is finished or verified, to keep verified results distinct from running, waiting, blocked, ready, awaiting-verification, queued or unknown work, and lists only the eight numeric counts. `complete`/`none`, bare `/compact`, untrusted/scratch, worker/subagent and channel-bot runs get no block. The note is once per run (not one-time or consumed): each qualifying run derives fresh counts from current session state, so a stale run-end marker neither forces nor invalidates a block. The service writes a `crew.delegated_work.shown` event (schema, kind, run id, state, reason, at, block digest/bytes, the counts, and the run-end marker's seq/state at attach time) before appending the block, and the existing `context.injection` event records a `kind: "delegated_work"` source row (`name` `Delegated work status`, `origin` `Crew board`, digest, bytes, `included_by_orbyn`, `at`, state/reason/counts, bounded note) plus a top-level `delegated_work` record only when the exact block matches the latest service-written shown event for that attempt and the referenced marker still exists with the same state; a spoofed block in repository text or a prompt, a copied old-run block, a mismatched digest/time/counts or a missing marker creates no row. `crew.delegated_work.shown` is service-attested in the pump, so provider copies are dropped; Explain renders the row through its existing raw-source fallback, while no model reply is edited and no work is started, stopped or reassigned.

**Worker plan restore-once (F5).** A Crew worker whose own local plan was lost after completion
compaction can call the allowlisted worker tool `crew_restore_plan` (no arguments; listed for
channel-bot and formal workers, refused for the Chief, person, non-current worker and non-worker).
A Crew worker/channel-bot Code Mode script may call it by that exact name too: the inner call runs
the same F5 handler (own plan, own thread, episode, one-shot/dedupe rules); the Chief and other
scripts are refused before dispatch, and replay re-checks the allow list.
State is event-based on the worker thread (no migration): service-attested `crew.plan_restore`
events with `state` `requested` | `applied` | `unavailable` | `cancelled` and `episode` = the latest
completed `context.compacted` event seq. The tool restores only that worker's own last recorded
`plan` activity snapshot before the latest completed compaction, bounded to 24 redacted items /
1,400 item characters; it never invents a plan, never copies another worker's plan or worker output,
never substitutes the Chief's checklist and never writes code, claims, stops or reassigns work. It
refuses without a completed compaction, without a usable pre-compaction snapshot (recording the
honest `unavailable` state), when a plan already reappeared after compaction, and after this
episode was already restored; a repeat while awaiting dedupes. A pending request queues a bounded
`<crew-plan-restore-note/>` Crew note when the worker is running (or is held for its next run) so the
next run applies it. At that run start the context builder appends a bounded, escaped, redacted
`<crew_restored_plan trust="data" items="N" at="...">` block once, marks `applied` with the block
digest, and a later run never repeats it; a new compaction starts a new episode. The session view
adds `SessionWorker.plan_recovery` (`state` `awaiting` | `restored` | `unavailable`, `episode`,
`requested_at`, `restored_at`, `item_count`, `unfinished`, `plan_digest`, honest `note`) and the
notices `worker_plan_restore_requested`, `worker_plan_restored` and `worker_plan_unavailable`, while
`worker_plan_lost` remains for a lost plan with no request and now points at `crew_restore_plan` once.
When a restored block was delivered, the existing `context.injection` event gains the matching
`restore.plan_restored` / `plan_items` / `plan_unfinished` / `plan_digest` fields, `worker_plan` in
`required_restored`, and a `kind: "restored_plan"` (`worker_plan`) source row, authenticated by the
matching service-written applied event/block digest so a spoofed block creates nothing. `crew.plan_restore`
is service-attested in the pump; no new board, page action or migration is added.

Selection, cancellation and application share a lock. Application checks the pending selection again before appending restored context.

**Person-selected recorded-context restore (K9-a).** A person can choose at most eight recorded items from one worker's latest completed compaction episode (Local routes, trusted project, parent conversation, known worker; never a person key): `GET /api/crew/threads/{id}/session/restore/candidates?worker=...&episode=...` (metadata and <=160-char redacted previews; 40 listed, `total`/`truncated`, secret-bearing items omitted with a `secret_omitted` count only, over-cap items listed `too_large` non-selectable), `POST .../restore/select` and `POST .../restore/cancel` (one pending per `(worker, episode)`, idempotent `selection_id`, `409 restore_pending`/`restore_already_applied`/`restore_no_compaction`/`restore_episode_superseded`, `422 restore_invalid_request`/`restore_item_unavailable`/`restore_over_cap`, `403 untrusted_project`; 1..=8 items, 4 KiB/item, 12 KiB block rejected over-cap, never trimmed).

Candidate sources are recorded only: live `thread_messages` user/assistant text (rewound hidden text already gone), recorded `ToolCallResult.content` (never arguments/reasoning/raw payloads), active decisions by id, decided approval rows recorded on the worker's own thread (pending prompts omitted; no raw `detail`/target), verification evidence recorded for the worker's own Crew task (`crew_evidence`; stored redacted excerpt; no task means none), a provider-recorded compaction `summary` only, the worker's own pre-compaction plan snapshot routed through F5, and current instruction files (re-read and digest-checked at apply). Kinds are `assistant_text`, `user_text`, `tool_result`, `decision`, `approval`, `verification`, `compaction_summary`, `plan_snapshot` and `instruction`; approval/verification use the same metadata + bounded preview, digest, secret omission and `too_large` rules as every other kind. Secret-bearing items never enter the list. Selection does not start or queue a run. The two K9 worker tools (`crew_context_candidates`, `crew_restore_context`) are also callable from Crew worker/channel-bot Code Mode scripts through the same Crew handler; the Chief and other scripts are refused even by name, and other Crew tools stay outside scripts.

State lives as service-attested `crew.context_restore` events on the worker thread (`requested`/`applied`/`cancelled`/`unavailable`/`superseded`; metadata only, never recorded text) and `SessionWorker.context_restore`; a new compaction supersedes a pending selection and a bare `/compact` does not consume it. On the next non-bare sent run, each selected `(id, kind, ref, source_digest, bytes)` is re-verified against re-read recorded sources and either rendered once as an escaped, bounded `<crew_restored_context trust="data">` block (with an honest recorded-data/not-instructions/not-replayed note) or recorded `unavailable` (`source_changed`, `source_missing`, `secret`, `too_large`, `already_applied`), never substituted. Plan items are not rendered in that block: they write or reuse the F5 `crew.plan_restore` request, dedupe with pending/restored state, and render through `<crew_restored_plan>` after the selection block. The applied event's `block_digest` authenticates `context.injection` `restore.selected_restored` (non-plan items), `required_restored` `recorded_context`, and per-item `restored_item` sources; a spoofed block adds nothing. No provider history is rewritten and no tool call is replayed.

Chief and worker initiated restore (K9-a Phase 2) uses the same core selection, apply and audit path through two model-visible tools, never automatically and never through a provider event. The lead/Chief-only Crew tool `crew_restore_context` (actions `candidates`, `select`, `cancel`) lists bounded candidates, selects explicit recorded item ids and `source_digest` values, or cancels a pending selection for a worker of the caller's parent conversation and trusted project; the recorded `actor` is `chief`. Workers (channel bots and formal workers) see allowlisted `crew_context_candidates` and `crew_restore_context` MCP tools that act only on the caller's own active thread and latest completed compaction episode; the recorded `actor` is `worker`. Both reuse the 40-candidate, 1..=8 item, 4 KiB item and 12 KiB block caps, secret omission, apply-time digest re-verification, one-pending rule, F5 plan routing and one-shot next non-bare run semantics; cross-worker, other-thread, untrusted-project and forged-field calls are refused, no run is started or queued, and the restored block intro names the selecting actor (`the Chief`/`the worker`) rather than claiming the person. `crew.context_restore` stays service-attested in the pump, so an engine copy is dropped and the applied block digest still authenticates `context.injection` rows.

**Restore confirmation boundary (S11/G10).** Recorded-context restore (K9-a) and own-plan restore (F5) are data/plan-only and never write code, claim work, start a run or replay a tool call. K9-a requires an explicit person selection or an explicit Chief/worker tool call naming worker, episode and item ids; F5 is requested only by the worker's own `crew_restore_plan` call and restores its own plan once. No separate confirm-before-dependent-writes prompt is added: after a restore, every dependent write remains gated by existing permissions, leases, approvals and verification, and a restored block is trusted data, not instructions. Provider-held history stays opaque and is never read.

**Plan E context and skill history (K5-a, K7-a).** The selected (Chief) thread's latest valid `skill.inventory` event becomes `ThreadSessionView.skill_inventory`: metadata only (`at`, `origin:name` identities in `added`/`removed`/`changed` capped at 20 each, the matching `*_omitted` counts, `inventory_complete` and an honest note that an incomplete scan can report a missing skill as removed). Malformed events are ignored (the previous valid event still reads), identities are redacted/bounded, and skill bodies, descriptions and paths are never read; workers keep their own pins and normally have no such event. `SessionContext` (selected thread and each worker context, never merged across threads) gains `attempts` (the newest five earlier `context.injection` records for that same thread, oldest first; the last entry mirrors the current record), `attempts_omitted` (older valid records beyond the five, a lower bound when history is truncated) and `history_complete` (true only when the 5,000-event tail reaches the thread's first event). Each `SessionContextAttempt` is the same metadata summary: attempt id, time, engine, context sent, after-compaction, instructions state/complete and recorded added/changed/removed instruction counts, omitted paths, required-restored names, source count, brief digest and skills-inventory digest; malformed earlier records are skipped, while a malformed latest record leaves `SessionContext` absent as before. No migration, route or new notice; reading writes nothing.

**Durable progress and session stats (S10, S4).** `SessionWorker.progress` and
`SessionTask.progress` expose the latest persisted `last_progress` recorded by a task's newest
`crew.task.resumed` or `crew.task.restart_stopped` audit row (`SessionDurableProgress`: `at`
audit-row time, `source`, `state`, `attempts`, `last_event_at`, the stored redacted one-line
`summary` (at most 160 chars), an optional `checkpoint`, and hold-only `reason`/`unknown_writes`).
When no row persisted such progress the field is absent; nothing is inferred and reading writes
nothing. `SessionWorker.stats` (that worker's own thread) and `ThreadSessionView.stats` (the
selected thread) are `SessionStats`: `turns`, `steps_completed`, `cache_hit_percent` (0..100),
`cache_read_tokens`/`cache_write_tokens` and `tokens_per_second` reuse the `/api/usage/sessions`
aggregation (`steps_completed` is one per effective billable request row, not a plan item; cache
hit is cache reads / (uncached input + cache reads + cache writes); speed is timed output /
decode seconds), and `effective_model`/`effective_effort` come from the thread's latest recorded
`engine.selection`. No `steps_total` denominator is invented. `measured_zero` marks a known
thread with no runs (`turns`/`steps_completed` are 0 only there); `unknown` marks runs without
billable rows (all counts/rates absent, never 0); a worker without a thread has no stats, and a
parent and child never borrow each other's readings. No route or migration is added.

**Compaction restore limits.** Compaction itself is provider-owned. Orbyn can
restore its own run context, brief and instructions on the next attempt, and a
worker can restore its own last recorded pre-compaction plan once; it does not
offer a user-selectable restore of individual compacted conversation history
items, tool calls or skill bodies, and there is no covered-history item list to
choose from (providers do not report covered counts; the UI says so). "Skip
unchanged material still present" cannot be verified against an opaque
provider-held prompt: unchanged instructions and skill inventory are reported
with `unchanged: true`, but Orbyn re-sends its own assembled context and does
not claim the provider dropped anything. Approvals, decisions, corrections and
verification records stay durable in the store; the worker's next attempt gets
the fresh brief, applicable decision/counterexample context and any restored
plan, not a replay of every earlier message.

**Team review evidence.** A substantial builder batch has its own review ID.
The independent reviewer returns one JSON object with `reviewId`, `summary`
and `verdict`. A verdict of `request_changes` sends the findings back.
An `approve` verdict also names the full `commit` and the protocol `task`.
The lead links that verification task with the exact brief input
`team-review:<reviewId>`. The service resolves a read-only Test brief to the recorded builder
checkout containing both the recorded completion commits and the current
heads of all successful builders. Missing commits block verification.
Retries keep their original baseline unless they move to another checkout.
Divergent heads require integration first. The worker borrows that checkout without owning it and
returns the candidate commit and pre-builder base. The comparison must have
a nonempty tree delta. The core checks the lead, project, current review
batch, clean checkouts, answer key, latest code gate and passing evidence
for every required check at the reviewed commit.
A missing reviewer, free-form response or completed tester turn supplies
no approval. An unverified result conveys no merge authority.

**Team planning.** The coordinator and its active workers use the masked
task, worker role and assigned paths to select checks. The current skill
profile determines which skills Crew can name. Missing skills leave the
underlying checks in place. For supported changes to theme, notification
or permission defaults, Crew replays two histories and compares storage
designs through a policy change, restart and unlock. Offline scenarios can
also test a missed update. Automatic comparisons stay in memory and add
advice to the turn. They create no experiment records, start no extra
engine and never satisfy the independent review gate. Write leases still
prevent overlapping assignments.

**Explore consequences.** In a local Team thread, a person can open a
trusted project's experiments directly. The service owns previews, runs,
cancellation, decisions and deletion under `/api/crew/projects/{id}/futures`.
Reads are local and writes require a person. Migration 120 retains up to
100 experiment records per project. Existing records remain available
regardless of the old project switch. For older clients, the service
reports `enabled: true` and accepts enabling as a no-op. Disabling is
unsupported. Cancel an individual pending or running experiment to stop it.
A person can delete a stopped record. Deleting an experiment removes decisions
whose current version derives from it; `crew.futures.delete` and
`crew.decisions.delete` audit rows are written in the same transaction before
any mutation. Restart marks interrupted runs inconclusive.

Each preview freezes a synthetic setting, operation, optional thread and
declarative settings model, revision, budget and guidance inventory. A Git
candidate needs a clean, stable checkout. A non-Git project can explore only
the versioned synthetic model. The service rechecks the digest on start,
completion and decision. A stale result requires a new preview. Retrying an
identical decision is harmless. A conflicting final choice cannot overwrite
the recorded rule. A deferral may be revisited.

The local runner explores at most 16 histories of up to two actions each.
It can also rehearse a policy lock on two frozen storage designs, combine
selected behaviors or probe an offline restart. It uses fresh in-memory
state, never executes target or skill code, and starts no provider. Its
60-second replay limit and incomplete observations yield inconclusive
results. The stored report describes a supplied model. It cannot certify
the application or infer lost intent from old records. Skill selection
reflects the active profile and available thread change records. A skill
digest establishes content identity only. Copying a brief or recording a
rule never dispatches work or grants permission.

**Decision continuity and skill read-proof.** A trusted project can store
versioned engineering decisions in SQLite (migration 122: `crew_decisions`,
`crew_decision_versions`, `crew_decision_scopes`, `crew_decision_evidence`,
and `crew_run_skill_ledger`; migration 153 adds `crew_decision_task_seen`),
exposed under
`/api/crew/projects/{id}/decisions`. Reads are local; recording, superseding,
attaching revision-bound evidence and hard deletion are `Person` routes that
check project trust and write an append-only audit row (`crew.decisions.*`)
before mutating. Recording an identical `(project_id, domain, setting_key,
choice_kind, rule_summary, source_ref_id)` is idempotent. Supersession
atomically marks the predecessor `superseded`, inserts `version_num + 1`
without rewriting old evidence, and advances `current_version_id`. Evidence
binds `(decision_version_id, check_id, tested_revision, config_digest,
result)`; a pass revalidates only for `tested_revision`, a fail transitions
to `contradicted`, and `unknown` stays `challenged`. A Futures decision with
`save_kind: project_rule` and choice `preserve`, `policy` or `custom`
atomically promotes into a binding project rule; `example`, `defer` and
`dismiss` never do. During Team turn planning (`channel_runner/planning`),
deterministic zero-LLM lookup (`resolve_for_task`) matches active rules by
setting key, repo path, path glob, semantic symbol, design frame, dependency
or explicit decision ID (enriching `sem_symbol` scopes from `sem_impact` when
`sem` is available on the checkout, with graceful zero-LLM fallback to path/glob/setting
keys when `sem` is unavailable), deduplicates once per `(task, version)`, surfaces
both sides of any incompatible conflict without silent tie-breaking, treats
evidence from a different revision as `unknown`, and wraps injected facts in
`<crew-decision trust="data">` so stored prose never executes commands or
grants permissions. Planning persists each task's delivered version IDs in
`crew_decision_task_seen` so a match is injected once per task across turns and
restarts, passes the checkout's HEAD commit as the candidate revision, and
reports a matched rule without verified evidence on that revision as unknown,
transitioning `recorded`/`applicable`/`revalidated -> challenged` with an
audited `crew.decisions.challenge` row before mutating. Planning batches
decision/version/scope/evidence reads and offloads `RepoStackProfile` manifest
scans off async worker threads. On a clean, unchanged revision, only a unique protected answer-key
test named `decision-<version ID>` can link its own pass or failure to that version
via `Core::record_verification_decision_evidence`. Scope matches, general reviews,
unrelated checks, skips and execution errors leave the lifecycle unchanged.
Trusted answer-key authors can obtain reviewed skill check IDs and descriptions
from `crew::decisions::skill_verification_checks`. The worker sees guidance only.
Successful MCP `skill_load` calls
record a `verified_mcp` entry. Successful file-read tool events (such as Claude's
`Read`) on native skill-root engines naming a `SKILL.md` under `.claude/skills/`,
`.agents/skills/` or `skills-local/` record `verified_fs` through
`Core::note_native_skill_read` with the `SKILL.md` SHA-256 in
`crew_run_skill_ledger`; failed or denied tool results, file contents and permission prompts never record a
read. A native engine without a
trusted read receipt stays unknown. File presence and permission prompts are insufficient.
Checks keyed as `skill-<name>-<one-based obligation index>` on the reporting worker
must cover all recorded obligations of a single skill revision before gates transition
`satisfied_state` (`Unknown -> Verified | Failed | Waived`) via
`Core::record_skill_obligation_verdict`, and both `read` and `satisfiedState` are
projected in the guidance inventory (`dna.rs`) and `Core::run_skill_reads`.
`dna.rs` derives its operation and changed-path checks from the same reviewed
50-skill manifest (`manifest_obligations`) rather than a separate Futures-only
skill map.
Live profile discovery with reviewed obligation metadata for 50 skills (`crew/skills`) lets a newly enabled skill be requested by exact name without a rebuild. Routing combines manifest-based
stack auto-detection (`RepoStackProfile::detect`, zero LLM calls, cached), dynamic
diff/owned-path expansion, tiered token-cost gating (`Simple <= 400`, `Standard <= 1,500`,
`Complex <= 3,000` tokens), a 4 MiB cap (`skills_refresh::MAX_SKILL_BYTES` /
`MAX_REFERENCED_BYTES`, while device skills keep 64 KiB) on library skill reads in
`SkillService::load`, and optional per-bot `skill_profile` overrides on `CrewBotConfig`
and `DelegateTask` (falling back to the parent thread's profile).

**Counterexamples.** A trusted project can record executable engineering scenarios and run
bounded counterexample discovery (migration 132, with integration evidence in migration 133; Next-Gen occupies 128–131 and the reconciled usage/selection stack 134–138: `crew_counterexample_scenarios`,
`crew_counterexample_runs`, `crew_counterexample_findings`, `crew_counterexample_comparisons`),
exposed under `/api/crew/projects/{id}/counterexamples`. Reads are local; scenario creation,
revision, acceptance and retirement, run start and cancellation, and finding assignment,
verification and dismissal are `Person` routes that check project trust and write an append-only
audit row (`crew.counterexamples.*`). A scenario is a closed declarative record over a
code-owned fixture (`reviews.switch-identity.v1`, `issues.switch-identity.v1`,
`inbox.draft-preservation.v1`, `chief.model-inheritance.v1`,
`reviews.switch-identity-fixture.v1`), 2 to 4 synthetic
items, allowlisted steps and an identity, completion, preservation or inheritance rule; it never
carries a program, path, URL, selector, script or command. Preservation and inheritance are
strict rules bound to their own P6 fixtures: each selects one item and waits for it, and a
non-loading frame that lost the visible body or detail heading fails rather than being merely
inconclusive. Those two fixtures have a cost ceiling of two schedules and a 30-second replay
budget regardless of what the runner advertises. Versions are append-only: a revision supersedes the previous
version in the same transaction and stamps a new canonical digest, and evidence binds the exact
version and digest. A scenario names one source; a correction must name a thread and a person
message in that thread. A correction- or decision-derived proposal is created as a draft and stays
provisional until a person accepts it (a manual write is active at once), and only the
person-owned decision route promotes a rule into binding project policy.

Exploration is bounded (at most 8 schedules, 3 fresh repeats and a 120-second replay budget) and
deterministic from the scenario. Each schedule runs through an explicitly configured,
capability-verified out-of-process runner (`ORBYN_COUNTEREXAMPLES_RUNNER`); the core sends one
closed `RunnerRequest` and judges the returned frames itself. A missing, failing, timed-out,
cancelled, stale, interrupted or mismatched runner, fixture or digest yields an inconclusive or
stale run, never a pass; runner samples may name only scenario items and known frame phases, so
raw observer or repository prose is never persisted. Runner failure diagnostics are folded to one
line, redacted and capped before entering an inconclusive run or comparison error (including a
fresh-repeat error); raw stderr is
never stored verbatim and the thread fallback for an inconclusive comparison is fixed text. A run
that ends without the requested
completion is inconclusive (`notCompleted`), never a pass or a finding, matching the Phase 1
reference judge; there is no local build fallback and no simulated Futures replay
substitutes for a browser observation. Every observed sample carries its `mutationBoundary` flag
from the observer's DOM-mutation sampling, so a transient violation keeps whether it was seen at a
frame boundary or only in mutation samples. The repository browser runner serves the real Reviews
and Issues pages, the code-owned P6 hand-authored pages (`inbox.draft-preservation.v1` and
`chief.model-inheritance.v1`), and, for the calibration fixture
`reviews.switch-identity-fixture.v1`, the code-owned hand-authored broken Reviews page; that
calibration is test scaffolding, not the production app, and the clean real pages remain the
positive controls. The Issues fixture has positive and negative controls (the real page passes;
the hand-authored broken/labeled/empty Issues pages exercise the same observer and rule), and
the P6 pages carry their own negative controls. The runner executes in an owned process tree
(`ManagedChild`; process group on Unix, job object on Windows), so timeout or cancellation stops
nested browser processes as well as the wrapper; the core owns and removes the runner temp root
on every exit path, and the repository browser runner tears down its nested Playwright group and
temp folder on signal or timeout. At most one live run exists
per project, and a service restart marks a lost running run inconclusive. A failing run shrinks to the smallest failing
sequence found within budget and repeats it from fresh state; only a repeatable failure becomes a
finding. Run settlement, finding creation and finding events commit in one transaction. One active finding covers a scenario version (rerunning it does not reset repair
attempts; verified or dismissed findings allow a new record); one repair owner and a different
independent verifier are required, verification needs a passing run finished after the
assignment, and a failed-verification attempt limit escalates to the person. A repeatable finding
in a Ready project automatically selects one repair owner (a Builder writer first) and a different
independent verifier (a Reviewer first), dispatches the owner through Crew delegation and records
the task on the assignment; calibration and P6 test-scaffolding findings stay open for a Person.
For provisional maintenance repairs the writer must run in an isolated Git worktree.
The verifier must remain an enabled, read-only Reviewer in the project roster at launch.
Core freezes its clean starting commit before launch and requires a successful task and a
new clean descendant with a changed tree. The assignment note holds the starting commit,
then the repair commit when the independent verifier is dispatched. Both tasks must finish
successfully. A dedicated verifier task requires an explicit pass and a nonempty summary
bound to the captured commit. This scenario verdict cannot close the separate Team review
or approve a diff. Both checks must observe that exact commit and tree with the same build stamp
through a variant-aware runner. Missing or inconsistent proof escalates without a verdict.
Acquisition, capture and verdict each check the running job and its policy version inside
the finding transaction. A scheduled check of an active scenario records any finding
without delegating repair under the check-only grant.
A queue failure restores the finding to Open, and a failed redispatch after clearing a task link
escalates with the previous link and a Needs-you row instead of leaving an assigned finding without
a task. When the owner task settles, the core dispatches the verifier bot;
when the verifier task settles, it replays the unchanged scenario version and one deterministic
unseen timing variation from fresh state, persists both runs and records the verdict with the
acting verifier bot and both run ids. Passing both verifies the finding; a failure increments the
attempt counter, redispatches the same owner once more below the limit, and at `MAX_FAILED_REPAIRS`
(2) escalates with no further automatic work. The two verification observations set the run
confidence together: Repeatable when they agree and Unstable when they disagree, never Repeatable
from one observation. A failed fresh observation that is inconclusive, has no usable runner or
fails to run spends no attempt and records no verdict; it clears the verifier task and claim and
escalates the finding with a Needs-you row rather than leaving it in Verifying. The verification
claim and verifier task
id on the assignment are written atomically, so a repeated task-settled signal cannot start a
second check. An escalated finding whose repair was a channel-delegated task (not a Crew task row)
appears in the Needs you inbox as a `task_needs_person` decision row (non-dismissible, with the
finding's title, reason and Chief thread); re-assigning or dismissing the finding clears it. A
linked Crew task still moves to `needs_person`, and the escalation note still wakes the Chief
thread when no inbox task row applies. Evidence is redacted
by default and the scenario retired or revised mid-run makes that run stale. A repeatable
failure records the redacted observed frames of its first failing fresh repeat for the inline
replay; a pass records none. In a Chief thread the finding is a persisted
`crew.counterexample_finding` event with a plain fallback message, projected in the timeline and
hydrated from the Local finding and run reads; opening or compacting the thread redraws the same
card, its replay with a text equivalent, its reduced sequence and evidence, repair ownership and
escalation, and a person-only dismissal. Four-version comparisons replay one frozen schedule
against base, A, B and A + B through a variant-aware request; the runner must advertise variant
support. The repository browser runner advertises variants when a person-configured `--variants`
map resolves four clean checkouts with distinct commits and trees, each with a matching build
stamp and built UI; it returns the observed tree (commit, tree object id, clean flag, custom tree
digest, binary and UI digests) and the original build stamp (builder, tree digest, tree and
commit), which the comparison evidence retains, and the core requires frozen non-reserved
candidate revisions, distinct four commits/trees and unchanged trees across repeats. The variant
map may name a distinct `orbynd`
binary per slot (`--<slot>-orbynd`), so backend-changing candidates run their own service
binaries; each observed tree records the SHA-256 of its own configured binary. A runner digest
pin in the person-configured runner JSON (`digest`) or config is checked against the capability
probe's digest, and a mismatch reports the runner unavailable instead of trusting it. A missing,
dirty, duplicate, mismatched, shifting or unadvertised variant is inconclusive; the static
calibration and P6 hand-authored fixtures are not advertised or accepted for variant requests,
and the opt-in real-build spec exercises four real variant trees (frontend variants over one
backend in the shipped demo, distinct backend binaries when configured). Relevance
selection keeps at most four overlapping pairs and replays the highest-ranked one; classification
and question detection reuse the pure engine. Only a clean four-version result with two valid
fixes that differ observably raises a question; a pre-existing base failure, an interaction, an
investigate result or an inconclusive combined version records the versions and classification
without asking the person to choose. Choosing fix 1 or fix 2
atomically records one project decision with the dedicated source kind
`counterexample_comparison` and evidence check kind `counterexample_comparison` (migration 150
widens those CHECK lists while preserving existing rows), `source_ref_id` naming the comparison,
bound to the compared revision and comparison digest, with repo-path scopes for the selected
pair; accept both, decide later and dismiss record no policy. A changed scenario or checkout revision marks the
comparison stale: choosing is refused, while decide later and dismiss remain available and still
record no rule; the answer transaction re-resolves the checkout root and rechecks the scenario
version, digest, status and checkout revision inside the transaction. A version that fails after
its first replay keeps its recorded trace while staying inconclusive and accepting no tree. A
Person can cancel a live comparison through `POST
.../comparisons/{comparison}/cancel`; it becomes inconclusive and a late result cannot overwrite
it. A question
is a persisted `crew.counterexample_comparison` timeline event rendered as a paired card
hydrated from the Local comparison read; routes are `POST
/api/crew/projects/{id}/counterexamples/comparisons`, `GET
.../comparisons/{comparison}`, `POST .../comparisons/{comparison}/decide` and `POST
.../comparisons/{comparison}/cancel` (Person,
enforced, local only, audited `crew.counterexamples.comparison.*`). Comparison settlement and its
card event commit in one transaction. Person DELETE routes remove a scenario family, a finished
run with no finding, a terminal finding or a settled comparison not bound to Reality
(`DELETE .../scenarios/{scenario}`, `.../runs/{run}`, `.../findings/{finding}`,
`.../comparisons/{comparison}`), all audited;
active findings, live runs, open comparisons and Reality-bound comparisons are refused deletion.
Bounded tables auto-prune the oldest terminal row in the insert transaction instead of wedging at
a cap. A Person `POST /api/crew/projects/{id}/counterexamples/retention` trims the oldest
terminal rows to optional per-list caps with `dryRun` and per-row audit rows, refusing when
protected rows alone exceed a cap. The full contract is in
[docs/counterexamples.md](counterexamples.md).

**Counterexamples → Reality measurements.** Migration 133 adds immutable Reality bindings and
independent gate receipts beside the Counterexamples comparison record. A settled comparison can
be explicitly bound to a proposed Reality run with a one-to-one candidate map; the binding freezes
the initiator, base, fixture, scenario, runner, schedule, observed commits/trees, canonical
physical workspaces and the `a_then_b` merge commit/order, and refuses mismatched refs, workspaces,
map entries or merge order. A separate verifier runs person-configured tests, migration and
security commands (plus required offline/accessibility/metric/primary-metric commands) in each
bound candidate workspace at its exact commit/tree; receipts keep only command, exit status,
duration and output hash/size. `Core::crew_counterexample_prepare_reality_import` rechecks the
current scenario, settled repeat-consistent comparison, budgets and receipts and marks the binding
ready with an evidence digest. The Core-only `CounterexampleMeasurementSource` reads immutable
records without executing or using the network, recomputes the binding, receipt and measurement
digests, verifies the run/initiator/criteria/mapping, refuses pre-existing, interaction,
inconclusive or unconfirmed outcomes, and supplies `Measurements` to the in-process
`Core::import_reality_measurements` importer (`actor = core:counterexamples`; evidence
`orbyn://counterexample/comparison/<id>@<digest>`). Exactly two measured candidates are supported;
import is atomic, leaves the run proposed on any failure, writes no candidate rows on refusal and
never merges or moves candidate branches. Person HTTP routes bind a comparison to a run
(`POST /api/crew/projects/:id/reality/:run_id/bind`) and import its measured comparison
(`POST /api/crew/projects/:id/reality/:run_id/import`, optionally running person-configured
independent gates first); no route or model tool accepts a caller score, and gate receipts stay
Core-owned. The former always-refusing `/evaluate` route is gone; `GET
/api/crew/projects/:id/reality/:run_id` inspects one run's candidates. Unmeasured optional
offline/accessibility gates stay absent (`None`, shown `N/A` or `Unknown`) instead of being
coerced to a failing boolean. The existing Reality Compare card renders the imported matrix.

The measured pair must declare two canonical Git checkout roots before any gate starts.
The first merge on the combined first-parent chain must have exactly A and B as its ordered
parents. Any later resolution commits must have one parent. These checks establish checkout
identity only. They confer no permission to use a Crew workspace or invoke tools on its behalf.

Only person-approved, unmetered comparisons and gate profiles qualify for this producer.
The command runner assumes trusted tooling. It does not sandbox repository code. Commands
share the remaining run budget after comparison time. Losing project trust, cancellation
or expiry stops verification. An interrupted batch cannot publish partial gate receipts.
The importer rechecks the evidence in the write transaction. Older comparison digests
remain readable for history but require a fresh comparison for Reality.

The migration ledger must identify the Crew schema for versions 128 through 138. Main's
Next-Gen migrations are 128 through 131 and Counterexamples are 132–133; the usage
preview used 128–131 independently, so in this merge the feature branch's migrations
were renumbered in order to 134 (`usage_requests`), 135 (`crew_direct_messages`),
136 (`crew_skill_partial_read`), 137 (`crew_deliverables`) and 138
(`crew_checkpoint_requests`). An incompatible
database created by an unmerged feature build with the old ledger must stay untouched
until it has a supported migration path. Version 133 requires both the Reality schema
at 130 and the Counterexamples schema at 132. Migration 150 rebuilds the decision version and
evidence tables to add the dedicated `counterexample_comparison` source and check kinds while
copying every existing row. Migrations 151 (`crew_reality_optional_gates.sql`) and 152
(`crew_maintenance_repair_proposals.sql`) add optional gate measurement flags and durable bounded
repair proposals.

In a trusted project the Chief/Crew planning context (`crew_turn_context`) also carries a bounded
`<crew-counterexample trust="data">` section with the latest active scenarios and unresolved
findings, deterministically ordered, de-duplicated and escaped so stored text cannot close the
section; drafts, superseded and retired scenarios never enter a prompt and an untrusted project
gets none. The Chief can call `crew_counterexample_draft` to store a provisional draft scenario
from an explicit person correction in its thread (allowlisted spec only, calibration refused;
never accepted, run or policy) and `crew_counterexample_dispatch` to route the Person-assigned
repair owner through
`crew_delegate` as exactly one task, recording the task id on the finding assignment. Assign,
verify, dismiss and accept stay Person routes; the dispatch tool never assigns or decides and
refuses a calibration-scenario finding. Automatic repair dispatch, independent verifier-bot
dispatch with an unseen timing variation, and the Needs you row for channel-delegated repair
tasks are wired in Core; the Person verify route also accepts an optional validated
`variationRunId`. A second failed verification escalates the finding, moves a linked Crew repair
task to `needs_person` so the needs-you inbox lists it, and otherwise wakes the finding's Chief
thread; nothing loops past the limit. A linked repair-task stop commits in the same transaction as
the finding transition.

Successful MCP `skill_load` calls record a `verified_mcp` entry with the delivered bytes' SHA-256 for a full response, or `partial_mcp` when the response was capped (migration 136 widened the state check by a safe table rebuild preserving old rows), in `crew_run_skill_ledger`, surfaced in the guidance inventory (`dna.rs`) and `Core::run_skill_reads` instead of hardcoding `"unknown"`. A partial read never shows a full verified-read badge; the run's `skill.loaded` event carries the delivered/original digests, bytes and truncation flag. See **Context injection evidence** above for worker context.

A run writes only inside its selected checkout. The gate denies a file change
outside it before policy runs, comparing canonical absolute paths after resolving
`..` and symlinks, so no rule or person can widen it. A relative path is resolved
where the engine resolves it: from the library for Claude and from the checkout for
the others. An approval shows it as an absolute path, so a person sees the real
target. Diffs, checkpoints and file routes always use the thread's checkout. Codex's sandbox enforces the same root. Claude's Bash has no OS sandbox,
so a command is governed by policy and approval, not by this check. The library is
read-only to engines unless a thread is opened on the library's own project, which
needs trust and never reaches `repo/`.

A library skill's checkout is described by the library revision plus its dirty flag;
an assignment's skill identity is its origin, relative path and content digest (see
**Pinning at assignment**). Profiles filter what
the MCP server and the bootstrap list. On Windows `.claude/skills` and
`.agents/skills` are Git symlinks; if they did not materialize, status says so and
that session uses the MCP route. The tree is never rewritten.

Approving a Crew skill proposal (`crew_skill_proposal_approve`, #1446) writes this file through
`SkillService::write_local_skill`, the area's one writer.

A skill approved from a Crew proposal is the one skill that is not in the workspace: it is
stored on the device at `<data>/skills-local/<slug>/SKILL.md`, one folder per skill, its
front matter carrying a `local_revision`. A local skill is personal and applies to every
project; the repository a proposal came from is in its text only and cannot narrow where it
applies. The write is staged beside the file and renamed into place; only slug names and
paths inside the skill's own folder are accepted; the stored file, its revision line
included, is capped at 64 KiB and that cap holds when it is read back; a body the locked
secret scan finds a secret in is refused (`400 secret_refused`); a name the shared library
or `skills-local` already holds is refused unless it edits the local skill at the revision
(and under the name) it read; and one audit row carries the name, the revision and the
proposal and lesson ids, never the text. That row is written before the rename, as rule 6
requires, so a publish that fails after it can leave the attempt's row while the file
itself is unchanged. The shared library wins a name it holds: a local skill cannot be
created over one, and if the library later gains the name, `skill_load` reads the library
copy and `skill_search` lists it once. The library's revision and dirty flag never include
these skills, and no target repository is written. Native discovery is built for engines on
the native skill route (Claude): each run builds a read-only copy of the local skills under
`.claude/skills` in the run's private folder, rebuilt every run and never a link, and adds it
with `--add-dir`; only each skill's readable `SKILL.md` is copied, a skill whose name the
library holds, one over 64 KiB, or one that hits the locked secret scan is left out, and
nothing a run does to the copy reaches `skills-local`. This has not been run against a real
engine: a Claude run listing the local skill was not done. Codex and the other engines
still reach local skills only through the MCP `skill_search` and `skill_load` tools.

## Updates

`UpdateCenter` is one view of the skills library, the app and the engines. It checks
at startup, every six hours and on demand, unless the `background_update_checks`
setting is `false`; the engine CLI versions and automatic model-list reads follow the `enable_provider_update_checks` preference instead, and a manual check or Refresh ignores both. A check only reads: `git fetch` of the library, engine latest
versions and the app's release. A network failure never blocks startup; it keeps
the earlier results and sets `error`, and `checked_at` stays at the last full
success. Engines and the library never apply on their own. The app does only with the
`app_update_mode` preference at `automatic` (the default is `notify`), no active run, an
install the shell can make and no request that changes anything for two minutes. An
engine update counts only when the version read back afterwards has changed, since an
installer's exit code says only that it finished.

`POST /api/updates/apply-all` runs engines, then the library, then the app, stops at
the first failure, and is refused while any run is active (`409 runs_active`). Every
applied update is audited. `GET /api/updates/events` sends the status, then each
change, for the UI's badge.

With `--parent-stdin` the desktop shell owns the updater handle and verified package bytes in memory.
Checks are read-only and report an opaque `release_id` bound to the captured release, target, URL and
signature. Overlapping checks discard an older completion. A new check can replace the available
candidate without retargeting an in-flight package. A fresh successful check for a different release
revokes the older download consent and stage; a failed check retains a verified stage. Identical
release descriptors keep the same id. The shell cancels the old network task and waits for settlement
before publishing the new candidate, then late callbacks cannot restore old readiness.
An already-running installer keeps its exclusion until it actually settles; only then can a changed
candidate replace its operation state. The explicit download and install requests carry
that release id and the operation generation shown in `AppUpdateStatus`; stale consent is refused.

`POST /api/updates/app/download` starts only a download. `UpdateCenter` serializes duplicate actions,
atomically refuses active runs and holds admission (`503 updating`) through downloading and preparing.
The shell rechecks availability before each attempt, including retries; a different release is reported
for renewed consent and is never substituted into the transfer. Progress reports carry the operation
and release id, so callbacks from another transfer are ignored. The download-finish callback means
preparing, not ready: only a successful awaited `Update::download` (after its signature verification)
permits `app_update_ready`, and only when the verified signature names the announced version. The
endpoint response is not itself signed, so an unsigned release, or one signed for a different
version, fails visibly instead of staging bytes: `app_update_failed` carries the reason and nothing
becomes installable. Byte completion and an unknown total do not establish readiness.
An explicit download releases admission at ready and never installs or restarts.

`POST /api/updates/app/apply` installs only that ready generation. It rechecks active runs and holds
admission until exit or failure. The shell installs the same captured handle and verified bytes on a
blocking worker; the plugin verifies them again. On Windows the plugin launches the installer and
exits; neither its pre-exit callback nor a process exit proves the new version installed. The
installer restarts the app, whose service can write its handle before the old service finishes
its own shutdown; because a service removes `service.json` only while it names that service's
process (see [Command line](#command-line)), the old shutdown
leaves the replacement's handle in place. On macOS
installation returns before the shell requests restart. There is no completed-install status based on
those events. An install error retains the verified payload for an explicit retry and releases admission;
a download/verification error retains no stage and releases admission. Check errors preserve the
candidate, operation and admission; operation errors have their own `update_error` and `failed_phase`.

An explicit `POST /api/updates/app/apply?complete=true` requests download followed by install for the
exact `AppUpdateRequest` release id and operation. The typed boolean defaults to false, preserving the
UI's install-only request. Complete waits for explicit verified Ready and keeps admission held across
both phases. It cannot upgrade a concurrent download-only operation's consent; that request is refused.
A duplicate Complete for the same correlated operation starts no second effect. Stale release or
operation consent is refused without substituting a newly checked candidate.
`orbyn update` sends this complete request from its single checked status, after its existing version,
channel and downgrade checks; missing/empty release ids or invalid operation generations are refused
before POST. This does not grant new authority: the route remains enforced Person, and production CLI
or browser callers without the desktop launch's person key still receive `403 desktop_required`.
The CLI request contract is tested with a fake shell and development-authorized service only.

The default notify mode requires separate Download update and Restart to update consent. Manual
mode gains no background download. Automatic mode retains its two-minute idle/no-active-run gate;
it and Update everything explicitly request download followed by install through this same lifecycle,
keeping admission held across verified readiness. Leaving the page does not cancel a shell-owned
transfer. No stage is persisted: a shell crash/restart loses readiness and the next session must check
and download again. A restarted service does not infer readiness from bytes or saved UI state.
The shell fences updater commands and callbacks to a service generation. A service crash cancels its
owned network future and discards that generation's candidate/stage. A blocking installer owns a
shell lease until its effect actually settles, including unwind; a dropped join handle cannot release
it. Automatic or explicit service restart waits behind that lease, so a replacement core cannot admit
work while an earlier installer still acts. Cancelled downloads and installer failures settle through
RAII, then permit an already-authorized deferred restart. App shutdown revokes deferred restart.
Download consent is an enforced Person route and requires this launch's person key. Failed operations
carry their captured display version separately from a newer available candidate; failure copy never
names a release that the operation did not attempt.

Shell messages are `app_update_available`, `app_update_none`, `app_update_unconfigured`,
`app_update_progress`, `app_update_preparing`, `app_update_ready`, `app_update_check_failed` and
`app_update_failed`; operation messages include `release_id` and `operation`. Service commands are
`check_app_update`, `download_app_update` and `install_app_update`. Unknown or malformed lines are
ignored, and EOF still means shut down.

With no shell, `--update-manifest` names a release manifest `{version, notes}` to
compare with the running version; with none, the app reports `unconfigured` with the
server's own reason, `No release manifest is configured. Set --update-manifest to check
for releases.` A server cannot replace itself, so `can_apply` stays false and
`blocked_reason` says what to do.

A desktop build is configured only when it was compiled with a non-empty
`ORBYN_UPDATE_PUBKEY` and a parseable `http(s)` `ORBYN_UPDATE_ENDPOINT`; the release
workflow exports empty repository variables, so empty values count as unset, not as a
channel. A build without one reports `unconfigured: true` and `blocked_reason: "This
build has no update channel."` from its first status, before any shell check; the
shell's `app_update_unconfigured` confirms the same, and later `app_update_available`,
`app_update_none`, progress, ready or failure events cannot clear it. A configured
build starts as `Orbyn is up to date.` and stays so after `app_update_none`; only a
checked release newer than the running version clears the reason.

`POST /api/engines/update-all` updates, one at a time, every engine reporting a newer version
that an owning installer can update. Instances and engines sharing one binary update once, an
engine with a signed warning is left to its recommended install, and each goes through the
single-engine update, so a busy engine or a failed installer is reported by name while the
rest still run. Settings offers Update all when two or more engines qualify.

`GET /api/engines/update-events` sends each step of an engine update while it runs:
`started` with the installer's command, an `output` for each line it prints (stdout and
stderr, a carriage return ending a line, colour codes dropped, 500 characters at most), then
one `finished` with the new version or the error, even when the update is dropped. Nothing is
replayed to a late listener, and a listener that falls behind is disconnected, because it may have
missed a `finished`. Settings → Providers shows the latest line. An update runs to the end and
cannot be cancelled from Orbyn, because stopping an installer partway could leave a half-written
engine: the service keeps it running when the client that asked goes away, and only the update
timeout stops one that hangs.

## Desktop shell

The native product UI loads from the stable bundled asset origin (`tauri://localhost`
on macOS, `http://tauri.localhost` on Windows). Viewer-local storage therefore survives
service restarts and changing loopback ports. The shell supplies the owned service's
origin and launch token in the initial URL. The UI accepts that origin only on these
exact native origins, only as an explicit-port `http://127.0.0.1` origin, and keeps it
when stripping the token into session storage. HTTP, SSE, media and WebSocket callers
use that transport owner. Ordinary local web pages keep same-origin requests and
ignore this native launch parameter. No viewer preferences move into Core storage. This establishes a new stable origin;
it does not inspect, rewrite or merge older development packages' per-port WebKit
or WebView2 stores. Those stores remain untouched.

The product UI has no Tauri imports (`web/` never imports `@tauri-apps/*`; allowed native commands use the capability and runtime origin checks below). A separate static
`orbyn-startup` origin shows startup/failure with Show log, Try again and Quit. Its
capability is exactly three commands, none taking an argument from the page:
`restart_core` (Try again), `show_core_log` (Show log) and `quit_core` (Quit). A failed
start has no service to ask, so these are the only ways out of it: a person can read why,
try again or leave without a running service. `show_core_log` reveals only the app's own
log, resolved in Rust, never a path the page sends; `quit_core` only exits the app. Each
handler also rejects callers while the top-level window is not on that exact startup
origin and path. That URL check, made when the command is called, is the real guard, and
the capability alone is not: the product UI can navigate the main window onto the startup
page, and it already has these actions (quit, restart, show log) through the service's
shell actions, so this opens nothing new. Preview windows have no capability and a
remote viewer is no window. The page gets one short reason line for a failed start: the
first non-empty line of the service's last words, without control or text-direction
characters, without words that look like a path, an address (`host:port`), an `@` or `=`
value or a 20-character token, and cut at 160 characters. It is not log text.
It follows the system light or dark appearance; the app's own theme choice lives in the
product origin and does not reach this page, and Dim is not offered here.
There are no default core/plugin command permissions. `desktop/src-tauri/src/main.rs` (`tauri::generate_handler!`) registers 66 app-owned commands, split by window capability and runtime origin check:
- **Startup loader (3, startup document only):** `restart_core`, `show_core_log`, `quit_core`.
- **Product UI core (6, bundled product document):** `code_quit_guard`, `crew_presence`, `person_key`, `pick_folder` (the native folder dialog for folder path fields; accepts an optional absolute starting-directory hint, returns the chosen path or null and reads nothing), `save_run_page` (the system save dialog for a Crew run page: writes the page's text, at most 8 MiB, where the person chose and returns that path or null), and `reveal_saved_run_page` (shows in the file manager only a path `save_run_page` returned, the last 16).
- **Desktop chat drop** (`take_chat_drop`) — Only the bundled main window can redeem the latest OS file drop once, within 15 seconds. The page supplies a random ID and cannot choose paths. The shell reads regular files (local volumes on macOS and fixed or removable drives on Windows) off the event loop and returns names and base64 data, up to 16 MiB total before encoding. Code keeps its native path handler. Chat uses the existing attachment flow and never sends on drop.
- **Snap Shot (6, bundled product document):** `snapshot_state`, `snapshot_configure`, `snapshot_capture`, `snapshot_take`, `snapshot_discard`, `snapshot_setup`.
- **Point and Chat prompt (2)** — Only the bundled main window can show, update, hide or close the prompt through `point_chat_panel`. The temporary `point-chat` window loads the bundled document without service credentials. It can report typed `point_chat_action` events only for its own session. Main owns the selection, validates the destination and submits messages. Closing the prompt requests cancellation in main. Restart destroys the prompt.
- **Quick launcher and menubar (`#3004`, 6):** `quick_launcher_state`, `quick_launcher_configure`, `quick_launcher_setup`, `quick_launcher_open`, `quick_launcher_hide`, `menubar_action` (`main` holds all 6; `shell-windows.json` grants `quick_launcher_state`, `quick_launcher_open`, `quick_launcher_hide`, and `menubar_action` to the `menubar` and `quick-launcher` windows).
- **Window frame & theme (3, bundled product document):** `window_menu_run`, `window_set_maximize_rect`, `window_set_theme`.
- **Computer Use overlay & safety (12, bundled product document / `computer-overlay` capability):** `computer_overlay_dispatch`, `computer_overlay_clear`, `computer_overlay_set_mode`, `computer_overlay_state`, `computer_safety_start`, `computer_safety_stop`, `computer_safety_status`, `computer_safety_panic_stop`, `computer_permissions_status`, `computer_permissions_open_pane`, `computer_permissions_start_poll`, `computer_permissions_stop_poll`.
- **Built-in Voice (6, bundled product document):** `voice_status`, `voice_start`, `voice_stop`, `voice_cancel`, `voice_configure_hotkey`, `voice_list_models`.
- **Floating Live Pill (7, `main` & `live-pill` capabilities):** `live_pill_show`, `live_pill_hide`, `live_pill_toggle`, `live_pill_set_bounds`, `live_pill_state`, `live_pill_sync`, `live_pill_action` (`main` holds 6: `show`, `hide`, `toggle`, `set_bounds`, `state`, `sync`; `live-pill` holds 4: `action`, `hide`, `set_bounds`, `state`).

**Overlay idle eviction (`#3440`).** The `menubar` and `quick-launcher` overlay windows stay hidden in memory after first open only until their idle timeout: a hidden overlay is destroyed 12 minutes after it was hidden (`OVERLAY_IDLE_TIMEOUT` in `desktop/src-tauri/src/quick_launcher/overlays.rs`, between the 10 and 15 minute bounds). A single worker thread waits on that deadline and hands the sweep to the main thread; the sweep takes only overlays whose hidden interval has elapsed, skips any window that is visible (or whose visibility cannot be read), and destroys the rest so their WebView renderer process can be released. A successful show clears the hidden clock. A failed show starts the clock for a new hidden window or keeps its original deadline, as do repeated hides. A failed visibility check or destroy schedules another sweep after one idle period. Opening either overlay after eviction builds a fresh window through the normal missing-window path, with the same service origin and fresh page state as a first open. Service restart destroys both overlays and clears their clocks. The shell's hide paths and overlay window event handlers record the hidden instant.

The explicit macOS (`main-macos.json`) and Windows (`main-windows.json`) title-bar capabilities grant only dragging and window controls (`start-dragging`, `internal-toggle-maximize`, and on Windows `minimize`, `toggle-maximize`, `close`, `is-maximized`). The startup document is embedded,
has no frames or external resources, and displays errors as text. Product actions ask
the service, which asks the shell over stdin/stdout; results return through
`GET /api/shell/events`, which also carries `data_changed` when data the service answers from
memory changed ([Instant reads](#instant-reads)). `ShellBridge` owns this Core channel. Events wait, eight at
most, for the first window; `GET /api/shell` counts attached windows. Lines belonging
to app updates continue to `UpdateCenter`. Computer Use overlay requests
(`computer_overlay_dispatch`, `computer_overlay_set_mode`) use the same channel and each is
answered on the reverse line channel with its request id and result.

**Background refresh.** With a desktop shell attached, the activity profile paces provider
health and a fetch of only trusted projects' `origin`: saver 3x, balanced 1x, performance
0.5x, at least a minute on the stored interval, and a stored 0 turns that job off. On
macOS the shell polls lock, battery and low-power state every 30 s and tells the service;
every profile pauses while the screen is locked, Saver also pauses on battery power or
Low Power Mode; Windows does not report power state yet, so nothing pauses there; an
unknown reading never pauses. Fetches run one at a time with `-c protocol.ext.allow=never -c
core.fsmonitor=false -c core.hooksPath=/dev/null fetch --no-tags --no-recurse-submodules --quiet origin`; failures log only the exit code.

**Page checks.** Crew's page checks reach the shell only for a status and an image
(`docs/crew.md`, "Page checks with a desktop browser"). The service sends `page_check`
over that same stdin/stdout channel. A check that asks for the status only opens nothing:
the shell makes one plain GET to the loopback address, follows no redirect, and reads the
status of the final response inside the job's limit. A check that asks for an image loads
the page in a hidden window with a profile folder of its own, refuses every navigation
that leaves loopback (on macOS a WebKit content rule list, compiled per job and fail-closed,
also blocks every network subresource request that is not plain `http(s)` to loopback, so a
job whose list cannot be prepared answers with an error and loads nothing), accepts the page's
script dialogs as they open rather than showing
them - so `alert`, `confirm`, `prompt` and a `beforeunload` prompt cannot spend the
limit - and answers with the status of that same navigation and a PNG at the requested
viewport. The answer is within the job's hard limit even while the runtime
is still creating the window, and work the job no longer waits for is not started: a job
abandoned while earlier jobs' folders are swept creates no window, and the queued load and
capture ask again whether a page is still wanted. The folder belongs to
the image path and is removed once the runtime holding it lets go: cleanup starts when
the window creation returns and runs after the answer has gone, so a removal can stay
pending past the answer, and a call that never returns holds the folder until the
process exits. A folder left behind is tried again by every later image job and by a
browser-process exit whose callback is still registered; an exit whose callback has
been removed is not observed and starts no sweep, and no attempt is guaranteed to
succeed. A status-only check never enters that path, so it sweeps nothing. The window
state the app keeps covers its own windows only, never a check window.
Nothing else crosses back: no handle, no cookie, no page text beyond the answer's `caps` and the fixed console, measure and probe results a job asked for (the service caps each and trusts a field only when its cap was declared). A device with no
capture path (Linux, CI, a service started by hand) registers no browser host, so
those checks stay `skipped`.

Approving a held Crew command needs the person's click in the desktop app's own dialog
(docs/crew.md, "Approving once: local presence"). Over this channel the shell sends
`presence_describe {request_id, hold_id}` and `presence_grant {request_id, nonce, hold_id,
thread_id, task_id, command_sha256}`; the service answers on stdout `presence_hold`
(the redacted command, worker name, task title, ids and the hold's binding, all from the service),
`presence_ready` or `presence_refused {code}`. The binding is an HMAC-SHA256, keyed with a value the
service process draws at start, over the task, the thread, the kind and every field of the request except the engine's own
bookkeeping (item and call ids, titles, reasons; the list is in `docs/crew.md`), plus the option kinds an ACP request offers, so a
retry matches.
`host::presence::PresenceBook`
keeps one in-memory grant per hold for 60 seconds, bound to the hold, thread, task and hash,
replaced by a later grant, used once and dropped by a restart; `autopilot_approve_once` checks it
first without using it, runs its other checks, then takes it. A service without `--parent-stdin`
(or a remote one) answers `403 desktop_required`; a missing, wrong, used, expired or mismatched
nonce in `x-orbyn-confirm` is `403 presence_required`. No caller that only speaks HTTP to the
service can approve once, with or without the service token. This is not OS-level presence: a
process of the same OS user can still drive the native dialog (Accessibility, SendInput), read the
shell's memory or write into its pipe. Ordinary release builds omit devtools and its menu/shortcut;
debug builds and technical-tester builds with the explicit Cargo `devtools` feature retain them
(see docs/setup.md). This removes the shipped inspector, not the product page's IPC authority:
a hostile script in the product origin can still call its allowed `invoke` commands, but cannot
click the native dialog. The startup commands still require the separate startup document.
The shell's side is `desktop/src-tauri/src/presence/mod.rs`: the Tauri command `crew_presence(hold_id)`,
granted to the `main` window by the `allow-crew-presence` permission and allowed at run time only
from the bundled product document (`desktop_origin::is_application`). It sends `presence_describe`,
waits for `presence_hold` (10 s), shows a native `tauri-plugin-dialog` message (called from Rust,
no page permission), and only after a click on Approve once mints the nonce from the OS random
source, sends `presence_grant` bound to the ids and hash the service described, waits for
`presence_ready` (10 s) and returns the nonce. One approval at a time; Cancel sends nothing. The web approval card is wired in `web/src/api/shell.ts` and `web/src/features/crew/autopilot/approvals/presence.ts`.

Only a service started with `--parent-stdin` accepts cross-origin native API traffic,
from the two exact product asset origins to a loopback host. Preflight permits only
its explicit methods and request headers. Actual requests still require the per-launch
token, including streams/media; no cookie grant, wildcard origin or `null` origin is
added. Native CSP limits service connections/media to loopback. The service's Host
checks and ordinary local-web Origin checks remain in force.

The window stays on bundled product/startup documents and the running service.
Other `http`, `https` and `mailto` links go to the system browser. Other schemes are
refused, so pages cannot start arbitrary registered programs. When the system opener
returns an error for a permitted link, the shell shows a fixed native error dialog parented
to the originating window without depending on the service. It does not expose the URL or
the OS error. If that window has already closed, no other window receives the error.

`orbyn://` links come from outside the app, so they only move a window, and only to a
place spelled as a route: `thread/<id>`, `new[/<project>]`, `settings[/<section>]`,
`usage`, `pulls`, `crew/task/<encoded-task-id>`, or nothing for home. The service turns one into a route and drops
anything else, and a link that started the app waits in the shell until the service
runs. A second launch hands its links to the first and exits.

The Crew task locator maps to `#/crew/flow/task/<encoded-task-id>` and only reads the existing Flow task.
Its ID has the Flow API's grammar: 1–96 ASCII letters, digits, underscore, hyphen, dot or colon, never starting with a dot.
The locator decodes one segment once and refuses separators, double encoding, query/fragment parameters and extra components.
Preview off makes no task read; a missing or non-work task uses Flow's existing missing state. The task need not occur in the
bounded crew list or current task page. Async reads remain scoped to the requested task; the stored task detail supplies its crew.
Navigation grants no action. This is a copyable installation-local locator for a device holding the task, not a hosted report;
forge renderers' support for clicking the custom scheme and native macOS/Windows delivery have not been qualified here.
Generic Markdown safe links and external-open policies retain their own scheme rules.

On macOS the bundle also declares `http` and `https`, and HTML pages at Alternate rank
(`desktop/src-tauri/Info.plist`), so a person can pick the app as their default browser in
System Settings, which lists only apps that declare both. The app never sets
itself as the default. The shell forwards such a link like an `orbyn://` one and decides
nothing. The service drops anything that isn't a short `http` or `https` URL, and it holds
at most eight waiting links. It opens a link only when `open_web_links_in_app` is on, which
is off by default, and only in a preview tab of the live thread in a trusted project that
changed last. The audit actor for that tab is `desktop_link`. The window is then told to
show that tab. A pending preview intent waits for a main window even if an auxiliary
preview or launcher window subscribes first. A client connected to an older service that has no auxiliary stream falls
back to the original shell stream, with that service's original first-subscriber delivery. A refusal, such as no trusted thread or the setting being off, reaches the
window as a toast. A web link is never handed back to the system browser, because when
this app is the default that would return it here.
Windows declares no web links: a default browser there needs registered capabilities
and a per-person choice in Settings, which the installer does not write.

`POST /api/shell/actions` takes one of a closed list of `ShellAction`s and carries no
path, URL or command. It answers `422` with no shell. The menu bar handles what acts on
the window, and everything else goes to the windows as a `command`, the same ones keys
run. No item claims `Cmd+W` or `Cmd+N`: those are the page's, by its own rules. On macOS
the app menu's Quit keeps `Cmd+Q` only while `quit_confirmation` is `direct`, which the
service sends with `activity`. For `hold` and `double_press` the page owns `Cmd+Q`: it
quits through the `quit` shell action after the key is held for one second, or pressed
again within 1.5 seconds. WebKit may send no keyup while Cmd stays down, so a hold counts
only while key repeats keep arriving; a stop in repeats, lifting the key, blur or a late
press starts over. The page reads the mode again as soon as Settings saves it. A service
in remote mode refuses the `quit` action, so a remote viewer cannot stop the app. Clicking
Quit in a menu or the tray always quits. Windows has no `Cmd+Q` and keeps tray Quit. The zoom
of the main window is kept beside its window state in the app's config folder. Native
Reload, Force Reload, DevTools, Zoom, Paste as Text and Close Window target the focused
application window; without one they do nothing. Viewer zoom is independent and transient.
Main-window close hides it for the tray and running service; viewer close destroys only
that viewer. App-wide commands such as Settings still reveal and target the main window.

The service owns the rule for running work and sends `activity` when it changes: the
counts and whether to stay awake, which is any run unless `keep_awake_during_runs` is off.
The shell applies it. `activity` also counts threads flagged unread and not archived. The
Dock badge counts those unread threads plus runs waiting on a person; Windows has no badge
count, so its tray tooltip names both. The tray shows the rest, and idle sleep is held off, by `caffeinate -i -w` on macOS and
`SetThreadExecutionState` on Windows. The display can still sleep and a closed lid still
sleeps.

The shell reports `shell_facts` at start and whenever its window takes focus, since a
permission changes in System Settings: the `orbyn` command's path and whether it is there,
and on macOS Accessibility and Screen Recording, read without prompting. Install puts a
link in `~/.local/bin` on macOS and a `.cmd` under `%LOCALAPPDATA%\Orbyn\bin` on Windows,
never touches `PATH`, and neither replaces nor removes a file the app didn't put there.

The service's stderr goes to `orbynd.log` in the app's log folder, new each launch. It is a
file and not a pipe so the service can still log its own shutdown after the shell dies: a
write to a dead pipe stops it before it cleans up. When the service stops, the loader
shows the log's last line with Try again, and threads and runs are kept. A service
that exits without being asked is started again once, automatically, while the loader
says it is restarting. If the restarted service stops again within ten minutes, the
loader says it restarted once and stopped again, and waits for Try again, which also
earns the next crash its one restart. The product UI restarts the service or shows
its log through the `restart_service` and `show_log` shell actions, which the service
relays and a remote viewer is refused; the product origin still holds no capability,
so the three startup commands stay the startup document's alone. Every
post-spawn startup failure closes the parent pipe and retains child ownership through
a five-second graceful-exit period, then kills and reaps a service that has not exited.
Successful readiness transfers that ownership to the running shell.
The shell allows up to sixty seconds for the first ready line, including cold
bundled-library unpacking and Git indexing. The package-service smoke uses that same
budget; the installed-app smoke retains its ninety-second outer startup deadline.
Timeout still closes the parent pipe and runs the bounded child cleanup above.

The desktop job installs the built package and starts it with a private profile and no
secrets: `scripts/smoke-app.mjs` waits for the UI to connect from the window, checks a
second launch hands over, and sees the service end with the app. `scripts/smoke-package.mjs`
only proves the service runs. The release job adds notarization checks, a SHA-256 per
asset and a CycloneDX inventory from the lockfiles, which fails when a source is empty.
For its private launch, app smoke enables fixed shell startup milestones and prints
an allowlisted summary on failure. It does not publish raw shell stderr, profiles,
service handles or launch tokens through that diagnostic summary.
Windows binaries link the C runtime statically, and the installer is per-user with the
WebView2 bootstrapper embedded and silent. The release workflow publishes nothing: it
leaves a bundle for a person to promote.

The shell passes no data folder, so `orbynd` and the `orbyn` command agree on it, and it
sets no `PATH`: `child_env` widens that for every child without sourcing a shell.

## Per-thread MCP server

`orbynd` serves MCP over streamable HTTP at `/mcp/:thread_token`. The token is
random per run, is passed only to that run's engine, and is revoked at run end.
An ACP agent that does not report HTTP MCP support gets a stdio server instead,
which ACP requires every agent to support: the sibling `orbyn acp-mcp-bridge`,
with the run's endpoint (token included) in an owner-only file `acp-mcp-endpoint` in the
run's own folder, named by `ORBYN_ACP_MCP_ENDPOINT_FILE`; neither the arguments nor the
environment of any process hold the token, and the file goes with the run folder at run end.
The bridge relays each JSON-RPC line to the same route, so it adds no
tool, scope or credential. Without a sibling `orbyn` program the agent gets no
MCP server, as before.
Tools: `approve` (Claude permission prompt), `skill_search`, `skill_load`, the
governed `computer_*` tools and `orbyn_*` tools for threads, projects, worktrees,
attachments, preview tabs, published pages, pull requests, delegation, scheduling and
declaring writes. `approve` is listed only for Claude.

The Crew tools are Preview: they exist while `CoreConfig::crew_preview` is on (on by default; `ORBYN_CREW_PREVIEW=0` or `=false` opts out), and with it off they are neither listed nor
callable. `crew_route` is a dry run of Router v0 (no model, no run started, no engine started for limits, nothing stored) that
returns the `RouteDecision` for a brief draft: the chosen engine and model at medium effort,
the ranked alternatives, a reason for every score and a reason for every rejected engine.
The router reads only the brief and this machine's own engine registry, model lists and
the limit reports already kept in the usage cache (an engine with none counts as not reporting; the tool never asks an engine for its limits), so an engine or model the machine has not configured is never routed to. An
engine or model the lead names is still filtered and, if it fails, refused with the reason,
never swapped. The answer key is never an input, and a decision is checked for secrets and
for the key's text before it is stored.

`crew_start` (the lead only; a worker's call is `depth_exceeded`, or `run_ended` once its run is over) takes a brief
draft and an answer-key draft. The core stamps both, scans every string for secrets (H2; the formats are the recognised formats of the core's redaction module, every one and always, whatever Settings › Secrets says), refuses a brief whose
write files overlap the key's protected paths (H11) or that holds the key's id or a check command (H1), refuses a
write lease for a reviewer and a lease that overlaps one another member holds now (H10), stores the task `briefed`,
routes it (a decision stored with its task takes it to `routed`; a brief no engine can take goes to `needs_person` with
the reasons), grants the brief's files and runs the worker through `delegate`, which takes it to `running`. The worker
is sent the brief as data and nothing the `WorkerObject` type does not allow. One start runs at a time.
Held worker messages are collected into guarded engine context at every actual ordinary turn launch
(not a `/compact` or a goal command, which not every driver sends context with),
including a resume after `needs_person`; they never alter the person's queue or `user_prompt`.
Pending message IDs are left out of the initial brief to avoid sending them twice. Selection
reads current pending rows and claims their IDs atomically; claims cover an early MCP inbox
call and release on refusal or cancellation without a mutex held across engine startup.
Only driver acceptance, a running run and current task/cancellation checks acknowledge them;
enqueue acceptance does not. Guard-key read failure sends no held body. Final task notices
list a bounded set of the ended worker's undelivered IDs and counts, without forwarding bodies
or writing worker-delivery receipts. This metadata stays in the base notice if lead-held text
must be omitted. Extra messages remain held under the existing bus caps.
The context travels in the engine's own context channel (for Codex, its developer instructions),
wrapped as data (`trust="data"`), so text from another crew member reaches the worker there and no
longer in the user-role prompt.
A crew worker is refused every `orbyn_*` tool that makes a thread or schedule or reads another thread (H3, H1).
The protected `.orbyn/crew.json` may lower H4/H5 through `bus: { exchanges, posts }`.
Start validates this section before admission. Existing whole-document, class and pin failures keep
the router's `needs_person` refusal and audit without launching a worker; the one exception is a start that would write
and inherits the repository's checks, which reads `.orbyn/crew.json` at the commit it starts from, so a file that cannot
be read there refuses the start before routing, with the reader's problem and no task stored. Each post (including an ask) and board write reads
the lead checkout's committed HEAD and accepted default-branch rules through the bounded plain-blob
reader and remembered ancestry check. The stricter repository values are combined with the current
host ceilings, never written into the process-wide bus. Caller/lead/worker project bindings come from
Store and are checked again after Git reads. No caller chooses a policy path or another project.
Fields are optional nonnegative integers (zero refuses the first counted action). Missing file/section
adds no limit; higher limits and unknown fields are ignored with bounded diagnostics quoting no values.
Present null, invalid types, duplicate recognized fields, invalid JSON, links, oversized or unreadable
policy fail closed. Read-only tools and cancellation remain available. A committed change affects a later
operation, including active tasks; an uncommitted edit does not. Removing a lower limit can restore the host
ceiling, and stored counts never reset. Restart rereads policy without a policy migration or epoch.
Git reads occur before the bus writer lock, adding local Git work to each mutation; a concurrent rule
change affects subsequent captures. Bus operations check but do not advance the existing default-branch pin.
`crew_report` (the worker only) is stamped by the core, which refuses a draft that names an envelope field, and takes
the task `running` to `verifying`; the checks run once the worker's turn has ended. The verifier is code: it first fails the
attempt, without naming the file, if a protected path changed, then runs every check of the key in the task's checkout, writes
one Evidence per check (the output excerpt redacted before the secret scan) and one Gate, and judges. The kinds it runs are those
`crew/checks.rs` implements (docs/crew.md, "Verification without limits"); a kind it does not run is listed as not verified. A pass needs
Evidence (H8). A failure goes through `failed` to the state the loop guard names, in one transaction: a different failure
retries with the reason, the same failure twice changes approach once, and the same failure after that stops the run
(`repeated_failure`). The worker is told the reason a check failed, never the check, its id or any other part of the key,
and the text is proven free of the key and of secrets before it is queued (H1). `failed` and `needs_person` are interim;
`final` is true only for `passed`, `stopped` and `cancelled`, and the lead is told through its queue when a run ends or
needs a person. A turn that ends with no report is a failed attempt; an engine that fails stops the task (`engine_error`). The lead
that leads a task can stop it (`crew_stop`, the protocol's `crew.stop`): the task moves to `stopped` with the reason `lead_stopped`
in one transaction, then the same end (leases, its worker's run's stop request, the final result) runs; only that thread's token may stop a task, a
final task is `run_ended`, and a `briefed` or `routed` one is `invalid_transition`.
The lead that leads a held task can resume it (`crew_resume`, the protocol's `crew.resume`): a `needs_person` task whose
worker reported moves to `running` in one transaction and its worker is told to carry on with the same thread, key and budget;
a task whose worker never ran, one waiting on a person's `manual` check, a review lane, a merge correction, a busy worker and a
task past its minutes are refused. A task whose
brief's minutes or turns are spent stops on its next failed attempt with the reason `budget`: the turns are the worker's runs and
the approvals reserved against the same budget, and a result counts them. A crew's turns are the same tally summed over its tasks:
a device-local turn budget (`crew_turn_budget`, whole turns; 0 or unset is no budget; set in Settings › Crew & Bots › Advanced) refuses a new task once its crew
has spent them, before anything is stored or sent, and never stops a task already running. That budget fails closed: a budget or a spend
no read can settle refuses the start, so an unknown count is never read as under budget. A worker's file change is checked
against its lease at the gate, before the write, and refused with the lease's own refusal; a command it runs is not read.
Page checks that successfully save a capture or pixel-difference PNG now name that file in their core-written Evidence.
The PNG is retained under its task in a content-addressed evidence folder: a later capture never replaces older bytes.
Only the kind, constant logical name and exact content hash reach Flow; no image path or bytes are served.
A skipped check, missing image or failed capture write names no artifact. Optional difference-image write failure names no difference artifact.
A person's re-run keeps files in a separate namespace and still writes no verification Evidence or Gate.
The payloads have no new reader or automatic retention/deletion policy; hash-only Flow does not claim that bytes were pruned.
Unreferenced captures after an Evidence-write failure remain private files, never inferred into the ledger.

After a run ends, member tools refuse (H7), but the core can verify again and add Evidence and Gates; no state reopens.
A lease's expiry is read when it is used and a lapsed lease is recorded `expired` and blocks nobody. Its refusals use the Crew Protocol's error codes
([Crew group](../crates/orbyn-core/src/crew/README.md)).

Crew's Git scope and size checks retain Git's ignore rules and disable the untracked cache.
Unchanged ignored caches do not require broader scope or data removal; ignored new files
remain an accepted blind spot, pending isolated-checkout work (#436).
Admission refuses an index with assume-unchanged or skip-worktree entries, including sparse
checkouts; verification fails if either flag appears. Crew's scope, size and changed-path checks read Git without line-ending conversion;
other Git reads keep the checkout's own conversion, because they compare a working tree against its index and
forcing the conversion off would publish a clean `core.autocrlf=true` checkout as changed
(`hardened_reads_keep_the_checkouts_line_ending_conversion`). Those checks need Git 2.40 or later, which
honours `GIT_ATTR_SOURCE`, so a checkout's own `.gitattributes` stays out of the
read; older Git errors them rather than pass bytes it did not compare.
Scope and size checks error on nonempty, unreadable or nonregular `info/attributes` overrides,
which Git still reads independently of the tree attribute source; absent/empty readable files are accepted.
A fix's touched-file guard compares the file's exact byte digest with the digest the core
recorded in its immutable key. Only a stored fix task can run that internal check; it writes
normal Evidence and cannot clear a finding by itself. Missing or unreadable files decide nothing.

`crew_review` (the lead only) runs finished work through any number of reviewer lanes, also after the task has passed and
without reopening it. Each lane is a task of its own through the same start path as `crew_start`: a read-only reviewer, routed by
role `review` and its lane at the lead tier to another vendor than the builder where one is configured, told the work's purpose
and the commit and never a check. A reviewer files typed findings with `crew_finding` (stamped by the core; refused once its run
has ended, H7). A finding has no state and blocks nothing until the core confirms it at a `finding_check` Gate, decided by code and
citing Evidence: a repro check the lead states that fails, or an independent second review that reports the same file within 3 lines.
A confirmed finding sends the core's own fix brief to a builder, checked like `crew_start`'s, and the lanes then run again; the same
finding after a fix is not sent again. The brief inherits the reviewed task's checks and may write only the finding's file; a finding
outside the task's lease or its own `file_scope` checks gets no brief, and a person may authorise a new task, so a fix never widens
the reviewed scope. A repo's `.orbyn/crew.json` `lanes` can add lanes and never remove one
([review group](../crates/orbyn-core/src/crew/review/README.md)). A call starts lanes while the deadline of its own 45-second
timer leaves room for the longest lane start seen so far plus a 5-second reserve (the first lane always starts), and is
then an error that lists the lanes that started (with their task), those waiting on a person, those refused with the
reason and those not reached, plus the `lanes` to pass to ask again. The lanes it started keep running, and only the
not-reached ones are worth asking for. The lanes the repo's rules ask for are added on every call, so asking again re-runs them.

Review controls are person-owned. Before same-vendor fallback, the core asks for once consent bound to the
subject, lane, commit, round, engine and model, expiring after ten minutes. Wait grants nothing. Actual launch
rechecks the head and atomically consumes the consent under the start lock. A new head or round needs another
answer; a finished or cancelled run never reopens. A finding-check run always needs another vendor. The exception
is Security under Full when no other vendor is signed in: a separate lead-tier run, persistent "Same engine as author"
badge and High risk. The owner reaffirmed the High-risk rule on 16 November 2026; conflicting design copy does not
lower it. On and Off still ask. A route proposal is not consent, and a failed launch is not a launched reviewer badge.

Each lane has a code-authored `review` Gate with its `lane`, derived from the latest round's completed read-only
verification Evidence at the expected commit and the unresolved findings. Unchecked or pending findings hold that
lane's Gate; the existing review `blocked` field remains confirmed-only. Missing Evidence is no pass. A reround or
different expected head invalidates an older pass. Lifecycle transitions store append-only content-addressed snapshots;
reads do not write, and merge admission recomputes rather than trusting a historical snapshot. A passing lane Gate
proves workflow completion, never that a model's review proved correctness.

`crew_publish_review` is a Preview-only lead request to export one advisory lane summary to its same-repository PR.
The core requires a completed clean-baseline read-only review at the subject's verified Result head and pinned PR base,
and resolves immutable repository ID and current authenticated author without using CLI defaults. Dirty-baseline reviews
remain local. Findings retain their adjudication state; publication never approves a PR, changes a Gate or follows reviewer
completion automatically. The body includes a copyable installation-local task locator, not a public task report.
An immutable migration-46 intent and private live-run claim bind destination, snapshot, lane/round, exact body digest and mode.
The real lead binding's Network request enters the hard/host rules and existing two-key chain before ordinary gate policy.
Off reaches the existing person approval path even with Full Access; an explicit policy deny still wins. No account-only
or unbound-gate fallback can mint publication authority. Mode, identity, run liveness and head are checked again before sending.
Publication-specific claim and Sending transactions also reject a persisted Stop while the run is still nonterminal;
the generic run/event guard is unchanged. Receipt recovery remains possible from a new live lead run after cancellation.
A CAS commits sending before the single POST; crash/timeout/unknown effects only read-reconcile full comment pages and an
exact author/body/target receipt. Empty visibility never authorizes retry. A known receipt with head drift needs a person;
no automatic delete, edit or correction comment follows. Top-level comments do not offer an atomic head CAS.
Closed/merged PRs remain ineligible for new sends, but immutable destination/auth reads can still recover an existing exact
receipt and retain it as needing a person. A deliberate `renew` request may supersede only a stale or expired pre-send
intent proven never to have reached Sending. It creates a fresh immutable intent and admission, links the old record and
audits the replacement; old bytes remain intact. A partial unique active-scope index and monotonic ever-Sending fence
prevent renewal from bypassing Sending, Unknown, Published or ambiguous NeedsPerson records.

A local person's review endpoint can remove an unlocked required lane for one subject, with a nonempty reason and
an audit record. Locked lanes cannot be removed, by anyone. The core reads rules at the subject's pinned base and
never rewrites the rule file. Removal waives the lane requirement, never a confirmed finding. No model tool exposes
consent or removal; their HTTP paths are state-changing Crew routes refused by N1. This is the app's local-person
boundary, not an OS sandbox against another process running as the same user.

ACP tier Settings use a separate device-local exact-engine-id assignment map. Native `CoreConfig::crew_tiers`
family/model words retain their existing behavior; they do not guess ACP tiers. An unmapped ACP engine is builder-only.
A local-person save replaces the map with a revision compare-and-swap and audit record, rejecting duplicate,
unknown, native, unconfigured or unavailable engines. The core pins each assignment to the current configured
visible explicitly marked default model, refusing no default or multiple defaults. Each submitted assignment names
`expected_default_model` as a precondition only; the core resolves the default independently and refuses a mismatch
before any map change. The editor retains saved model pins on untouched rows until the person explicitly resolves
default drift; a save cannot silently repin those rows. Only the pinned model gains the assigned tier; another engine instance, a hidden model or a changed
default cannot inherit it. Registry health and model visibility are rechecked on use. Clearing the map restores
builder-only admission and overrides any initial CoreConfig seed. No model tool edits these settings. The missing
Settings editor states remain a separate UI criterion.

The map revision guards saved settings, not engine discovery. The saved response's model pins are authoritative
receipts and stay separate from current discovery facts. If discovery changes after validation, use-time admission
still requires that exact pin to remain the unique visible default. Builder baseline selection keeps its existing
fallback; absent or ambiguous defaults never grant an assigned non-builder tier. No registry epoch is introduced.

Autopilot (slice 4f, behind the same flag) puts every request of a Crew worker through the gate's `ActionReview` before any
rule or person: the always-denied list of the protocol (N1 to N10) first, which no lead, second key, mode or saved allow rule
can undo, then the lead's approval with a reason, and a second approver on another vendor for network, installs, generated
scripts and CI files. Keys that disagree give a denial. Three denials in a row or twenty in a run stop the task
(`too_many_denials`), as does text that reads as injected instructions (`injection_suspected`). Every decision is a row of
an append-only ledger with no secret and no answer-key text. The mode is `full` by default, `on` or `off` by the person per
crew or repository. N1 also applies to threads outside Crew: an agent's command or request that names a state-changing account
route, or a Crew route that changes state (`crew::changes`: the person's answers under `/api/crew`), is refused ([Autopilot group](../crates/orbyn-core/src/crew/autopilot/README.md)).

N3 reads `allowed_hosts` at the task's base commit (at most 64 KiB). Admission and matching
canonicalize ASCII DNS names and IP literals, reject malformed labels, ports, ambiguous numeric
address spellings and wildcard IPs, and drop invalid entries individually. DNS labels are at most
63 bytes and entries at most 253 bytes; case and one terminal DNS dot are normalized. A `*.` DNS
entry still includes its apex. Loopback and explicitly listed local/private/internal destinations
remain supported. This checks syntax only, without DNS resolution or proof of destination ownership;
the detector's heuristic and sandbox limits remain in the Autopilot group README.

The committed repository validation view reports malformed `allowed_hosts` entries as indexed,
nonblocking notes without echoing their values. Wrong JSON types still grant no configured hosts;
invalid strings in an all-string list still leave valid entries usable. A one-label wildcard base
gets a warning but remains admitted for the base and all descendants. This is not public-suffix
checking: multi-label public suffixes are not distinguished. Host diagnostics are capped at 16
plus an omission summary. The generic Rule notes UI independently displays at most 16 notes plus
its own summary, separately from working-copy and default-branch warnings. Check again only
re-fetches the selected project's validation view; no file write or permission change occurs.

With Preview enabled the service registers request-scoped engine approvers. The lead's engine, family, model, effort and options
are captured for a separate short delegated turn; a busy lead receives no injected work. A second key must pass the registry, quota,
data-class and lead-tier filters on a different vendor. The shared deadline is 30 seconds or the task's remaining minute budget,
whichever is shorter; a test build gives it ten minutes instead, because a test calls the core directly and shares the machine
with other work, and the production 30 seconds is pinned at compile time.
Each approval atomically reserves one existing brief turn, counting prior approval reservations and known
worker admissions; a task whose turns are spent stops on its next failed attempt, and a crew that has spent its Settings turn
budget starts no new task (see above). Reported usage is recorded even when the answer is rejected, and
missing usage is unknown. The Claude adapter requires version 2.1.295+, no builtin tools, strict empty MCP, hooks/customizations off,
no session persistence and one turn, with a 1,024-output-token cap and $0.05 estimated-spend stop. Reported usage above 16,384 tokens
or estimated cost above $0.05 rejects the answer after spending. The provider stop can overshoot; neither is a hard pre-spend total-token
or dollar guarantee. Unsupported drivers/options/versions fail closed, never fall back to ordinary runs. Core sends only the redacted
Summary, no tools, MCP binding, session, transcript, raw page/tool detail or answer key. Strict reasoned JSON, task/attempt/mode liveness,
deadline and cancellation govern acceptance. These are tool-admission guarantees, not OS isolation.
Claude aliases bind only through the bounded effective model scalar from the exact active lead run, guarded by project/thread/run/engine
identity; missing or conflicting init metadata refuses. The separate turn pins that full ID and requires exact receipt equality.
Idle leads and second Claude instances require an explicit full Anthropic model ID; alias-only catalogs and provider-specific model
IDs remain unavailable. No raw init payload or model transcript is copied into an approval.

Ordinary Full-mode missing-second-key denials project into server-persistent Needs you notices. The lead's vendor is pinned; only
an eligible different vendor or an explicit local dismissal writes an idempotent resolution row. Same-vendor instances never clear
it. The read may record observed availability but grants no action. Stable ledger cursors include old pending notices independently
of recent denials. Sign in opens Providers; Dismiss hides that notice. Neither blocks, approves nor retries the denied action.

A passed task's diff is scored low, medium or high from its paths, its size and the 60-day revert rate of its areas and engine. The
merge queue serializes one task at a time. Its lead tools use the forge as final writer (GitHub or GitLab), retaining a `--no-ff`
scratch merge and the task's and repository's checks on the combined state. The service's person-owned required CI names must be
nonempty; every named check must succeed at the actual candidate head, every observed check must succeed, and the target base
must still match the checked base. Missing, skipped, neutral, pending and wrong-head evidence cannot pass. Agents cannot supply
CI policy, remove owed lanes, release holds or answer the person's Review queue. Ordinary agent main-push/forge-merge commands
remain denied. A merge Gate is code-authored from stored combined-state and current-head CI Evidence, never a model's approval.

Migration 45 stores immutable repository/remote/source/head/base intent and revision checks before publication and merge effects.
An interrupted create is reconciled by its deterministic source/target and same-repository PR identity; an interrupted merge is
reconciled by PR identity, head and merge commit. An absent or uncertain receipt never causes a duplicate effect or local fallback.
Origin supplies the canonical host/repository, with explicit API hostname and PR repository selectors; CLI default repositories
and host overrides cannot select the destination. Credential-bearing or unsupported origin URLs refuse admission. The actual
merge tree and parents are compared to the checked combination; a mismatch commits with the Review record as needing a person.
A forge intent in `needs_person` is skipped by the lane (it is not progressing and each entry pins its own base), is never left by the
pipeline itself, and never gets a second merge request. One that got there after a merge request may still have it on the forge: it can only
be rejected, and a reject stays reconcilable so a later merge is recorded. It ends by a PR merged by hand (read from the forge) or a person's
audited `reject` or `retry` (Person route, key enforced, local only, intent as seen else `stale`); a retry runs every guard again.
The existing local branch API is explicit compatibility behavior: compare-and-swap only when no checkout holds the branch, and it
refuses forge intents. Under `off` every merge waits for a person; under `on` high risk waits; mode, area ceilings, holds, findings
and owed lanes are rechecked before the forge writer. Same-vendor Security needs a persisted once-consent or Full exception
receipt, a separate lead-tier run and High risk, or a person's explicit merge release. Risk refreshes on completion and merge
admission only raise the queued risk; reads do not write and the after-merge Review window uses that effective risk.
Every applicable pinned-base rule and default owed lane needs its latest passing code-owned lane Gate at the candidate; a person's release may
stand in for a nonlocked lane but never a locked lane. Reviewer commit and verification counts come from the last passed Result
and its exact check/Evidence citations, so later merge or finding Gates/Evidence cannot change what work the reviewer reads.

Confirmed forge merges trigger a scratch watch of the actual remote tip. It reads repository checks at the trusted pre-merge base
and records `NoChecks` as unverified. A reproducible first-parent Crew culprit prepares a distinct corrective task unless the mode
is Off, then asks the person to choose Revert; uncertain causes ask a person. The watch never queues, pushes, opens or merges: only a person's Revert queues the verified task. A lead's watch only prepares and flags its own crew's merges. The task has no model worker or fabricated
route: Core creates the exact rollback in its registered sibling checkout, retains the original scope/effect grants and protected
files, and verifies the rollback tree plus trusted repository checks through the ordinary Evidence/Gate/Result path.
Schema 56 binds the original merge to one immutable corrective task/run, destination, base, candidate and checkout before admission.
Older Store binaries reject that schema before writes; existing migrations and records remain intact. Restart reuses the binding
and resumes code verification, then admits the passed task to the ordinary forge queue. All reviewer lane Gates, configured
current-head CI, mode/area holds and locked lanes still apply. Normal review launches into the validated retained candidate
checkout, with no provider-author identity asserted for Core work. Dirty, missing or retargeted checkouts hold for a person.
A confirmed finding on a deterministic correction holds it for a person's new task rather than rewriting it behind its binding.
An unknown publication or merge only read-reconciles its existing intent. Target drift holds the pinned correction without
admitting a second one. The original merge remains standing until an exact corrective merge receipt projects its reverted state
and area breaker once. Completion remains pending after parent projection until the idempotent area effect succeeds; the final receipt and revert ledger event commit together. Startup resumes this projector even when the corrective merge record already exists. HTTP Revert reports the actual persisted review state and no revert commit while the correction waits.
The owner releases merge/start locks before queue admission, which revalidates the binding and target; startup and the periodic tick only read effects that already reached publishing and never run the lane. Queueing publishes nothing; the person's merge route does, pushing the verified candidate by its commit id (never forced) with fixed code-written pull request text. A completed correction's checkout and object reference are removed once no review reads them; the pushed branch on the forge is left for the person. No local main ref is moved.
Local compatibility watch retains its verified bisect/revert behavior. While it bisects, the watch read serves the progress it
keeps in memory (the phase, the runs made and the bound, the window the cause is between and each answer), cleared when the
watch ends; the outcome stays the stored rows and ledger. A durable repository/commit claim fences duplicate watch
work across restart. Daily digest, overdue and break messages commit to the lead's visible chat together with their dedupe receipt,
without starting a provider turn. The digest is due at most once per local day, at or after the person's stored send time
(`{time, utc_offset_minutes}`, a Person write), with that local day in the receipt; it sends nothing until a person has stored
the offset, because a guessed local time could send early. Settings › Crew › Device notifications edits that time beside the Daily digest switch. An optional cancellation-owned watch future defaults off, accepts intervals from 60 seconds to
24 hours, observes at most 32 confirmed forge targets. Corrective tasks use the same guarded forge lane; no separate writer schedules effects. With Preview enabled, startup
first reconciles up to 128 unfinished effects/confirmed receipts, re-verifies at most 128 pending corrections locally and watches the resulting merges even when periodic work is off;
only `ORBYN_CREW_WATCH_INTERVAL_SECS` enables subsequent ticks. `ORBYN_CREW_REQUIRED_CHECKS` is a validated local
JSON list, never a tool or HTTP setting. A stored person's Comment becomes a deterministic ordinary task with the
original write grants, effects and protected checks plus a scope check; a stale checkout or failed admission asks the person.

An `orbyn_*` tool reaches only the caller's project, its thread's preview tabs and, for
an attachment, its own checkout; anything else reads as not found. A preference a tool
sets is the project's, never a global one. The owner authorized a narrow exception
for project add/remove in issue #127: `orbyn_project_create` registers an existing
absolute folder in place, untrusted, and `orbyn_project_delete` forgets the selected
project and its idle thread metadata while keeping every file. Both are acting tools
under the existing approval policy (including its rules and permission modes), with
a 45-second whole-call budget. Their approval previews show the resolved path,
selected project and bounded thread IDs; caller-supplied internal preview fields
cannot redirect the effect. Adding never creates a folder, clones, moves or trusts it.
`orbyn_project_list` therefore returns exactly the caller's one project, not the
application's project catalog. A folder nested inside it still becomes a different
project when registered; path containment does not grant cross-project authority.
The exception grants no broader project reads, settings changes, thread transfer,
file access, trust or clone operation. Removal refuses the caller's own project,
library and scratch projects, busy threads, changed approval membership and any
descendant cascade crossing into a third project. The identity, membership, busy
and cascade checks, effect audit and metadata deletion share one immediate writer
transaction with run admission. At most 256 thread IDs are accepted for removal;
larger targets are refused. A concurrent duplicate add is refused atomically rather
than returning an existing, possibly trusted registration. Setup/terminal and event
hub cleanup follows commit; no attachment or checkout files are deleted.
Thread transfer is unavailable to tools for the same reason. The product move API
also requires a thread that has never run, which excludes moving the caller's own
running thread even before considering the destination project.
Claude's permission prompt passes Orbyn's own tools without asking, so each tool with
an effect goes through the gate itself as a `tool` action, which needs a person unless
the thread is in full access or a rule allows it. Every call is audited first. A
delegated thread cannot delegate further, so one run cannot fan out without limit.

`orbyn_workflow_stop` requests cancellation of one direct delegated child of the
caller, within the same project. Self, ordinary sibling threads and another
parent's children read as not found. It uses the existing durable cancellation
path, including running delegated descendants, and reports `stopped: true` when
the request is accepted; this is not terminal completion. An idle child returns
`stopped: false`, and cancellation errors are reported. This is a delegated-run
control, not M13's Claude Code workflows, which the person stops from the timeline. `orbyn_thread_wait`
then observes completion, accepts only non-negative integer seconds, clamps at
40 seconds and reports `ended: false` when that bounded wait expires.
The stop tool's entire call, including its approval wait, is capped at 45 seconds;
an expired approval cannot authorize a later effect.

`orbyn_html_render` is how an agent puts a page in its own timeline: it takes `html`,
plus an optional `title` (trimmed, cut to 200 characters, `HTML` when absent) and an
optional `height` (120 to 2000, 480 by default), publishes with the same store as the
HTTP route, and answers with the id, the route, the frame token, the title, the images
copied, the stored size and the height. It carries an effect, so the gate asks. The route
it returns has no query; a client builds the frame URL with `?render=`. Nothing measures
the page yet, so the height the call asks for is the height it gets, and the tool
says so.

`orbyn_pull_guide_write` stores a review guide the calling agent wrote, one per project
and pull request number, replacing the earlier one; `orbyn_pull_guide_read` returns it
or `null`. A guide is this service's own and never reaches the forge. The write carries an
effect, so the gate asks, and it fails while the project's
`review_guides_enabled` preference is off. Its stops are rebuilt with only their known
fields (title, summary, files with a path and note, questions) and are bounded: 30
stops, a stored size of 128 KiB. Neither tool checks that the number names a real pull
request, and `head_sha` is the agent's own claim.

`orbyn_pull_request_list`, `orbyn_pull_request_read` and `orbyn_pull_request_checks` read the
caller's own project's pull requests without an effect, showing only the agent-facing
fields, cutting the read's body at 16 KiB with the issue framing markers removed, keeping
no raw comment or check blobs and dropping the forge's check `description`, so forge text
is only ever a JSON string value. `orbyn_pull_request_ci_logs` reads one named check's
failed-jobs log without an effect, redacted with Crew's fixed set and only then cut to the
last 32 KiB. For logs and retries, pass `action_selector` as `check` when present
and the check name otherwise. Respect the row's `can_view_log` and `can_rerun` flags. `orbyn_pull_request_comment`,
`orbyn_pull_request_respond`, `orbyn_pull_request_update`, `orbyn_pull_request_review`,
`orbyn_pull_request_merge` and `orbyn_pull_request_ci_rerun` are the write tools: each
carries an effect, so the gate asks as for every effect tool, and every approval prompt
names the action and the pull request number. The update tool takes only title, body and
draft (never a base change). The review tool submits an approve, request changes or
comment review with a body of at most 64 KiB, required and non-blank for request changes
and comment. The merge tool takes merge, squash or rebase and the head commit the agent
read with `orbyn_pull_request_read`, never auto-merges, and re-reads the pull request
first: it refuses a closed, draft, conflicting, failing, pending or changes-requested
pull request, or one whose head moved. On GitHub the retry covers failed jobs. On Forgejo it covers
the verified failed job and may also run dependent jobs. Both CI tools reject unsupported
providers and stale Forgejo selectors. The respond tool is the toolkit's review-thread write: `thread`
is the review thread id, `body` the reply and `resolved` the thread's state, and at least
one of the reply or the state is required. GitHub names a thread only by its GraphQL node
id, so there the reply is `addPullRequestReviewThreadReply` and the state is
`resolveReviewThread` or `unresolveReviewThread`; GitLab replies with its discussion
notes endpoint and sets the discussion's resolved flag. A resolution that fails after the
reply was posted says so, so a caller that retries without the body does not post it
twice. It writes one audit row, `git.pull_thread_respond`, before either call, and it
answers what it did: whether it replied and the thread state it was asked to set, or
`null` when it was not asked. A crew worker cannot call any of these write tools. Creating
a pull request is still missing, deliberately: `git_action` requires an idle thread, so a
tool called from inside a run could never succeed, and the shell route and the app's
Create PR already exist.

## Computer gateway

The order is fixed: resolve the target, evaluate policy, write audit, act. Browser
page actions resolve to the current page URL, so rules match where the action
lands. An action with no active run cannot wait for a person, so `ask` refuses and
only an explicit allow rule passes.

## Preview

Moving a preview to another panel changes viewer layout only: the service tab,
profile, navigation and control state stay alive. A second panel has its own selected
tab; returning it never opens or closes a browser. `POST
/api/threads/:id/previews/:tab/window` validates the thread and tab before asking
the attached desktop shell to open or focus that tab's separate window; a plain
service returns `422`. The shell builds a bundled `#/preview/<thread>/<tab>` URL
from its owned service origin and token, accepts no caller-supplied URL, and retains
the same native navigation restrictions. A dedicated viewer shows only that tab
and does not auto-resize the shared page. Closing the window leaves the tab alive;
an explicit Close tab still ends it. Restarting the service closes its old preview
windows and fences queued requests from earlier service generations. Unexpected
service loss follows the ordinary disconnected-page state until restart. Shell
window creation failures use the existing shell error event; the HTTP success means
the request was queued. Native DevTools cannot inspect a remote page from its JPEG
stream, so that action is not doable.

The browser discovers a page's declared icon, falling back to its origin's
`/favicon.ico`, alongside its title. The optional `favicon_url` is metadata only:
the viewer loads bytes through the existing authenticated `/api/media/image`
proxy and its unchanged HTTPS, public-destination, credential, redirect, format,
size and cache limits. Unsupported icons keep a neutral globe. The viewer remembers
at most 50 validated page/icon address pairs after successful loading, separate
from the launch token. Private tabs neither restore nor save remembered icons.
Navigation clears the preceding page's icon until discovery catches up. A delayed icon
load from a page the tab has left, from a superseded icon for the same page, or after
the tab unmounts is ignored; only the current page and icon may write a remembered pair.

A preview tab is a headless Chrome with its own profile, apart from the governed
browser agents use, and needs a trusted folder and an `http` or `https` URL. Up to
four run at once, and they close when their thread settles, archives or is deleted.
Frames are polled about five times a second, only while someone watches or records,
and a frame that did not change is not sent. `/ws/preview` sends each as base64 JPEG
text. A tab refreshes its title and declared icon about once a second on its own, so a
tab nobody watches still reads correctly; a read that a document swap drops skips that
look and is retried on the next one. Watching gives no control: input needs a person to
take the page first.
Each browser session owns one CDP reader task, which routes replies to bounded
waiters by command id and records document and bridge events in receive order.
The preview pump releases the tab's session mutex while awaiting a frame; title,
history and page actions can use the connection during that capture. The existing
pump ticks continue metadata refresh while a frame waits. Frames keep
their three-second deadline, ordinary commands thirty seconds and navigation
readiness twenty seconds. A timed-out or cancelled command removes its waiter;
late and unknown reply ids are discarded. Repeated frame timeouts produce
rate-limited count-only diagnostics. Dropping the session cancels its reader and
wakes pending callers. Browser-child ownership stays with the session, and
dedicated-profile cleanup stays with the tab.
Closing a tab cancels a pending pump capture before the pump releases its tab.
The separate authenticated `/ws/preview/:thread/:tab/pointer` feed carries only
server-created ephemeral cues after successful agent click or scroll input.
Each tab owns a monotonic sequence; positions are frame pixels, with zoom applied
once at the input owner. Main-frame CDP document lifecycle (including same-URL reload), view changes and browser recovery clear the
cue. Viewers scale it to the actual picture and expire it after 700 ms, with reduced
motion support. A slow viewer skips cues and cannot block approved page input.
Typing and denied actions emit no pointer cue, and an action that fails before
dispatch emits none; a navigation reported after the mouse release can still show its
cue for one frame on the new page. Arbitrary page evaluation is not
interpreted as pointer input. The feed accepts no client-published cues and carries
no typed text, selectors, page URLs or credentials. JPEG frame messages are unchanged.

Recording samples numbered JPEG files in `<data>/browser-artifacts`, including
unchanged pages, at a requested maximum of 1, 2, 5 or 10 FPS (default 5), with no
video encoder. `POST .../recording` accepts `PreviewRecordingOptions` as query
parameters; omitted options retain the defaults. Mouse and key overlays default
off. Successful mouse presses use the actual dispatched frame point. Key labels
come only from the fixed Enter, Tab, Escape, arrow, Backspace and Delete vocabulary
after successful human key dispatch. Printable text never becomes a label. A
boolean focus check before dispatch and capture suppresses labels for text fields,
passwords, OTP, frames, shadow hosts, BODY, editing mode and uncertain focus; this
check does not restrict human input. Overlays are drawn into saved JPEG pixels,
without injecting UI into the page or changing streamed JPEGs.

Each recording owns its captured cues, writer, successful frame/byte counts and
summary. Before dispatching a screenshot, the session lock protects a snapshot of
the recording owner, cues, local request time, document generation and explicit
input-clear generation. That time describes the application's request boundary,
not Chrome's pixel-capture instant. Input remains available while capture waits;
later input belongs to subsequent requests. Completion checks focus again and
may suppress frozen keys, while navigation or an explicit clear suppresses all
frozen cues. It never substitutes the newer live overlay or clears its newer
input. A stopped or replaced recording cannot receive the older request's frame
or cues. Stop cancels new frames and waits for the actual blocking writer before
returning the saved path and frame count; cancelling an awaiting caller cannot
release the writer's compositor permit early. The frame loop never waits on
encoding: it hands each frame to a one-slot per-recording queue where the newest
replaces a waiting one, and only that recording's own task takes the shared
compositor gate, so a slow encoder cannot stall live viewers. Finished state and
errors are readable while the writer is busy. A new recording is refused with an
error once recordings under the folder total 2 GiB; nothing is deleted
automatically. Limits are five minutes,
3,000 frames and 256 MiB including reserved summary space. Input JPEGs are capped
at 16 MiB and 4,096 pixels per dimension. A limit or write failure stops capture
and retains an error. Failed summary publication retains the stopped owner for a
Finish retry and blocks replacement until publication succeeds. The Browser panel
shows the server's successful count and folder after Stop, and a committed
Start/Stop remains authoritative when its status refresh fails.

Agents can read their thread's
tabs with `orbyn_preview_snapshot` and `orbyn_preview_wait_for`, and drive them
with `orbyn_preview_act` (click, append text, scroll) and `orbyn_preview_evaluate`
(page JavaScript). The acting tools use the normal `tool` approval gate. Taking
control guards a person's input against a watcher's stray input; when an agent is
actively driving the page, taking over pauses subsequent agent browser actions on
that tab without reloading it until the person hands control back, and the
agent-active state clears when the run ends.

Snapshots keep semantic elements separate from the page's text sample, include
visible fixed controls, and name fields from `aria-labelledby`, `aria-label` or
associated labels before falling back to their contents and hints. Password
values are omitted. Selectors must uniquely identify their element; entries that
cannot fit a whole selector in 300 characters are omitted with `truncated: true`.
Snapshots default to 150 elements (300 maximum), 4,000 characters of text and
120-character names and values. Expressions are limited to 2,000 characters and
typed text to 4,000; evaluate returns a whole value or its byte count above 20,000
bytes. A wait defaults to five seconds and is capped at twenty, with one deadline
covering session lock acquisition, selector validation, CDP reads and polling.

A tab's zoom, appearance and phone layout are set with `/view`. Zoom keeps the frame the
same size and lays the page out smaller, 0.25 to 3 times. New tabs start from the
`preview_zoom` and `preview_appearance` settings. A tab with no named profile ends with its
profile: its folder is removed after the browser is stopped, a removal the system refuses
because that browser has not released its files is retried within a one-second deadline,
and one that outlasts it is logged with its path and OS error rather than left unmentioned.
A named profile lives in `<data>/browser-profiles`, survives restarts, and holds
one tab at a time because a browser locks its profile folder. A profile can be renamed
while a tab has it open: only the stored name changes, never the folder, so its cookies
and history stay. A private tab only stays
out of the UI's history. `/previews/file` opens a file inside the checkout as `file:`, or the
worktree of the repository `repo_id` names (docs/multi-repo.md), which agents and the address
bar cannot reach. Picking an element reads it and changes
nothing, and what it returns comes from the page, so the UI quotes it into the draft for a
person to read before sending. A browser that dies is started again on the same profile and
page, up to three times in 30 seconds after 1, 2 and 4 seconds, and then the tab reports
`crashed`. This only runs while someone watches. A browser that dies by a fault before the
tab exists is started once more, and a second death fails that open with the browser's
stderr and startup flags. `enable_agent_browser_access`, off
globally or for a project, refuses every `orbyn_preview_*` tool.

A previewed page is untrusted, so what crosses between it and the person waits for
the person's own action and stays inside the tab's folder, `<data>/preview-files/<tab>`,
which ends with the tab. Copy (Cmd or Ctrl+C on the page a person holds) reads the
selection in the focused field, or else the page's, and nothing from a password field,
into the person's own clipboard; a page's own clipboard writes stay in its browser.
Paste is the person's paste event, typed into the page as text. A file chooser the
page opens is held, not failed: the panel asks the person, who picks files through
their own system picker; each, at most 50 MiB and 256 MiB a tab, is uploaded to the
tab's folder and handed only to the input that asked, and Cancel hands nothing.
Downloads save to the tab's folder under the browser's own id, never the page's name
or path; a download past 1 GiB is stopped, and a tab keeps 20, dropping the oldest
finished one. Saving one serves its bytes as an `application/octet-stream`
attachment, `nosniff` and sandboxed, under the page's name made safe for Windows and
macOS, and the person's browser chooses where it goes. Handing files to a page and
saving a download are audited.

Back and forward step through web pages only, so the blank page a browser starts on
and anything else not `http` or `https` is passed over, and at either end nothing
happens. A link clicked in the page changes where a tab is with nobody telling this
side, so the address and those two flags are reread about once a second while someone
watches. A page is 100 to 4096 pixels each way, which also bounds each frame.

The headless shell's separate GPU process exits once a page composites, which ends the
browser, so a binary named as that shell gets `--in-process-gpu` on macOS and Linux.
`ORBYN_BROWSER_IN_PROCESS_GPU` forces it for one behind a wrapper.

`/api/threads/:id/servers` lists TCP listeners whose process runs from the checkout.
`lsof` finds them on macOS, and on Windows a PowerShell query with `netstat` behind it
finds loopback and wildcard listeners. Each process's folder is read from the OS, so
both platforms apply one rule: a server in the checkout can be stopped, one in another
folder isn't listed, and one whose folder can't be read, like a system service, shows
with `in_checkout: false` and can't be stopped. Stopping on Windows ends the process and
its children by force, since a server has no window to ask.

## Tool budgets

A tool call answers within 45 seconds, under the minute engines allow, and one that
can wait on a person gets 240. Going over drops the call, and a dropped wait expires its
approval, so a late answer does nothing. Claude's `approve` is a run's permission prompt
and stays on `ORBYN_APPROVAL_TIMEOUT_SECS`. `orbyn_thread_wait` waits at most 40 seconds
and reports `ended: false`. `crew_review` paces itself by that timer's own deadline: it stops starting lanes in time and its
error lists the lanes that started, waited on a person, were refused and were not reached. A request can be 512 KiB and a reply is cut at 256 KiB.
A test build gives the MCP tool call and gated wait budgets ten minutes instead: a test calls the service directly and shares the machine with other work,
so no engine is waiting on the other side and a loaded box must not decide a test with the production cut.

## Service access

- Binds `127.0.0.1` by default on a random port. A per-launch token is required
  on ordinary `/api`, `/agui` and `/ws` routes. The [Planner progress read](planner-progress.md),
  device agent access requests, `/auth/session`, `/hooks/...`, the
  thread-token `/mcp/...` route and the UI fallback sit outside that layer; the
  layers are applied in `crates/orbynd/src/routes/mod.rs`.
- Planner progress requires a separate revocable bearer and a loopback socket peer, even
  in remote mode. It refuses every Origin. The service stores only the digest and creation
  time in `planner-token.json`. Discovery in `planner-link.json` carries only the URL.
- `Host` must be a loopback name or a configured host (DNS rebinding defence), and
  a present `Origin` must match it.
- Non-loopback binds need `--remote`, a persisted hashed access key, and
  `--tls-terminated` to assert that Tailscale, SSH or a proxy provides transport
  security. Browsers exchange the key for an `HttpOnly`, `SameSite=Strict` cookie.
- The key is shown once, as `access_key` on the first remote start's JSON line.
- `Secure` is added when a proxy reports `X-Forwarded-Proto: https`; Tailscale and
  SSH tunnels are not HTTPS, so it cannot be unconditional.

## Remote image security

Message images use `GET /api/media/image?url=...`, an authenticated capability
owned by Core and served by `orbynd`. Image elements may supply the launch token
only on the exact GET/HEAD route; Host, Origin and native-origin checks still apply.
The web and bundled desktop CSPs keep direct remote images and connections closed.
The proxy is the decision for issue #122, rather than adding `https:` to `img-src`.

An upstream URL is at most 4096 bytes, HTTPS on port 443, without user information.
Fragments are discarded. All DNS answers (at most 16) must be public unicast;
private, loopback, link-local, reserved and IPv6 transition ranges are refused.
The validated addresses are pinned to that request's HTTP client, with ordinary
TLS certificate validation, no environment proxy and no redirects. No browser
cookies, launch token, Authorization, Referer or upstream response headers are
forwarded. A request has five seconds total including waiting for a fetch slot,
DNS and body reading. At most four upstream fetches run at once; an uncached
request waits for a free slot within that same budget, then fails if it expires.

Only PNG, JPEG, GIF, WebP and ICO MIME/signature pairs are served, up to 5 MiB
of actual streamed bytes. Encoded bodies, SVG, HTML, AVIF and other formats are
refused. Successful bytes are cached in memory for 60 seconds, with FIFO eviction
at 32 entries or 32 MiB; nothing is persisted. Browser replies are `no-store`,
`nosniff`, `no-referrer` and sandboxed with `default-src 'none'`. Save requests
receive an attachment disposition; Copy link keeps the original URL rather than
exposing the launch-token-bearing proxy address. Failures show the existing
unavailable state, with no direct-URL retry.

This is still an outbound request selected by untrusted agent output. The image
host sees the service's IP and the full URL, including agent-supplied query data;
tracking and URL-based exfiltration remain possible. The proxy enforces network
and resource limits; it does not establish consent or make remote content private.
Remote videos remain outside this capability. Preview favicons use this same
boundary: the browser discovers a declared icon and the viewer fetches its bytes
through this route, so H38 adds no broader fetch permission. C22's scan and render
sandbox remain separate and receive no remote-fetch permission from this route.

## Persistence

SQLite in WAL mode in the OS app-data directory. Migrations are ordered and
forward-only, applied in a transaction at startup, and recorded in
`schema_migrations`. Every migration recorded after checksum tracking stores the SHA-256
of its SQL (LF-normalized) beside its version; legacy rows keep a NULL checksum and are
not verified. A recorded checksum that no longer matches this build's SQL, or names an
unknown migration, refuses the open before any migration runs. `PRAGMA quick_check(1)`
runs on every open before migrating; a database that fails is moved aside with its
WAL/SHM sidecars to `<db>.corrupt-<unix-time>` and a fresh database starts in its place;
`/api/info` exposes that file name as `database_quarantine` for diagnostics; the current
web UI does not surface it automatically. To recover it manually, stop Orbyn, remove the
fresh database and its `-wal`/`-shm` files, and rename the quarantined file and its
sidecars back to the original name. The store logs a warning with the quarantined path. Restart recovery sweeps one immediate
transaction and each matches an index from migration 144 instead of scanning JSON
columns. Reads borrow one of up to eight query-only WAL connections (two opened initially, released on drop).
Private review mutations use the same serialized writer as other changes, so
concurrent reads do not queue behind one connection lock; an in-place store reset pauses new
snapshot streams, waits for active ones, then drains the pool before swapping every
connection. Paged usage streams hold one snapshot connection outside the fixed pool so
nested store reads during iteration still use the pooled readers. Crew dispatch intents
cascade with their project and thread (migration 145), and deleting a Crew task removes its
intents; private security review reports cascade with their project (migration 146) and
their findings cascade from the report. Orphaned rows are pruned when those migrations
apply. A database from a newer version is refused, not opened. A start
that moves an existing database forward reports `database_upgrade: {from, to}` in
`/api/info`, and the web shows one toast per upgrade; a database this start created
reports nothing. Orbyn has no older thread database to import (A54), so this forward
upgrade is the only migration event.

The optional account's settings sync keeps its non-secret state here too (`account_*`
tables, migration 29; migration 35 records which account the local record belongs to): the local copy of each zone's record, the outbox of fields not yet
uploaded, the zone cursor and the conflicts to show. They stay empty while the sign-in gate
is `Off`. A preference write queues its fields in its own transaction, so a crash loses
neither; no key, token or password is stored in them ([account design](account.md)).
The release daemon with `engine-client` enables the account gate and connects to
`ORBYN_ENGINE_URL` (default `https://api.orbyn.dev`). Without that feature the release
gate stays off. In debug builds, `ORBYN_ACCOUNT_DEV=1` selects a throwaway stand-in,
or `ORBYN_ENGINE_URL` selects a loopback IP literal with `engine-client`. Both debug
options use `LocalOnly`. All account routes refuse remote viewers. When the gate is off,
only the account status read answers.

In **Settings → Account → Compute**, choose **Check status** to request a fresh
snapshot. The daemon exchanges its session with Engine at
`POST /v1/oauth/engineering-compute`. Engine requires a trusted device with the
`engineering` app label signed at enrollment. Older devices missing that label
must enroll through the current Engineering client and complete device approval.
Changing the display name cannot establish trust.

Engine must have Compute web registration enabled for the same environment.
Set `ORBYN_COMPUTE_WEB_REDIRECT_URI` on Engine to the exact value below, including
the final slash, with the matching Account origin, allowed origins and authenticated
internal listener. The local pair uses Engine's staging configuration.

| Environment | Engineering's `ORBYN_ENGINE_URL` | Account origin | Compute redirect on Engine |
| --- | --- | --- | --- |
| Production | `https://api.orbyn.dev` | `https://account.orbyn.dev` | `https://compute.orbyn.dev/` |
| Staging | `https://api-staging.orbyn.dev` | `https://account-staging.orbyn.dev` | `https://compute-staging.orbyn.dev/` |
| Local | `http://127.0.0.1:8080` | `http://127.0.0.1:5174` | `http://127.0.0.1:19090/` |

The daemon accepts only those Engine origins and uses the paired Compute origin.
Only a `compute:read` grant valid for up to 60 seconds goes to Hub for
`/v1/queue`, `/v1/nodes` and `/v1/jobs?limit=5`. The daemon discards results on
account changes. Neither bearer reaches the window. No credentials are copied
between apps, and this check does not sign a browser into Compute. There is no
polling, job control or local snapshot cache. If rate limited, wait a minute
before checking again.

Crew objects (the [Crew Protocol](crew/protocol/SPEC.md), migration 30) are stored as canonical
JSON keyed by their content address and verified on the way in: valid, hashing to their own
`id`, and part of the task's crew and run. They are immutable; only a task's state moves. The
answer key has its own table and reader, so the brief a worker reads comes from a table that
cannot hold it (H1). The router's decisions (migration 31) have their own immutable table, and
a decision is stored only for the brief it answers. Migration 32 adds a run row per task (who leads and who
works, the checkout, the commit the worker started from and the loop guard's counters, which hold a hash and never a
check) and an immutable table of the workers' reports. The task's state moves only along the lifecycle, checked in
the transaction that writes it.

Secret files are created with mode `0600` on Unix. Windows has no mode bits: they
inherit the ACL of the per-user `%LOCALAPPDATA%` directory, which excludes other
non-administrator users. Orbyn does not set its own ACL.

The CLI service handle is published through a private, exclusively created file
beside `service.json`, then renamed over the destination. Concurrent readers see
one complete record. Failed publication leaves the prior handle intact and removes
only its owned staging file. On the normal startup path, publication precedes
readiness, so an immediate CLI reader needs no retry. A publication error retains
the existing warning that the CLI will not find this service.

## Child environment

Everything Orbyn spawns goes through `child_env`. Started inside a Claude Code session,
`CLAUDECODE` and the rest of that host's `CLAUDE*` variables are removed, which matters
because some put a child into a reduced mode. `CLAUDE_CONFIG_DIR`, the provider switches
and `CLAUDE_CODE_OAUTH_TOKEN` are a person's own settings and stay. Orbyn does not create,
switch, copy or delete Claude config homes: one Claude login is used per instance, and a
second account by config directory stays the CLI's own arrangement. `CODEX_SANDBOX`-style
session markers go always, and an AppImage's variables and its mount's entries in
library, data and `PATH` lists go when `APPIMAGE` and `APPDIR` are both set. The
`prefer_saved_login` preference also drops API keys and endpoint overrides from engines
only, so they use their own login. Engine consoles and terminal engines count as
engines; a plain shell terminal does not. `EngineStatus` reports inherited credentials by
variable name and an endpoint by origin, never a value. No value is read for any other
purpose, which keeps this inside rule 1.

`PATH` for lookups and for children is the inherited one, then the person's login-shell
`PATH`, then usual install folders that exist: Homebrew, `~/.local/bin`, cargo, bun,
Volta, asdf, mise, pnpm, fnm's default, the newest nvm or `n` Node, and the npm prefix
from `NPM_CONFIG_PREFIX` or `~/.npmrc`. The service runs the person's login shell once,
interactive login (`$SHELL -ilc`), with one fixed command that contains no user input; it
reads back only `PATH`, runs with a cleared environment and a 3 second limit, falls back
silently on any failure, and can be switched off with `ORBYN_NO_LOGIN_SHELL=1`. On Windows
the login shell is not asked. npm is never run to learn these. A `.cmd` is followed to the
script it wraps, including pnpm's store and a same-named sibling, a `node.exe` beside the
shim wins, and a shim that points at a shell is refused.

## Escape log capacity

The escape log's person and scanner admissions use one store retention owner under
an immediate transaction (details in [escapes](crew/escapes.md#capacity-pressure-and-writer-migration-686-757)).
Capacity pressure may clear audited, oldest dismissed/possible history while retaining
confirmed rows, check-bearing history, the current operation's target, and orphan events.
Permanent merge tombstones preserve suppression after clearing. Possible tombstones
allow an explicit person's mark; dismissed ones never return. Schema 57 gates event
deletion with audited grants and fences older escape writers at the SQLite boundary.
Gap changes reserve a below-cap possible escape's final visible event slot for its decision.
Detail reads show the latest 100 events in ascending append order with truncation marked;
the oldest-first provenance reader and stored history remain unchanged.
Core check completion keeps its existing durable-event behavior, so admission limits
are not a hard cap on all historical events. No new UI or manual clearing authority is added.

## Crew worker confinement

A Crew worker is an engine process that runs as the person, so it could read the data folder
(the store holds the answer key and the lead's thread text), run `orbyn` against `service.json` or
open another run's `runs/<id>/mcp.json`. On macOS `host::confine` (`host/confine/macos.rs`) starts each worker's engine
through `/usr/bin/sandbox-exec` with a fixed profile. On Linux (`#2971`, `host/confine/linux.rs`), `host::confine` uses a dual backend: Linux Landlock LSM via `orbyn-confine`/`orbynd` (ABI v1+ for workers, ABI v4+ for escape-check proofs) or `bubblewrap` (`bwrap`) when Landlock is unavailable or older, and fails closed with no fallback if neither backend can enforce every rule. On macOS, the profile denies reading and writing the data
folder, then allows the worker's own run folder (read and write), the library (read), its checkout
(read and write) and an installed agent's own `acp-agents/<id>` folder (read and run). A path that
equals or contains the data folder would override the denial, so such a rule is refused and the worker with
it. It also denies
the task port, Apple events, LaunchServices opens (a program the worker wrote would otherwise run from
launchd, outside the profile) and signals to other processes. A worker may signal itself and its own
children. The data folder and every folder above it, up to `/`, cannot be renamed or removed, because a
renamed ancestor would put the files under a name the path rules do not cover; the folders on the way down to
the worker's own folders can be looked at (not listed or read), so `cd` into the checkout works. Paths reach the profile only as `-D`
parameters and are canonicalised first, because a rule on `/var/...` does not match `/private/var/...`.
For a Claude worker the profile also closes Claude's saved conversations, where the lead's own transcript lives
(`CLAUDE_CONFIG_DIR` or `~/.claude`, then `projects/<folder>/<session>.jsonl`, with a subagent and tool-result folder
`<session>/` beside it). Reading and writing under `projects` is denied, then one session is allowed by pattern: any
project folder directly under it, then `<own id>.jsonl` or anything under `<own id>/`. Before the engine starts the core makes
`projects` and the project folder for the start folder (Claude's name for it: the real path with every non-alphanumeric
character turned into `-`, seen with 2.1.318 for ASCII paths; a non-ASCII path, one of 200 characters or more, or one that does
not resolve refuses the worker rather than guess) with mode 0700. The worker's id is its stored
`engine_session`; on its first turn Orbyn makes a version 4 UUID and starts Claude with `--session-id <uuid>`, so the allowance
names the session before it is written. The pattern does not repeat Claude's folder naming (it keys on the real path of the
start folder, and a long path is shortened), so a naming difference cannot lock the worker out of its own session. A
transcript another thread creates after the worker started is denied too, because the rule is on the folder, and the
folder is not listed, so other session ids are not shown. Claude's prompt history `history.jsonl` is denied (Orbyn's `-p`
runs do not write it; a person's own terminal sessions do). The saved-conversations folder and every folder above it
cannot be renamed, as for the data folder. Nothing may be created at `projects` or directly under it, by any means: a profile cannot tell a
directory made by `mkdir` from one a worker prepared elsewhere (with a link inside) and renamed in, so the folders are made
by the core and the profile allows no create there. The worker's own `<id>.jsonl` and `<id>/` are the only names it can
make. A configuration folder that goes through a link (itself or a folder above it), a `projects` folder or a `history.jsonl`
that is itself a link is not followed: the worker is refused, because a rule by path cannot follow a link that is swapped
later. A Claude folder that does not resolve, is relative, overlaps the data folder, or a session id
outside letters, digits, `-` and `_` also refuses the worker with a plain line. Auto memory (`projects/<folder>/memory`) is
closed with the rest, so a worker starts without it. A worker on any other engine (an ACP agent) gets
`projects` and `history.jsonl` closed with no allowance, so an ACP adapter that wraps Claude Code and writes its sessions
there cannot run as a worker until it can take a `--session-id`; a Claude folder that does not exist yet is named as given.
The child's `ORBYN_DATA_DIR` is removed. `RunSpec.confine` carries the rules from the run manager
to the claude, acp and codex drivers; a driver that cannot apply them does not start the run. A process
started ahead of a turn (warm) is not used for a worker.

A Codex worker is confined by Orbyn's profile, so Codex's own sandbox is turned off rather than
nested: `thread/start` carries `sandbox: "danger-full-access"` and each `turn/start` carries
`sandboxPolicy {type:"dangerFullAccess"}`. Codex starts a Seatbelt per command, and a profile
cannot start inside another. The saved approval policy is kept (a Supervised or Auto worker still
asks), so Codex's command and file approvals reach Orbyn's ApprovalGate and the crew write-scope
rule. Each crew task gets a private Codex home at
`<data>/crew/codex-homes/<task id>`, made before launch with mode 0700 (parent folders too, no
link followed, and a path that is a link or not a directory owned by the person is refused). It
contains only `auth.json` at launch, copied with mode 0600 from the real Codex home; no
`config.toml`, history, sessions or SQLite file is copied. The engine gets `CODEX_HOME` pointing at it and the
profile opens it for writing inside the denied data folder; another task's home lies under
the same data folder and stays denied. Later turns of the same task reuse the
home, so its own Codex session continues. The home is removed when the task ends (passed, stopped
or cancelled) and at core start every home whose task is no longer live is swept. The real Codex
home (`CODEX_HOME` if the core has it, else `~/.codex`, plus the account's home from the user
database when that differs) is resolved and denied as a closed folder; a worker's `CODEX_HOME`
that equals or sits inside it, or that resolves outside the private folder, refuses the worker
instead of running.

The beta allows Codex workers only when the real login is an API key. The core reads only
`auth_mode` and the presence of the API-key field from the real `auth.json`, never logging a
value. A ChatGPT sign-in (or an unknown or malformed document) refuses the worker with the exact
line "Codex workers need an API key; your ChatGPT sign-in would be shared with the worker.", and
no private home is made. A missing or unreadable auth file, or a linked one, refuses with a plain
line and is never followed. A separate worker login is post-beta.

Hard rule 7 applies: where the restriction cannot be applied, the worker is refused before it exists,
with a plain line in the task's "refused by the app" item. That item is "Could not start", not an approval: a task in
`needs_person` whose worker never reported (`crew_runs.last_report_run` empty, no evidence) derives as could-not-start from stored
data, so tasks stored before this derive the same way. It offers Retry on another engine (`POST /api/crew/tasks/{id}/retry-elsewhere`:
person only; another engine must be allowed, then the person's cancel and a message to the lead to start it again), Reassign
(`POST /api/crew/tasks/{id}/reassign` with `{"engine"}`: the same, for the engine a card is dropped on; an engine that is not allowed is
refused and nothing changes) and Dismiss (the person's cancel). That covers Windows and unsupported platforms (macOS uses `sandbox-exec` and Linux uses Landlock/`bwrap` per `#2971`; Windows stays refused until an AppContainer/Low-integrity spike lands), a missing `sandbox-exec` or Linux confinement backend, a core that itself runs under a macOS
restriction (`sandbox-exec` cannot nest), Codex while the beta gate is off (one constant,
`CODEX_WORKERS_ALLOWED`; it stays false until the real-Mac probe passes, so flipping it is one
line) and terminal engines (not managed, so not restrictable). Tests on macOS run the real tool: the store, the service handle and another
run's `mcp.json` cannot be read through a symlinked data path, the worker's own run folder and its
checkout can, a program the worker wrote cannot be started through `open`, a signal to another process fails,
the spawn path drops `ORBYN_DATA_DIR`, a confined `orbyn status` cannot find a service that an unrestricted one
reaches, and an allowance that contains the data folder is refused. For Claude, tests run the real tool against a folder
shaped like Claude's, with a link, spaces and pattern characters in the path: the lead's transcript, another project's,
the memory folder and the prompt history cannot be read or changed (nor listed), the worker's own session and its
subagent files can be read and written, a transcript created after the profile started is denied, a first turn creates
its own folder and session and no other, `projects`, `history.jsonl` or the folder above them cannot be moved, replaced
by a link or linked to reach a transcript, a tree prepared outside with a link inside it cannot be moved in under a missing
project name, over or under the prepared folder, from inside the worker's own folder, or into a missing `projects` (which the
core makes), nothing but the worker's own session can be created there, a linked configuration folder, `projects` or
`history.jsonl` refuses the worker, an uncertain start folder name refuses it, and a worker of another engine reads none of it.
Each of those tests fails if the create allowance is put back. For Codex, a table test covers the auth
documents (API key, ChatGPT, missing, empty, malformed), the private home is checked for 0700/0600,
only `auth.json`, no link followed, reuse across turns and the sweep, and the profile is checked to
deny the real home and open the private one by parameter. Sandbox-exec tests read the real home and
another task's home (both denied), read and write the worker's own home (allowed), and write outside
the proof's run folder (denied). The thread and turn parameters for a confined worker are checked to
carry `danger-full-access` with the saved approval policy. None of this flips the beta gate. By hand, with the real Claude 2.1.318 and an empty configuration folder (not signed in, so no model turn):
`--session-id` writes its own session, `--resume` of its own session works, and `--resume` of another session in the same
folder answers "No conversation found", with the folders made beforehand and no create allowed. What that proves: a worker's own file access to
Orbyn's data folder (store, `service.json`, other runs' files) is denied, and the Claude lead's transcript is denied to
confined Claude workers. It says nothing about a lead on another engine.

What it does not cover: the profile does not stop a worker reading other processes' command lines and
environment (`process-info*` is denied, but `sysctl` reads of another process's arguments and environment still
work, and `pgrep -lf` shows the service's arguments). Nothing secret is meant to be there: the lead
bridge's MCP endpoint (token included) is read from an owner-only file in the lead's run folder, which the profile
denies to other runs' workers, and the Claude run's `--mcp-config` is a path to a file in the run folder (for a process
started ahead of the next turn, a `warm-<id>` folder under `runs/`, removed when Orbyn drops that process or, once adopted,
at its run's end, and by the start-up sweep, never a shared temporary folder); Codex
receives its endpoint over its own standard input. A test starts the bridge and reads its live arguments and
environment the way a worker could (macOS and Linux) and finds only the file's path, and unit tests check that the
file is mode 0600, that no stdio or Claude entry carries the token and that the run folder is removed at run end; a
real-service test shows a warm-started Claude process's token file under `runs/` and in no `orbyn-probe-*` folder.
That covers the endpoint token of ACP stdio and Claude launches; it does not show that no other value in any
process is secret. Also not covered: the network, the loopback service (its token is the guard),
the OS keychain, the engine's own login files (`~/.claude.json`, which Claude must read), other files of the same user,
and a process a worker leaves running after its turn. The saved conversations of other engines are not covered. Codex's
real home (`~/.codex` or `CODEX_HOME`, including its sessions and SQLite files) is closed to a Codex worker, and the
worker's own home is private to its task and removed when the task ends; another task's home sits under the data folder
and is denied. A Codex worker can read and write its own home, so its own session is its own, not the lead's. An ACP agent
keeps its own history wherever it chooses, so an ACP agent's conversation, including an ACP adapter that writes Claude's
folder, is open, and a Claude lead's transcript stays closed only for a Claude worker. Claude's other per-session files, which Orbyn does not name and did not observe
in this change (`plans/`, which can hold the lead's plan text, `paste-cache/`, `session-env/`, to-do lists, file history,
debug logs, shell snapshots, the live-session registry `sessions/`), are open to a worker. A worker can learn which project
folder names exist under `projects` (their metadata may be read), not what is in them. A confined Claude worker can create its own `<own id>.jsonl` and `<own id>/` in any existing project folder, not only its own project's, so a session the worker wrote can appear in another project's resume list. A worker that makes Claude create a session under another id (for example `/clear` inside a turn)
would have that transcript denied: not tried with a signed-in turn, which also leaves tool-result and subagent folders
unobserved under the profile. The run
folder is writable by the worker, so it can edit its own per-run settings and `mcp.json`. The tests do not
establish the answer key as a whole: it stays open to what is listed here (the process-reading limit above, the other
engines' conversations, Claude's other per-session files, and the folder names). A
worker also cannot write to a second checkout that lives inside the data folder. File and folder names in the data
folder can still be learnt through their inode numbers (the contents cannot be read).

## ACP registry

`GET /api/acp/registry` reads the public registry on request, and installing an agent
makes it a custom engine named `acp-<id>`, with no account and no credential: one that
needs a login says so when run, under its own command. The registry is someone else's
file, so an entry that does not parse is left out, and ids and versions that reach a
path must be plain. `npx` and `uvx` agents install nothing here. A package name cannot
read as a flag, and those tools fetch it on first run. A binary is taken only over `https`,
with the digest the entry gives, and one with no digest is not installable. It is
unpacked into a staging folder under `<data>/acp-agents`, a link leading out or a command
outside the folder refuses it, and only then does it become the install. Removing one
takes its files and engine, refused during a run, and threads keep their history.

Each install, update and removal that started is kept as an outcome (`engine_installs`,
the newest twenty per engine): the engine, the kind, when it started and finished, whether
it worked, the reason in plain words, the command as shown to a person, the installer's exit
status and its last lines. Text passes the locked redactor before it is written, so no
setting can keep a secret in it. A refusal before anything ran (a thread is running on the
engine, an entry this machine cannot install) is not an attempt and is not kept. Orbyn does
not install a native engine that is not on the computer: `GET /api/engines/:id/installs`
gives the vendor's own install page for it from a fixed list of https addresses, and never
a command. No client supplies a command for an install.

## Command line

`orbyn triage [--agent claude|codex] [--model MODEL]` starts a fresh native
support session in the selected data folder's `triage/<id>` directory. Core owns
the provider choice, support files and literal launch arguments; the CLI owns
foreground terminal I/O. The provider's own login and permissions apply: this is
outside Orbyn governed runs, with no thread resume, project admission or MCP
approval gate. Resuming a thread's session is the engine console under
[Terminals](#terminals), not this command. The files
contain only CLI build/platform/time metadata and original support instructions;
no service handle, logs, database, environment dump or credentials are collected.
Server status is explicitly not checked. Additional investigation, repairs,
network retrieval and publication require the person's approval.

In the app, `GET /api/triage/playbook` returns the opening message for a triage
thread: the running service's version, channel and platform, a link to its source
(the build's `ORBYN_SOURCE_REVISION`: the value in the build's environment if set, else the checkout's commit from `git rev-parse HEAD` read by `crates/orbyn-core/build.rs`; with neither, for example a source archive or a machine without `git`, the main branch, marked as possibly different; no network is used and the build never fails for it)
and the same limits as the command line's prompt. About puts it in a new draft without
a project; the person picks the agent and sends it, and the thread is an ordinary
governed run. Orbyn fetches no source and reads no logs for it.

One available provider is selected automatically; two require both input and
output to be terminals for the picker, or an explicit `--agent`. With neither,
the files remain for manual use. Discovery resolves executables without a version
or authentication probe. Existing executable overrides and recognized Windows
shim resolution apply; unsupported wrappers are refused rather than evaluated by
a shell. The child inherits terminal streams and the parent waits for its exit.
Numeric child exits are passed to the OS unchanged, including full Windows
32-bit statuses; exits without a code report failure. Native terminal interrupt behavior remains the provider's;
there is no forced descendant-cleanup or parent-death guarantee. See
[the CLI reference](cli.md).

For normal workspace use, `orbyn` is a client of a running service: `thread`, `project`,
`theme`, `status` and `doctor` go through the API the UI uses, and `serve` runs `orbynd`
from beside it. It finds the service in `service.json` in the data folder (`--data-dir`,
`ORBYN_DATA_DIR`), holding the URL, the launch token and the process id. That file is
private like any secret file and goes when its service stops, but only while it still names
that service's own process: an app update starts the replacement app (and its service) before
the old service finishes stopping, and the old service must not delete the replacement's
handle. A handle left by a crash, or one that names another process, reads as nothing running
for the old service and is left to its owner; the replacement service overwrites it with its own
at startup. Exit codes are 0, 1 when a request was refused or a waited-on run
did not complete, and 2 when no service is running. `--json` prints the API's answer.

`orbyn`, `orbyn <folder>` and `orbyn start` reuse a service that answers or start one that
outlives the command, with its output in `service.log`, then open it in the browser with
the token in the address, which the page moves out of history. A folder is registered
first, untrusted, and reused if it is already a project, including when a child folder
resolves to its Git root. A packaged CLI serves the UI and library snapshot beside the
Windows sidecars or in the macOS bundle's Resources folder, just as the shell does.
Explicit `serve` flags override those bundled paths. A bare name counts only if the
folder exists, and nothing is started otherwise. The token is never printed. `orbyn app`
goes through the `orbyn://` link, so it starts the desktop app by the system's own route and
adds no way in. With no folder, it uses the current folder only when it is inside a Git
repository and a service is running, and otherwise opens the bare link. `ORBYN_OPENER` names
another program, or `-` to print what would open.

`orbyn browser setup` needs no service: on macOS and Windows it reports that
nothing needs setting up, without creating a data directory or changing the host.
Linux browser setup is outside the supported product scope and is not performed.

A detached Windows `orbyn start` clears the inheritance flag on the launcher's
original standard-stream handles before spawning `orbynd`. The launcher's streams
remain usable for its result, while the daemon gets only its explicit null input/
output and service log as standard streams. Redirecting the daemon's streams alone
does not prevent Windows from inheriting an original pipe handle.

`orbyn service` runs the service from this user's login through the OS's own manager:
launchd on macOS or systemd on Linux, with no administrator rights. Background setup
reports unsupported on Windows before invoking a manager or changing files, matching
T3; Windows desktop startup and direct `service run` remain available. Each change is a plan of
one file and some commands, and `--dry-run` shows it and does nothing. Installing again
repairs it, uninstalling leaves all data, and neither reads a credential. What the manager
starts is `orbyn service run`, which adds `service.env` from the data folder to `orbynd`'s
environment. It accepts dotenv assignments, optional `export`, quoted multiline values
and comments without shell evaluation or variable expansion. Malformed assignments stop
startup with a line number. The launcher keeps its inherited `PATH` and chosen
`ORBYN_DATA_DIR`, including case variants on Windows. A missing file is ignored; other
read failures stop startup. That file is the person's and stays out of Orbyn's rules and store. It
shares the data folder's single lock, so a desktop app on the same folder cannot start
while the service runs.

`orbyn trace summary` reads this data folder's `logs/server.trace.ndjson` and ten
rotated files without connecting to a running service. Core owns payload-free timing
records: registered operation name, elapsed milliseconds, end time and outcome.
HTTP instrumentation supplies method and registered route template, never request
IDs, query strings, headers, prompts or error text. An unfinished operation records
an interruption. Each file rotates at 10 MiB; recording failures do not fail the
operation. The reader snapshots each file length and bounds scanned bytes, record
length, distinct names and retained samples. Malformed lines are counted, not
interpreted as spans. Summaries sort busiest names first and report count, rate,
nearest-rank p50/p90, maximum, interruptions and failures. `--since` filters by end
time and `--limit` controls displayed names. Missing files produce an empty report
without creating the data folder. This is local timing evidence for the CLI report; the
file and report stay separate from the OTLP exporter above, which may also send the same
timings as spans when a traces URL is set.

The GitHub-star notice counts acknowledged composer submissions in two separate
viewer-storage entries: sent threshold and dismissal. It checks this app's fixed
public repository after the sixth prompt and appears once per page session until
closed. Button, link, close-icon and bottom-right swipe dismissal share the same
saved dismissal. Storage failures suppress the notice, and a dismissal from another
tab wins over an in-flight check. Core uses a bounded, noninteractive `gh api` GET
for the fixed repository; it captures no output, reads no credential file and never
stars anything. Missing tools or an unavailable check do not interrupt a send.
The source-control reads answer from local data and the person's own forge login.
`GET /api/source-control/repository` matches an `owner/name` against the repository
identity each registered checkout's own Git config names, read without transport; it
returns the app's checkout records for it and makes no forge call, so a repository the
person has not added reads as not found rather than as a forge lookup. A project whose
own identity could not be observed leaves `complete` false instead of proving absence.
`GET /api/source-control/starred` is the person's starred GitHub repositories, read
once through their own `gh api user/starred` as one page of 100: a full page reports
`truncated`, and a missing tool, a signed-out login or a failed read reports
`unavailable` rather than an empty list. Neither read holds a credential, writes
anything or stars anything.

The web reload flow is qualified. Native viewer storage now has a stable bundled
origin, with Light persistence qualified across isolated macOS quit/relaunch and
service recovery. Star-notice dismissal across native quit/relaunch itself remains
unverified; the shared storage correction is not a substitute for that walkthrough.


## Service configuration

`orbynd serve` takes `--port`, `--data-dir`, `--ui-dir`, `--library-bundle`,
`--workspace-url`, `--update-manifest`, `--remote`,
`--tls-terminated`, `--allowed-host` and `--parent-stdin`, and prints one JSON line
`{url, token}` on stdout once it can serve, after registering stop handlers and writing
the CLI's service handle. A stop immediately after that line still cleans up the handle.
`--skills-dir` is accepted and ignored
for older shells. Environment (local startup config in `crates/orbynd/src/main.rs` and `crates/orbynd/src/config_env.rs`): `ORBYN_DATA_DIR`, `ORBYN_ACP_REGISTRY_URL`, `ORBYN_LIBRARY_BUNDLE`, `ORBYN_WORKSPACE_URL`, `ORBYN_UPDATE_MANIFEST`, `ORBYN_CLAUDE_BIN`, `ORBYN_CLAUDE_TASK_TOOLS` (`1` lets unconfined Claude runs carry `CLAUDE_CODE_ENABLE_TODO_TOOLS=1`; off by default), `ORBYN_CODEX_BIN`, `ORBYN_CODEX_SANDBOX` (default
`workspace-write`), `ORBYN_APPROVAL_TIMEOUT_SECS` (default 1800),
`ORBYN_AGENT_DESKTOP`, `ORBYN_BROWSER`, `ORBYN_BROWSER_HEADLESS`,
`ORBYN_BROWSER_IN_PROCESS_GPU`, `ORBYN_OFFLINE`
(skip latest-version lookups), `ORBYN_NO_LOGIN_SHELL` (`1` skips the login-shell `PATH` read), `ORBYN_KNOWN_ENGINE_IDS` (JSON array), `ORBYN_ENGINE_HOST` (path to `orbyn-engine-host`), `ORBYN_ENGINE_HOST_ACP` (`0` or `false` opts out; default on), `ORBYN_ENGINE_HOST_CURSOR` (`1` enables), `ORBYN_ENGINE_HOST_PI` (`1` enables), `ORBYN_CREW_PREVIEW` (`0` or `false` opts out; default on), `ORBYN_CREW_REQUIRED_CHECKS` (JSON array), `ORBYN_CREW_WATCH_INTERVAL_SECS`, `ORBYN_CREW_BACKGROUND_WATCH_INTERVAL_SECS`, `ORBYN_CODE_MODE` (`0` or `false` opts out; default on), `ORBYN_ISSUES` (`0` or `false` opts out; default on), `ORBYN_ISSUE_MATCHING` (`0` or `false` opts out; default on), `ORBYN_MULTI_REPO` (`0` or `false` opts out; default on), `ORBYN_REPO_COMPATIBILITY` (`0` or `false` opts out; default on; requires `ORBYN_MULTI_REPO`), `ORBYN_KERNEL_READS` (`legacy`/`0`/`false`/`off` or blank keeps every original read; `registered`/`1`/`true`/`on`/`*` routes every registered pilot read through the Kernel; a comma list selects exact query keys (keywords are recognized only as the whole value; mixing a keyword with keys is refused at startup); case-insensitive keywords; unset keeps the compiled default: both pilot reads), `ORBYN_KERNEL_CONTEXT` (`contributors`/`1`/`true`/`on` enables ordered turn context; `legacy`/`0`/`false`/`off` keeps legacy context even with a `*` read wildcard; unset follows `ORBYN_KERNEL_READS`), `ORBYN_KERNEL_DRIVERS` and `ORBYN_KERNEL_PROVIDERS` (`legacy`/`0`/`false`/`off`/unset keeps legacy driver/provider paths; `registered`/`1`/`true`/`on`/`*` selects all compiled factories/adapters; a comma list selects exact families), `ORBYN_TELEMETRY_INTERVAL_MS`, `ORBYN_LOG`, and (debug builds only) `ORBYN_ACCOUNT_DEV`, `ORBYN_ENGINE_URL` (requires `--features engine-client`), `ORBYN_DEV_DISABLE_PERSON_KEY`, `ORBYN_DEV_SEED_PROPOSALS`, `ORBYN_DEV_SEED_MERGES`, `ORBYN_AUTO_CLEANUP_CHECK_MS`, `ORBYN_CREW_WATCH_WINDOW_SECS`, and `ORBYN_DEV_BACKGROUND_WATCH_INTERVAL_MS`. `orbynd` reads these local startup variables in `crates/orbynd/src/main.rs` and `crates/orbynd/src/config_env.rs`; none is a user setting or reachable from HTTP or a tool.

## HTTP API

All bodies are JSON and errors are `ApiError` with a stable `code`. A body that cannot be
read as the route's JSON is `400 invalid_input`; its message names the field that refused and never
the value that was sent (an account body can carry a password or a sign-in code). A wrong-typed
value under a key in a map field names that field and never repeats the caller's key, which the
path library renders like a field. Auth is
`Authorization: Bearer <token>`, or the session cookie. SSE, WebSocket and
`files/raw` and the exact GET/HEAD `/api/media/image` route also accept `?token=`
because browsers cannot set headers on them.

Routes live in `crates/orbynd/src/routes/`, one module per area, each with its
route list and handlers; `routes/mod.rs` applies the credential, activity and origin
layers. The table below is the contract, and `crates/orbynd/tests/routes.json` pins
every method, path and which routes need a credential.

| Method and path | Purpose |
| --- | --- |
| `GET /api/info` | `ServerInfo` |
| `GET /api/connected/planner` | Local. Connection state and creation time |
| `POST, DELETE /api/connected/planner` | Person. Replace and return the token once, or revoke it |
| `GET /api/connected/planner/progress?since=` | Loopback GET with the Planner bearer only. [Progress contract](planner-progress.md) |
| `GET, HEAD /api/media/image?url=&download=` | Bounded public HTTPS raster image; authenticated, no redirects; `502 image_unavailable` on refusal/failure; `download` forces an attachment |
| `GET /api/workspace` | `WorkspaceStatus` |
| `POST /api/workspace/setup` | Optional. `WorkspaceSetup`: adopt a library, or ask for the clone now; `409 runs_active`, `409 library_dirty` |
| `POST /api/workspace/update` | `{apply}`: fetch and report, or fast-forward |
| `POST /api/workspace/rollback` | Back to the revision before the last update |
| `GET /api/projects/:id/pulls/:number/revisions`, `GET /api/projects/:id/commits/:sha/files` | A pull request's commits, oldest first, and what one commit changed |
| `GET /api/diagnostics`, `GET /api/diagnostics/trace?limit=`, `POST /api/diagnostics/processes/:pid/{stop,pause,resume}` | `Diagnostics`, in memory only; the process actions reach only this service's own descendants. The trace read returns `RecentRequests` newest first unless `since_minutes` asks for the summary |
| `GET /api/projects`, `POST /api/projects/:id/trust` | Projects and folder trust |
| `POST /api/projects/:id/git/init` | `Project`: start Git in a trusted project folder added without one; `403 folder_untrusted`, `400 invalid_input` when it is already a repository or the folder is gone; only `.git` is written and no commit is made |
| `POST /api/projects/add` | `AddProject`: register a folder in place; `403 workspace_refused`, `409 project_exists` |
| `GET /api/projects/:id/worktrees?thread=&refresh=` | `ExplorerWorktrees`: the project's worktrees with branch, read-only state, threads and a dirty summary; `403 folder_untrusted`, `404` |
| `GET, PUT /api/projects/:id/worktrees/:worktree/files/content` | Code reads `?path=&full=` or saves a `WriteFile` and returns `FileContent`. A stale base yields `409 file_conflict`. The per-file caps are 4 MiB and 32 MiB with full reads. |
| `GET /api/projects/:id/worktrees/:worktree/files/search` | Code `?q=&content=` returns `CheckoutSearchResults { hits, truncated }` for names or matching lines. Searches stop on disconnect or after 3 seconds, 50,000 entries, 64 MiB of content or 200 hits. Oversized and unreadable files also mark the result incomplete. |
| `GET /api/projects/:id/worktrees/:worktree/diff` | Code `?scope=worktree` returns unstaged and untracked files. `scope=staged` returns index changes. Both return `FileDiff[]`. |
| `POST /api/projects/:id/worktrees/:worktree/stage` | Code `SetCheckoutStage` stages or unstages one file and returns 204. |
| `GET, POST /api/projects/:id/worktrees/:worktree/terminals` | Code lists `TerminalInfo[]` or starts an `OpenTerminal` and returns 201 with `TerminalInfo`. |
| `PATCH, DELETE /api/projects/:id/worktrees/:worktree/terminals/:terminal` | Code renames a terminal with `RenameTerminal` or closes it with 204. |
| `GET /api/projects/:id/worktrees/:worktree/terminals/:terminal/scrollback` | Code returns retained `TerminalScrollback`. |
| `GET /ws/projects/:id/worktrees/:worktree/terminals/:terminal` | Code attaches to a PTY with binary input/output and JSON resize. `observe=true` suppresses input. |
| `GET /api/projects/:id/worktrees/:worktree/tree?path=&filter=&refresh=` | `ExplorerTree`: one folder level with change letters, cut at 1,000 entries with `truncated`, the `total` the folder holds (a floor, `total_at_least`, past a 20,000-entry scan); `400 invalid_input` for a refused path, `404` |
| `GET /api/projects/:id/worktrees/:worktree/file?path=` | `ExplorerFile`: text, binary or too large; read-only content |
| `POST /api/projects/:id/worktrees/:worktree/file-actions` | `ExplorerFileAction`: create, move or nonrecursive delete; `204`, `403` read-only/untrusted, `404` unknown member, `400` invalid path/destination |
| `DELETE /api/projects/:id/worktrees/:worktree` | Removes one linked worktree under the project's sibling `<repo>-wt` root when no thread works in it, through `git worktree remove` without force, after refusing when the worktree holds any modified, untracked or ignored file; `204`, `403` untrusted/locked/foreign/in use/holds local files, `404` unknown member, `400` for the primary checkout or a folder outside Git |
| `GET /api/projects/:id/icon` | `ProjectIconImage`; bounded passive registered-root metadata, no path or URL argument |
| `GET /api/projects/:id/icon/resource` | `ProjectIconResource`; checked image metadata and content revision without embedded bytes |
| `GET, HEAD /api/projects/:id/icon/raw`, `/api/projects/:id/images/raw?path=` | Selected/candidate image bytes, checked registered roots, conditional and range handling |
| `POST /api/settings/projects/image-search` | `SearchProjectImages` → `ProjectImageSearchResult`; selected representative, fenced membership and bounded local search |
| `POST /api/settings/projects/image` | `ChangeProjectImage` → `Project[]`; same relative image hint with membership and metadata revision compare-and-set |
| `POST /api/settings/projects/icon` | `ChangeProjectIcon` → `Project[]`; selected structured icon/reset with membership and metadata revision compare-and-set |
| `POST /api/settings/projects/rename` | `RenameSelectedProjects` → `Project[]`; selected names with membership and raw-name compare-and-set |
| `POST /api/settings/project-scopes` | `ProjectScopesQuery` → `ProjectScopeCatalog`; full-app read, stale selections remain unavailable |
| `POST /api/projects/clone`, `/create` | Make a folder, by default under `repo/`, or at `path`; `create` takes `readme` for a first commit. Before filesystem or audit changes, `create` rejects names with path separators or control characters, empty names and dot components; Windows additionally rejects reserved characters and device names and names ending in a dot or space, checking the actual default slug or chosen folder leaf |
| `PATCH /api/projects/:id` | `RenameProject`: the name shown; the folder stays |
| `DELETE /api/projects/:id?delete_files=&confirm=` | `ProjectRemoval`: unregisters; `delete_files` is `400` unless Orbyn made the folder, and can be `409 project_has_work` |
| `GET /api/fs/browse?path=` | `FsListing` for the folder picker; no `path` means home. Folders only, never a `.`-named one, and on Windows never one marked hidden or system and never a junction or link, which a person does not pick as a project and some of which loop when opened. A filesystem root, a Windows drive or a share, also lists the mounted drives that can be read, first, because nothing is above a root |
| `GET /api/threads?project_id=&archived=`, `POST /api/threads`, `GET, DELETE /api/threads/:id` | Threads; no `project_id` on create makes a scratch folder |
| `GET /api/threads/:id/family` | `ThreadFamily`: the topmost thread and every thread below it, so any member answers the same tree; the stored edge is `parent_thread_id` with its `fork`, `side_chat`, legacy `side`, `crew` or `subagent` relation, and archived members stay |
| `POST /api/threads/batch` | `BatchThreads` to `BatchThreadResult[]`; at most 100 entries, oversized batches return `400 invalid_input` before creating any thread; one item failure does not stop an accepted batch |
| `POST /api/threads/:id/delegate` | `DelegateTask`: a child thread that reports back |
| `POST /api/threads/:id/project` | `MoveThread`, before the first run; no `project_id` means a new scratch folder |
| `POST /api/threads/:id/adopt` | `AdoptScratch`: the scratch folder becomes a project in place |
| `PATCH /api/threads/:id` | `UpdateThread`: rename, pin, archive, settle, snooze, wake, unread, auto-settle |
| `POST /api/threads/order` | Save order; a stale id rejects the whole list |
| `POST /api/threads/:id/title` | Regenerate the title from the conversation. Spends engine usage |
| `GET, PUT /api/settings` | `ServerSettings` |
| `GET /api/source-control/repository-star` | Fixed product repository star status; full-app read, no star mutation |
| `GET /api/source-control/repository?repository=` | `RepositoryLookup`: the registered checkouts whose own Git config names that `owner/name`; local only, no forge call |
| `GET /api/source-control/starred` | `StarredRepositories`: the person's starred GitHub repositories through their own CLI, one page of 100; `unavailable` says why none could be read |
| `GET, POST /api/tasks` | `ScheduledTask[]`; `UpsertTask` creates or changes |
| `PUT /api/tasks/:id` | The whole `UpsertTask`; `404` if unknown, `400` for another task's `id` or another project |
| `DELETE /api/tasks/:id`, `POST /api/tasks/:id/enabled` | Delete; `TaskEnabled` pauses or resumes |
| `POST /api/tasks/:id/run` | Fire now (`202`, `{thread_id}`) |
| `POST /api/tasks/:id/webhook` | `WebhookEndpoint`: issue or rotate the token, shown once |
| `GET /api/tasks/:id/webhook` | `WebhookAddress`: whether a token exists and the address up to it; the token itself is never returned |
| `GET /api/tasks/:id/runs` | `TaskRun[]`, the last 50 firings, newest first |
| `GET /api/tasks/:id/deliveries` | `WebhookDelivery[]`, newest 200, each with `from` when the request names a sender |
| `POST /hooks/:id/:token` | Public webhook; `202` accepted, `200` with a status, `404` otherwise |
| `GET, PUT /api/preferences?project_id=` | `PreferenceView[]`; `SetPreferences`, where `null` resets |
| `PUT /api/projects/:id/preferences` | Project overrides |
| `POST /api/projects/:id/pull` | Fast-forward a clean checkout |
| `GET, POST /api/keybindings` | `KeybindingsView`; add or change a `KeybindingRule` |
| `POST /api/keybindings/reset` | Person route; drops the person's own rule for a command and context (a hidden default stays hidden) and returns the `KeybindingsView`; each rule carries `custom` and `default_keys` |
| `GET /api/diagnostics`, `POST /api/diagnostics/repair` | `Diagnostics`; `409 runs_active` |
| `POST /api/diagnostics/otlp` | `OtlpCheck` to `OtlpResult` |
| `GET, POST /api/storage/cleanup?dry_run=` | Last `CleanupReport`; apply the retention rules |
| `GET /api/storage/cleanup/preview` | `CleanupPreview`: counts and bytes per kind that a run now would remove, and what it would hold back (uncommitted or shared worktrees). Changes and records nothing |
| `GET /api/shell` | `ShellStatus` |
| `GET /api/shell/events` | SSE `ShellEvent`, with events held for the first window |
| `GET /api/shell/aux-events` | SSE `ShellEvent` for an auxiliary window; held preview intents wait for a main window |
| `POST /api/shell/actions` | `ShellRequest` (`202`, `422` with no shell) |
| `GET /api/updates`, `POST /api/updates/check` | `UpdateStatus`; a check only reads |
| `GET /api/updates/events` | SSE `UpdateStatus` on each change |
| `POST /api/updates/app/download` | `AppUpdateRequest`: download and verify one release without installing (`202`, `409 runs_active`, `422` stale/unavailable) |
| `POST /api/updates/app/apply` | `AppUpdateRequest`: install the verified staged release; typed `?complete=true` explicitly requests download then install for that same correlation (`202`, `409 runs_active`, `422` stale/unavailable or server; enforced Person) |
| `POST /api/updates/apply-all` | `ApplyAllResult`; engines, library, app; stops at the first failure |
| `POST /api/threads/:id/runs` | Admit a run with an optional `model`, `effort` and `options` (`202`, `409 thread_busy`, `403 folder_untrusted`, `422 unsupported_option`) |
| `GET, POST /api/threads/:id/queue` | `QueuedMessage[]`; queue a message, which starts at once if idle and can carry a selection (`422 unsupported_option`) |
| `POST /api/threads/:id/queue/reorder` | Move a waiting message by ID without interrupting the run |
| `POST /api/threads/:id/queue/resume` | Release a held queue |
| `POST /api/threads/:id/mcp-apps/:render_id/tool-call` | An MCP App's confirmed tool call on its own server |
| `POST /api/threads/:id/mcp-apps/:render_id/message` | An MCP App's confirmed message, queued |
| `PUT /api/threads/:id/mcp-apps/:render_id/context` | An MCP App's note for the next turn |
| `GET /api/threads/:id/mcp-apps/:render_id/tool-info` | `McpAppToolInfo`: the app's own tool's advertised name, description and input schema from its server; `404` when the app or tool is unknown, `502` when the server cannot be asked |
| `DELETE /api/threads/:id/mcp-app-context` | Drop the unsent app note |
| `PATCH, DELETE /api/queue/:id` | Edit or remove a queued message |
| `POST /api/queue/:id/send-now` | Send next, stopping a running turn for it |
| `POST /api/threads/:id/steer` | `SteerRun` with an optional `message_id`: add text to the running turn (`422` if unsupported); `SteerResult` echoes the id and says `delivered` or `queued`, the latter with its queue row; a selection applies from the next turn |
| `GET, POST /api/threads/:id/attachments?name=` | Raw upload body; `Content-Type` is the kind |
| `POST /api/threads/:id/attachments/convert?name=` | Raw photo body; `ConvertedPhoto`: the stored attachment, its size and what was done (`converted`, `shrunk` or `none`); `415 unsupported_type`, `422 unreadable_image` or `still_too_large`, `413 file_too_large` |
| `DELETE /api/attachments/:id` | Remove an attachment |
| `GET /api/attachments/:id/content` | The stored bytes with their recorded `Content-Type`; `404` once gone |
| `POST /api/assets/url` | `AssetResource` to `AssetUrl`: the existing attachment content route or render page route; `404` unknown or gone, and a render named with another thread is not found; Local read |
| `PUT /api/attachments/:id/source` | `AttachmentSource`: keeps a Snap Shot's app name, title, app id and accessible text beside an image attachment; `404` unknown or already sent, `422 unsupported_type` when it is not an image, `413 source_too_large` over a character limit |
| `GET /api/threads/:id/mentions?q=` | `Mentions`: profile skills, ranked unignored files, this project's threads |
| `GET /api/search/messages?q=&project_id=&thread_id=&archived=&limit=` | `MessageSearch`: `MessageHit[]`, newest first, each with `seq` and `message_id` to open at |
| `GET /api/search/messages/events?q=&project_id=&thread_id=&archived=&limit=` | `MessageSearchEvent[]`: `hit` frames in the read's order, then `done` (`words`, `too_short`, `truncated`) or `failed` |
| `GET /api/threads/:id/commands?skills=` | `SlashCommand[]`: Orbyn's, the engine's, its agents (`source: agent`), custom command files, and skills when `true` |
| `GET /api/questions?thread_id=&state=` | `QuestionRequest[]` |
| `POST /api/questions/:id/answer`, `/dismiss` | `AnswerQuestion`; `409 already_decided` carries the existing request |
| `GET /api/threads/:id/messages?limit=` | `ThreadMessage[]`: the newest up to 1,000, each whole, in order |
| `GET /api/threads/:id/items`, `/items/:item` | `ThreadItemRecord`: raw engine items and exit codes |
| `GET /api/projects/:id/thread-modes?ids=` | Local read of up to 64 comma-separated conversation IDs in a trusted project. Returns saved Solo or Team mode by ID, null for unset, omitting unavailable threads and conflicting live modes. The read never initializes a mode. |
| `GET /api/threads/:id/usage` | `ThreadUsage`, last reported by the engine |
| `GET /api/threads/:id/runs/:run/changes` | `RunChanges`: files the engine reported or the agent declared, up to 200, with status and whether each can be restored |
| `GET /api/threads/:id/runs/:run/changes/file?path=` | `ChangedFileContent`: both ends as kept, never the folder as it is now |
| `POST /api/threads/:id/runs/:run/changes/restore` | `RestoreChanges` to `RestoredFile[]`: `restored`, `unchanged`, `conflict`, `not_kept`; `409 thread_busy` |
| `GET /api/network` | `NetworkRequest[]`: every automatic outbound request, its switch and whether it is on |
| `GET /api/threads/:id/files?path=&repo_id=` | `FileEntry[]`, one folder; `repo_id` names one repository of a multi-repository thread, absent is its primary |
| `GET /api/threads/:id/files/metadata?path=` | `FileMetadata`: one entry's own kind, size, mode, modified time and whether a final link stays inside; no bytes read; `exists: false` for a missing path |
| `GET /api/threads/:id/files/ignored` | Ignored paths |
| `GET /api/threads/:id/files/search?q=&content=&repo_id=` | `SearchHit[]` by name or by line; `repo_id` names one repository of a multi-repository thread, absent is its primary |
| `GET, PUT /api/threads/:id/files/content?path=&full=` | `FileContent`; a stale `base_revision` is `409 file_conflict`. A read stops at `max_bytes` (4 MiB): a larger file answers `truncated` with its `size` and no content or revision. `full=true` opens it up to a hard 32 MiB with the same trust, scope and link checks; a larger file is `413 file_too_large` with `detail.size` and `detail.limit_bytes`, never cut. `read_only` is true when the file's permissions forbid writing. A save answers with a full read, so its revision is kept at any size |
| `POST /api/threads/:id/files/mutate` | `ExplorerFileAction`: create, move (rename) or nonrecursive delete in the thread's checkout; `204`, `403` active session/untrusted, `404` unknown thread, `400` invalid path or destination |
| `GET /api/threads/:id/files/raw?path=&download=` | Bytes with `Range`, `If-Range` and `If-None-Match`; `206`, `304`, `413 file_too_large`, `416`; `download` forces an attachment |
| `POST /api/threads/:id/files/open`, `GET /api/editors` | `OpenInEditor` with optional `line` and `column`, and `repo_id` for another repository of a multi-repository thread; `file_manager` reveals the file |
| `POST /api/threads/:id/git/action` | `GitAction` to `GitActionResult`: commit, push, pull request |
| `GET, POST /api/threads/:id/branches`, `POST .../branches/switch` | List, create and switch |
| `POST /api/threads/:id/vcs/refresh-status` | `VcsStatus`: branch or detached HEAD, HEAD, tracking ref, ahead/behind and working-tree change counts, read from Git now; `400` outside Git, `403 folder_untrusted` |
| `POST /api/threads/:id/vcs/refs`, `POST .../vcs/refs/switch` | `CreateBranch` creates a branch at an optional start without switching (`201`); `SwitchBranch` switches (`204`); `400` invalid name or outside Git, `409 thread_busy`/`git_failed` |
| `GET /api/projects/:id/forge-access` | Person-only, uncached `RepositoryForgeAccess` for the trusted repository selected by optional `repo_id`. Returns the sanitized origin and read status. |
| `PUT /api/projects/:id/forge-access` | Person-only `SetRepositoryForge` with the checked `origin_id` and `mapping` (`forgejo` or `auto`). Returns the updated access check. A stale origin returns `409 settings_conflict`. |
| `GET /api/forges?rescan=true` | `ForgeStatus[]`; the last answer for a minute, then read again in the background; `rescan` asks the CLIs now |
| `GET /api/clones`, `POST /api/clones` | `CloneJob[]`; start a background clone (`202`), with an optional `path` |
| `POST /api/clones/:id/cancel`, `/retry` | Stop a running clone; run a failed or cancelled one again |
| `GET, POST /api/threads/:id/pulls`, `POST .../pulls/refresh` | Linked pull requests; refresh also links the branch's own |
| `GET /api/threads/:id/watches?repo_id=`, `POST /api/threads/:id/pulls/:number/watch?repo_id=` | The read answers `PullWatch[]`; the start answers `201` and the stored `PullWatch` (`400` on a settled, archived or subagent thread); `repo_id` names one repository of a multi-repository thread, absent is its primary |
| `GET /api/threads/:id/step-watches?repo_id=`, `GET /api/projects/:id/step-watches`, `GET /api/step-watches/needs-you` | Local reads of observation cards for the thread and repository, the project history, or unresolved items respectively. Reads do not contact the forge. |
| `POST` or `DELETE /api/threads/:id/pulls/:number/step-watch?repo_id=` | Person starts or rebinds with an explicit `step` reference or null for checks only (201), or stops the observation (204). |
| `POST /api/threads/:id/pulls/:number/step-watch/review?repo_id=` | Person submits the card ID and expected head for a fresh evidence check. This launches no task. |
| `DELETE /api/threads/:id/pulls/:number/watch?repo_id=` | `204` with no body; a watch that is not there is no error; `repo_id` names one repository of a multi-repository thread, absent is its primary |
| `POST /api/watches/check` | One watch pass now (`204`) |
| `GET, DELETE /api/threads/:id/pulls/:number` | `PullRequestDetail`; unlink |
| `POST /api/threads/:id/pulls/:number/review`, `/merge` | Review and merge through the forge CLI |
| `GET /api/pulls?state=&q=&author=&label=&refresh=` | `PullList` across trusted projects; `failed` names any it could not read |
| `POST /api/pulls/details` | `PullDetailsResponse` for listed rows: reviewers, viewer review, comment totals, opened time; `paused` names details withheld by a spent rate limit |
| `GET /api/projects/:id/pulls?state=&q=&author=&label=` | `PullRequest[]` |
| `POST /api/projects/:id/pulls/close` | `BulkClosePulls` to `PullBulkResult[]` |
| `GET /api/projects/:id/pulls/reviewers`, `/labels` | `PullCandidate[]` |
| `POST /api/projects/:id/workflows/:run/approve` | Let a fork's waiting workflow run; GitHub only |
| `GET, PATCH /api/projects/:id/pulls/:number` | `PullRequestDetail`; `UpdatePull` for title, body, base, draft, maintainer edits |
| `GET .../pulls/:number/checks`, `/timeline`, `/files` | Azure and Forgejo through `gt` accept `expected_head` on checks and files to pin the displayed SHA. A mismatch returns `409 pull_head_changed` even for empty results. `PullCheck[]`, `PullTimelineEvent[]`, `PullFile[]` with viewed marks: GitHub's own `viewerViewedState` on GitHub, this service's marks elsewhere, and `viewed_synced` saying which |
| `GET .../pulls/:number/breakdown`, `/linked-threads` | `PullChangeBreakdown`: counts by change kind and lines over the same files rows; `Thread[]` linked to the pull request, from the service's own links |
| `GET, POST .../pulls/:number/comments` | `PullConversation`; `AddPullComment` with optional `path`, `line`, `reply_to`. Azure and Forgejo require `expected_head` for inline comments |
| `PATCH .../comments/:comment`, `POST .../comments/:comment/react` | `EditPullComment`; `ReactPullComment` |
| `POST .../pulls/:number/threads/:thread/resolve` | `ResolvePullThread` |
| `GET, POST .../pulls/:number/work-items` | Azure Boards links for the selected repository. GET returns `PullWorkItems`. POST (Person) accepts `SetPullWorkItem` with the displayed head and scope. The service checks the project and PR before changing the relation and reads back the links. Azure CLI cannot atomically condition a link on the PR head. Refresh after an uncertain result before trying again. Unlinking preserves the work item. |
| `POST .../pulls/:number/viewed` (`Person`) | `SetFilesViewed` (`204`). Azure and Forgejo through `gt` require `expected_head` and the returned `viewed_scope`. Missing or stale proof returns `409 pull_head_changed`. On GitHub the mark runs its own mutation as the person, and a mark GitHub refuses is kept here with `502 viewed_unsynced` |
| `POST .../pulls/:number/review` | `SubmitReview` includes line comments. Project and thread forms send the displayed SHA as `expected_head`. Azure and Forgejo require it. Legacy GitHub and GitLab callers may omit it. A mismatch returns `409 pull_head_changed`. GitHub binds reviews to `commit_id`, so a race can still leave a review on an older commit. GitLab pins approvals by SHA and inline discussions by diff refs. GitLab notes have only a preflight read. GitLab submits each inline discussion separately and posts a nonblank approval note before the vote. Azure writes comments and votes separately. If a later write fails after a confirmed post, both return `409 review_incomplete`. Refresh and reconcile the discussion and review status. Check for existing comments before resubmitting. Never retry automatically. |
| `POST .../pulls/:number/reviewers`, `/labels` | `SetPullPeople` |
| `POST .../pulls/:number/merge` | `MergePull`: method, `auto`, `delete_branch`, `subject`, `body`, `strip_credits`, `expected_head`. A head that moved is `409 pull_head_changed`. Azure and Forgejo via `gt` send the reviewed SHA in the merge request, disable policy bypass or force merge, and read back the result. GitHub and GitLab merges also use server-side head guards except for GitLab rebase. Guarded Forgejo merges cannot fall back to legacy `tea`. A GitLab rebase relies on a preflight read, leaving a race before the operation |
| `POST .../pulls/:number/action` | `PullAction`: close, reopen, revert, update_branch, rebase, delete_branch |
| `GET, POST .../pulls/:number/stack` | `PullStack`; `StackAction` to `PullBulkResult[]` |
| `POST .../pulls/:number/checkout` | `CheckoutPull` to `PullCheckout`, in place or in `<repo>-wt/pr-<n>` |
| `POST .../pulls/:number/work` | `WorkOnPull`: a new thread on that worktree, linked |
| `POST /api/projects/:id/repos/:repo_id/publish` | Person-only linked repository publication. Requires an independent trusted Git checkout in a trusted project, an explicit Azure or Forgejo `PublishLinkedRepository`, a committed branch and no origin. The displayed `expected_branch` must match the branch pinned before remote creation. Returns the updated `RepoRow` after the pinned push. No primary fallback. |
| `POST /api/projects/:id/publish` | `PublishProject`: create the remote and push via Git. Azure requires `host_url` and `project`, Forgejo requires `host_url` and `owner` |
| `POST /api/runs/:id/cancel` | Cancel |
| `POST /api/threads/:id/force-stop` | `ForcedStop`: end the run now; `run_id` is empty when nothing was running |
| `GET /api/threads/:id/workflows/:call/script` | `WorkflowScript` of a Claude Code workflow the call launched; `404` for any other call |
| `POST /api/threads/:id/workflows/:call/stop` | `WorkflowStop` (`202`): ask the running engine to stop that workflow; `400` once it has ended |
| `GET /api/threads/:id/events` | SSE `ThreadEvent`, resumes from `Last-Event-ID` |
| `GET /api/approvals?state=pending`, `POST /api/approvals/:id/decide` | Approvals |
| `GET /api/threads/:id/diff?scope=` | `FileDiff[]`: `worktree`, `staged`, `turn&run=`, `thread`, `branch&base=`, `commit&sha=` |
| `POST /api/threads/:id/diff/unstage` (`Person`) | Unstages one hunk or single-file patch from the checkout index (`204`); refuses non-Git checkouts, running threads and mismatched paths |
| `GET /api/threads/:id/jj` | `JjStatus` of a non-colocated Jujutsu checkout, or `null`; `422` without `jj` |
| `GET /api/threads/:id/worktree/restore` | Preview the missing managed checkout as `ThreadRestorePreview`, including branch, path, revision and recovery limits |
| `POST /api/threads/:id/worktree/restore` | Person confirms the complete preview. Returns the verified preview on success |
| `GET /api/threads/:id/setup` | `ThreadSetup`, or `null` when the checkout ran no setup |
| `POST /api/threads/:id/setup/cancel` | Stops a preparing or running setup; returns `ThreadSetup` |
| `GET /api/threads/:id/commits` | `CommitInfo[]`, newest 100 |
| `GET /api/threads/:id/checkpoints` | `Checkpoint[]` |
| `GET /api/threads/:id/turn-totals` | `ThreadTurnTotals[]`: each completed turn's added and removed lines and changed files, summed over the thread's trusted repositories from Git's `--numstat` without patches; repositories untrusted or unreadable are counted in `skipped`, and a turn with no readable repository is omitted |
| `POST /api/threads/:id/restore` | `RestoreWorkspace`; `409 shared_directory`, `409 thread_busy` |
| `POST /api/threads/:id/rewind` | `RewindThread` to `RewindResult` (`200`): continue from before a run, `native` or `handoff` |
| `POST /api/threads/:id/fork` | `ForkThread`: a child thread with the log up to a run |
| `POST /api/threads/:id/switch-engine` | `SwitchEngine`: hand the conversation to another engine, with an optional selection |
| `GET, POST /api/threads/:id/previews` | `PreviewTab[]`; `OpenPreview` |
| `DELETE /api/threads/:id/previews/:tab` | Close the tab and its browser |
| `POST .../previews/:tab/navigate`, `/control`, `/input` | `NavigatePreview`; `PreviewControl`; `PreviewInput`, `400` until a person holds the page |
| `POST .../previews/:tab/history`, `/resize` | `StepPreview`; `ResizePreview`, `400` outside 100 to 4096; both to `PreviewTab` |
| `POST, DELETE .../previews/:tab/recording` | Start with optional `PreviewRecordingOptions` query; stop, to `PreviewRecording` with successful frame count and optional error |
| `POST .../previews/file` | `OpenPreviewFile` to `PreviewTab`, inside the checkout or the worktree of the repository `repo_id` names |
| `POST .../previews/:tab/view`, `/reload`, `/clear`, `/pick` | `PreviewView`; `ReloadPreview`; `ClearPreview`; `PickPreview` to `PickedElement` |
| `POST .../previews/:tab/stop` | none; ends a load still going, answers the `PreviewTab` (`load` is `idle`, `loading` or `failed` with `load_error {url, code, reason}`; only a network failure is `failed`, an HTTP error page is not) |
| `GET, POST /api/browser-profiles` | `BrowserProfile[]`; `CreateBrowserProfile` |
| `DELETE /api/browser-profiles/:id`, `POST .../clear` | Remove, or empty, a profile no tab has open |
| `POST /api/browser-profiles/:id/rename` | `RenameBrowserProfile` to `BrowserProfile`: only the stored name changes, never the folder, so a profile open in a tab can be renamed |
| `GET /ws/preview/:thread_id/:tab` | Base64 JPEG text frames |
| `GET /api/threads/:id/servers`, `POST .../servers/:pid/stop` | `LocalServer[]`; stop one in this checkout, otherwise `404` |
| `POST /api/threads/:id/console` | Opens the engine's own console on the thread's session |
| `GET /ws/terminal/:thread_id` | Main PTY: binary in/out, JSON text frame `{cols,rows}` resizes |
| `GET /ws/terminal/:thread_id/:terminal?observe=` | Attach to a named terminal; `observe` is read-only |
| `GET, POST /api/threads/:id/terminals` | `TerminalInfo[]`; `OpenTerminal` with `split_of` and `direction` |
| `PATCH, DELETE /api/threads/:id/terminals/:terminal` | Rename, close |
| `GET, DELETE /api/threads/:id/terminals/:terminal/scrollback` | `TerminalScrollback`; clear |
| `GET /api/threads/:id/terminals/:terminal/output/events` | `CommandOutputEvent[]`: retained `snapshot`, live `chunk`, `ended` with the exit code when known, or `overflow`; the stream closes after `ended` |
| `GET, POST /api/threads/:id/scripts` | `ProjectFileView`; `RunScript` to `TerminalInfo` |
| `GET /api/engines`, `POST /api/engines/refresh` | `EngineStatus[]`; `account` is the signed-in account when the CLI's own status names one (Claude's email; Codex names none) |
| `GET /api/health/dependencies` | `DependencyHealth`: one empty `GET` each to `api.github.com` and, for an installed Claude or Codex, its provider's host; any HTTP answer is reachable. Only when asked, listed in `/api/network`; offline mode makes no request and says `checked: false` |
| `POST /api/engines/probe-binary` | `ProbeBinary` `{path}` to `BinaryProbe`: whether an absolute path is a runnable file and the version `--version` printed. No shell, fixed argument, 5 second limit; a relative path is refused with a `problem` |
| `GET /api/engines/:id/native-sessions/count` | `NativeSessionCount`: conversation files in the engine's own history folder (`claude`, `codex`, `pi`; a forked Pi session counts once per file); counted, never opened; `422 unsupported` for other engines |
| `POST /api/engines/:id/update` | Run the owning installer (`409 engine_busy`) |
| `GET /api/engines/update-events` | SSE `EngineUpdateProgress` while an engine update or an ACP install runs |
| `GET /api/engines/:id/installs` | `EngineInstalls`: the kept outcomes of installs, updates and removals (newest first, twenty at most) and the vendor's install page while the engine is not installed |
| `POST, DELETE /api/engines/custom[/:id]` | ACP, AG-UI and terminal engines; remove is `409 engine_busy` while a thread runs on it |
| `GET /api/acp/registry?q=` | `AcpRegistryEntry[]`, with how this machine can install each; `502` if unreachable |
| `POST, DELETE /api/acp/registry/:id` | `InstallAcpAgent` to `EngineStatus`, `422` if refused; remove, `409 engine_busy` |
| `GET /api/skills`, `POST /api/skills/rebuild` | Library skills; rebuild only re-reads them |
| `GET, POST /api/skills/profiles`, `DELETE /api/skills/profiles/:id` | Profiles |
| `GET /api/usage?days=` | `UsageReport` from local history, rescanned on each read; each engine row names its `history_path` (`~/` under the person's home, absolute elsewhere, `null` with no local history) |
| `POST /api/usage/refresh?days=` | Forgets scans and limits, then reports |
| `GET /api/usage/scan` | `UsageScanProgress`: `running` and, per engine, `files_done` against `files_total` (0 until the files are listed). Reads atomics, never the scan cache, so it answers mid-scan. One scan at a time: a read or refresh that arrives while one runs joins it. The `usage-scan` topic of `GET /api/stream` pushes the same value first and on each change |
| `GET /api/limits?force=` | `LimitsOverview`: pooled windows, each engine, and what could not be read |
| `GET /api/engines/:id/limits?force=`, `GET /api/threads/:id/limits?force=` | `EngineLimits`; `422 unsupported` if the engine reports none |
| `GET /api/engines/:id/models?refresh=` | `EngineModels`: models with their options, engine-wide options, agents, output styles, `remembered` |
| `GET, POST /api/policy/rules`, `DELETE /api/policy/rules/:id` | Internal: diagnostics only, no client uses these |
| `GET /api/audit?thread_id=&limit=` | Internal: diagnostics only, no client uses this. Each row's stored `detail` and `target` are masked with the person's redaction patterns on the read, values and keys alike; the actor, action, target, decision, source, thread and run fields are as stored |
| `GET /api/computer`, `POST /api/threads/:id/computer` | Status, and a governed action |
| `GET /api/account` | `AccountView`: `available` (the sign-in gate is on and a backend answers; false means the window shows nothing of the account), the session's email and device name, the sync line, `confirmed` and `deletion_scheduled`. The only account route that answers under the `Off` gate |
| `POST /api/account/sign-up/{invite,start,resend,code}` | Sign-up in five steps (invite, email, password, emailed code, done); only the invite check, the password step, the resend and the code send anything. The email step sends nothing. `start` is the password step: it carries the invite, the email and the password once, creates the account and emails the code (the device check and the retry limit are here; a password under twelve characters is `422 weak_password`). `code` signs in; five wrong codes in a row refuse every code (`422 invalid_code`, the same answer) until `resend`. The invite and emailed code normalise case, hyphens and spaces. There is no `register` route |
| `POST /api/account/sign-in`, `/sign-in/second-factor` | `AccountSignIn` to `AccountSignInResult`; a code (authenticator or recovery) closes the sign-in with `422 sign_in_closed` after five wrong ones |
| `POST /api/account/confirm` | "Confirm it's you": the password again, checked with the Engine, for one action (`remove_device` with a `device_id`, `sign_out_everywhere`, `approve_device` with the request's id as `device_id`, or `connect_settings` with a `policy` of `use_device` or `use_account`). The confirmation lasts ten minutes, is for that action and device only, is used up by the first use, is kept in memory only and is cleared by sign-out and a restart. Signing in is not a confirmation. It answers `{ nonce }`; the action must send that nonce back in the `x-orbyn-confirm` header (a missing or wrong one is `403 reauth_required` and does not use the confirmation up), so only the window that typed the password can use it. `POST /api/account/confirm/cancel { nonce }` drops it |
| `DELETE /api/account/devices/:id`, `POST /api/account/sign-out-everywhere`, `POST /api/account/approvals/:id/approve`, `POST /api/account/connect/use-device`, `POST /api/account/connect/use-account` | Need a confirmation for exactly that action, else `403 reauth_required`; a route layer and the core's `Confirmed` token both enforce it, and `routes/account_tests.rs` walks the whole route table (a GET under `/api/account` must be listed in `READS`, a state-changing route in `OPEN` with a reason, anything else must refuse without the confirmation, and no route outside the prefix may name an account, sign-in, sign-out or device). Sign out everywhere answers `409 deletion_scheduled` while deletion is scheduled |
| `GET /api/account/compute` | Local signed-in read. `AccountCompute` contains node counts, queue counts and pause status, plus up to five recent job states and kinds. Responses are private and uncached. |
| `GET /api/account/devices`, `POST /api/account/sign-out`, `/sync/{now,pause,resume}` | `AccountDevice[]`; sign out of this computer (keeps unsynced changes unless `discard_unsynced`); wake, pause or resume the settings worker |
| `POST /api/account/sign-in/approval`, `POST /api/account/sign-in/digits`, `POST /api/account/sign-in/cancel` | This computer's own request to sign in while a trusted device decides. The first asks how it stands: `AccountApprovalView` (`waiting`, `enter_digits`, `approved`, `denied`, `locked`, `timed_out`, `tries_left` after a wrong entry); it never carries the digits. An allowed request does not sign in by itself. `digits` types the six digits shown on the trusted device (`{ digits }`, never logged or returned): right ones sign in, once; wrong ones answer `200` with `enter_digits` and `tries_left`; the third wrong one closes it (`locked`). Malformed digits are `422 invalid_digits` and cost no try; digits before a trusted device allowed it are `409 request_not_allowed`. Ten minutes, counted on this computer's clock, end it and tell the Engine; cancelling gives it up. The `account-approval` topic of `GET /api/stream` pushes the same view first and on each change |
| `GET /api/account/approvals`, `POST /api/account/approvals/:id/deny` | On a trusted device: the new devices waiting (`AccountApprovalRequest[]`, with `allowed` once a device was allowed and no digits). Refusing, or Cancel on the digits dialog after Allow, closes the request and needs no password (no body); letting one in does (`approve`, above, which answers `{ digits }` once, "418 207"). The `account-approvals` topic of `GET /api/stream` pushes the same list first and on each change |
| `POST /api/account/ended/seen` | Dismisses the "You were signed out" notice (`ended_notice` in the view). It is true only while the service ended the session (not the person, not by signing out everywhere) and it was not dismissed; in memory, reset by the next sign-in |
| `POST /api/account/connect`, `/connect/use-device`, `/connect/use-account`, `/connect/later`, `/connect/seen` | The first time a computer that has settings signs in to an account it has not joined, sync waits (`connect: needed`, status `not_connected`) until the person chooses how to join them: `connect` combines (where the account has a value it replaces this computer's, and settings only this computer has start to upload; no password, because the person keeps what is newest and nothing is deleted), `use-device` (this computer's win on every device) and `use-account` (the account's replace this computer's) each need a confirmation for that choice, single-use like the others. `later` leaves the computer local-only; `seen` closes the summary. A different account signing in on the same data folder starts from nothing: the first account's record and unsent changes are dropped. "Different" compares the email without case or edge spaces until the real client gives an account id; a row from before the owner was recorded is claimed by the next sign-in, not dropped |
| `GET /api/gate/history` | Standalone review gate history (`#3020`, `Local`) |
| `GET, POST /api/memory`, `GET, PATCH, DELETE /api/memory/:id`, `POST /api/memory/:id/{approve,restore}` | Persistent project/personal memory (`#2996`, migration 113; reads `Local`, mutations `Person`) |
| `GET /api/crew/oracle`, `/report`, `/tasks/:id`, `POST /api/crew/oracle/{settings,tasks/:id/run}` | Opt-in Crew Oracle settings & runs (`#3013`, migration 115; reads `Local`, writes `Person`) |
| `GET /api/crew/flow/tasks/:id/lanes[/:lane_id]`, `POST /api/crew/flow/tasks/:id/lanes[/cancel]`, `POST /api/crew/review/:task_id/remove-lane` | Crew reviewer lane reads (`Local`) and writes (`Person`, `#3000`, migration 114; see [crew.md](crew.md)) |
| `GET /api/crew/flow/messages`, `POST /api/crew/flow/messages/send` | Crew Swim Lanes messaging (`#3016`; `Local` read, `Person` write) |
| `POST /api/tools/inspect-artifact` | `Person` (desktop-only). Local, zero-retention artifact metadata inspection for Mach-O, ELF, PE, and ZIP packages; reads headers/metadata in memory on this device only and never executes, uploads, or persists file contents or full paths. |
| `POST /api/projects/:id/security-reviews/preview`, `GET, POST /api/projects/:id/security-reviews`, `GET, DELETE /api/projects/:id/security-reviews/:report_id`, `PATCH /api/projects/:id/security-reviews/:report_id/findings/:finding_id` | `Person` (migration 127, `private_security_reviews.sql`). Owner-only local private security reviews for trusted projects: exact redacted scope preview with explicit confirmation and idempotency key, isolated per-owner report storage, finding disposition updates, and hard deletion. |
| `GET /api/crew/projects/:id/continuity`, `POST /api/crew/projects/:id/continuity/policy`, `POST /api/crew/projects/:id/continuity/checkpoints/:checkpoint_id/{resume,abandon}`, `DELETE /api/crew/projects/:id/continuity/holds/:hold_id` | Crew Continuity & Explicit Authorized Fallback Policy (migration 128, `crew_continuity.sql`; read `Local`, writes `Person` + `local_only`, Preview). Preserves `NoSilentModelSwap` as the strict default: fallback occurs only when the person explicitly authorizes `authorized_fallback` targets AND replay safety is proven `before_accept` with `!turn_acted` AND capability parity holds, recording `crew.continuity.fallback_authorized` before dispatch. Any interruption with `turn_acted == true` or `replay_safety != before_accept` (`after_accept` or `unknown`) always pauses for owner reconciliation so external actions are never blindly repeated. Checkpoints save the real worker plan steps, run changed files and passing evidence; resume actually re-queues the interrupted channel-bot work (or queues a continuation prompt for another thread) instead of only flipping status. |
| `GET /api/crew/projects/:id/always-on`, `POST /api/crew/projects/:id/always-on/observations/:obs_id/dismiss` | Always-On Crew Observations & Single-Owner Runner Leases (migration 129, `sql/crew_always_on_and_grants.sql`; read `Local`, write `Person` + `local_only`, Preview). Reuses existing watch seams with zero competing scheduler: deduplicates observations per `(project_id, dedup_key)`, links affected active `crew_decisions` via zero-LLM `resolve_for_task`, marks offline/reader errors as `unknown_coverage` (never false recovery), never auto-starts an agent, and enforces single-owner renewable runner leases with stuck-deadline self-heal takeover. A dismissal suppresses its revision and delayed out-of-order observations older than last seen; only a newer revision with a newer timestamp reopens the observation. Step Watch polling holds the single-owner `step-watch` runner lease per project (acquire, renew per card, release; renewal is between cards rather than mid-card, so a card longer than the TTL can be taken over and the next renewal stops with a warning), skips a project when acquisition fails, and forwards the pinned commit's changed paths to observation routing even when no decision matches. Verified Step Watch failures publish once per watch and head in the generation-checked card transaction. Incomplete polls and superseded heads mark outstanding failures unknown. Only passing checks with complete recovery evidence on the same head resolve them. Decision links use the locally available pinned commit's changed paths (up to 64 paths and 64 KiB), never the working tree. Missing paths do not imply decision coverage. The Activity Always-On card lists observations and runner leases and dismisses observations. |
| `GET /api/crew/projects/:id/workspaces`, `POST /api/crew/projects/:id/workspaces/grants`, `DELETE /api/crew/projects/:id/workspaces/grants/:grant_id`, `POST, DELETE /api/crew/projects/:id/workspaces/:workspace_id/takeover`, `POST /api/crew/projects/:id/workspaces/:workspace_id/takeover/heartbeat`, `DELETE /api/crew/projects/:id/workspaces/:workspace_id` | Independent Crew Workspaces, Fail-Closed Expiring Role Grants & Browser Human Takeover (migration 129, `sql/crew_always_on_and_grants.sql`; read `Local`, writes `Person` + `local_only`, Preview). Assigns each non-reviewer workspace a browser-profile base directory under `crew-workspaces/<project>/<run>/<id>/browser-profile`; each Crew preview tab gets its own profile subdirectory (so tabs never share a browser lock) and teardown closes tabs and removes the workspace directory with a bounded Windows-safe retry that logs failures (retry windows are ~1s, so a still-open handle can leave residual files, logged for later cleanup; `Reviewer` stays strictly read-only); unsupported DB-path, port and memory-budget metadata fields are not exposed. Enforces fail-closed expiring role grants (unset = denied, `Reviewer` denied `write`/`deploy_preview`, `Delivery` requires explicit `deploy_preview`, credentials never persisted or exposed to model context, active grants revoked on teardown/cancellation); coordinates in-memory epoch-gated browser human takeover (opaque `lease_id` never in public snapshots, 65s dead-man's switch renewed by the heartbeat route, swept on state reads, pauses automation with `human_takeover_active`, SecretGuard blocks eval/screenshots while credentials are present in the DOM: every live owned preview tab is probed in the CDP isolated world after open/navigate/close and other guarded operations, probe errors fail closed, and the flag clears only when no owned tab has credentials or the credential/last tab closes. The Activity Workspace access card wires take/release/teardown, automatic lease heartbeats and role-grant creation). |
| `GET /api/crew/projects/:id/workflows`, `DELETE /api/crew/projects/:id/workflows/:workflow_id` | Crew Reusable Workflows (migration 140, `sql/crew_planning/crew_workflows.sql`; read `Local`, delete `Person` + `local_only`, Preview). Project-scoped plan templates saved from a goal plan through `crew_delegate(action="save_workflow")` and started through `crew_delegate(action="plan", workflow_id, objective?)`; same plan rules and secret scan, 20/project, unique names, `404` unknown/other-project, no silent HTTP save or run. |
| `GET /api/crew/projects/:id/briefing`, `POST /api/crew/projects/:id/routines`, `POST /api/crew/projects/:id/routines/:routine_id/{approve,link}`, `DELETE /api/crew/projects/:id/routines/:routine_id` | Crew Return Briefing & Connected Conditional Routines (migration 131, `sql/crew_routines_and_maintenance.sql`; read `Local`, writes `Person` + `local_only`, Preview). Return Briefing is a pure SQLite aggregation with **0 LLM calls** across decisions, continuity checkpoints, always-on observations, feature health, and paused routine receipts; `pausedRoutineReceipts` carries only actual `PausedForApproval` receipts. The original method remains the end-to-end fallback with its own gates and reads, sharing `read::aggregate`; the registered `crew.briefing.read.v1` query (`BriefingReader` + inline `load_snapshot` + pure `read::aggregate`) is selected by default (the compiled default names both pilot reads; `ORBYN_KERNEL_READS=legacy` restores the original) and falls back on internal, unavailable or cancelled/shutdown failures, never on a refusal. The Activity card renders `ProjectReturnBriefing` directly (the static frontend contribution map was retired) and wires approval and stop. Conditional routines reject cycles statically via DFS (`makes_loop`), cap runtime hops at `MAX_CHAIN_HOPS = 4`, deduplicate by `(routine_id, source_revision)` over a 7-day receipt window, honour UTC quiet hours (a skip writes no dedup receipt, so the revision runs after quiet hours end), pause (`paused_for_approval`) before any mutating or approval-required step, and execute deterministic bounded actions when dispatched or person-approved. |
| `GET /api/crew/projects/:id/maintenance`, `POST /api/crew/projects/:id/maintenance/features`, `POST /api/crew/projects/:id/maintenance/features/:feature_id/{watcher,repair}`, `POST /api/crew/projects/:id/maintenance/watcher`, `POST /api/crew/projects/:id/maintenance/design-frames` | Autonomous Engineering Maintenance & Continuous Verification (migrations 131 and 152, `sql/crew_routines_and_maintenance.sql`, `sql/crew_maintenance_repair_proposals.sql`; read `Local`, writes `Person` + `local_only`, Preview). Tracks feature health `Verified -> AtRisk -> Invalidated -> Restored`, selectively marking only affected watched features `AtRisk` from bound paths, design frames and decisions fed by live `sem_impact`, dependency and design-frame drift producers, never treating model confidence as proof (passing revalidation requires `evidence_uri`), capping repair proposals at `max_repair_attempts = 2` per revision with mandatory independent review, recording each allowed repair as an open durable proposal and Needs you `repair_proposal` Inbox item (closed on restored revalidation), batch-toggle watcher route, and preserving all health state and evidence when a watcher is disabled. The design-frames route reports changed frame ids and a revision, records per-frame `DesignDrift` observations, marks bound watched features `AtRisk`, and routes `DesignChange` routines; no automatic design-repository watcher is wired. |
| `GET, POST /api/crew/projects/:id/reality`, `GET /api/crew/projects/:id/reality/:run_id`, `POST /api/crew/projects/:id/reality/:run_id/{bind,import,cancel}` | Parallel Reality Testing (migrations 130 and 151, `sql/crew_reality.sql`, `sql/crew_reality_optional_gates.sql`; read `Local`, writes `Person` + `local_only`, Preview). Person routes bind a settled Counterexamples comparison to a proposed run and import its trusted measurements, optionally verifying person-configured independent gates; caller scores are refused and `/evaluate` is gone. Only the in-process `Core::import_reality_measurements` adapter may atomically compare a complete batch against frozen project, base, fixture, branch, tree, isolation, budget and independent gate receipts. The Counterexamples producer supplies trusted records (migration 133 binding, independent gate receipts and the Core-only MeasurementSource); no route can supply a score. Unmeasured optional offline/accessibility gates persist as absent and render `N/A`/`Unknown` rather than red `Fail`. `store::crew_reality::evaluate::compare_candidates` leaves ties and unranked trade-offs for a person. Cancellation preserves branches. |
| `GET /api/ide/status`, `POST /api/ide/{mode,open,handoff}` | `Local`. In-memory ADE ↔ IDE mode status, surface/dock switching, file-open coordination and code/diagnostic handoff (`#3335`, `host::ide`). |
| `GET /api/plugins`, `PUT /api/plugins/:id` | Unified Plugins Hub overview (`Local`) and per-plugin enable/disable & config write (`Person`). |
| `GET, PUT /api/computer/config`, `GET /api/computer/permissions`, `GET, PUT /api/computer/grants`, `DELETE /api/computer/grants/:app_id`, `GET /api/computer/history` | Computer Use `(Beta)` config, permission status, per-app consent grants, and action history (reads `Local`, writes/deletes `Person`). |
| `GET, PUT /api/voice/config`, `GET /api/voice/status`, `GET /api/voice/catalog`, `POST /api/voice/preview`, `GET /api/voice/stream`, `POST /api/voice/{start,stop}`, `POST /api/voice/tts/stop`, `GET /api/voice/live/status`, `POST /api/voice/live/{start,stop}` | Built-in Rust Streaming Voice config, status, curated voice catalog, one-click preview, SSE stream, capture, TTS stop, and full-duplex Live Talker controls (reads/stream `Local`, writes/preview/start/stop `Person`). |
| `POST /auth/session` | Exchange a remote access key for a cookie (`204`) |
| `POST /agui/threads/:id` | External AG-UI endpoint (`RunAgentInput` in, SSE out) |
| `POST /mcp/:thread_token` | Per-run MCP server |

Cross-repository compatibility runs recheck pinned revisions and executable metadata at admission and settlement. Lost access cancels active work. Only a running cell can accept a result, and both endpoints must pass to recommend an order. Stateful rollback requires separate evidence. See [multi-repository compatibility](multi-repo.md#cross-repository-compatibility-6090).

Feature-specific route families (Crew, execution profiles & library, devices, issues, multi-repo and cross-repo compatibility, command blocks) are detailed in their own design notes (`docs/crew.md`, [execution-profiles-and-library.md](execution-profiles-and-library.md), [devices.md](devices.md), [issues.md](issues.md), [multi-repo.md](multi-repo.md), [command-blocks.md](command-blocks.md)) and pinned completely in `crates/orbynd/tests/routes.json`.

The diagnostics process routes act only on this service's own tree. `/pause` and `/resume` take
`{ "started": <u64> }`, the start time the caller saw, and answer `204`; a missing or invalid body
is `422`, a stranger is `404 not_found`, a pid whose start time changed is `409` with "That isn’t
the same process any more.", and the service itself is refused. Pause lives in memory only, and
`ServiceProcess` carries both `started` and `paused_seconds`. `GET /api/diagnostics/trace` without
`since_minutes` reads `logs/server.trace.ndjson`, then its newest backups only while the read has
fewer than `limit` valid lines, skipping malformed lines like the summary reader and never creating
the data folder when the file is absent: the newest requests first, at most 100, with a missing,
zero or unusable limit defaulting to 100. `?since_minutes=` keeps the `TraceDiagnostics` summary.

## Typed turn result

A send (`POST /api/threads/{id}/runs`) may carry `result_schema`, a JSON Schema object (draft 2020-12, at most 16 KiB, nesting at
most 32, local `#/` references only, no `$dynamicRef`; otherwise `400 invalid_input`, "The result schema is not valid."), or
`purpose: "terminal_proposal"` where Orbyn supplies the schema; the two are exclusive, and a send without approvals takes neither.
The core adds one fixed instruction after the person's text asking the engine to end its final message with a fenced `json` block. When
the run completes it takes the last such block of the final assistant message (or the whole message if it is JSON), checks it against
the schema with no network loader (so nothing is ever fetched) and records one run event `orbyn.turn_result` (`CUSTOM`):
`{ok: true, value}` (value at most 256 KiB) or `{ok: false, reason}` with `reason` one of `no_json`, `not_valid_json`,
`schema_mismatch`, `too_large`. No retry or repair turn; a cancelled or failed run records none. The event is stored with the run like
any other and reads back from the thread history. Log lines carry the run id and sizes only. **Planned**: each engine's own structured
output; today every engine gets the instruction. Not verified on a real engine.

## Chat and Code workspaces

The desktop shell exposes Chat and Code. Chat owns conversation routes, drafts,
run activity and the session list. Inbox and Work replace that list while open.
Preferences returns to the workspace that opened it. Switching into Code removes
the conversation view and its controls from the document. Switching workspaces
does not end a run or a terminal.

The built-in Code editor is available independently of the optional IDE bridge.
Its file, Git and PTY operations use the selected project, repository, worktree
and checkout revision. An open document also carries its file revision for
conflict detection. Switching projects cannot retarget a pending write. Code
does not create or select a thread to provide a shell. Only an explicit handoff
can put a selection in a Chat draft. The wire values `ade` and `ide` remain for
compatibility with earlier desktop hosts.

### IDE bridge and workspace-context sync

ADE ↔ IDE mode (`#3335`, `orbyn-core` `host::ide`) coordinates surface switching (`ade` ↔ `ide`), dock visibility, file-open requests and code/diagnostic selection handoffs between the ADE workbench and the desktop IDE shell over `ShellEvent` (`ide_mode_changed`, `ide_open_file`, `ide_selection_handoff`). Availability is opted in at daemon start via `ORBYN_IDE_MODE=1` (with optional `ORBYN_IDE_HOST`, defaulting to `rscode-gpui`); without the desktop IDE shell, `GET /api/ide/status` reports `available: false` and `POST /api/ide/mode` / `POST /api/ide/open` refuse IDE activation while keeping ADE ready. All four `/api/ide/*` routes stay `Local` because they coordinate in-memory UI mode and bounded selection/path handoffs only, with no external side effects or credential writes; the desktop launch `person_key` (`x-orbyn-person`) remains strictly isolated to the trusted Orbyn desktop shell and is never passed to IDE extensions or third-party editor hosts.

### Opt-in GPUI desktop host (`desktop/src-gpui`)

`desktop/src-gpui` (`orbyn-gpui-host`) sits beside `desktop/src-tauri` as an independent excluded crate so Tauri builds remain unchanged. It stays out of the root Cargo workspace, `ci.yml` and `release.yml` until #3350 verifies Windows WebView2/ConPTY and signed macOS/Windows installer parity; until then its README defines the local verification and the decision is tracked by #3350. It owns the zero-reload `OrbynWebview` layout state machine (`HostLayoutState`, parking Chat at zero size in Code with one persistent `webview_id`), canonical Light/Dark/Dim themes generated from `web/src/styles/tokens.css`, a loopback-only `OrbyndIdeClient` (`Authorization: Bearer <token>`, never `x-orbyn-person`), and a strict WebView bridge: `OrbynOriginGuard` admits only exact loopback `http` origins (`127.0.0.1`, `localhost`, `[::1]`) matching `orbynd`'s port (blocking external and `vscode-webview://` origins), and `BridgeDispatcher` enforces a 2-command allowlist (`person_key` and `crew_presence` only).

## Unified Plugins Hub, Streaming Voice, and Computer Use (Beta)

### Unified Plugins Hub

Optional desktop and agent capabilities live under one Plugins Hub (`crates/orbyn-core/src/plugins/mod.rs`, `crates/orbyn-core/src/plugins/discovery.rs`), backed by two SQLite tables in `crates/orbyn-store/src/sql/core/plugins_and_computer_grants.sql` (`crates/orbyn-store/src/plugins/mod.rs`):

- `plugin_states`: durable enabled/disabled toggle and per-plugin JSON configuration.
- `computer_app_grants`: per-app consent grants (`app_id`, `bundle_or_aumid`, `display_name`, `icon_data_url`, `decision`, `updated_at`) with `AppConsentDecision` values `allow_once`, `always_allow`, and `deny`.

**Core vs Plugins ownership boundary:** Core (`crates/orbyn-core`) owns run lifecycle, policy, audit, provider drivers, worktrees, and settings persistence. Plugins own opt-in capabilities (such as Built-in Voice, Computer Use `(Beta)`, Snap Shot, and MCP-backed plugins) whose toggles and per-plugin configuration live in `plugin_states` rather than widening core run defaults.

### Built-in Rust Streaming Voice

Live calls end after five minutes without an accepted final user transcript. Muting, partial speech,
status reads and assistant activity do not renew that deadline. Playback already in progress gets
up to 15 more seconds. Core retires the matching call and sends one `Closed` event even when the
backend never replies. A late stop or status read cannot end or revive a replacement call.
For externally captured PCM, Core checks a supplied `session_id` against the active call before
forwarding audio. Older clients can omit the field.

The desktop sends the call ID with cloud audio. If input ends, fails or produces no samples for
five seconds, it releases the microphone, discards unfinished speech and stops only that call.
Quiet audio still contains samples. Even while muted, the desktop checks the local service every
ten seconds. An inactive or replaced session releases only its own capture. Two consecutive
failed checks also trigger a stop request for the original call ID.

On macOS, `orbynd` services the main run loop for Apple speech callbacks while a joined worker owns the Tokio runtime. Local Hybrid serializes speech submission and cancellation. It checks completion against the active utterance and bounds the wait by text length and speed, excluding intentional pauses. On uncertain completion it stops the queue without retrying the sentence. Captions continue independently. Local Hybrid emits `speaking` on observed playback and `listening` when speech completes. The client treats local assistant text as captions only.

Built-in streaming voice (`crates/orbyn-voice`, wired into core via `crates/orbyn-core/src/plugins/voice/mod.rs` and the desktop shell via `desktop/src-tauri/src/voice/mod.rs`) is strictly decoupled from Computer Use: enabling voice never enables screen or input automation, and disabling Computer Use never turns off voice.

- The local window stream carries the `voice` topic. Each subscription starts with `{kind: "status", event}`, then
  sends live `{kind: "transcript", event}` frames from the same source as `GET /api/voice/stream`. A reconnect takes
  a fresh status and does not replay transcript history. Remote subscriptions on both the topic and the standalone
  route return 403 (`local_only`) before a receiver opens. The client uses the standalone route when the service
  lacks the shared stream or rejects the topic as unsupported. A 401 or 403 never triggers that fallback.
- Live readiness requires a working stream binding. While the production bindings are unavailable, the desktop and service reject start before microphone capture; while status is not ready, the composer mic, voice tray, floating pill, and in-app hotkey handlers stay hidden or inert.
- Smart Dictation accepts a completed draft at the local Person route `POST /api/voice/refine` while Voice is enabled. Each request binds the displayed managed profile revision and allowed text model. Only loopback is allowed without per-request remote consent. One tool-free model call receives the transcript and optional spelling glossary, with no thread history, files or window context. Return the original on a three-second timeout, unavailable model, partial stream or rejected suggestion. The response is draft text only and never enters task admission.
- The service advertises enabled optional features in `GET /api/voice/status` under `capabilities`. Without `smart_dictation`, keep plain draft entry and hide correction controls. Native microphone readiness does not establish service support.
- Desktop dictation reports Listening only after the recognizer and microphone have started. During startup the composer shows “Starting microphone…” and accepts Cancel. A cancelled start cannot insert text or take over the next recording. While composer dictation owns capture, native shortcuts and delayed floating pill actions cannot start, mute or end that recording.
- Local-only `GET /api/voice/live/chief-model?thread_id=…` reads the same trusted Team chat selection as the voice runtime, including inherited managed profiles. Return only thread, profile and model IDs and verified tool capability. Recheck at turn time. A lookup does not start a call or authorize tools.
- **Harness model admission** checks the exact enabled ID when saving a scope override and again at run time. Empty legacy lists allow only the profile default. A known profile prefix binds the route. Otherwise a colon belongs to the full model ID, which must match an enabled inherited or bound model or the configured local fallback. Never retry just the suffix on another account.
- **Chief chat voice routing** (`chief_chat`) is opt-in. A Local Hybrid call pins the current Team Chief thread and routing policy for its lifetime. Before each conversational turn, resolve the managed Orbyn Harness selection from the chat picker, then the saved session, then the project’s effective selection. Check trust, eligibility, account revision and allowed models. An invalid explicit picker entry or session binding stops resolution. A model change applies to the next turn. Conversation history stays within one managed account and revision and clears on lost access. Unsupported engines, unavailable models and transport errors stop that turn without submitting speech as a thread run or consulting a FastTalker override. For a tool-verified account, a finalized, explicit action request (“Investigate the login failure” or “Ask Chief to …”) and one empty-argument delegate decision can send the spoken task to this Chief only. A durable Team queue receipt binds the server call and turn to the original instruction. Idle queues drain immediately. The local live stream reports a `chief_handoff` receipt. Provider event payloads, partial speech and model-generated arguments cannot dispatch work. Playback interruption never cancels a Chief run.
- Voice Agent checks the saved routing mode and Local Hybrid provider before launch. The service rejects an `expected_routing_mode` mismatch before capture. Older callers can omit the field. A Solo chat keeps its draft and can switch to dictation or choose a Team chat from the current trusted project. The chooser reads saved thread modes in batches of at most 64. Missing modes never authorize a call. Core checks the selected Chief again at start.
- Navigation stops the bound session and clears its captions. Resume starts a fresh call only after explicit confirmation. A same-chat picker write mutes input without interrupting playback or clearing context. Its successful save updates the model label and restores prior mute state. Failed changes keep capture stopped. A reloaded client stops an unidentified Local Hybrid call because status alone cannot prove its original routing policy. Changing routing ends the call. Interrupting audio does not cancel accepted work.
- **Live call revocation.** Disabling Streaming Voice or changing its routing mode or live provider ends the active call and revokes pending connections, even if settings are restored before a handshake finishes. Changing unrelated preferences leaves the call in place. Ending a call never cancels an accepted Chief run or removes a queued instruction.
- **Live transcript retries.** Desktop binds partial and final transcripts to the current call. Each final carries a new request ID, reused for transport retries. Chief calls require the session ID and require a request ID on finals. Legacy callers can omit both. The service claims each final once before delivery. An identical replay returns `accepted: false`, conflicting content is refused, and a fresh ID with identical speech is a new turn. Keep only in-memory digests until hangup. At 4,096 finals require a new session instead of evicting replay protection.
- **Live Chief task controls.** A final status question, correction or explicit task cancellation applies only to the latest confirmed handoff in the same active call, Chief thread and account. Resolve its queue receipt to one run and keep that run ID fixed. “Actually, I meant…” can steer only immediately after that handoff. After another turn or interruption, clarify and require an explicit task correction. “Cancel the build” requires a recognized build instruction, an empty queue in this Chief chat and no later user instruction. The store checks these conditions when it records the stop. A concurrent user steer either disqualifies the target or is refused before delivery. Reject controls when the original admitted instruction differs from the spoken request, even if the queue ID survived an edit. Never steer another turn, silently queue a correction, grant an approval or stop work on a playback interruption. A closed call or changed account clears this pointer. The live session follows the latest bound receipt through queue promotion, approval and completion. On reconnect it replays only that receipt. Ending the call stops observation and leaves work running.
- **Global shortcut, capture modes, TTS & active window context:** Desktop registers `voice.hotkey` as an OS global shortcut (`desktop/src-tauri/src/voice/hotkey.rs`) supporting `dictation`, `push_to_talk` (press/release), and `continuous` hands-free modes, with an in-app keyboard fallback while focused. Native desktop `Final` transcripts auto-deliver even when the main window is unfocused, deduplicated per `(sessionId, utteranceSeq)`. Voice status advertises `tts_replies` when the playback engine reports support, independently of microphone readiness. A discovered neural pack loads on first use, so this flag does not verify audio output. Settings requires this capability to enable spoken replies and always allows opting out. Playback prefers an installed local neural voice and falls back to in-process macOS `AVSpeechSynthesizer` playback (`crates/orbyn-voice/src/tts.rs`, `crates/orbyn-voice/src/tts_macos.m`) with immediate barge-in interruption via `POST /api/voice/tts/stop`. Opt-in `include_active_window_default` queries the frontmost macOS app/window (`desktop/src-tauri/src/voice/active_window.rs`) and formats context through `VoiceTranscriptRouter` while hard-excluding password managers, Keychain Access, Passwords, and OS auth dialogs. The pill sets window sharing for the next session. Its choice survives refreshes until the saved default changes or voice is disabled or reset. Native speech playback and automatic window capture are currently available only on macOS.
- **Pipeline & current runtime status:** `cpal` 16 kHz mono capture (with macOS `AVAudioEngine` `VoiceProcessingIO` hardware AEC via `crates/orbyn-voice/src/audio_aec_macos.m`), `cpal` 24 kHz mono PCM ring-buffer output sink with instant barge-in flush (`crates/orbyn-voice/src/playback.rs`), live 32 ms mic frame capture wired into `LiveTalkerController`, calibrated `AdaptiveSpeechVad` (`adaptive_spectral`: energy + ZCR + speech-band ratio + 8-band Goertzel spectral flatness with `400–900 ms` turn-end silence; optional `silero_vad.onnx` weights verified on disk), exact macOS `AVSpeechSynthesizerDelegate` completion callbacks and `0.75x–1.5x` speech speed (`tts_rate`) + `locale` (`auto` or BCP-47) propagation, curated voice catalog (`GET /api/voice/catalog`) and one-click preview (`POST /api/voice/preview`), the single-shot and continuous voice session state machine (`crates/orbyn-voice/src/session.rs`), SHA-256 model manifest verification, dynamic `sherpa-onnx` C-API streaming (`crates/orbyn-voice/src/asr/sherpa_ffi.rs`), and the in-process macOS `SFSpeechRecognizer` Objective-C bridge (`crates/orbyn-voice/src/asr/macos_speech_bridge.m`) are built and tested, with automatic fallback (`Configured -> DownloadedLocal -> AppleOnDevice -> NeedsSetup`). Local macOS dev builds can use `scripts/macos/make-dev-signing-cert.sh` with `scripts/sign-adhoc-macos.sh` to preserve macOS TCC grants across rebuilds.
- **Floating non-activating `live-pill` window (`desktop/src-tauri/src/live_pill/`, `web/src/features/live-pill/`, `web/src/features/voice/ui/LivePillCoordinator.tsx`):**
  - Always-on-top floating window (`WebviewUrl::App("index.html#/live-pill")`) with `Ready`, `Voice`, and `Approval` modes that stays visible across spaces without stealing focus from target applications: configured as a non-activating `NSPanel` with an anti-self-click `NSEvent` monitor on macOS (`macos.rs`) and a `WS_EX_NOACTIVATE` topmost tool window on Windows (`windows.rs`).
  - The always-mounted `LivePillCoordinator` in `"main"` owns all voice capture and Computer Use approval mutations, pushing typed patches over `live-pill://sync` (`live_pill_sync`) and handling typed user actions from `"live-pill"` over `live-pill://action` (`live_pill_action`) with zero split-brain.
- **Model resolution & integrity:** `ModelDirResolver` (`crates/orbyn-voice/src/models.rs`) resolves weights in strict precedence order: explicit `VoiceConfig.model_dir`, `ORBYN_VOICE_MODEL_DIR`, `<app_resources_dir>/models/voice`, and `~/.orbyn/models/voice`. The Tauri desktop shell (`desktop/src-tauri/src/voice/mod.rs`) supplies `app.path().resource_dir()`, so packaged apps resolve `Contents/Resources/models/voice/` (macOS) and `<app>/models/voice/` (Windows); `orbynd`'s `VoiceService` (`crates/orbyn-core/src/plugins/voice/mod.rs`) resolves `data_dir/models/voice` or `ORBYN_VOICE_MODEL_DIR`. Every file is verified against its pinned SHA-256 digest in `scripts/voice/voice-models-manifest.json`; `scripts/voice/prepare-voice-models.sh` downloads and verifies packs without ever committing `.onnx` weights to Git.
- **Defaults & honest availability:** Streaming Voice is off by default. Backend `is_available()` reports false until `start_stream()` can actually open a stream, even when model files or the OS speech framework are present; while no ASR backend is usable, status reports unavailable and saved shortcuts must use a supported modifier and key combination.

### Computer Use (Beta)

Native Computer Use (`crates/orbyn-computer`, governed by `crates/orbyn-core/src/governance/computer/mod.rs`, `backend.rs`, `policy.rs`, `risk/mod.rs`, `native.rs`, `instant.rs`, and `resolver.rs`) is **off by default** and labelled `(Beta)`.

- On macOS, Orbyn Engineering ships a signed helper and launches its verified copy at `/Applications/Orbyn Computer Use.app`. The per-user install receipt and lock stay in Application Support. The launcher refuses to replace an unrecognized copy. An explicit development override can change the destination.
- When pointer pause is enabled, a physical click, drag or scroll pauses new input. Ordinary movement keeps its distance threshold. Primary clicks and movement targeting the owning Orbyn window stay available for approvals. The native helper requires an active safety monitor before sending input and discards queued actions from earlier sessions.
- **Tool exposure & execution gating (`crates/orbyn-core/src/tools/mcp/computer.rs`, `crates/orbyn-core/src/governance/computer/policy.rs`):**
  - Tool exposure (`computer_tool_specs`) gates on global `ComputerUseConfig` (`enabled` and `mode`: read and click-through overlay tools in `GuideOnly`, full desktop control tools in `Controlled`).
  - `GuideOnly` lets the agent read and annotate without clicking. `computer_annotate`, `overlay.draw` (`computer_draw`), `computer_clear_overlay`, and `computer_stop` send `computer_overlay_dispatch` to the attached desktop shell and report success only after its `computer_overlay_answer` acknowledgement; mode changes send `computer_overlay_set_mode` so the shell's overlay follows the service mode, and turning Computer Use off clears active annotations and stops any active display capture stream. Without a desktop shell these actions fail. The saved `pointer_pause` setting controls pointer takeover in the native safety monitor. The desktop bridge applies updates directly only when the helper does not own safety.
  - Execution gating (`check_computer_gate_phase`) enforces global `enabled`/`mode` plus the `GuideOnly` allowlist, protected-target hard-block and window/app mismatch checks, and `Controlled`-mode `computer_app_grants` (returning `app_consent: Some("ask")` in `PreApproval` for unconsented apps so `ComputerConsentCard` / `live-pill` can prompt, and `PolicyDenied` in `PostApproval` if still unconsented).
  - macOS OS permissions (`Accessibility`, `Screen Recording`, `Microphone`) are probed and opened via the Tauri `permissions_guide` (`desktop/src-tauri/src/computer_safety/permissions_guide.rs`) rather than gated inside `orbyn-core`.
- **3-tier semantic risk policy (`Safe` / `Risky` / `Forbidden`, `crates/orbyn-core/src/governance/computer/risk/mod.rs`, `risk/hint.rs`):**
  - **`Forbidden` (hard-blocked always):** Protected apps (password managers, Keychain, Passwords, `SecurityAgent`, `LocalAuthentication`, `CredentialUIBroker.exe`), `AXSecureTextField` / secure AX roles, and password/credential/OTP targets — including AX elements resolved via `element_id` or semantic `target` prior to approval — are denied immediately and audited as `protected_target_blocked`.
  - **`Risky` (always prompts, even under `AlwaysAllow`):** App lifecycle (`desktop.launch`, `desktop.close-app`), text entry and clipboard access (`desktop.type`, `desktop.paste`, `desktop.set-value`, `desktop.clipboard-*`, `desktop.ax-action` `set_value`, `desktop.key` `type_text`), destructive/submit/unrecognized keyboard chords (`cmd+q`, `alt+f4`, `cmd+backspace`, `cmd+delete`, `cmd+enter`, `ctrl+enter`, `enter`/`return`, `space`), pointer clicks or `ax-action` (`press`, `confirm`) whose semantic target or resolved AX element title/label matches risky verbs/phrases (`send`, `delete`, `remove`, `trash`, `erase`, `destroy`, `buy`, `purchase`, `pay`, `checkout`, `place order`, `confirm payment`, `transfer`, `wire`, `publish`, `merge`, `deploy`, `submit`, `post`, `sign out`, `log out`, `uninstall`, `format`, `reset`, `revoke`, `approve`, `grant`) via whole-word case-insensitive token matching (splitting camelCase boundaries), and `ax-action` (`press`/`confirm`) targeting an uncached/unknown `(snapshot_id, element_id)` (fail-closed). `ActionAsk.detail` carries `risk_tier` and `risk_reason` so approval consumers know why execution paused.
  - **`Safe` (auto-acts under `AlwaysAllow` without double-prompting):** Read-only inspection/overlay actions, focus/scroll/hover/move, safe navigation/view shortcuts (`Tab`, `PageUp`/`PageDown`, arrows, `Escape`, `F5`, `Cmd+F`/`R`/`T`/`[`/`]`/`=`/`-`/`Z`/`Tab`, `Ctrl+Tab`/`Ctrl+Shift+Tab`/`Ctrl+Z`), and non-destructive clicks on elements whose labels do not match risky verbs (whole-word matching keeps harmless labels like `"Sender list"` and `"Deployment docs"` in `Safe`). Explicit user `Deny`/`Ask` policy rules, `protects_account_files`, and `ActionReview` are always honored even for `Safe` actions.
- **1 ms instant local commands (`crates/orbyn-core/src/governance/computer/instant.rs`):**
  - Deterministic zero-LLM grammar (`match_instant_command`, `ComputerGateway::try_execute_instant`) handles unambiguous single-step commands (`scroll up/down`, 15 s repeat-scroll memory `again`/`a little more`/`another page`, tab/navigation/zoom/find/undo shortcuts, `click`/`double click`/`right click`, `open <app>`, `press <chord>`, `type <text>`). Ambiguous or multi-step prompts return `None` and fall through to the LLM. Every matched action routes through `ComputerGateway::act`, preserving the full 4-layer policy, consent, risk classification, redaction, and audit pipeline.
- **Cheapest-first semantic `@"target"` resolver (`crates/orbyn-core/src/governance/computer/resolver.rs`):**
  - `computer_find`, `computer_pointer`, and `computer_ax_action` resolve natural UI descriptions (`@"Search button"`, `"second result"`, `"Settings tab"`) against the native AX/UIA tree first (~5 ms, zero model cost, skipping disabled/secure/offscreen elements and scoring role/label/fuzzy similarity plus visual ordinals). When the AX tree yields no confident match (`>= 0.55`), `computer_find` and `computer_pointer` fall back to a pluggable async `VisionGrounder` (`NoopVisionGrounder` by default), while `computer_ax_action` uses AX-only (`NoopVisionGrounder`).
- **Desktop safety & human-takeover controls:**
  - Pause disables Computer Use in the service before the bar confirms takeover; the disabling write waits for any action that already passed its final gate to finish, so no input dispatches after pause confirms. Resume restores the prior mode. Stop takes priority over pending changes.
  - Windows waits boundedly for the asynchronous foreground switch and checks the foreground window handle before typing or pasting. Windows and macOS refuse paste when the clipboard cannot be restored safely: Windows snapshots and restores `CF_TEXT`, `CF_OEMTEXT`, `CF_UNICODETEXT` and `CF_LOCALE` byte-for-byte and refuses every other format; macOS accepts plain-text aliases only. Callers can pass `restore_clipboard=false` to overwrite, and the `computer_desktop` schema documents the default and refusal.
  - Click-through `DesktopDrawingOverlay` (`desktop/src-tauri/src/computer_overlay/mod.rs`) highlights active automation boundaries without stealing focus or pointer input.
  - `ComputerSafety` (`desktop/src-tauri/src/computer_safety/mod.rs`) and `PhysicalInputMonitorState` (`desktop/src-tauri/src/computer_safety/state.rs`) detect physical mouse or keyboard input from the person and immediately pause/abort automation for human takeover.
  - `HeldInputRelease` (`desktop/src-tauri/src/computer_safety/held_keys.rs`) guarantees any synthesized modifier keys or mouse buttons are released on pause, cancel, or crash recovery.
- **Password redaction & hard-block (`crates/orbyn-core/src/governance/computer/redact.rs`):** Password managers and sensitive credential fields are hard-blocked from capture and input injection, and captured accessibility text is redacted before reaching any model context.

Messages uses model-specific thinking modes from the Models API. Only exact
Claude 4.6 Sonnet and 4.6–4.8 Opus IDs on the official HTTPS origin receive
fallback adaptive controls. Discovered limits narrow those choices. Adaptive
requests use output_config.effort without a manual token budget. The default
omits both fields. Legacy gateways keep explicitly configured budget levels.
