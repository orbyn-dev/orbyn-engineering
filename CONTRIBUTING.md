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
| Core behaviour: runs, drivers, workspace, approvals, crew | `crates/orbyn-core/` | `area: core` | @kinqsradio |
| Shared store, host, utilities and Code Mode sandbox | `crates/orbyn-store/`, `crates/orbyn-host/`, `crates/orbyn-util/`, `crates/orbyn-code-sandbox/` | `area: core` | @kinqsradio |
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
- The [Title](.github/workflows/pr-title.yml) workflow checks pull request titles
  automatically and re-runs when the title is edited. Dependabot pull requests are
  skipped.

## Frames built

A pull request that changes `web/` names the screens it draws in a line of its
description, `Frames built: pr-list-failed, pr-detail-running @ v56` (the ids are in
[docs/match-kit.md](docs/match-kit.md), then the design version), or says `Frames built: none`.
Automatic [UI previews](.github/workflows/ui-preview.yml) are disabled. For visible
changes, tick “Visible UI change” in the [template](.github/pull_request_template.md),
including desktop changes without a frame. In **Before / After (UI/UX)** embed
two distinct screenshots of the running app per row. Use sanitized data and
match the viewport and theme. For a new screen, show the previous entry point.

The [UI screenshots check](.github/workflows/pr-ui-evidence.yml) checks the
box, named frames and comparison section. On ready PRs claiming no UI change,
it also checks production web patches for visible text and layout changes.
Those require images even if the box is empty. For nonvisual work, use
`Frames built: none` and `n/a (no UI changes)`. If the check flags an ambiguous
style or control edit, add a line such as `Nonvisual reason: This class was
renamed with its rules unchanged.` Keep visible changes in draft until the
images render. Edit the description to retry. The check cannot see every
rendered state. Reviewers still verify visibility, image contents and coverage.

For PRs opened before #3657, saving the description automatically triggers
the [older PR check](.github/workflows/ui-evidence-backfill.yml). It reads the
saved description and uses the validator from `main` even when the PR branch
predates the check. Attach both screenshots in the description and save once.
Images in comments do not count.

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
when `engine-host/node_modules` exists (it prints a SKIPPED line otherwise). It also runs the
`scripts/` unit tests (`test_ci_timing.py`, `test_main_red.py`, the Counterexamples security gate
tests under `scripts/counterexamples`, plus `host-plan`, `node-host-check` and
`smoke-app-install` under `node --test`) since `ci.yml` only runs on manual `workflow_dispatch`. It
runs no other build or test.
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

Windows Crew tests create projects in the temporary directory, independently of
`CARGO_TARGET_DIR`. Keep at least 5 GiB free on the temporary volume throughout
the run or worker starts can fail with `disk_low`. To use another volume for this
PowerShell session, enter the full path of an existing writable folder.

```powershell
$testTemp = Get-Item -LiteralPath (Read-Host 'Test temporary folder') -ErrorAction Stop
if ($testTemp -isnot [System.IO.DirectoryInfo]) { throw 'Choose a directory' }
$env:TMP = $env:TEMP = $testTemp.FullName
```

One component with tests is outside the root Cargo and `web` commands: `engine-host` is a
separate npm package. For a host change, run `cd engine-host && npm ci && npm test` (and
`.githooks/pre-push` runs `npm test` there when `engine-host/node_modules` exists).

Run the architecture guardrails and affected suites locally before opening a pull request:

```bash
python3 scripts/check_rust_arch.py && python3 scripts/structure_audit.py --check scripts/structure-baseline.json && node web/scripts/arch-check.mjs
```

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

```bash
cd web && npm run check && npm test
```

```bash
cd engine-host && npm ci && npm test
```

