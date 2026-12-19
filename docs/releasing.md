# Releasing

How a release is built today. Nothing here publishes: a person reviews and promotes the uploaded files.

## Jobs

- `.github/workflows/release.yml`, run by hand (`workflow_dispatch`), `release` environment.
- Separate platform jobs: `package-macos` for macOS aarch64 and x86_64 (`.app` built via Tauri, then per-binary signing, notarization, DMG via `scripts/pack-macos-dmg.sh`, and updater `.tar.gz` + `.sig` from the signed `.app`) and `package-windows` for Windows x86_64 and aarch64 (`nsis`). Both jobs run `scripts/voice/prepare-voice-models.sh` before `scripts/prepare-bundle.mjs` so release installers ship SHA-256 verified offline voice weights. Both jobs set `ORBYN_REQUIRE_VOICE_MODELS=1`, so `scripts/voice/stage-voice-models.mjs` fails the build if the models are missing instead of writing the placeholder; PR CI and local builds leave it unset.
- Each job builds the bundle (including updater files when both `ORBYN_UPDATE_PUBKEY` and `TAURI_SIGNING_PRIVATE_KEY` secrets are present; see [Updates](#updates)), checks the bundle, packs the CLI, writes checksums and an inventory (`scripts/release-evidence.mjs`), and uploads a 14-day artifact.
- Installer contents are not covered by that lockfile inventory. `node scripts/installer-scan.mjs <out-dir> <installer>...` writes `installer-scan.json` with one entry per file: `scanned` (a scanner listed components, and its full BOM is kept beside the report), `incomplete` (the scanner failed or listed nothing), or `skipped` (no scanner was found, so the contents were not inspected). A skipped or incomplete installer makes the summary say `INCOMPLETE` and must not be read as clean. The release job installs syft v1.57.2 (the `anchore/sbom-action` download step, pinned by commit) and scans each updater `.tar.gz` and `-setup.exe`; syft lists nothing inside a `.dmg`, so the macOS app is covered through its `.tar.gz` and a `.dmg` is never scanned directly. Whether syft lists anything inside the NSIS installer is UNVERIFIED until a Windows run; an empty result is recorded as `incomplete`. Locally, set `ORBYN_SBOM_SCANNER` to a syft-compatible program or put `syft` on PATH.
- `ci.yml` is manual (`workflow_dispatch`). When run it also builds desktop bundles on macOS and Windows
  (`Desktop build`, aggregated as `Unsigned desktop build`; on macOS the app is ad-hoc signed with the
  same config and its seal is verified), runs `scripts/smoke-app.mjs` and keeps a `bundle-<os>` artifact
  for one day, which `packaged` reuses for a signed-out-Codex smoke. Pull-request and push checks are
  separate lightweight workflows and do not build a desktop bundle.
- `release.yml` also has `Updater end to end (windows-2022)`, run by hand with the rest of that workflow: it runs `scripts/updater-e2e-windows.mjs`, takes no secret, publishes nothing and is not required. The
  macOS harness has no CI job and stays local. Neither job is part of `ci.yml`, so no pull request waits for one.

## What is signed

| Platform | State |
| --- | --- |
| macOS, all 6 Apple secrets set (`APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`) | Signed per binary with `scripts/sign-macos-release.sh` (engine host with `engine-host/entitlements.plist`, all other binaries with hardened runtime and no entitlements), notarized & stapled, then packaged into `.dmg` via `scripts/pack-macos-dmg.sh` and updater `.app.tar.gz` + version-bound `.sig` (#2418). Partial Apple secrets fail fast before building. UNVERIFIED on a live Developer ID run until an Apple Developer account is configured. |
| macOS, no secrets (today) | Ad-hoc signed (`-`), `.app` built alone and packaged into `.dmg` via `scripts/pack-macos-dmg.sh`. Not notarized. |
| Windows | Authenticode signed through Azure Artifact Signing when all six signing values are configured; otherwise unsigned with a warning. Credentials are not provisioned yet; see [Windows Authenticode signing](#windows-authenticode-signing-tracked). |

A local build is ad-hoc signed the same way by `scripts/sign-adhoc-macos.sh` (run it after `npm run build` in `desktop/`; it signs the whole `.app` with `-`, no hardened runtime, and verifies it). Without it a local bundle fails `codesign --verify --deep --strict` ("code has no resources but signature indicates they must be present"), because Tauri does not sign a bundle when it has no identity.

`scripts/sign-macos-release.sh` is the per-binary release signer (the host with `engine-host/entitlements.plist`, everything else with none); `package-macos` in `release.yml` runs it after an app-only Tauri build (`--bundles app`, `createUpdaterArtifacts: false`) and before `scripts/pack-macos-dmg.sh` and updater archiving (#2418, pinned by `scripts/macos-signing-config.test.mjs`). The desktop build runs the signer's and the check's tests on the macOS leg, and `scripts/macos-signing-config.test.mjs` guards the per-binary config and workflow split on every platform.

Do not wire the signer between Tauri builds. With the pinned Tauri CLI (`@tauri-apps/cli` in `desktop/package.json`), `tauri build --bundles app,dmg` and a later `tauri bundle --bundles dmg` each recreate and re-sign the `.app`, with no entitlements. `scripts/macos-signing-config.test.mjs` fails if `release.yml` has that shape. The Developer ID path is UNVERIFIED on a real Apple account until credentials are provisioned.

In both macOS cases `codesign --verify --deep --strict` runs on the `.app` and the dmg's `.app`, and a failure fails the job.

## Windows Authenticode signing (tracked)

The `package-windows` job signs the Windows binaries and NSIS installer with Azure Artifact Signing (formerly Azure Trusted Signing) through Tauri's `bundle.windows.signCommand` (`artifact-signing-cli -e <endpoint> -a <account> -c <profile> -d "Orbyn Engineering" %1`, pinned to `artifact-signing-cli` 0.12.0). The signing CLI does not search `PATH` for these tools: on an arm64 runner it may not find the default x64 SDK path either, so the job locates the Windows SDK's `signtool.exe` (preferring the host architecture) and Azure CLI's `az.cmd`, exports `SIGNTOOL_PATH` and `AZURE_CLI_PATH` for subsequent steps, and scopes the Azure secret values to the configuration-check and Windows build steps. The signing path runs only when the signing configuration is complete:

| Name | Kind | Value |
| --- | --- | --- |
| `AZURE_CODESIGN_ENDPOINT` | repository variable | Azure Artifact Signing account endpoint (`https://...`) |
| `AZURE_CODESIGN_ACCOUNT` | repository variable | Azure Artifact Signing account name |
| `AZURE_CODESIGN_PROFILE` | repository variable | Certificate profile name |
| `AZURE_TENANT_ID` | secret | Entra ID tenant ID |
| `AZURE_CLIENT_ID` | secret | App registration client ID |
| `AZURE_CLIENT_SECRET` | secret | App registration client secret value |

When none of the six is set, the job warns and builds the unsigned installer as before. When only some are set, it fails before building. When all six are set, it installs the pinned signing CLI, locates `signtool.exe` from the Windows SDK and `az.cmd` from Azure CLI, exports `SIGNTOOL_PATH` and `AZURE_CLI_PATH` for the signing CLI, passes the `signCommand` to the Tauri build, and verifies the installer with `$env:SIGNTOOL_PATH verify /pa /all`. The Azure values are scoped to the configuration-check and Windows build steps, not the whole job. **The credentials are not provisioned yet: this is explicitly tracked by issue #3810 and by [docs/handoff.md](handoff.md#what-the-owner-must-supply). The signed Windows path is UNVERIFIED until a release run has those values.**

There is no Apple Developer account, so no Developer ID and no notarization. Expect a Gatekeeper block on a downloaded Mac build and SmartScreen on the Windows installer. Tester steps: [first run on an unsigned build](setup.md#first-run-on-an-unsigned-build).

## Offline voice models

Binary `.onnx` weights are never committed to Git. Packaging is split between release builds and CI/dev builds:

- **Release builds (`.github/workflows/release.yml`):** Both `package-macos` and `package-windows` run `scripts/voice/prepare-voice-models.sh --dest desktop/src-tauri/resources/models/voice` before `npm run prepare-bundle`. The script downloads the default packs pinned in `scripts/voice/voice-models-manifest.json` (`silero-vad-v5` and `sherpa-zipformer-en-int8`) over HTTPS and verifies every file's SHA-256 digest before moving it into place. `scripts/prepare-bundle.mjs` (via `scripts/voice/stage-voice-models.mjs`) copies those files (or `$ORBYN_VOICE_MODELS_DIR` if set) into `build/models/voice/`, which Tauri bundles to `Contents/Resources/models/voice/` (macOS) and `<app>/models/voice/` (Windows).
- **PR CI and local `--dev` builds:** Without downloaded weights present, `scripts/voice/stage-voice-models.mjs` writes a `build/models/README.txt` placeholder so Tauri's `../../build/models` resource entry always resolves without downloading ~75 MB of weights during pull-request checks.
- **macOS signing:** `scripts/sign-macos-release.sh` and `scripts/sign-adhoc-macos.sh` scan `Contents/Resources/models` alongside `Contents/Resources/sdk` and sign any Mach-O `.dylib` or `.so` files (with no entitlements) before sealing the outer `.app` bundle; when only `.onnx` weights or `README.txt` are present, the scan is a clean no-op.

## Not built

- A live Developer ID release run exercising the hardened-runtime, `get-task-allow` and `disable-library-validation` release check (`scripts/sign-macos-release.sh` -> `scripts/check-macos-entitlements.sh --release`): `package-macos` wires the split pipeline (#2418), but without an Apple Developer account only ad-hoc runs and unit tests on stand-in bundles have executed so far. Partial Apple secrets fail fast before building.
- A live Windows Authenticode signing run (the gated step is wired above, but its six signing values are not provisioned), notarization, an MSI or MSIX.
- The opt-in `desktop/src-gpui` GPUI/RSCode host and `Orbyn IDE.app`: it is excluded from the root workspace, `ci.yml` and `release.yml`; its workspace/CI decision and remaining Windows/signed-installer verification are tracked by #3350 (see [desktop/src-gpui/README.md](../desktop/src-gpui/README.md#workspace-ci-and-release-decision)).

## Updates

The updater reads `ORBYN_UPDATE_PUBKEY` and `ORBYN_UPDATE_ENDPOINT` at compile time. No endpoint or key is configured, so an unsigned build has no update channel ("Updates aren't set up for this build."): the API reports `app.unconfigured: true` with `blocked_reason: "This build has no update channel."` from the first status, and `error` stays empty. Empty repository variables count as unset; the shell asks the updater only when both a non-empty key and a parseable http(s) endpoint exist. The release build turns on updater files only when both `ORBYN_UPDATE_PUBKEY` and `TAURI_SIGNING_PRIVATE_KEY` exist; otherwise it builds without them. UNVERIFIED: a run of that path.

`tauri.conf.json` sets `plugins.updater.requireSignedVersion`, so the app only accepts a release
whose artifact signature names the version the endpoint announced. The endpoint response is not
signed, and without that binding a compromised endpoint could pair an older, validly signed
artifact with a higher version and force a downgrade. Two consequences for releases:

- Every release users can still update from must be signed by a Tauri CLI that records the version
  in the signature's trusted comment. Re-sign and re-publish anything signed before that.
- A release whose signature carries no version, or another version, is refused: the shell reports
  `app_update_failed` and never offers the download as ready.

## Release notes

The notes are written when a release is made. Two account changes the next one has to say, so they
reach people who already have a build:

- **No last seen.** Device rows do not say when a device was last seen, and `AccountDevice` has no
  `last_seen`: the Engine's `Device` has none, so nothing is stored, synced or shown for it
  ([account.md](account.md)).
- **Sign-up makes no live account before the emailed code, and never replaces one.** The password step
  only asks for one; the emailed code is what makes the account, and a sign-up for an address that
  already has an account ends as a wrong code, with that account untouched
  ([the threat model](account-threat-model.md)).

## Not yet verified on a real machine

Each item is UNVERIFIED: only CI has run.

- UNVERIFIED: `orbyn://` links open the app on macOS and Windows.
- UNVERIFIED: keep-awake (`caffeinate`, `SetThreadExecutionState`).
- UNVERIFIED: notifications in WKWebView and WebView2.
- UNVERIFIED: macOS Screen Recording, Accessibility and folder access are re-granted after an update.
- UNVERIFIED: Gatekeeper behaviour with the ad-hoc signed bundle on current macOS (Open Anyway, or "damaged").
- UNVERIFIED: SmartScreen on a Windows installer that arrived through a browser, which is the only way it
  gets a mark-of-the-web. The updater's own download over https is not exercised end to end either (the
  local harness serves loopback `http`), and the WebView2 bootstrapper is never needed on a machine that
  already has WebView2.

## The updater end to end

The updater has a local harness per platform (issue #515): `scripts/updater-e2e-macos.mjs` and
`scripts/updater-e2e-windows.mjs`, with their pure helpers in `scripts/updater-e2e-lib.mjs`. Each builds
two throwaway releases (`0.1.0` and `0.1.1`) with a generated minisign key pair, serves `latest.json`
and the update artifact from a loopback server (fixed port 47155, since the endpoint is compiled in;
`ORBYN_UPDATER_E2E_PORT` overrides it), installs `0.1.0` into a sandbox, and covers the happy path, a
wrong-key signature, a version-binding mismatch and a no-update answer. Neither needs the release key,
the endpoint or a certificate.

macOS (`scripts/updater-e2e-macos.mjs`): arm64 only. The test apps carry a throwaway bundle identifier
(`com.kinqsradio.orbyn.engineering.updater-e2e`): the single-instance plugin keys a fixed `/tmp` socket
on the identifier, so with the real identifier any installed Orbyn app would swallow every launch. Its
limits: throwaway keys; loopback `http` through `dangerousInsecureTransportProtocol` (the production
build uses https); a debug-assertions service so `ORBYN_DEV_DISABLE_PERSON_KEY` bypasses the person-key
gate (the gate itself is not exercised); an ad hoc signed bundle, so Gatekeeper and Developer ID
notarization are not exercised; and the relaunch uses Tauri's direct-spawn fallback because
LaunchServices would drop the sandbox environment, so the preferred LaunchServices restart is not
exercised.

Windows (`scripts/updater-e2e-windows.mjs`): x64 only, and the same four cases against the NSIS build.
The differences it has to handle: the app is a per-user NSIS install, not a bundle, so each case
installs `0.1.0` silently into a directory of its own with `/S /D=`, because the installer otherwise
reuses the directory it remembers under `HKCU\Software\<publisher>\<product>` and a leftover uninstall
entry makes it exit 0 without installing anything (both probed); the updater artifact is the
`-setup.exe` itself, not a zip, so the plugin writes the raw installer to a temp `.exe` and runs it;
`Update::install` hands over with `/P /UPDATE /R` and `std::process::exit(0)`, so a case watches its own
process exit with code 0 and then waits for the installer to replace the program; the installed version
is the executable's PE version resource plus the uninstall entry's `DisplayVersion`; a relaunch is
`taskkill` and a process table rather than signals, and it is witnessed by a new service pid in
`service.json`, since the restarted copy can leave the process table before a poll sees it. It also runs
unsigned, which is enough: the updater verifies the minisign signature over the artifact, not the
installer's Authenticode signature, so the throwaway NSIS build exercises the same assertions the
release path does. Its limits: throwaway product name and identifier, throwaway keys, loopback `http`
through `dangerousInsecureTransportProtocol`, the debug-assertions service profile, no Authenticode and
no SmartScreen (a loopback download carries no mark-of-the-web), on a non-elevated machine one sandboxed environment reaches the installer and the
restarted app; on an elevated runner (GitHub windows-2022 runs as administrator with UAC off)
NSIS RunAsUser restarts the app through CreateProcessWithTokenW, whose NULL environment comes
from the user profile, so the harness writes the case's sandbox ORBYN_* variables into the user
profile for the relaunch and restores them afterwards; the app's other profile paths stay real,
so nothing here measures a real profile's paths, and the Windows leg
of `release.yml` is manual (`workflow_dispatch`), not a required check.

What these checks need, and what they do not cover: `updater-e2e-macos.mjs` builds its two throwaway
apps with `npm run build` in `desktop/` (Tauri; a local Rust build, macOS arm64 only) and does not
accept a prebuilt app; `updater-e2e-windows.mjs` builds its NSIS apps locally on Windows x64.
`scripts/smoke-app.mjs [bundle-root]` installs and drives an already-built bundle (default
`desktop/src-tauri/target/<profile>/bundle`, `ORBYN_CARGO_PROFILE`; `ORBYN_SMOKE_CODEX_BIN` names an
optional signed-out Codex). `smoke-app-install.mjs` resolves the installed executable and the other
`smoke-app-*.mjs` modules are its helpers. None of this exercises Repair/Recheck, a real update
channel, Gatekeeper/SmartScreen, Developer ID/notarization, or a clean-machine install: those need a
signed release or a clean machine and remain open on #3534. A host that allows only remote Rust
builds and has no prebuilt bundle cannot run these local packaged-app checks; build on macOS arm64
where a local desktop build is allowed.

Last run: 1 Dec 2026, macOS 27 arm64 (Apple silicon), all four cases passed on real builds: happy path
(available, downloading, ready, installing; installed 0.1.1 and relaunched), wrong key and version
binding (both refused before ready, 0.1.0 kept), no update (idle).

Last run: 3 Dec 2026, Windows 11 (build 10.0.26300) x64, all four cases passed on real 0.1.0 and 0.1.1
NSIS builds: happy path (available, ready, installing; the executable and the uninstall entry report
0.1.1, a new service pid answered and the old process exited with code 0), wrong key and version binding
(both refused before ready, 0.1.0 kept), no update (idle). Both builds, the four cases and the uninstall
also completed from an empty work directory.

The `Updater end to end (windows-2022)` job in `release.yml` failed in the 15 Dec 2026 run on an older
main; no successful CI run of that job is recorded.
