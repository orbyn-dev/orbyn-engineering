# Adding a first-party capability through the Orbyn Kernel

This is the maintainer guide for the compiled Kernel pilot (`crates/orbyn-core/src/plugins/kernel/`). It
shows how an Orbyn engineer adds a first-party read capability without changing the Kernel's generic
dispatch, lifecycle or validation code. The two compiled consumers are the working examples:

- **Thread session plan** — one plugin, one query, one narrow reader
  (`crates/orbyn-core/src/conversation/plan_kernel.rs`).
- **Crew Return Briefing** — one plugin, one query, multi-read snapshot loader + pure aggregation
  (`crates/orbyn-core/src/crew/briefing/kernel.rs`, `read.rs`).

The Kernel is a logical boundary inside one compiled Rust process. It is not a second runtime, a dynamic
loader, a marketplace, or a general event bus. First-party plugins are compiled into `orbynd`; the host
keeps authentication, authorization, project trust, persistence and effects. Registration is never
execution permission.

## 1. Choose the extension boundary

| Need | Boundary | Why |
| --- | --- | --- |
| A read that several surfaces or a future replacement may share, and that already has a `Core` method | **Kernel read query** (new plugin) | Stable query key, host-issued narrow reader, lazy activation, failure isolation, fallback and a selector |
| A stateful read-only helper genuinely shared by two or more query plugins | **Kernel service** provided/consumed through `ServiceKey` | Typed dependency injection; no shipped pilot capability needs a service yet |
| A mutation, approval, execution, external effect, stream or scheduled job | **Existing route + `Core` method** — not the Kernel | The pilot covers pure reads only; effects, approvals and credentials stay in the host |
| A one-off helper used by one caller with no parity or replacement requirement | Ordinary function/module | Do not add a plugin for its own sake |

Keep a capability out of the Kernel when it needs arbitrary database access, writes, process execution, credentials
or cross-feature state. A plugin receives only what its declaration lets the host issue.

## 2. The shape of a query plugin

1. **Contract (`ReadQuery`)** — a stable key, a scope, minimal input, an output type and a host-issued reader.
2. **Handler (`QueryHandler`)** — receives `Call { reader, cancel, input }` (where `reader: Q::Reader<'_>: ScopedReader<'_>`) and returns `Result<Output>`.
3. **Host-issued reader** — a small struct constructed by the host from the scope id that exposes only the
   store reads the feature needs for that one project/thread. It borrows `&'a Store` privately (both
   `PlanReader<'a>` and `BriefingReader<'a>` do), exposes no write method, no generic query method and no
   `Core`; narrowness is a per-reader review convention, not a sandbox.
4. **Descriptor (`KernelPluginDescriptor`)** — `id`, `version`, `host_api`, `scope`, `provides`, `requires` (at most 16);
   identifiers are lowercase letters/digits/`.`/`-`/`_`, at most 96 chars.
5. **Registration** — the capability's module exposes `register_kernel(builder)` and the composition root
   (`crates/orbyn-core/src/app/kernel.rs::build`) calls it once.
6. **Selector** — a stable key in `CoreConfig::kernel_reads` / `ORBYN_KERNEL_READS`; the `Core` method checks
   `kernel_read_selected(KEY)` and keeps the original method as the fallback.

### Minimal example: the thread session plan

`crates/orbyn-core/src/conversation/plan_kernel.rs` is the template for a single-plugin read:

- `PlanQuery` implements `ReadQuery`: `KEY = "thread.plan.read.v1"`, `SCOPE = ScopeKind::Thread`, `Input = ()`,
  `Output`, `Reader = PlanReader`.
- `PlanReader<'a> { store, scope }` borrows `&Store` and a validated `RequestScope<'a>` via `ScopedReader`.
- `PlanHandler` checks `call.cancel.is_cancelled()`, then performs one store read. It returns `CoreError`; the registry classifies a refusal versus
  an internal failure (see §8).
