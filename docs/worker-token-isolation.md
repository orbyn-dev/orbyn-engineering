# Keeping person-only routes out of a worker's reach

Design note for [#441](https://github.com/orbyn-dev/orbyn-engineering/issues/441). It decides how
the service stops an engine process that runs as the person from calling routes only the person should call.

## The problem

The ordinary service credential covers `/api`, `/agui` and `/ws`: the per-launch service token (`crates/orbynd/src/http/access/mod.rs`,
`require_auth`). `orbynd` writes it to `<data>/service.json` (`main.rs`, `SERVICE_FILE`) so the `orbyn` CLI can find it
(`bin/orbyn.rs`, `Service::find`), and sends it to the desktop shell on the ready line. The file is mode 0600 on Unix
(`util::write_private_atomic`); on Windows no ACL is set, so it keeps the data folder's. Any process of the same OS user
can read it.

The Planner progress GET accepts only a separate loopback bearer. Creating or revoking it
requires a Person call. The protected data folder holds a digest and creation time in
`planner-token.json` and the URL alone in `planner-link.json`. Neither supplies the bearer.

An engine child is such a process. With the token it can call every protected route as the person, including
`POST /api/approvals/{id}/decide` (approve its own request), `/api/threads/{id}/console`, `/api/updates/app/apply` and
the explorer's file actions. Two flags stood in for a fix (as written before step 3; see "Step 3: what is built"):

- Explorer file actions (#601) answered only under the Preview flag. Step 3 removed that gate and the core check; the
  person key guards the route now.
- Crew routes and tools are Preview-only (`docs/crew.md`, slice 4f). The flag stays for readiness, not for worker-proofing.
## What exists today

- **macOS and Linux Crew workers** start confined (`host::confine`: `sandbox-exec` on macOS `#527`, Landlock via `orbyn-confine`/`orbynd` or `bwrap` on Linux `#2971`) with the data folder denied. So a confined
  worker cannot read `service.json`. Only Windows and unsupported platforms stay refused (hard rule 7). This covers Crew workers only.
- **Every other engine run** (a person's own threads, the lead, a terminal engine) is unconfined on every platform, and
  `crew_confine_workers` can turn the profile off. These can read `service.json`.
- Env: `host::child_env` already strips account names, including `ORBYN_SERVICE_TOKEN`. The token is not in any child's env
  or argv today. The leak is the file.
- Precedent for a credential no file holds: approve-once needs a nonce that only the desktop shell can obtain over the
  stdio channel (`host::presence`, `403 desktop_required` without `--parent-stdin`).

## Options

**(a) Move the token out of a worker's path.**
- A 0600 file outside the data folder gains nothing. An unconfined worker reads any file of its user, and a confined
  macOS worker is protected today only because the file is inside the denied data folder. Moving it out removes that.
- The OS keychain helps on macOS only: an item whose access list trusts only the `orbynd` and `orbyn` signatures makes
  another program prompt. That needs a stable Developer ID identity; CI ad-hoc signs today, so the list would change
  every build ([account threat model, control 1](account-threat-model.md)). Main has only the development key store.
- On Windows, Credential Manager and DPAPI open to any process of the same user. No gain.

**(b) Per-worker scoped token** (task-scoped, small route allowlist, no person routes, revoked at the end).
- Alone it protects nothing: the worker already holds, or can read, the full token, and it needs no HTTP API (it uses the
  per-thread `/mcp/{thread_token}` endpoint). A scoped token only matters once the full one is unreachable.
- It would become useful if a worker must run `orbyn status` or similar. No such need exists now.

**(c) Both.** Closes the gap on signed macOS builds only. Nothing on Windows, where a same-user process can read the
keychain entry, the file or the shell's memory alike.

## Recommendation

Neither (a) nor (b) works on Windows, and the token's problem is what it opens, not where it lives. So take the part of
(b) that holds on every platform and drop the per-worker token:

1. **Two classes of route.** `Local` is today's behavior, opened by the service token (what the CLI and browser mode need).
   `Person` routes also need a **person key**.
2. **The person key never touches disk, env, argv or a URL.** `orbynd` makes it at start and prints it only on the ready
   line the shell reads from the pipe it spawned (the same line that carries the token). The shell hands it to the
   bundled product page through an allowed Tauri command, as `crew_presence` is, and the page sends it in `x-orbyn-person`.
   `Access` keeps only its SHA-256. Without `--parent-stdin`, or for a remote session, a `Person` route answers
   `403 desktop_required`.
3. **A worker that reads `service.json` gets `Local` only.** A route that needs the key refuses it, so reading the file
   is no longer the way to act as the person.
4. **Per-worker tokens are deferred** until a worker needs the HTTP API, then added as a third class with a route allowlist
   and a run-end revoke. **(a) keychain storage** is later hardening for the `Local` token, after Developer ID signing.

Which routes are `Person`: explorer file actions, `approvals/{id}/decide`, questions answer/dismiss, `threads/{id}/console`
and terminal opens, `updates/*/apply`, account sign-in and key routes, Crew's person-only writes (already `local_only`).
The final list is an open question below.

## Rollout

1. Class table and key plumbing, with every protected route classified; an unclassified route fails a route-table test.
   No behavior change: all routes stay `Local`.
2. Shell and page send the key; `Person` is enforced for explorer file actions and approvals only. **Done (#631).**
3. Enforce the rest of the `Person` table, add the field-level checks, remove the explorer Preview gate and the core
   `crew_preview` check on file actions, and reword the #441 sentences on Crew's flag. **Done (this change).**
4. Per-worker tokens, only when a worker needs the HTTP API (item 4 above), and the sandbox work in "Still open after step 3".
   The `person_route.refused` audit row ("The audit row for a refused call") gains a worker caller class when per-worker tokens land.

## Tests

- **Worker-env process.** Start the real service with `--parent-stdin` (as `tests/presence_stdio.rs` does). Spawn the fake
  engine through the real spawn path. Its script reads `<data>/service.json` and calls every `Person` route with the
  token: all `403 person_required`; `Local` routes still answer. Runs on macOS and Windows; the Unix mode check stays Unix-only.
- **The key is nowhere a file reader looks.** After start, search the data folder, the child's env and argv, and the
  service's own argv for the key: none.
- **Class table.** A test walks the router and fails for a route with no class; another fails if a handler listed `Person`
  is reachable without the key. A mutation (check removed) must fail both.

## Platform notes

- **macOS.** Sandbox and keychain stay as above. The key is in the shell's memory, which another same-user process cannot
  normally read it in a hardened-runtime build without a debug entitlement; a development or ad-hoc build gives no such guarantee.
- **Windows.** No sandbox exists for a worker, so Windows workers stay refused. Same-user `OpenProcess` can read the
  shell's memory, so the key is a barrier against file readers and env readers, not against a determined local debugger.
  A Low-integrity or AppContainer worker is the real answer and needs its own spike.
- **Both.** Ordinary release builds omit devtools. Debug builds and technical-tester builds with the explicit Cargo `devtools` feature retain it
  ([setup](setup.md#developer-tools-for-technical-testers)). A hostile script already running in the product origin can still call `person_key`; disabling
  the inspector does not remove the page's IPC authority or protect against script injection.

## What still stays open

A process of the same user can read the shell's memory (Windows always; macOS in unsigned builds), use devtools in debug/tester builds, drive
the native dialog, or write into the shell's pipe. Anything the person can type in a terminal, a worker can type too, so
`Local` routes remain open to an unconfined worker, including the CLI's. This design removes the person-only routes from
that set; it does not make the data folder unreadable. Browser mode (`orbyn start`) has no key, so it loses `Person`
actions, as it already does for approve-once.

## Flags that can go

- Explorer file actions: the Preview gate and the core check. Gone in step 3.
- The #441 wording on Crew's Preview flag. Gone in step 3. The flag itself stays while Crew is unfinished, as a readiness
  flag, not a worker-proof one.

## Open questions for the owner

1. Accept that browser mode and the CLI cannot use `Person` routes (desktop only)?
2. Is `approvals/{id}/decide` a `Person` route? It is the largest hole today, and the change stops a page-less client
   from approving. It also stops `orbyn` from approving.
3. Split #441: this note closes "worker acts as the person"; the sandbox for Windows workers and the store read stay open.
4. Should the key travel by a Tauri command (proposed) or the webview's initialization script?

## Step 2: what is built

The owner accepted questions 1, 2 and 4 above (browser mode and the CLI cannot use `Person` routes, approvals included, and the
key travels by a Tauri command). This is what step 2 does.

- **The key.** `orbynd serve --parent-stdin` draws a 32-byte random key at start and adds it to the ready line as
  `person_key`. Without `--parent-stdin` there is no key and the line has no such field. `Access` keeps only the key's SHA-256.
  The channel is the pipe the shell spawned, the same stdout the token and `access_key` already use. The line is printed before any
  engine is spawned, and only the parent holds the pipe. Nothing writes the key to
  `service.json`, the environment, argv, a URL or a log (`tests/person_key.rs` searches for it in the data folder, the
  service's argv and env from the process table, the engine's own argv and env, and the service log).
- **The shell.** `core_process.rs` keeps the key in the `CoreProcess` it already owns. The `person_key` Tauri command returns it
  to the bundled page only: the same caller check as `crew_presence` (main window, bundled origin), listed in `build.rs` and
  `capabilities/main.json`. It is a command, not an initialization script, so the startup page and a preview window cannot read it.
- **The page.** `web/src/api/personKey.ts` asks the shell once, keeps the key in memory and sends `x-orbyn-person` on the routes in
  `PERSON_ROUTES` only. The header is in the native CORS allow-list (`NATIVE_HEADERS`) and is checked by the route, not by being
  allowed. In a dev or test build with no shell it sends a fixed fake key (`__ORBYN_PREVIEWS__` is false in production, so it is
  not shipped).
- **The service.** `routes/classes.rs` holds `ENFORCED`, a list of `(method, path)` that must also be in `PERSON`. The
  `require_person` layer sits inside `require_auth` (no credential is still `401`) and checks the matched route pattern: an
  enforced route without a valid key is `403 person_required`; a service with no shell is `403 desktop_required`. The compare is
  constant time (digest to digest, `secrets_match`). Enforcing another route is one line in `ENFORCED`, one in `PERSON_ROUTES`
  on the web side, and a test fails for an entry that is not a `Person` row.
- **Enforced now:** `POST /api/projects/{id}/worktrees/{worktree}/file-actions`, `POST /api/approvals/{id}/decide`, and
  `POST /agui/threads/{id}` when its `resume[]` is non-empty. A resume answers an interrupt, which approves or denies a pending
  request exactly as `decide` does, so it needs the key (`routes/stream.rs`, a field-level check). A plain run on that route stays
  `Local`. No other route answers an approval: `gate.decide` has two callers in `orbynd`, these two. `queue` and `steer` do not
  touch approvals. The other
  `Person` routes stay classified only until their step. The explorer Preview gate stays until step 3.
- **Development override.** `ORBYN_DEV_DISABLE_PERSON_KEY=1` lets `Person` routes through with no key, so web tests, the
  browser e2e and local development work. It is off by default, read only under `cfg(debug_assertions)`, and not compiled into a
  release build: the code that reads it is compiled out, so a release service ignores the variable entirely. Every Rust integration test and the real-service e2e set it,
  except `tests/person_key.rs`, which sets it to `0`.

### What browser mode and the CLI lose

Browser mode (`orbyn start`, a tab on the service address, a remote session) has no shell, so no key: an enforced route answers
`403 desktop_required`. Today that means no file actions in the explorer and no approving or denying from the browser. The `orbyn`
CLI reads `service.json` and has the token only, so it cannot call an enforced route either, and `orbyn` cannot approve. Both
still read, run threads and use every `Local` route. Each later group moved to `ENFORCED` adds its routes to this list.

### Still open after step 2 (closed by step 3)

Step 2 closed the routes above only; the list it left, `POST /api/policy/rules`, `PATCH /api/threads/{id}`,
`POST /api/threads/{id}/runs` (`permission_mode`), project trust, workflow approve, questions answer and dismiss, Crew's
approve-once, deny and dismiss, and the console, terminals, scripts, file writes, pull merges, reviews and viewed marks, updates,
workspace and account routes, is closed by step 3.

## Step 3: what is built

- **Every `Person` route needs the key.** `ENFORCED` in `routes/classes.rs` now lists all of the `Person` table (including Planner issue and revoke, plus 3 `FIELD_LEVEL` routes below):
  Account, Crew's person writes, engines, updates, workspace, shell actions, scheduled tasks, preferences, policy rules,
  redaction settings, questions, project trust and publish, workflow approve, pull merges, reviews and viewed marks, the explorer, the
  console, terminals, scripts, file writes, computer use and the routes that move a checkout (`POST /api/projects/{id}/git/init`,
  `POST /api/threads/{id}/branches` and `/branches/switch`, `POST /api/threads/{id}/vcs/refs` and `/vcs/refs/switch`; ruling F3:
  a service-token agent cannot move the checkout under the person; `GET .../branches` stays `Local`). A test (`routes/tests.rs`) fails for a `Person` route that is
  not enforced, and for an `ENFORCED` line that is not a `Person` row. The web side is the same list in
  `PERSON_ROUTES` (`web/src/api/personKey.ts`); its test fails if the list differs from the service's person rows.
- **Field-level.** `FIELD_LEVEL` lists the three routes that stay `Local` as a whole and check the key for part of the body:
  `POST /api/projects/{id}/pulls/{number}/checkout` when `worktree` is false (ruling F3: that runs `git switch` in the
  project's own checkout; the check comes before the fetch, so a refused call changes nothing; `worktree: true` adds a
  worktree and stays `Local`; the web sends the key on this route for both modes),
  `POST /api/threads/{id}/runs` when `permission_mode` is looser than the thread's current mode (`Supervised`, `AutoEdits`,
  `Auto`, `FullAccess`, loosest last; keeping or lowering it needs no key), and `POST /agui/threads/{id}` when `resume[]`
  is non-empty. `PATCH /api/threads/{id}` is `Person` as a whole, so any patch needs the key.
- **Sockets.** `GET /ws/terminal/{thread}` and `/ws/terminal/{thread}/{terminal}` are enforced. A browser cannot set a header
  on `new WebSocket`, and the key must not be in the URL (the URL already carries `?token=` for the service token). The page
  offers the key as a subprotocol: `new WebSocket(url, ["orbyn.v1", "orbyn.person.<key>"])`. The service reads the offer on an
  upgrade request only (`person_candidate`, `http/access.rs`), checks it as it checks the header, and the upgrade selects
  `orbyn.v1` and never the key. A header is still read first, so a non-browser client may use `x-orbyn-person`.
- **The explorer gate is gone.** `routes/explorer.rs` has no `preview_gate` and `Core::explorer_file_action` no
  `crew_preview` check. The route needs the key, as the table says. `docs/architecture.md` ("Person only, and gated") says so.
- **Crew's flag.** Crew's routes still answer 404 with the flag off, because Crew is unfinished. `docs/crew.md` and
  `routes/crew.rs` no longer say the flag is a worker-proofing measure.
- **Tests.** The fake engine's probe now calls every `Person` route from `tests/routes.json` with the service token alone
  (`ORBYN_FAKE_PROBE_ROUTES`): every answer is `403 person_required`. The same calls from the test with the key are never
  refused for want of it, and a socket opens with the subprotocol and is refused without it
  (`tests/person_key.rs`). Web unit tests check the list, the header and the subprotocol; the mock and the browser e2e send
  the fixed fake key or run with the development override.

### The audit row for a refused call

An enforced `Person` route that answers `person_required` or `desktop_required` writes one `person_route.refused` audit row
(decision `deny`, source `access`), so the owner can see a worker trying one. The row has the target `METHOD pattern` (the
matched route, never the URL), the caller class as actor and the code; the time is the row's own. It holds no body, header,
token, id or query. A repeat of the same route and class inside a minute writes no row (the log is append-only, so there is
no count). The map behind that holds at most 1024 pairs; a full map drops new pairs until a minute passes. A failed write is
logged and the call is still refused. Caller classes: `service_token` (token, no browser origin) and `browser` (a session
cookie or an `Origin` header). A worker that read `service.json` is `service_token`: there is no per-worker class until
per-worker tokens exist. A refusal made inside a handler for part of the request (`FIELD_LEVEL`: the run's `permission_mode`, the
AG-UI `resume[]`, the pull checkout's `worktree: false`) is audited the same way, through the same helper
(`Access::person_check_field`), with the field's name added to the target, as `POST /api/threads/{id}/runs [permission_mode]`.
The name is a fixed label; the row never holds the field's value. The window is shared per route, field and caller class.

### What browser mode and the CLI lose now

Everything `Person`, which is now every write that grants authority: no sign-in, preferences, policy rules, approvals,
trust, terminals, console, scripts, file writes, updates, forge writes (comments, labels, reviewers, edits, close, reopen, revert, delete branch, stack actions) or Crew writes from a browser tab or a remote session, and a run
cannot raise its permission mode there. The `orbyn` CLI loses `orbyn theme set` and `orbyn theme clear` (`PUT /api/preferences`)
and `orbyn update` (`POST /api/updates/app/apply`); each answers `403 desktop_required` or `person_required`. Reads,
thread runs, queueing and every other `Local` route work as before.

### Still open after step 3

The `Person` routes are closed to a token-only worker. This is what #441 still holds, as its own checklist:

- [ ] **Windows workers.** No sandbox exists, so Windows workers stay refused. A Low-integrity or AppContainer worker needs a
  spike of its own.
- [ ] **The store read.** A worker that can read the data folder can read the store and the answer-key table
  (`crew/classes/pin.rs`). The macOS sandbox denies the folder, so this is Windows and any unconfined engine.
- [ ] **`.git` closure on macOS.** The confinement does not close the repository's `.git` (`crew/classes/mod.rs`).
- [ ] **`Local` routes stay open to a token holder.** Among them `POST /api/threads/{id}/git/action` (push), which is `Local`
  on purpose, runs without a raised mode, and the CLI's. Per-worker tokens (item 4) are the answer when a worker needs the API.
- [x] **Agent tool `orbyn_thread_configure`** refuses a looser `permission_mode` than the thread has (done in step 3); lowering or keeping it works.
- [ ] **`POST /api/diagnostics/processes/{pid}/stop`** is `Local`. It can stop any process in the service's own tree, so a
  token holder can cause a denial of service; it cannot act as the person, so it is not an impersonation route.
- [ ] **Thread-level pull request bookkeeping** (`POST /api/threads/{id}/pulls`, `.../refresh`, `.../watch`, `DELETE
  .../pulls/{number}`, and a pull's `work` and `guide`, and `checkout` with `worktree: true`) stays `Local`: none
  of it writes to the forge. Be exact about what it does do: `checkout` runs local `git fetch` and `worktree add` (with
  `worktree: false` it also runs `switch`, which is why that mode needs the key, see "Field-level"), and `work` and `guide`
  create a worktree or start an engine thread at the default permission mode. That grants nothing beyond what the open
  `Local` runs route already does. A pull's `POST /api/projects/{id}/pulls/{number}/viewed` is not in that list: it runs the
  person's own GitHub `markFileAsViewed`/`unmarkFileAsViewed` mutation through the person's `gh` login, so it is `Person`
  like every other forge write.
- [ ] **A same-user process that reads the shell's memory or drives its devtools** still gets the key (platform notes above).
- [ ] **Remote sessions** have no key, so they are read and `Local` only. A remote approve flow needs its own design.
