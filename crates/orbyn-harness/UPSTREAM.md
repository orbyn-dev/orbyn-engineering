# Upstream references

This register lives inside `crates/orbyn-harness/` so upstream harness comparisons stay local to
this crate without touching shared engineering skills or their watcher.

| Reference | Repository | License | Reviewed commit | Next comparison |
| --- | --- | --- | --- | --- |
| **Pi runtime** (`packages/coding-agent`) | `https://github.com/earendil-works/pi` | `MIT` | `48ea5afad39f2386efe8381078c36debc27df697` | Paired benchmark baseline in #4327 / #4329 |
| **PI Desktop** | `https://github.com/vastsa/PI-Desktop` | `LGPL-3.0` | `e764d10231ac6fd7f5a61a554332ee36482a9bd5` | Reconnect snapshots and scoped approval expiry in #4309 / #4310 |
| **DeepSeek Harness** | `https://github.com/deepseek-ai/deepseek-harness` | `MIT` | `9e7a0955611d0ce6ad198b8b750cbb90ee1d120b` | Durable intent/crash recovery in #4309 and paired benchmark baseline in #4327 / #4329 |
| **OpenCode** | `https://github.com/anomalyco/opencode` | `MIT` | `43d38a13cd1b03b82fd4e6dfe2e01b0debcd4ef3` | Bounded iteration and call pairing in #4307 / #4308 |

## Review instructions

1. Review relevant upstream changes before updating a reviewed commit SHA in this table.
2. Never copy upstream code into `orbyn-harness` or any other Orbyn crate, and never execute
   upstream code during review.
3. Selectively adapt proven ideas behind Orbyn's own crate boundaries, event contracts, and
   governance rules.
4. Rerun affected tests (`cargo test -p orbyn-harness` and `cargo test -p orbyn-core harness`) and
   matched benchmarks before advancing a reviewed commit pin or claiming a performance/reliability win.
5. Keep shared engineering skills and their watcher untouched; all harness upstream tracking stays
   inside `crates/orbyn-harness/`.

## Running the read-only monitor manually

The monitor never mutates this file or advances pins automatically.

- **Offline deterministic dry-run** (zero network calls):
  ```bash
  python3 crates/orbyn-harness/scripts/fetch_upstream_snapshot.py --offline-fixture --dry-run
  ```
- **Live read-only dry-run** (queries GitHub REST API read-only; uses `GITHUB_TOKEN` or `GH_TOKEN`
  if set):
  ```bash
  python3 crates/orbyn-harness/scripts/fetch_upstream_snapshot.py --dry-run
  ```
- **Recording a review decision:** inspect the generated compare links and any license drift
  warnings, document accepted or rejected ideas in the tracking issue or PR, rerun the affected
  tests above, and then manually update the `Reviewed commit` (and `License` if reviewed) in the
  table above.
