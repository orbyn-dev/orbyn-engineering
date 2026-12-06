# Opengrep rules

Starter static-analysis rules for this project, run by the **advisory** workflow
[opengrep.yml](../.github/workflows/opengrep.yml). It is not a required check, never fails a pull request on a
finding, and **does not replace CodeQL**.

## What is here

- `rules/rust.yaml`, `rules/web.yaml`: ten Rust and eight TypeScript or JavaScript rules. The starter set was written
  from the project's risk list (process spawning and shells, SQL built with `format!`, TLS verification, `unsafe`,
  secret-named values in logs, hardcoded non-loopback `http://` URLs, `eval`, unsafe HTML, secrets in browser storage,
  reflected HTML from a request URL, first-occurrence-only `replace`, incomplete HTML-comment and multi-character
  sanitization). Rules covering CodeQL query classes:
  - `orbyn-rust-request-path-to-fs` for `rust/path-injection`: the request's own URL text reaching a filesystem path,
    with this repository's `resolve` confinement as the sanitizer, with `taint_interfile: true` and `taint_intrafile: true`
    (the workflow passes `--enable-interfile` on `scan`).
  - `orbyn-rust-sql-built-query-reaches-execute` for `rust/sql-injection`: a `format!`-built statement reaching a query
    call through a variable, which the inline `orbyn-rust-sql-format` rule cannot see.
  - `orbyn-rust-secret-field-in-log` for `rust/cleartext-logging`: a secret-named field reaching a log call through
    another value; `redact`, `redacted_tail` and length-only reads are sanitizers.
  - `orbyn-rust-cleartext-http-url` for `rust/cleartext-transmission`: audit lead for hardcoded non-loopback `http://`
    URLs in Rust code (excluding `127.0.0.1`, `localhost`, `[::1]`, `.localhost` custom origins, and XML namespace/DTD URIs).
  - `orbyn-js-reflected-html-from-url` for `js/reflected-xss`: `$REQ.url`, `new URL($REQ.url, ...)`, and derived
    `searchParams.get(...)` reaching `res.end`, `res.send`, or `res.write` without `encodeURIComponent` or `escapeHtml`.
  - `orbyn-js-incomplete-multi-char-sanitization` for `js/incomplete-multi-character-sanitization`: single-pass
    `.replace()` / `.replaceAll()` stripping multi-character HTML or path tokens (`<script`, `</script`, `../`, `..\`,
    `-->`, `]]>`, `javascript:`), complementing `orbyn-js-strip-html-comment-incomplete` (`<!--`).
  - `orbyn-js-regex-escape-skips-backslash` for `js/incomplete-sanitization`: `replace(/[…]/g, "\\$&")`, in either
    quote style, whose character class matches no backslash of its own: not negated, and without a `\W`, `\S` or `\D`
    shorthand, a `\x5c` or `\u005c` escape, an octal `\134`, an escaped backslash, or a range that spans a backslash
    (`[A-z]`, `[[-^]`). The pattern reads the class as the JavaScript grammar does, token by token from the left with no
    backtracking into a token: an atom, or an atom, a hyphen and an atom (a range); a hyphen after a completed range, a
    leading hyphen, an escaped `\-` and a hyphen before `]` are literals, so `[A-Z-a.]`, `[A-Z-a-z]` and `[A-Z---a]` are
    reported ([#1840](https://github.com/orbyn-dev/orbyn-engineering/issues/1840)). A range with an escaped hex, unicode,
    octal or control endpoint cannot be classified, so it is skipped rather than guessed. A `\p{…}` property escape is
    outside the rule.
- `tests/`: a matching case and a safe look-alike for every rule. A rule is unproven without both. The workflow runs
  them first. Note that `opengrep test` runs single-file suites without `--enable-interfile`, so `orbyn-rust-request-path-to-fs`
  verifies helper propagation via `taint_intrafile: true` in `.opengrep/tests/rust.rs` while cross-file flows are checked
  during `opengrep scan --enable-interfile`.

## Run it locally

Build the engine from the pinned source with the library's helper (`opengrep_source.py build --yes`, see the
`orbyn-opengrep` skill), then, from the repository root:

```sh
opengrep test --config .opengrep/rules/rust.yaml .opengrep/tests/rust.rs
opengrep test --config .opengrep/rules/web.yaml .opengrep/tests/web.ts
opengrep scan --config .opengrep/rules --exclude .opengrep --exclude node_modules --exclude generated --enable-interfile --timeout 20 .
```

Use only local rules: a `p/...` ruleset or `opengrep validate` downloads from `semgrep.dev`.

Test, tooling, and script files (`*_tests.rs`, `tests/`, `web/e2e/`, `web/tools/`, `scripts/`) stay separated in
product-scope comparisons (such as `evidence/side-by-side-2026-12-02.md`, which scoped to `crates/`, `desktop/`, and
`web/src/` excluding tests) because loopback fixture servers, intentional test URLs, and PR-preview helpers generate
expected audit leads that are noisy when mixed with product code. The advisory CI workflow still scans all git-tracked
files outside `.opengrep`, `node_modules`, and `generated` so test/tooling leads remain visible for audit triage.

## Status against CodeQL (record updated 2026-12-06)

Gap 3 of issue #849 is closed for the literal replacement the rule matches: `orbyn-js-regex-escape-skips-backslash`
covers `js/incomplete-sanitization` written as `"\\$&"` or `'\\$&'` — the same replacement in either quote style — with
a matching case and a safe look-alike for each, and the one instance it named
(`web/src/styles/tokens.test.ts:165`) is fixed, so the helper now carries a backslash through instead of eating it.

What the rule does not read, so this record does not claim it: a replacement built another way (a variable, `$1` with a
capture group, `replaceAll`); a regex flag other than `g`, so `/[…]/gi` and a flagless `/[…]/` are not matched; a negated
class, which is skipped even where it really does exclude a backslash (`/[^\\]/` is not reported); a class range with an
escaped endpoint, skipped rather than classified, which can hide a real finding; and a class that matches a backslash of
its own, including through a range such as `[A-z]` or `[[-^]`, which needs no backslash-specific fix, though other
regex metacharacters in that class may still need their own escaping.

Gap 4 (a side-by-side run) was run on 2026-12-02, and it is not a true side-by-side: Opengrep v2.0.0 (the pinned
release) covered the stretch chosen in advance (`main` at `1dba9b717`, scoped to `crates`, `desktop` and `web/src`)
with the repository's own rules and their tests passing 9/9 Rust and 7/7 web, while the CodeQL side is the open-alert
set read from the code-scanning API — the last analysis of `main`, 2026-11-20, twelve days before the stretch. No CodeQL
run covered 2026-12-02, so only the Opengrep side did. The record is
[evidence/side-by-side-2026-12-02.md](evidence/side-by-side-2026-12-02.md), with the raw JSON beside it
([side-by-side-2026-12-02.json](evidence/side-by-side-2026-12-02.json)).
It found 240 findings in 70 files, **11 files that would not parse** (five more than gap 1's six), and confirmed the two
misses: Opengrep does not look in test/tooling/script files (where all 11 CodeQL alerts are) and has no rule for
`cleartext-transmission` or multi-character sanitization, and covers `reflected-xss` only for `req.url` reaching
`res.end`, `res.send` or `res.write`.

Gaps 1, 2, and 3 have technical closures recorded below and in [evidence/scan-2026-12-06.md](evidence/scan-2026-12-06.md);
Gaps 4 and 5 stay **open** and need the owner's decision, so the advisory workflow stays non-required and does not
replace CodeQL.

- **Gap 1 — parser limits (`11 -> 0`, technically closed).** Upgrading the pinned engine from `v2.0.0` to `v2.1.0`
  (`68a00d2db5c33efc871c59524053887280f2cd7c`, `tree-sitter-rust 0.24.2`) eliminated all 10 Rust partial-parsing errors
  (`quickjs.rs`, `cancel.rs`, `cdp.rs`, `mod.rs`, `process.rs`, `unix_tree.rs`, `acp.rs`, `ax.rs`, `macos.rs`, `system.rs`).
  Hoisting `import type { McpAppToolInfo }` and `import type { TerminalAttentionOpen }` to top-of-file imports in
  `web/src/api/client.ts` resolved the remaining TypeScript `PartialParsing` error, bringing parse errors to **0**
  across 3,504 git-tracked files ([evidence/scan-2026-12-06.md](evidence/scan-2026-12-06.md)).
- **Gap 2 — rule coverage and interfile taint (technically closed for static patterns; dynamic config limits noted).**
  `orbyn-rust-request-path-to-fs` now sets `taint_interfile: true` and `.github/workflows/opengrep.yml` passes
  `--enable-interfile` (0 findings on the 2026-12-06 scan; default interfile call depth stopped at depth 3). Added
  `orbyn-rust-cleartext-http-url` (88 leads, 0 in production runtime code) and `orbyn-js-incomplete-multi-char-sanitization`
  (0 hits beyond the 2 `orbyn-js-strip-html-comment-incomplete` hits in `web/tools/pr-preview/`), and broadened
  `orbyn-js-reflected-html-from-url` to cover `new URL($REQ.url, ...)` and `searchParams.get(...)` (6 loopback e2e
  fixture leads). All 10 Rust and 8 Web rule tests pass. Note: runtime-configured endpoints where `http` vs `https`
  depends on dynamic configuration rather than a hardcoded literal remain outside static-literal rules.
- **Gap 4 — owner decision open (concurrent CodeQL comparison).** On 2026-12-02 Opengrep ran without a concurrent CodeQL
  run (CodeQL alerts were from 2026-11-20), and the 2026-12-06 `v2.1.0` run likewise measured Opengrep alone. A true
  concurrent comparison over one shared stretch and explicit owner acceptance are still required before retiring CodeQL.
- **Gap 5 — owner decision open (the session-storage question).** Eleven test files (12 `orbyn-ts-storage-secret` findings
  in `web/src/**/*.test.ts(x)`) write the launch token with `sessionStorage.setItem("orbyn.token", ...)`, and product code
  writes it at `web/src/api/token.ts:12` (via variable key `KEY`). Decision needed: whether the product should keep it
  there; it is a design decision, not a rule.

Do not turn CodeQL off until gap 4 has a concurrent comparison and owner acceptance and the owner has signed off on gap 5
(`web/src/api/token.ts:12`) and dynamic-config `cleartext-transmission` limits. Gaps 1, 2 and 3 have technical closures
verified; gaps 4 and 5 remain open, and replacement is not approved here.

## Findings are leads

A finding is a place to look, not a verdict. The 29 SQL-format findings on that snapshot were read (18 in product
code, the rest in tests) and none builds SQL from request data: fixed table names, `?` placeholder lists and
constants sit next to bound parameters. The rule stays as an audit lead.
