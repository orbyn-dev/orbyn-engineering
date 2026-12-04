# Opengrep rules

Starter static-analysis rules for this project, run by the **advisory** workflow
[opengrep.yml](../.github/workflows/opengrep.yml). It is not a required check, never fails a pull request on a
finding, and **does not replace CodeQL**.

## What is here

- `rules/rust.yaml`, `rules/web.yaml`: nine Rust and seven TypeScript or JavaScript rules. The starter set was written
  from the project's risk list (process spawning and shells, SQL built with `format!`, TLS verification, `unsafe`,
  secret-named values in logs, `eval`, unsafe HTML, secrets in browser storage, reflected HTML from a request URL,
  first-occurrence-only `replace`, incomplete HTML-comment stripping). Four rules cover a CodeQL query the starter set
  did not:
  - `orbyn-rust-request-path-to-fs` for `rust/path-injection`: the request's own URL text reaching a filesystem path,
    with this repository's `resolve` confinement as the sanitizer.
  - `orbyn-rust-sql-built-query-reaches-execute` for `rust/sql-injection`: a `format!`-built statement reaching a query
    call through a variable, which the inline `orbyn-rust-sql-format` rule cannot see.
  - `orbyn-rust-secret-field-in-log` for `rust/cleartext-logging`: a secret-named field reaching a log call through
    another value; `redact`, `redacted_tail` and length-only reads are sanitizers.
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
  them first.

## Run it locally

Build the engine from the pinned source with the library's helper (`opengrep_source.py build --yes`, see the
`orbyn-opengrep` skill), then, from the repository root:

```sh
opengrep test --config .opengrep/rules/rust.yaml .opengrep/tests/rust.rs
opengrep test --config .opengrep/rules/web.yaml .opengrep/tests/web.ts
opengrep scan --config .opengrep/rules --exclude .opengrep --exclude node_modules --exclude generated .
```

Use only local rules: a `p/...` ruleset or `opengrep validate` downloads from `semgrep.dev`.

## Status against CodeQL (record updated 2026-12-02)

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

Gaps 1, 2 and 5 stay **open** and need the owner's decision; none is accepted here, and the advisory workflow stays
non-required. The parser set below is enlarged by the 2026-12-02 run.

- **Gap 1 — parser limits, not rules.** The 2026-12-02 run found **eleven** files Opengrep v2.0.0 could not parse,
  the six the issue names plus five more: `crates/orbyn-code-sandbox/src/quickjs.rs`,
  `crates/orbyn-core/src/crew/cancel.rs`, `crates/orbyn-core/src/governance/computer/cdp.rs`,
  `crates/orbyn-core/src/governance/computer/mod.rs`, `crates/orbyn-core/src/host/process.rs`,
  `crates/orbyn-core/src/host/process/unix_tree.rs`, `crates/orbynd/src/bin/orbyn_fake_engine/acp.rs`,
  `desktop/src-tauri/src/snapshot/ax.rs`, `desktop/src-tauri/src/snapshot/macos.rs`, `desktop/src-tauri/src/system.rs`,
  `web/src/api/client.ts`. Several are process, sandbox, governance and snapshot code; a clean scan says nothing
  about them. Decision needed: wait for a parser fix, rewrite the constructs, or keep CodeQL's Rust analysis for them.
- **Gap 2 — no rule for what CodeQL's Rust queries find.** `rust/path-injection`, `rust/sql-injection` and
  `rust/cleartext-logging` have taint rules with tests. Still missing: cleartext transmission (telling `http` from
  `https` needs the configured endpoint, which a rule cannot see) and the cross-file flow where request data reaches
  a filesystem path across the route/core boundary (needs `--enable-interfile` and `taint_interfile: true`, a workflow
  change neither made nor measured). Decision needed: accept the gap or fund those rules.
- **Gap 4 — Opengrep ran on 2026-12-02; the CodeQL side is from 2026-11-20.** Recorded above with the raw JSON over
  the stretch chosen in advance. Only Opengrep covered that stretch; no CodeQL run did, so nothing here re-runs on the
  CodeQL side. It does not by itself approve a replacement.
- **Gap 5 — the session-storage question.** Eleven test files write the launch token with
  `sessionStorage.setItem("orbyn.token", ...)` (the issue counted seven), and product code writes it at
  `web/src/api/token.ts:12`. Decision needed: whether the product should keep it there; it is a design decision, not a
  rule.

Do not turn CodeQL off until gap 4 has run for that stretch and the owner has accepted gaps 1, 2 and 5. Opengrep ran
for the 2026-12-02 stretch and no CodeQL run covered it, so a comparison of the two scanners over one stretch has not
happened. Gap 3 is closed; gaps 1, 2 and 5 are open, none is accepted, and the replacement is not approved.

## Findings are leads

A finding is a place to look, not a verdict. The 29 SQL-format findings on that snapshot were read (18 in product
code, the rest in tests) and none builds SQL from request data: fixed table names, `?` placeholder lists and
constants sit next to bound parameters. The rule stays as an audit lead.
