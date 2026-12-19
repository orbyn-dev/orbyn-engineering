# Setup on macOS and Windows

> Public product-line documentation lives at [orbyn-doc](https://github.com/orbyn-dev/orbyn-doc), and open-source design frames and briefs live at [orbyn-designs](https://github.com/orbyn-dev/orbyn-designs).

Install **Node.js 22** (`>=22.22.2 <23`, matching `.nvmrc`, `web/package.json`, and `engine-host/package.json`), npm 11.4.0, Rust 1.90 or later with [rustup](https://rustup.rs/),
Git and the [GitHub CLI](https://cli.github.com/). For native builds, install the
platform tools in [Tauri's prerequisites](https://v2.tauri.app/start/prerequisites/)
(Xcode Command Line Tools on macOS; MSVC build tools and WebView2 on Windows).
Use Terminal on macOS or PowerShell on Windows. Install the npm version pinned by
`web/package.json`. On macOS:

```bash
npm install --global npm@11.4.0
```

In PowerShell on Windows:

```powershell
npm.cmd install --global npm@11.4.0
```

If PowerShell blocks `npm.ps1`, use `npm.cmd` in place of `npm` in every command
below (and `npx.cmd` in place of `npx`). See [troubleshooting](#when-something-fails).
Check the tools in a new terminal:

```text
node --version
npm --version
rustc --version
cargo --version
git --version
gh --version
```

## Clone and install

In either shell:

```bash
git clone https://github.com/orbyn-dev/orbyn-engineering.git
```

The repository's `.gitattributes` keeps stylesheets at LF line endings, including
on Windows with `core.autocrlf=true`; no clone option or Git configuration change
is needed. Then:

```text
cd orbyn-engineering
cd web
npm ci
npm run test:e2e:install
```

The last command downloads Playwright's headless shell into `web/node_modules`.
The app and tests do not need an engine login for the mock API.

## Run with the mock

From `web`:

```text
npm run dev
```

Open the URL Vite prints (normally `http://localhost:5273`). Stop it with Ctrl+C.

## Run with the real service

From the repository root, select this checkout's own Cargo target and start the
service. Leave this terminal open. On macOS:

```bash
export CARGO_TARGET_DIR="$(git rev-parse --show-toplevel)/target"
cargo build -p orbynd
cargo run -p orbynd --bin orbynd -- serve --data-dir target/setup-data
```

In PowerShell:

```powershell
$env:CARGO_TARGET_DIR = Join-Path (git rev-parse --show-toplevel) 'target'
cargo build -p orbynd
cargo run -p orbynd --bin orbynd -- serve --data-dir target/setup-data
```

Development data stays in this checkout's ignored `target/setup-data`. The service
prints JSON with a `url` and `token`. In a second terminal, from
`web`, set `ORBYN_API` to that **url** and start Vite. On macOS:

```bash
export ORBYN_API='http://127.0.0.1:PORT'
npm run dev
```

In PowerShell:

```powershell
$env:ORBYN_API = 'http://127.0.0.1:PORT'
npm run dev
```

Replace the example with the service's actual URL. Open Vite's printed URL with
`?token=TOKEN` appended, substituting the token from the service output, for
example `http://localhost:5273/?token=TOKEN`. Keep the token private. Stop both
processes with Ctrl+C. To return to the mock in that terminal, unset `ORBYN_API`
(`unset ORBYN_API` on macOS, `Remove-Item Env:ORBYN_API` in PowerShell).

## Checks

From `web`, after installing dependencies and the headless shell, clear the real
API setting before running the mock spec. On macOS:

```bash
unset ORBYN_API
```

In PowerShell:

```powershell
Remove-Item Env:ORBYN_API -ErrorAction SilentlyContinue
```

Then run:

```text
npm run -s check
npm test
npx playwright test e2e/workspace.spec.ts
```

The example E2E uses the mock and requires port 5274. To run a real-service spec,
build the service from the root with the private target selected above:

```text
cargo build -p orbynd --bin orbynd
```

On Windows, from the repository root, set the executable path in the PowerShell
session that will run the test:

```powershell
$env:ORBYN_BIN = Join-Path (git rev-parse --show-toplevel) 'target/debug/orbynd.exe'
```

Then, from `web`, run a specific real-service spec:

```text
npx playwright test e2e/real/settings-search.spec.ts
```

See [contributor checks](../CONTRIBUTING.md#checks) for the Rust checks and the
required PR checks. The real-service fixture creates symbolic links; Windows
needs permission to create them (for example, Developer Mode). A single example
spec does not replace the full E2E suite.

## Unsigned desktop build

From the repository root, select its private `target` as above, then:

```text
cd desktop
npm ci
npm run prepare-bundle
```

This builds the web UI and service and fetches the pinned skills library; it needs
network access. `npm ci` in `web` must already have completed. Build an unsigned macOS
app bundle from `desktop`:

```bash
npx tauri build --bundles app
```

Or build an unsigned Windows installer from `desktop` in PowerShell:

```powershell
npx tauri build --bundles nsis
```

Tauri's `beforeBuildCommand` checks the effective `build.frontendDist` before
native compilation, including platform JSON configuration and `--config`
overrides. It must be a relative directory containing a nonempty `index.html`.
The repository default, `../../build/ui`, is already safe. In a separate local
build configuration, keep the path relative to that build's `desktop/src-tauri`
directory; an absolute Windows drive path such as `C:/work/orbyn/build/ui` can be
parsed as a URL and embed no UI assets. Leave the preflight hook enabled.

After preparing the bundle, run `node ../scripts/check-desktop-assets.mjs` from
`desktop` to check the default configuration alone. For custom builds, use
`npx tauri build --config <local-config.json> --bundles nsis` so Tauri passes the
actual merged override to the hook. Direct Cargo builds do not run this CLI hook.
Before sharing a test package, launch it with an isolated application identity
and profile and confirm that the native window renders the product UI. Service
readiness and the packaged smoke tests alone do not establish that the UI rendered.
Do not change the installed app or its data, and do not start a provider run.

### Optional local voice models and macOS privacy permissions

- **Staging offline voice models locally (optional):** Pull-request CI and default local builds stage a `build/models/README.txt` placeholder so you do not need to download ~75 MB of `.onnx` weights. To bundle or test Built-in Streaming Voice locally, run:

  ```bash
  bash scripts/voice/prepare-voice-models.sh
  ```

  This downloads the pinned Silero VAD and `sherpa-onnx` English Zipformer int8 packs into `desktop/src-tauri/resources/models/voice` (ignored by Git) and verifies every file against `scripts/voice/voice-models-manifest.json`. Pass `--bilingual` to include the optional ZH+EN pack, or set `ORBYN_VOICE_MODELS_DIR` to point `scripts/prepare-bundle.mjs` at a pre-populated directory. At runtime, `ORBYN_VOICE_MODEL_DIR` overrides the voice model search path.
- **macOS privacy permissions:** Optional desktop plugins never prompt directly for OS grants; the macOS permission guide inspects current grant status and opens the relevant System Settings panes when needed:
  - `Privacy_Microphone` (System Settings → Privacy & Security → Microphone): required for Built-in Streaming Voice capture.
  - `Privacy_ScreenCapture` (System Settings → Privacy & Security → Screen & System Audio Recording): required for Snap Shot and Computer Use `(Beta)`.
  - `Privacy_Accessibility` (System Settings → Privacy & Security → Accessibility): required for Computer Use `(Beta)` input/inspection and optional Snap Shot accessible text.

## Developer tools for technical testers

Ordinary release and `ci-release` builds omit the webview inspector and the native
Toggle Developer Tools menu item and shortcut. Debug builds (`npx tauri dev`)
retain them automatically.

After preparing the bundle as above, technical testers can deliberately opt in
when building a release from `desktop`:

```bash
# macOS
npx tauri build --features devtools --bundles app
```

```powershell
# Windows
npx.cmd tauri build --features devtools --bundles nsis
```

The Cargo feature forwards to `tauri/devtools`; it is off by default. The app has no
runtime setting or switch of its own. Leave `--features devtools` out of normal
release builds and label tester packages accordingly. In an opted-in build, use
View > Toggle Developer Tools (`Alt+Cmd+I` on macOS, `Ctrl+Shift+I` on Windows).

Disabling the inspector does not prevent hostile script already in the product
origin from invoking its allowed shell commands. Runtime window/origin checks and
the native approval dialog remain required.

## First run on an unsigned build

Builds we distribute are not signed with a Developer ID or an Authenticode certificate yet (the Windows Authenticode step is wired but its credentials are not provisioned), so the first run needs one
approval. Copy these two lines into the release notes:

- **macOS:** right-click the app and choose Open, or approve it under System Settings > Privacy & Security > Open Anyway.
  If macOS says the app is damaged, run `xattr -dr com.apple.quarantine "/Applications/Orbyn Engineering.app"` once.
- **Windows:** when "Windows protected your PC" appears, choose More info, then Run anyway.

Crew runs on macOS and Linux (`#2971`, Landlock/`bwrap`); Windows later.

Unsigned builds have no update channel yet, so install a newer build over the old one to update. Sign-in to an Orbyn
account stays off in these builds (see the [account sign-in gate](account.md#sign-in-gate)).

## When something fails

- **PowerShell blocks `npm.ps1`:** use `npm.cmd` (and `npx.cmd`) for the commands
  above; these do not require changing the execution policy. Alternatively, if
  your machine's policy permits it, run
  `Set-ExecutionPolicy -Scope CurrentUser RemoteSigned`, then retry `npm`.
- **Port in use:** Vite can choose another port for development; use its printed
  URL. Playwright requires 5274 and refuses an existing server. Stop only a
  process you own, or free that port before rerunning.
- **Headless browser missing:** run `npm run test:e2e:install` from `web` again
  after `npm ci`. Use Playwright's shell, not an installed browser.
- **Shared Cargo target:** select this checkout's `target` in every terminal as
  shown above; do not run two checkouts against a writable target. If artifacts are
  suspect, follow [the recovery steps](../CONTRIBUTING.md#keep-cargo-artifacts-private-to-each-worktree).
- **Low disk space:** the browser, Rust targets and desktop bundle need space.
  Free space in artifacts you own before retrying; do not remove another worktree's
  outputs.
- **Windows paths or PowerShell:** run the PowerShell commands in PowerShell, not
  `cmd`; quote paths containing spaces. Start a new terminal if an installed tool
  is not on `PATH`, and check the platform prerequisites above.