- `register_kernel(builder)` registers the query and returns `Result<(), String>`.
- `Core::session_plan` in `crates/orbyn-core/src/operations/store_facade/workspace.rs` keeps
  `session_plan_original`; it selects the registered query only when the key is selected. Malformed scope ids
  stay on the original path so the original error contract is unchanged; `Refused` errors surface unchanged;
  only `Unavailable`, `Failed` or `Cancelled` fall back.

Use this shape when the read needs no shared service and one SQLite snapshot is enough.

### Multi-read query example: Return Briefing

`crates/orbyn-core/src/crew/briefing/kernel.rs` registers one plugin:

- `orbyn.crew.return-briefing` — a project-scoped **query** (`crew.briefing.read.v1`, `requires: &[]`). Its
  handler calls `load_snapshot` directly with the host-issued `BriefingReader`, timestamp and cancellation
  token; tests inject a failing loader through the `#[cfg(test)]` `register_kernel_with_loader` seam.

The pure aggregation lives in `read::aggregate`, which takes no clock, database or environment; the same
snapshot yields the same wire value. The host checks Crew Preview and project trust **before** building the
scope and reader, so a refusal never reaches a plugin. The query handler validates reader/scope agreement and
runs `load_snapshot` with the host timestamp and shutdown token; it returns `CoreError` (for example
`CoreError::Internal` when `load_snapshot` sees cancellation between reads). The registry maps `Internal` to
`Failed` and a shutdown cancellation to `Cancelled`; `crew_return_briefing_original` remains the independent
fallback.

Together, `app::kernel::build` registers 2 plugins (`orbyn.crew.return-briefing` and
`orbyn.thread.session-plan`), both with `requires: &[]`.

## 3. Declaring dependencies and injecting services

Only register a service when two or more query plugins genuinely share a stateful dependency. A single read
with no shared dependency should be one query plugin (`requires: &[]`), like both shipped pilot queries.
Note: `KernelPluginKind::Service`, `ServiceKey`, `register_service`, and `ServiceAccess::required` are
currently `#[cfg(test)]`-gated pending the `#3619` owner decision (zero production callers today; preserved
to exercise `#4084`/`#4086` DAG and depth-cap hardening tests). When a shared service is promoted to
production, declare the dependency with `requires` and resolve it with `ServiceAccess`:

```rust
// Provider: constructs the shared service; host-issued per-call readers still arrive in `Call`.
let shared = ServiceKey::<MySharedService>::new("feature.shared.v1");
builder.register_service::<MySharedService>(
    SHARED_SERVICE_PLUGIN, // id, version, host_api, scope, provides, requires: &[]
    &shared,
    |_deps| Ok(MySharedService::new()),
)?;

// Query: resolves only its declared service; the handler receives `Call { reader, cancel, input }`.
builder.register_query::<MyQuery>(MY_QUERY_PLUGIN, move |deps| {
    let shared = deps.required(&shared)?;
    Ok(Box::new(MyHandler { shared }) as Box<dyn QueryHandler<MyQuery>>)
})?;
```

The provider factory builds the service lazily on first activation of a requiring query; it does not load
per-request data (no reader exists yet). On activation of the query plugin the registry resolves the declared
service once, and each request passes its host-issued reader in `Call`.

Rules enforced by the builder at startup:

- A descriptor may require at most 16 capabilities; requirements must be registered service capabilities,
  cannot cross scopes, cannot reference the plugin itself and cannot form a cycle (the error names the path).
- A dependency chain is at most 64 plugins deep, counting the dependent down to its base; a deeper
  chain is refused at build, which bounds recursive activation, disposal and availability walks.
- Plugin ids and capability keys are unique; versions and ids are shape-checked; the host API is fixed.
- Requirements are resolved when the requiring plugin activates; `ServiceAccess::required` resolves only the
  capabilities its descriptor declares, in the same scope and as a service. A factory receives the access only
  for its own activation and cannot reach services it did not declare.
