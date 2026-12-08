# Releasing

How a release is built today. Nothing here publishes: a person reviews and promotes the uploaded files.

## Jobs

- `.github/workflows/release.yml`, run by hand (`workflow_dispatch`), `release` environment.
- One job per target: macOS aarch64 and x86_64 (`app,dmg`), Windows x86_64 and aarch64 (`nsis`).
- Each job builds the bundle (including updater files when both `ORBYN_UPDATE_PUBKEY` and `TAURI_SIGNING_PRIVATE_KEY` secrets are present; see [Updates](#updates)), checks the bundle, packs the CLI, writes checksums and an inventory (`scripts/release-evidence.mjs`), and uploads a 14-day artifact.
- Installer contents are not covered by that lockfile inventory. `node scripts/installer-scan.mjs <out-dir> <installer>...` writes `installer-scan.json` with one entry per file: `scanned` (a scanner listed components, and its full BOM is kept beside the report), `incomplete` (the scanner failed or listed nothing), or `skipped` (no scanner was found, so the contents were not inspected). A skipped or incomplete installer makes the summary say `INCOMPLETE` and must not be read as clean. The release job installs syft v1.57.2 (the `anchore/sbom-action` download step, pinned by commit) and scans each updater `.tar.gz` and `-setup.exe`; syft lists nothing inside a `.dmg`, so the macOS app is covered through its `.tar.gz` and a `.dmg` is never scanned directly. Whether syft lists anything inside the NSIS installer is UNVERIFIED until a Windows run; an empty result is recorded as `incomplete`. Locally, set `ORBYN_SBOM_SCANNER` to a syft-compatible program or put `syft` on PATH.
- `ci.yml` also builds a desktop bundle (`Unsigned desktop build`) on pull requests and pushes to main; on macOS it is ad-hoc signed with the same config and verified.
- `release.yml` also has `Updater end to end (windows-2022)`, run by hand with the rest of that workflow: it runs `scripts/updater-e2e-windows.mjs`, takes no secret, publishes nothing and is not required. The
  macOS harness has no CI job and stays local. Neither job is part of `ci.yml`, so no pull request waits for one.

## What is signed

| Platform | State |
| --- | --- |
| macOS, `APPLE_SIGNING_IDENTITY` or `APPLE_CERTIFICATE` set | Refused on purpose: the job fails before it builds (`Refuse a Developer ID build` in `release.yml`). Tauri alone would sign the engine host with no entitlements, so it would crash at launch (#877), and `scripts/verify-macos-release.sh` would pass it because the seal and the ticket are valid. The split in [#2418](https://github.com/orbyn-dev/orbyn-engineering/issues/2418) has to land first. |
| macOS, no secrets (today) | Ad-hoc signed (`-`), whole bundle. Not notarized. |
| Windows | Not signed. The Azure step only reports that. No Authenticode signing exists yet. |

A local build is ad-hoc signed the same way by `scripts/sign-adhoc-macos.sh` (run it after `npm run build` in `desktop/`; it signs the whole `.app` with `-`, no hardened runtime, and verifies it). Without it a local bundle fails `codesign --verify --deep --strict` ("code has no resources but signature indicates they must be present"), because Tauri does not sign a bundle when it has no identity.

`scripts/sign-macos-release.sh` is the per-binary release signer (the host with `engine-host/entitlements.plist`, everything else with none); no release job runs it yet, and `release.yml` fails a run that has the Apple secrets rather than build one without it (`Refuse a Developer ID build`, pinned by `scripts/macos-signing-config.test.mjs`). The desktop build runs the signer's and the check's tests on the macOS leg, and `scripts/macos-signing-config.test.mjs` guards the per-binary config on every platform.

Do not wire the signer between Tauri builds. With the pinned Tauri CLI (`@tauri-apps/cli` in `desktop/package.json`), `tauri build --bundles app,dmg` and a later `tauri bundle --bundles dmg` each recreate and re-sign the `.app`, with no entitlements. A `scripts/sign-macos-release.sh` step between them, or after a single `app,dmg` build, is silently undone: the seal verifies, but the engine host has no entitlements and crashes at launch. `scripts/macos-signing-config.test.mjs` fails if `release.yml` has that shape. The split that avoids it (steps 1-6 in [#2418](https://github.com/orbyn-dev/orbyn-engineering/issues/2418); background in [#877](https://github.com/orbyn-dev/orbyn-engineering/issues/877)) has not been run: it needs a macOS runner, a Developer ID and Apple credentials. The Tauri behavior above comes from reading the dependency's source (#2418), not from a run.

In both macOS cases `codesign --verify --deep --strict` runs on the `.app` and the dmg's `.app`, and a failure fails the job.

There is no Apple Developer account, so no Developer ID and no notarization. Expect a Gatekeeper block on a downloaded Mac build and SmartScreen on the Windows installer. Tester steps: [first run on an unsigned build](setup.md#first-run-on-an-unsigned-build).

## Not built

- The hardened-runtime, `get-task-allow` and `disable-library-validation` release check that [the sign-in gate](account.md#sign-in-gate) relies on, run against a real Developer ID build: `scripts/sign-macos-release.sh` ends with `scripts/check-macos-entitlements.sh --release`, but no release job runs that signer, so CI only runs their tests on ad hoc signed stand-in bundles. Ad-hoc builds set no hardened runtime. A release run with the Apple secrets therefore fails before it builds; it does not fall through to a Developer ID build.
- Windows signing, notarization, an MSI or MSIX.

## Updates

The updater reads `ORBYN_UPDATE_PUBKEY` and `ORBYN_UPDATE_ENDPOINT` at compile time. No endpoint or key is configured, so an unsigned build has no update channel ("Updates aren't set up for this build."). The release build turns on updater files only when both `ORBYN_UPDATE_PUBKEY` and `TAURI_SIGNING_PRIVATE_KEY` exist; otherwise it builds without them. UNVERIFIED: a run of that path.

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
no SmartScreen (a loopback download carries no mark-of-the-web), one sandboxed environment reaching the
installer and the restarted app, so nothing here measures a real profile's paths, and the Windows leg
of `release.yml` is manual (`workflow_dispatch`), not a required check.

Last run: 1 Dec 2026, macOS 27 arm64 (Apple silicon), all four cases passed on real builds: happy path
(available, downloading, ready, installing; installed 0.1.1 and relaunched), wrong key and version
binding (both refused before ready, 0.1.0 kept), no update (idle).

Last run: 3 Dec 2026, Windows 11 (build 10.0.26300) x64, all four cases passed on real 0.1.0 and 0.1.1
NSIS builds: happy path (available, ready, installing; the executable and the uninstall entry report
0.1.1, a new service pid answered and the old process exited with code 0), wrong key and version binding
(both refused before ready, 0.1.0 kept), no update (idle). Both builds, the four cases and the uninstall
also completed from an empty work directory.
