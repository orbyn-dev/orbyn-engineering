# Opengrep vs CodeQL side-by-side run — #849 gap 4

One run, one machine, read-only, recorded for issue
[#849](https://github.com/orbyn-dev/orbyn-engineering/issues/849) gap 4
("a side-by-side run over a stretch chosen in advance, recording what each
scanner reports and the other misses").

## Setup

- **Repo state:** `main` at `1dba9b717` (merge of #2296), 2026-12-02.
- **Opengrep:** official pinned release `v2.0.0`
  (`526deafe6f0519c272bbee316fea8df26dd85dfa`), asset `opengrep_osx_arm64`,
  downloaded to the ignored `orbyn-references/opengrep-bin/` and run locally —
  the same engine the source build produces, at the same pinned commit. The
  binary is not committed (LGPL-2.1 stays out of the repo); only this evidence is.
- **Opengrep rules:** the repo's own `.opengrep/rules` (9 Rust + 7 web). Rule
  tests pass: `rust.yaml` 9/9, `web.yaml` 7/7.
- **CodeQL side:** read from the GitHub code-scanning API
  (`/code-scanning/alerts?state=open`). No live CodeQL run was triggered —
  default setup is `not-configured` and the last analysis on `main` was
  2026-11-20 (see the issue comment of 2026-12-02).
- **Stretch chosen in advance:** `crates`, `desktop`, `web/src`, excluding
  tests and generated files (the same scope as the 2026-11-21 record).

Raw Opengrep output: `side-by-side-2026-12-02.json` (next to this file).

## What Opengrep reported

1,887 git-tracked files scanned; 886 excluded; **240 findings in 70 files**;
**11 files partially analyzed (parse or internal error).**

| Rule | Findings |
| --- | --- |
| `orbyn-rust-unsafe-block` | 174 |
| `orbyn-rust-sql-format` | 35 |
| `orbyn-rust-command-nonliteral` | 21 |
| `orbyn-js-replace-string-literal-first-only` | 6 |
| `orbyn-rust-shell-spawn` | 3 |
| `orbyn-rust-sql-built-query-reaches-execute` | 1 |

No finding from the other three Rust taint rules
(`orbyn-rust-request-path-to-fs`, `orbyn-rust-secret-field-in-log`) or any web
rule beyond the one `replace` rule. All findings are leads, not confirmed
vulnerabilities.

### Files Opengrep could not parse (gap 1, and it grew)

The issue named six. This run shows **eleven** — the six plus five more:

```
crates/orbyn-code-sandbox/src/quickjs.rs          (new)
crates/orbyn-core/src/crew/cancel.rs
crates/orbyn-core/src/governance/computer/cdp.rs  (new)
crates/orbyn-core/src/governance/computer/mod.rs
crates/orbyn-core/src/host/process.rs
crates/orbyn-core/src/host/process/unix_tree.rs
crates/orbynd/src/bin/orbyn_fake_engine/acp.rs
desktop/src-tauri/src/snapshot/ax.rs              (new)
desktop/src-tauri/src/snapshot/macos.rs           (new)
desktop/src-tauri/src/system.rs
web/src/api/client.ts                             (new)
```

Several are process, sandbox, governance and snapshot code — exactly the
security-relevant files a clean scan says nothing about. The parser gap is
wider than the issue recorded, which strengthens gap 1's "keep CodeQL's Rust
analysis for these files, or rewrite the constructs" choice.

## What CodeQL reported (and Opengrep missed)

11 open CodeQL alerts, all in test, tooling or script files:

| CodeQL rule | Path |
| --- | --- |
| `rust/cleartext-logging` | `crates/orbyn-core/src/account/tests/e2e_engine.rs` |
| `rust/cleartext-logging` | `crates/orbynd/tests/project_image_picker.rs` |
| `rust/cleartext-transmission` | `crates/orbynd/tests/cli.rs` |
| `js/reflected-xss` | `web/e2e/real/browser.spec.ts` |
| `js/reflected-xss` | `web/e2e/real/browser-panels.spec.ts` |
| `js/reflected-xss` | `web/e2e/real/action-preview.spec.ts` |
| `js/incomplete-multi-character-sanitization` | `web/tools/pr-preview/preview.test.ts` |
| `js/incomplete-multi-character-sanitization` | `web/tools/pr-preview/frames.mjs` |
| `js/incomplete-sanitization` | `web/tools/pr-preview/shoot.mjs` |
| `js/incomplete-sanitization` | `web/src/styles/tokens.test.ts` |
| `js/incomplete-sanitization` | `scripts/release-evidence.mjs` |

Opengrep did not report any of these, for two separate reasons:

1. **Scope.** The scan excludes test files, and 9 of the 11 alerts are in
   tests, tooling or scripts. The two sets do not overlap because the scan does
   not look where the alerts are.
2. **Rule coverage.** The starter rules do not target `cleartext-transmission`.
   `orbyn-js-reflected-html-from-url` covers `reflected-xss` only when `req.url`
   or `request.url` reaches `res.end`, `res.send` or `res.write` without
   `encodeURIComponent` or `escapeHtml`. Other reflected-XSS sources and sinks
   are not covered. Gap 3's rule
   (`orbyn-js-regex-escape-skips-backslash`) covers the one
   `js/incomplete-sanitization` instance it matches
   (`web/src/styles/tokens.test.ts:165`, already fixed), but not the
   `*.mjs`/tooling variants or `incomplete-multi-character-sanitization`.

## The two misses, named

- **Opengrep misses:** everything in test/tooling/script files (scope), and the
  `cleartext-transmission`, `reflected-xss` and multi-character-sanitization
  classes (no rule). This is gap 2 made concrete: Opengrep's starter set does
  not reproduce CodeQL's data-flow coverage for these classes.
- **CodeQL misses (by omission here):** the 240 Opengrep findings in product
  code (`unsafe`, `format!`-built SQL, non-literal `Command::new`) are not
  CodeQL alerts — CodeQL has no open product-code alert — but these are
  unreviewed leads, not confirmed findings, so this is not evidence CodeQL
  missed a real issue.

## Bottom line for the gaps

- **Gap 4 (this run):** done — the side-by-side is recorded above with raw JSON.
- **Gap 1:** still open and now larger (11 parse failures, not 6). Owner choice
  stands: keep CodeQL for these files, rewrite the constructs, or wait upstream.
- **Gap 2:** confirmed real — Opengrep's rules do not cover
  `cleartext-transmission`/`reflected-xss`/multi-char-sanitization. Needs either
  rules for those classes or the owner's accepted gap.
- **Gap 3:** closed (verified; `orbyn-js-regex-escape-skips-backslash` + fix).
- **Gap 5:** unchanged — a security design decision on sessionStorage, owner's call.

One run on one machine; not a general equivalence. The JSON beside this file is
the primary record.