`cargo test --workspace` cannot reach `desktop/src-tauri` or `desktop/src-gpui`: both are
excluded from the root workspace (`Cargo.toml`) and keep their own `Cargo.lock`. When you
change the Tauri shell, run `cargo test` in `desktop/src-tauri` too, after staging the
`build/` and `binaries/` stand-ins its build script needs
([desktop/README.md](desktop/README.md#testing)). The opt-in GPUI host stays out of
`ci.yml` and `release.yml` until #3350; verify it locally with
[desktop/src-gpui/README.md](desktop/src-gpui/README.md#verification).

### Automatic pull request checks

[Title](.github/workflows/pr-title.yml), [Commit trailers](.github/workflows/pr-commit-trailers.yml),
[PR AI usage](.github/workflows/pr-ai-usage.yml), [Arch guardrails](.github/workflows/arch-guardrails.yml)
and [UI screenshots](.github/workflows/pr-ui-evidence.yml) run on eligible pull request events.
The [contributor licence agreement](.github/workflows/cla.yml) uses
`pull_request_target` and issue comments. A workflow can fail at startup before
it creates a job, leaving no result in `gh pr checks`. Check Actions separately
and report any missing or failed run.

From the checked-out pull request branch, use the published head to look
up the matching CLA run. If there is no match, inspect the Actions history
for the branch and event before reporting coverage.

```bash
gh pr checks
gh run list --workflow cla.yml --event pull_request_target --commit "$(gh pr view --json headRefOid --jq .headRefOid)" --json conclusion,headSha,url
gh workflow list --all
gh api repos/orbyn-dev/orbyn-engineering/rules/branches/main
```

[Main red](.github/workflows/main-red.yml) watches completed CI runs on
`main`. It cannot detect a regression on a revision where nobody dispatched CI.
If a merge turns main red, the person who merged it fixes or reverts it in
the same working session. Never weaken a check or merge red.

[Real-spec smoke](.github/workflows/real-smoke.yml) and `E2E soak`
are disabled on GitHub. Check live workflow state before relying on either.
For browser coverage, see [Manual CI](#manual-ci).

### Manual CI

[CI](.github/workflows/ci.yml) runs only on manual dispatch. Check for an
existing run with the same head, base and scope first. Use the Actions UI or
`gh workflow run ci.yml --ref <branch>` for the default full run. Keep that
default for high-risk changes or uncertain impact.

For bounded, low-risk work, use `gh workflow run ci.yml --ref <branch> -f mode=affected`.
On a non-main branch, CI compares the checked-out head with its merge base
against `origin/main`. It combines the checks for all changed files with
Git mode `100644` (ordinary non-executable files).

| Path | Checks |
| --- | --- |
| `web/src/**/*.css` | Web and E2E |
| `web/src/**/*.test.ts` or `web/src/**/*.test.tsx` | Web |
| `web/e2e/**/*.spec.ts` except paths containing `perf-baseline` | Web and E2E |
| `engine-host/test/**/*.test.mjs` | Engine host |

In affected mode, any other change selects the full suite. Spec changes include
Web so type checks and lint run alongside browser tests.

To investigate web failures while iterating on a broader branch, use
`gh workflow run ci.yml --ref <branch> -f mode=diagnose-web`. This requests
Web and E2E even when the diff includes other areas. A diagnostic run never
substitutes for full verification.

Both modes fall back to the full suite on `main`, tags or a missing, ambiguous
or empty comparison. Verify the head, base and selected jobs before quoting a
result. A green run covers only the checks that ran.

The full multi-OS suite runs `Cheap checks`,
`Rust (linux)`, `Rust (macos-15)`, `Rust (windows-2022)`, `Web`, `Engine host`, `E2E`,
`Unsigned desktop build (macos-15)`, `Unsigned desktop build (windows-2022)`, and the
packaged smoke app, using the `release` Cargo profile (`ORBYN_CARGO_PROFILE` empty or
`release`). `scripts/check_ci_required_names.py` keeps each aggregate check name owned by
one non-matrix job with `if: always()`.
The Windows desktop build caches the NSIS download (`%LOCALAPPDATA%\tauri`), keyed on the Tauri CLI version.

The end-to-end suite runs in Playwright's headless shell, never your installed
Chrome. Launch the packaged app after changes to the desktop shell; a passing build
has hidden a crash on startup before.

### Local speedups

Built into `web/package.json` by default:

- **`tsgo` (`@typescript/native`)**: `npm run check` and `npm run build` run native TypeScript 7 (`tsc --noEmit`); `npm run typecheck:tsc6` stays available as the TypeScript 6 fallback.
- **ESLint `--cache`**: `npm run check` caches lint results in `web/node_modules/.cache/eslint`.

Optional Rust tools (none required; every command above works without them):

- **`sccache`**: caches compiled Rust crates across worktrees (`RUSTC_WRAPPER=sccache`).
- **`cargo-nextest`**: runs Rust tests faster in parallel using the repo's `.config/nextest.toml` (`cargo nextest run --workspace`).
- **Fast linker (`lld` / `mold`)**: speeds up Linux debug and test links via `RUSTFLAGS="-C link-arg=-fuse-ld=lld"` (or `mold`). Windows already uses `rust-lld`, and macOS uses Apple's linker.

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

- The required status check is `UI screenshots`. Only visible changes require images.
  See [automatic pull request checks](#automatic-pull-request-checks) and
  [manual CI](#manual-ci) for the scope of each result.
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

The [PR AI usage](.github/workflows/pr-ai-usage.yml) workflow fails while the section is
empty. Dependabot's pull requests are exempt. Issue forms ask the same question, with
"Human only" as an answer.

## Dependencies

Dependabot opens weekly grouped minor and patch updates for Cargo, npm and GitHub
Actions. Review them like any other change: every required check must pass. It does
not propose major versions of Cargo or npm packages: those change APIs, so they are
planned work in an issue labelled `dependencies`, done in their own pull request.
Pin GitHub Actions to a full commit SHA with the version in a comment.
