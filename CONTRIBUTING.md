# Contributing

Thanks for helping. Everyone here follows the [code of conduct](CODE_OF_CONDUCT.md).
Read [AGENTS.md](AGENTS.md) and
[docs/architecture.md](docs/architecture.md) before you change behaviour. The
architecture's product rules and lifecycles are the contract; change that document
in the same commit as any change to them.

## Before you start

- Public product-line documentation (setup, architecture, contributor guides) lives in
  [orbyn-doc](https://github.com/orbyn-dev/orbyn-doc); open-source UI design frames and
  briefs live in [orbyn-designs](https://github.com/orbyn-dev/orbyn-designs).
- Follow the [setup guide](docs/setup.md) for macOS or Windows; Linux also runs the
  `orbynd` service, Rust tests and Landlock/`bwrap` worker confinement.
- Open an issue first for anything larger than a small fix, so the maintainer of
  that area can agree the approach. Use the issue forms; blank issues are off.
- Features come from the planned list in [docs/parity.md](docs/parity.md). Cite
  the row in the issue. A screen, control or status word that is not on the list
  needs the maintainer's agreement first.
- Write your own code. Do not copy source from another project. Packages and
  programs the app uses are listed in [UPSTREAM.md](UPSTREAM.md).
- Windows and macOS are both supported desktop targets, and `orbynd` plus worker
  confinement also run on Linux. Never add a Unix-only path, shell or signal
  without its Windows branch and a test on the CI matrix.

## Maintainers

Each area has a maintainer, who is asked for review automatically through
[.github/CODEOWNERS](.github/CODEOWNERS). Tag them in an issue with the mention
below, and use the area label.

| Area | Paths | Label | Maintainer |
| --- | --- | --- | --- |
| Core behaviour: runs, drivers, workspace, approvals, storage | `crates/orbyn-core/` | `area: core` | @kinqsradio |
| Code Mode sandbox | `crates/orbyn-code-sandbox/` | `area: core` | @kinqsradio |
| Wire contracts and generated types | `crates/orbyn-contracts/`, `web/src/generated/` | `area: contracts` | @kinqsradio |
| Local service and CLI | `crates/orbynd/` | `area: service` | @kinqsradio |
| Node engine host | `engine-host/` | `area: core` | @kinqsradio |
| Web UI | `web/` | `area: web` | @kinqsradio |
| Desktop shell, packaging and updates | `desktop/` | `area: desktop` | @kinqsradio |
| Bundled skills library | `scripts/library.lock`, `scripts/prepare-bundle.mjs` | `area: library` | @kinqsradio |
| CI, release and repository settings | `.github/`, `scripts/` | `area: ci` | @kinqsradio |
| Documentation | `docs/`, `*.md` | `area: docs` | @kinqsradio |
| Security reports | [SECURITY.md](SECURITY.md) | `security` | @kinqsradio |

One person maintains every area today (`CODEOWNERS` defaults `*` to `@kinqsradio`). To take on an area, open an issue that
names it; the maintainer adds you here and in CODEOWNERS in the same pull request.

## Labels

Labels are defined in [.github/labels.json](.github/labels.json). Pull requests
get area labels from the paths they change, through
[.github/labeler.yml](.github/labeler.yml), once the labeler workflow is enabled
again (it is disabled on GitHub, #2186, so labels are applied by hand at the
moment). After editing the definitions, a maintainer applies them with:

```bash
node scripts/sync-labels.mjs
```

| Group | Labels |
| --- | --- |
| Kind | `bug`, `enhancement`, `documentation`, `question`, `accessibility`, `security`, `dependencies` |
| Area | `area: core`, `area: contracts`, `area: service`, `area: web`, `area: desktop`, `area: library`, `area: ci`, `area: docs` |
| Engine | `engine: claude`, `engine: codex`, `engine: acp` |
| Platform | `platform: macos`, `platform: windows`, `platform: linux` |
| Workflow | `needs triage`, `full-ci`, `ci: main red`, `parity`, `good first issue`, `help wanted`, `duplicate`, `invalid`, `wontfix` |

## Titles

Pull request and issue titles say what kind of change it is, in the same form as a
[Conventional Commits](https://www.conventionalcommits.org/) subject, so a title
reads like the commit it becomes:

```
type(scope): summary
```

- A kind is required: `feat`, `fix`, `docs`, `test`, `refactor`, `perf`, `build`,
  `ci`, `chore`, `style` or `revert`. An issue may also use `question`, when the
  issue only asks something and no change is settled yet.
- A scope is optional and lowercase, and names the area the change touches, such
  as `feat(web):` or `fix(core):`. `!` before the colon marks a breaking change,
  as in `feat(core)!:`.
- The summary is a short imperative phrase: lowercase first letter, no full stop
  at the end, no run of spaces, and a whole title of at most 72 characters.
- A title names the change and never credits a tool or an assistant for it. A
  change may still be *about* an engine or a model ("show the claude usage limit"),
  and a scope may name one, as in `fix(codex):`. AI use belongs in the body, as the
  AI usage section describes.
- The issue forms start the title with its kind. If the work changes shape, edit
  the title rather than opening a second issue.
- The [Title](.github/workflows/pr-title.yml) workflow fails a pull request whose
  title does not fit, and starts again when the title is edited. Dependabot opens
  its own titles and is skipped. That workflow is disabled on GitHub, so no title
  is checked at the moment.

## Frames built

A pull request that changes `web/` names the screens it draws in a line of its
description, `Frames built: pr-list-failed, pr-detail-running @ v56` (the ids are in
[docs/match-kit.md](docs/match-kit.md), then the design version), or says `Frames built: none`.
The [UI preview](.github/workflows/ui-preview.yml) workflow reads it and posts
screenshots of those screens from the app's dev-only mock data, Light first, up to 12.
It shows our screens only, not the source frames from the open-source
[orbyn-designs](https://github.com/orbyn-dev/orbyn-designs) repository. That workflow is disabled on
GitHub, so nothing is posted at the moment, and nothing is blocked: the line is still
how a `web/` change says what it draws.

## Credit

A person who writes or amends the commits on a branch is an author of that change,
and the record should say so:

- Their own commits already carry them as author, which is the strongest record and
  needs nothing extra.
- The pull request lists every such person in its `## Co-authors` section, with the
  commits they wrote, so the change credits them where people read it.
- When their work is folded into a commit someone else authors, as happens when a
  review fix is amended into the row commit, that commit carries the trailer
  `Co-authored-by: Name <email>`.
- Assistants and tools are never an author, a trailer, a title or a branch name; what
  they did belongs in the AI usage section, which is the only place for it.

## Branches and commits

- Branch from `main` with a short purpose name: `feat/`, `fix/`, `docs/`,
  `chore/` or `refactor/`.
- For parity work, use one branch per section and one small commit per completed
  row, so a regression can be found and reverted.
- Write [Conventional Commits](https://www.conventionalcommits.org/) subjects,
  such as `fix(codex): wait for tools before the first turn`.
- Commit `web/src/generated` in the same commit as every contract change. Run
  `npm run generate` in `web` after editing `crates/orbyn-contracts`.
- Commits and branch names carry no agent or tool attribution: no `Co-Authored-By`
  trailer for an assistant, no generated-by line, and no model or tool name in
  commit messages, pull request titles or branch names. Record AI use in the pull
  request's AI usage section instead.
- Keep active branches current by merging `main` into them at least daily.

## Leaving work behind

Some work does not finish inside the pull request that found it: a row that was
deliberately deferred, a limit the change had to accept, a test that was already
failing, or a decision only the maintainer can make. None of it may stay in a chat,
a session or a local note, because nobody else can pick it up there.

Open an issue for it before the pull request merges, with the evidence that makes it
actionable:

- what is unfinished or wrong, and the row ID when a parity row owns it;
- how to reproduce it, with the command and its output;
- the options and the trade-off, when it is a decision;
- what done looks like, so someone else can finish it;
- the pull request it came from, and the label that puts it in the right queue
  (`parity`, the area label, and `help wanted` when it is deliberately left open).

The pull request then links the issue where it records the limit, so the two places
point at each other.

## Checks

### Optional pre-push hook

`.githooks/pre-push` runs the cheap checks of CI's "Cheap checks" job before a push, for the
paths you changed: `cargo fmt --all --check`, `cargo test -p orbyn-contracts` (which
regenerates the committed wire types), the script checks, `npm run check` in `web`
when `web/node_modules` exists (it prints a SKIPPED line otherwise), and `cd engine-host && npm test`
when `engine-host/node_modules` exists (it prints a SKIPPED line otherwise). It also runs the five
`scripts/` unit tests no workflow names — `test_ci_timing.py` and `test_main_red.py`, plus
`host-plan`, `node-host-check` and `smoke-app-install` under `node --test` — because every
pull-request workflow is disabled manually. It runs no other build or test.
It is opt-in: run `sh scripts/install-hooks.sh` once per clone (undo with
`git config --unset core.hooksPath`), and skip it once with `git push --no-verify`. Test it
with `sh scripts/test_pre_push_hook.sh`.

### Keep Cargo artifacts private to each worktree

Use a separate target directory for every checkout, including worktrees in
`<repo>-wt/<purpose>/`. Never run builds, Clippy or tests from different checkouts
against one writable `CARGO_TARGET_DIR`. In [issue #123](https://github.com/orbyn-dev/orbyn-engineering/issues/123),
Cargo reported packages as `Fresh` while tests ran another checkout's binary;
concurrent runs also produced fingerprint errors and tried to spawn a partially
written `orbynd`.

Before running the checks below, select this worktree's own ignored `target/`
directory. These commands override an inherited shared `CARGO_TARGET_DIR` and use
an absolute path, so changing into a subdirectory keeps the same target.

From the selected worktree, in Bash (macOS or Git Bash):

```bash
export CARGO_TARGET_DIR="$(git rev-parse --show-toplevel)/target"
```

Or in PowerShell (Windows):

```powershell
$env:CARGO_TARGET_DIR = Join-Path (git rev-parse --show-toplevel) 'target'
```

Use that target for only this checkout, and finish its Cargo commands before
starting another verification run there. Do not launch an integration binary
while a build is replacing it.

If the selected target was previously shared or contains suspect artifacts, stop
its Cargo processes and test binaries, then run `cargo clean` with the private
target selected above and rebuild. Do not clean a target another checkout uses.
Before trusting an integration result, confirm the binary in the selected target
contains the change: exercise a new route or other changed behavior and check its
expected response. A `Fresh` message alone does not establish that.

Issue #123 records a hard-link-copy workaround. Hard links still share file
contents, so that copy is not independent of writes to the original cache. Prefer
a fresh private target for verification; do not use a hard-linked target alongside
a writer to the original. The per-worktree convention above works on both
supported platforms without a cache-copy tool.

One component with tests is outside both commands: `engine-host` is a separate npm
package. Once check workflows are enabled again (#2186), `ci.yml` defines the `Engine host`
check to run its suite on pull requests and full runs, and `.githooks/pre-push` runs
`cd engine-host && npm test` when `engine-host/node_modules` exists. For a host change, run
`cd engine-host && npm ci && npm test`.

Run the affected checks locally before pushing:

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

```bash
cd web && npm run check && npm test
```

`cargo test --workspace` cannot reach `desktop/src-tauri`: it is excluded from the root
workspace (`Cargo.toml`) and keeps its own `Cargo.lock`. When you change the shell, run
`cargo test` in `desktop/src-tauri` too, after staging the `build/` and `binaries/`
stand-ins its build script needs ([desktop/README.md](desktop/README.md#testing)).

No status check is required on the current head before a merge: the ruleset on main asks
for one code-owner approval. On pull requests, [Real-spec smoke](.github/workflows/real-smoke.yml)
(informational) and [Contributor licence agreement](.github/workflows/cla.yml) are active,
while `ci.yml`, `pr-title.yml`, `pr-commit-trailers.yml`, `pr-ai-usage.yml`,
`ui-preview.yml` and the other seven disabled workflows (`account-e2e.yml`,
`ci-retry.yml`, `ci-timing.yml`, `labeler.yml`, `main-red.yml`, `opengrep.yml`,
`ui-preview-cleanup.yml`; twelve in all, #2186) remain disabled on GitHub. When they
run, a pull request reports the light set, `Cheap checks`,
`Rust (linux)`, `Web` and `Engine host`, besides the AI usage section, the commit trailers and the CLA
from their own workflows; the full suite (browser suite, Rust on macOS and Windows,
the unsigned desktop builds, the packaged app) runs on every push to main, nightly and on
manual runs once `ci.yml` is enabled again — while it is disabled none of those triggers
fires and nothing runs the full suite. Add the `full-ci` label to a risky pull request to run the full
suite on every OS for it, but only once CI is enabled again: a disabled workflow starts nothing, so while
it is off the label changes nothing; run the local commands above instead. If a merge turns
main red, the person who merged it fixes or reverts it in the same working session. Never
weaken a check or merge red.

With the `full-ci` label the unsigned desktop build on a pull request uses the `ci-release` Cargo profile (no link-time
optimisation, so it builds faster). Main, the nightly run and releases build the real `release`
profile. `ORBYN_CARGO_PROFILE` (empty or unset means `release`) is read by `scripts/prepare-bundle.mjs`,
`scripts/smoke-app.mjs` and `ci.yml`; Tauri does not read it, so `ci.yml` passes `--profile` to `tauri build`.
A job on pushes to main warms the `ci-release` cache, so a new pull request's first desktop build starts warm;
that job and the desktop build are both in `ci.yml`, disabled on GitHub (#2186), so nothing warms that cache
while it is off.

With the `full-ci` label (once CI is enabled), a pull request runs everything on every OS, whatever it changes. On main, the Windows Rust tests
are split into three shards plus a
lint job, and the `Rust (windows-2022)` check is the job that passes only when all of them did (or when the change needs none of them).
On the light set, a heavy job a change cannot affect is skipped at the job level, so a docs-only or web-only pull
request never starts the Rust, Windows or desktop jobs, and a docs-only one starts no browser job either. Each aggregate check name
belongs to a small job that always runs and passes when its heavy job succeeded or was skipped by that
scope (`Rust (linux)`, `Rust (macos-15)`, `Web`, `Engine host`, `E2E`, `Unsigned desktop build (macos-15)` and `(windows-2022)` follow
`Rust (windows-2022)`); the heavy jobs have other names, such as `Rust build (ubuntu-24.04)`. `Cheap checks`, `Rust (linux)`, `Web` and `Engine host` are the light set the workflow reports in full when it runs on a pull request; the others pass there by design and run for real on main after the merge. A skipped matrix
job reports an unexpanded name, so never give one of these names to a matrix job:
`scripts/check_ci_required_names.py` fails the cheap checks when one of these names is missing, duplicated
or produced by a job that can skip.
The Windows desktop build caches the NSIS download (`%LOCALAPPDATA%\tauri`), keyed on the Tauri CLI version.

The end-to-end suite runs in Playwright's headless shell, never your installed
Chrome. Launch the packaged app after changes to the desktop shell; a passing build
has hidden a crash on startup before.

## Pull requests

- Open one pull request when a section, or a coherent group of about 20 rows, is
  ready. Fill in the template.
- Say what you verified and what you did not. Mock data and the fake engines have
  hidden real bugs, so name any real engine or platform run.
- Keep pull requests and issues short: bullets and fragments, under about 150 words
  outside AI usage. Leave out repair rounds, retries and pasted check output. Link
  long logs instead of pasting them.
- Merge with a merge commit. Do not squash the per-row commits.
- Never include secrets, engine credentials, personal data or files from your own
  machine. The repository is public.

## Protected main

`main` accepts changes only through pull requests, for everyone, maintainers
included. Force pushes and deleting the branch are blocked.

- No status check is required. On pull requests, `real-smoke.yml` (informational) and
  `cla.yml` are active; `ci.yml`, `pr-title.yml`, `pr-commit-trailers.yml`,
  `pr-ai-usage.yml`, `ui-preview.yml` and the other seven disabled workflows
  (`account-e2e.yml`, `ci-retry.yml`, `ci-timing.yml`, `labeler.yml`, `main-red.yml`,
  `opengrep.yml`, `ui-preview-cleanup.yml`) remain disabled on GitHub (#2186).
- One approval from a code owner is required, and a new push dismisses it. Open
  review conversations must be resolved.
- Only merge commits are allowed.
- The maintainer can merge their own pull request without a second approval, because
  GitHub does not let authors approve their own. That bypass works only on a pull
  request whose checks have passed.

## AI usage

Every pull request says how it was made, so a change can be traced. Fill in the AI
usage section of the template from what actually ran:

- **Written by hand:** tick that box. Nothing else is needed.
- **With AI:** the harness, such as Claude Code, Codex or Cursor, with its version;
  every model by exact ID, such as `claude-opus-5-5`, and what each did, whether one
  model did everything or several shared it; the effort level, such as low, medium
  or high; and what you decided, reviewed or changed yourself.
- **Sources:** every outside project, document or page the change used, with its link,
  or "none".

The PR AI usage workflow fails while the section is empty. Dependabot's pull requests are
exempt. That workflow is disabled on GitHub, so nothing checks the section at the moment.
Issue forms ask the same question, with "Human only" as an answer.

## Dependencies

Dependabot opens weekly grouped minor and patch updates for Cargo, npm and GitHub
Actions. Review them like any other change: every required check must pass. It does
not propose major versions of Cargo or npm packages: those change APIs, so they are
planned work in an issue labelled `dependencies`, done in their own pull request.
Pin GitHub Actions to a full commit SHA with the version in a comment.