- The factory runs lazily on first activation, never during `build()`; a factory that fails leaves that
  plugin `Failed`, its dependents `Blocked` (callers get `Unavailable` and fall back), and independent
  capabilities working.
- A `build()` error, registration error or registration/build panic at startup is logged by
  `app::kernel::build_with` and yields the empty registry; every selected read falls back to its original
  implementation. Never make registration failure a startup crash. (Panic containment is unwind-only; the
  shipped release uses `panic = "abort"`.)

Keep the dependency graph narrow and shallow. The depth cap bounds recursive activation, disposal and
availability walks; availability checks still walk dependencies without memoisation, so run the synthetic
scale harness before adding hundreds of capabilities.

## 4. Host gates, permissions and reader design

- **Authority stays in the host.** Run authentication, person/project authorization and feature gates before
  creating a `RequestScope` or reader. The plugin must not decide whether a project is trusted; it receives data
  for the id the host validated. If the original read re-checks authority, keep that check before the selector
  and re-check it in the fallback method.
- **Do not add or remove a gate accidentally.** The briefing has Crew Preview + trust gates; the session-plan
  read has no trust gate, matching the original. A migration preserves the original gate set exactly and adds a
  test for each refusal.
- **Refusals never fall back.** A `CoreError` denial or domain error is returned unchanged (`Refused`) and is
  never retried through the original method; only internal, unavailable or cancelled-by-shutdown failures use
  the fallback. Preserve this ordering when shutdown and a refusal race.
- **Readers expose the minimum.** Construct the reader with a validated `RequestScope<'_>` (`ScopedReader<'_>`),
  filter by `scope.id()` in every query, and do not expose generic query/write methods.
- **Cancellation:** check `call.cancel.is_cancelled()` before slow reads and between steps where the original
  would observe cancellation, returning a `CoreError` (e.g. `Internal("…cancelled…")`). The registry maps a
  call whose token was cancelled by shutdown to `Cancelled`; a handler cannot construct `Cancelled` itself and
  must not turn cancellation into a refusal. Reads that never check the token may still be discarded after
  shutdown, but they keep running; check it.
- **No side effects:** no writes, model calls, network, filesystem, process execution, credentials or duplicate
  execution. If the capability needs any of these, it does not belong in the Kernel.

## 5. Lifecycle and cleanup

