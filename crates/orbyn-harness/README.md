# `orbyn-harness`

First-party model loop behind `orbyn-core`'s `EngineDriver` boundary.

## Purpose and ownership

`orbyn-harness` executes bounded model turns and emits a frozen stream of `HarnessEvent` values.
Orbyn (`orbyn-core` and its sibling domain crates) retains sole authority over tools, process
execution, storage, approvals, credentials, confinement, and Crew orchestration.

## Dependency direction

Dependencies are strictly acyclic:

- `orbyn-core -> orbyn-harness`
- `orbyn-harness` never depends on `orbyn-core`, `orbyn-host`, `orbyn-store`, `orbyn-contracts`,
  `reqwest`, `rusqlite`, or any network, filesystem, or UI crate.

## Frozen event schema

- `TurnLimits`: finite `max_steps`, `max_output_bytes`, `max_events`, and
  `stream_channel_capacity` (all validated to be greater than zero before a turn starts).
- `TurnInput`: `run_id`, `thread_id`, `user_prompt`, `context`, optional `model`, and `limits`
  (keeps `user_prompt` and `context` separate; carries no URLs, env, out-of-scope paths, or
  credentials).
- `HarnessEvent`:
  - `TextStart { message_id }`
  - `TextDelta { message_id, delta }`
  - `TextEnd { message_id }`
  - `Leftover(Box<HarnessEvent>)`
  - `Finished(TurnOutcome)`
- `TurnOutcome`: `Completed | Cancelled | Failed(String)`.

## Feature gate and runtime opt-in

The scripted test driver in `orbyn-core` is doubly gated:

- **Compile-time feature gate**: `orbyn-core` feature `harness-test-driver` (enabled by
  `test-support`, off by default in production builds).
- **Runtime opt-in**: `ORBYN_HARNESS_SCRIPTED_TEST=1` (off by default).

### Fallback when disabled

When either the compile-time feature or the runtime opt-in is off:

- No harness driver is registered in `EngineManager`.
- Default engines and existing engine registrations remain untouched.
- Requesting `orbyn-harness-scripted` fails with the standard unknown-engine error.

## Upstream references

See [UPSTREAM.md](UPSTREAM.md) for the pinned upstream reference register and review instructions.