- Activation is lazy and single-flight per plugin; concurrent first calls share one factory run. The same
  factory is never run twice for one activation. `Registry::retry` and `RegistryBuilder::disable` exist as
  library/test controls; the pilot has no product surface for them (issue #3619), so a failed plugin serves the
  original path until the process restarts or an explicit test/operator action retries it.
- A factory or handler panic is contained (`catch_unwind`) and reported as a bounded activation failure or
  `Failed` outcome **only when the binary unwinds** (dev/test builds). The shipped release profile sets
  `panic = "abort"` (`Cargo.toml`), so a release panic in a factory, handler or `Drop` terminates the
  process: keep all three panic-free. A `Drop` panic is never caught; locks and waiters drop before `Drop`.
  A test pins that a panicking `Drop` is not caught in unwinding builds and leaves the registry stopped
  and idempotent.
- `Registry::shutdown` is a `draining -> stopped` barrier: it wakes `Starting` waiters, drains in-flight
  calls, disposes ready plugins in reverse dependency order outside locks and blocks concurrent callers
  until disposal finishes (`Drop` repeats safely; re-entrant calls inside `invoke` mark closing without
  deadlock). `invoke_with` supports per-request `CancelToken` and `CallOptions` deadlines (`TimedOut`).
- Keep observations small and redacted: plugin id/version, query key, scope kind (project or thread — no id),
  duration, outcome, bounded error class/cause. They are not exposed through HTTP or CLI in the pilot. Never log
  payloads, prompts, credentials or file contents; the ring is bounded (64 entries per Core).
- Do not spawn long-lived tasks, subscriptions or polling from a plugin; the pilot has none. If a future
  capability needs one, it needs an explicit owner and cleanup design first.

## 6. Frontend views

Render feature components directly at their call sites (the static frontend view map was retired and kernel
descriptors declare no client view id). Do not add dynamic imports, user-controlled view ids, arbitrary JS,
design changes or new subscriptions when migrating a backend read to the Kernel. A Kernel read migration must
not change DOM, copy, layout, focus, keyboard, reduced-motion or loading behavior. For a visual change, stop and
follow `docs/match-kit.md` / `orbyn-designs` first.

## 7. Enabling, disabling and rolling back

- The compiled default lives in `crates/orbyn-core/src/app/config.rs` (`kernel_reads`). Only the two pilot
  reads are compiled and registered; the 17 default-off experimental read queries and the bool-only
  integration adapter registry were retired, and the plugin catalog no longer projects kernel ids or
  client views. Add a new key only when
  its parity/lifecycle/performance evidence is complete; prefer naming exact keys over `*` so future plugins
  are not enabled implicitly.
- `ORBYN_KERNEL_READS` at service start is a trusted local recovery control, not a user setting:
  `legacy`/`0`/`false`/`off`/blank clears the selection; `registered`/`1`/`true`/`on`/`*` selects every registered
  read; a comma list selects exact keys; mixing a keyword with keys is refused at startup; unset keeps the
  compiled default. Parsing is pure and unit-tested in `crates/orbynd/src/config_env.rs`.
- `ORBYN_KERNEL_CONTEXT` (`contributors`/`1`/`true`/`on` or `legacy`/`0`/`false`/`off`) overrides only
  turn-context assembly; with `ORBYN_KERNEL_READS=*` and legacy context the wildcard stays selected.
  `ORBYN_KERNEL_DRIVERS` and `ORBYN_KERNEL_PROVIDERS` use the same grammar and are parsed in the same
  module into `CoreConfig::engines`; `orbynd` is the only process reading these `ORBYN_KERNEL_*` variables.
- Per-capability rollback: remove the key from the selector (default or env), disable the plugin at registration
  or revert the PR. Keep the original host method in place for at
  least two supported releases and until a rehearsed rollback and clean parity run exist; retirement is a
  separate, owner-reviewed change.
- Rollback is a read-path switch: no schema migration, database restore, restart of workers or data repair.
  After a rollback, verify the original route, a refusal case and one project/thread before closing the incident.

## 8. Errors and observations

| Outcome | Meaning | Host behavior |
| --- | --- | --- |
| `Ok(value)` | Handler returned the read | Return the value; record an `Ok` observation |
| `Refused(CoreError)` | Authorization or domain refusal | Return the refusal; **never** call the original |
| `Unavailable` | No provider, plugin disabled, blocked dependency, or Kernel shut down | Fall back to the original |
| `Failed` | Activation/factory failed, handler returned a fallback-eligible `CoreError`, or (unwind builds) panicked | Fall back to the original |
| `Cancelled` | Shutdown or per-request cancellation observed | Fall back to the original (which may re-check authority) |
| `TimedOut` | Per-call deadline expired before completion | Fall back to the original (refusals still win) |

- `CoreError` classes `Internal`, `Store`, `Io`, `Json`, `Unreadable` and `StoredDataDamaged` map to `Failed`
  (fallback-eligible). Every other `CoreError` maps to `Refused` and never falls back; it surfaces unchanged.
- A call whose token was cancelled by shutdown becomes `Cancelled` (even if the handler returned an internal
  error), unless it returned a refusal first; refusals always win.
- A handler panic becomes `Failed` only in unwinding builds; in the shipped release (`panic = "abort"`) it
  terminates the process.

Return `CoreError` from handlers; never construct `KernelError` directly. Use internal errors for failures the
original could recover from; never convert a refusal into an internal failure (that would bypass it through
fallback).

## 9. Tests to add

Use the existing suites as templates:

- **Frozen expectation** when changing an existing feature: a test that passes on the unmodified implementation
  and pins wire values from documented rules and seeded fixtures, not from the implementation.
- **Parity** (`crew/briefing/tests/read_model.rs`, `kernel.rs`): same fixture and controlled timestamp through
  original and registered paths; compare the full object; refusal cases assert no fallback and no duplicate read.
- **Selection/fallback** (`kernel.rs`, `plan_kernel/tests.rs`): default, explicit legacy, wildcard, unrelated key,
  malformed scope id, moved-thread tombstone, thread switching, history, restart recovery.
- **Gates** (`frozen.rs`, `routes/crew_briefing/tests.rs`, `session_plan.rs`): preview off, untrusted, missing
  project/thread, trust/person-key revocation; each on default and explicit legacy paths where practical.
- **Failure/lifecycle** (`plugins/kernel/tests/*`, `kernel.rs`, `plan_kernel/tests.rs`): missing/cyclic/duplicate
  registration, factory failure + retry, disabled provider/query, reader/scope mismatch, cancellation during
  disposal, shutdown while activation is blocked, independent failure of the other read.
- **Route contract** (`crates/orbynd/tests/threads/session_plan.rs`, `routes/crew_briefing/tests.rs`): unchanged
  status/body/headers with `ORBYN_KERNEL_READS=legacy`, `=registered` and unset. Route tests are parity-only;
  selection/observations are proven by Core tests and `config_env` parsing.
- **Frontend**: existing feature tests pass with unchanged DOM and loading behavior.
- **Performance/scale:** run the release matrix (`crates/orbyn-core/examples/kernel_perf.rs`), the UI matrix
  (`web/perf/kernel-perf.spec.ts`), and the synthetic scale test (`ORBYN_KERNEL_SCALE=1 cargo test -p
  orbyn-core --lib plugins::kernel::tests::scale -- --nocapture --test-threads=1`). Compare identical release
  builds/data with selection as the only variable; at least 30 cold and 100 warm samples; balanced order; p50/p95;
  memory; no eager initialization; check request counts and model calls stay unchanged. The E2E matrix is a
  maintainer harness outside `web/e2e`, so default CI does not collect it.

## 10. Performance and review checklist

Before enabling a capability by default:

- [ ] Typed contract, architecture test, and documentation updates (`docs/architecture.md`, feature README).
- [ ] Host gates preserved and covered on both selector states; refusals never fall back.
- [ ] Reader exposes only the needed read and filters by the validated scope id.
- [ ] Lazy activation proven (no factory runs at build or for unrelated reads); repeated calls do not re-activate.
- [ ] Failure isolation/recovery and cancellation/disposal covered; startup registration failure degrades to original.
- [ ] Parity on identical fixtures, controlled timestamps, and moved/missing thread cases; no new query, model
      call, subscription or write (verify request counts).
- [ ] Frontend renders with unchanged DOM/visual behavior.
- [ ] Release performance within the 5% p95 / memory-noise budget on the agreed journeys, with noise controls;
      regressions investigated, not hand-waved.
- [ ] Selector/rollback rehearsal: compiled default, explicit legacy, previous-build rollback; no data restore.
      Remember: keywords are recognized only as the whole value; mixing a keyword with keys is refused at startup.
- [ ] Repository checks: `cargo fmt --all --check`, focused `cargo test`/`cargo clippy`, structure audit, rust arch,
      hygiene, `web` check/tests, `pr_scope.py`; independent reviewer before opening/marking ready.
- [ ] Old host path retained; retirement issue filed if cleanup is deferred.

## 11. Current limits (pilot)

- The shipped release profile uses `panic = "abort"`: panic containment is unwind/dev-test-only. A release
  plugin panic in a factory, handler or `Drop` aborts the process; locks and waiters drop before `Drop`.
- Compiled first-party code only; no dynamic third-party loading, second process, marketplace or downloadable
  library. Trusted compiled plugins share the process address space and privileges: they are not a sandbox
  against malicious first-party code. The boundary is about authority, narrow data access and lifecycle, not
  memory isolation. A reader is narrow by convention and code review; shipped readers borrow `&'a Store`
  privately.
- `invoke_with` supports cooperative per-request cancellation and deadlines, and `shutdown` drains in-flight
  calls before disposal; handlers must still check `call.cancel.is_cancelled()` between slow steps.
- The control plane (`retry`, `disable`, availability, observations) and safe-mode recovery have no product
  surface in the pilot; see issue #3619.
- A query handler cannot call another query directly; reuse shared work through a declared service.
- Registration is validated at startup and failures degrade to the original path; observations are bounded and
  redacted, and not yet exposed through a product diagnostic surface.
- Dependency chains are capped at 64 plugins at build (bounding recursive activation, disposal and
  diagnostics); `availability_of` walks dependencies without memoization, bounded by the 64-depth cap rather
  than linear on diamond DAGs, so check the scalability evidence before very wide or diamond-heavy graphs.
- No new route, schema, user setting, generated contract or design frame is introduced by a Kernel migration.

## 12. Architecture Decisions & Migration Sequence (#3581 / #3619)

| Decision | Status & Rule |
| --- | --- |
| **1. Service DI surface** | `KernelPluginKind::Service`, `ServiceKey`, `register_service`, and `ServiceAccess::required` remain `#[cfg(test)]`-gated until two production query plugins share a stateful read-only helper (tracked in `#3619`); `#4084`/`#4086` DAG and depth-cap tests stay active. |
| **2. Release `panic = "abort"`** | Keep release `panic = "abort"` (`Cargo.toml`). `catch_unwind` isolation applies only to unwinding dev/test builds; factories, handlers, and `Drop` must remain panic-free. |
| **3. Golden oracle & parity** | New Kernel reads ship with frozen-expectation and parity tests comparing full wire payloads (original vs. registered) on identical fixtures and controlled timestamps; refusals never fall back. |
| **4. Legacy rollback window** | Retain `crew_return_briefing_original`, `session_plan_original`, and `ORBYN_KERNEL_READS=legacy` for at least 2 supported releases / 28 days and until a 4-step rollback rehearsal (`legacy` -> default -> single-key -> `legacy` -> default on one SQLite DB) and clean parity run pass. |
| **5. Write-authority prerequisites** | The Kernel remains read-only; mutations, approvals, credentials, and external effects stay in host `Core` methods unless a separate ADR specifies explicit authorization, audit, and idempotency contracts. |

### Subsystem Boundary Status (7 areas)

1. **Pilot reads (`crew.briefing.read.v1`, `thread.plan.read.v1`)** — compiled default on; legacy fallback and 4-step rollback rehearsal retained (`crates/orbynd/tests/threads/session_plan.rs`).
2. **Retired experimental reads (`#3808`)** — 17 default-off read queries and 15 dead `*_original` thin wrappers removed; host `Core` methods serve directly.
3. **Turn-context assembly (`ORBYN_KERNEL_CONTEXT`)** — isolated behind local selector; `*` read wildcard preserves explicit legacy context override.
4. **Engine drivers (`ORBYN_KERNEL_DRIVERS`)** — local family selector hardened to reject mixed keywords and keys at startup (`crates/orbynd/src/config_env.rs`).
5. **Engine providers (`ORBYN_KERNEL_PROVIDERS`)** — local family selector hardened with identical mixed-selector rejection.
6. **Frontend views** — static view map retired; feature components render directly at call sites with zero Kernel view ids.
7. **Control plane (`retry`, `disable`, observations)** — library/test-only in the pilot; product surface deferred to `#3619`.
