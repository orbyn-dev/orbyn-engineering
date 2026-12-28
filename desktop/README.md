# desktop

The thin Tauri 2 shell. It starts `orbynd`, loads the bundled UI and does only
what the operating system must do: windows, menus, tray, links, file dialogs and
app updates. Its rules are in
[docs/architecture.md](../docs/architecture.md#desktop-shell).

## Building the app

`npm run dev` and `npm run build` need Node 22 from [nodejs.org](https://nodejs.org), not Homebrew's Node. For a development build without the engine host, using the Rust drivers only, set `ORBYN_NO_ENGINE_HOST=1` for `npm run dev` only; release builds always include the engine host.

```sh
ORBYN_NO_ENGINE_HOST=1 npm run dev
```

On Windows, set `ORBYN_NO_ENGINE_HOST=1` in the environment before running the dev command.

### Local macOS signing

`npm --prefix desktop run build:macos` builds and signs both `Orbyn Engineering.app` and `Orbyn Computer Use.app`. When `ORBYN_MACOS_SIGNING_IDENTITY` is unset, it uses ad-hoc (`-`) signing, which changes the app's code-directory hash on every rebuild and causes macOS to reset Keychain ACLs and permissions.

To keep Keychain ACLs intact across local rebuilds without an Apple Developer account:

1. Open **Keychain Access**, then choose **Keychain Access** -> **Certificate Assistant** -> **Create a Certificate…**
2. Set **Name** to `Orbyn Local Dev`, **Identity Type** to **Self-Signed Root**, and **Certificate Type** to **Code Signing**, then create it in your login keychain (or run `scripts/macos/make-dev-signing-cert.sh`).
3. Build with that certificate:

```sh
ORBYN_MACOS_SIGNING_IDENTITY="Orbyn Local Dev" npm --prefix desktop run build:macos
```

## Computer Use on macOS

The local installer places `Orbyn Computer Use.app` beside Orbyn Engineering in
`/Applications`. Opening the helper from Finder opens Orbyn Engineering. Choose
Guide Only or Controlled in Orbyn Engineering. If macOS asks for Accessibility or
Screen Recording access, select **Orbyn Computer Use** in Applications.

To check permissions without starting a session or capturing the screen, run

```sh
"/Applications/Orbyn Computer Use.app/Contents/MacOS/orbyn-computer-use" --self-check
```

macOS can attribute a command-line check to Terminal. For the helper’s own
grants, use the Computer Use permissions panel in Orbyn Engineering.

## Contract

- It runs `orbynd` with `--parent-stdin` and talks to it over that process's
  stdin and stdout. `src-tauri/src/main.rs` exposes 22 IPC commands across five groups:
  - **Product UI (5):** `crew_presence` (`src/presence.rs`), `person_key`
    (`src/person_key.rs`), `pick_folder` (`src/folder_picker.rs`), `save_run_page`
    and `reveal_saved_run_page` ([below](#saving-a-crew-run-page),
    `src/run_page_save.rs`).
  - **Startup loader (3):** `restart_core`, `show_core_log`, `quit_core` (startup
    loader document only).
  - **Snapshot (6):** `snapshot_state`, `snapshot_configure`, `snapshot_capture`,
    `snapshot_take`, `snapshot_discard`, `snapshot_setup` (`src/snapshot/commands.rs`).
  - **Quick launcher and menubar (6):** `quick_launcher_state`,
    `quick_launcher_configure`, `quick_launcher_setup`, `quick_launcher_open`,
    `quick_launcher_hide`, `menubar_action` (`src/quick_launcher/mod.rs`).
  - **Window frame (2):** `window_menu_run`, `window_set_maximize_rect`
    (`src/window_frame.rs`).
- It answers Crew's page checks (`src/browser/`). A check that asks for the status only
  reads it with one plain HTTP request to the loopback address: no webview opens and no
  profile folder is made. A check that asks for an image loads the page in a hidden
  webview with a profile folder or non-persistent data store of its own, and answers with
  the status of that same navigation and a PNG at the viewport the check named (1280x800
  today). The snapshot width is asked for in points divided by the window's backing scale,
  so the image is exactly the viewport in pixels on a Retina display too. Windows and macOS
  today; every other target registers no browser with the service, so those checks stay
  `skipped`.
  On macOS, a WebKit content rule list compiled for each job blocks every request except plain http(s) to loopback (the whole 127.0.0.0/8, `localhost` or `[::1]`); local `data:` and `blob:` resources still render. A job whose list cannot be prepared answers with an error and loads nothing. Windows still checks document navigations only, so a loopback page's images, scripts, stylesheets, fetches and XHR may still go elsewhere there. Follow-up (not built, owner Luan or Eng 3 with a Windows build check): a WebView2 `WebResourceRequested` filter that blocks every request except loopback, as macOS does. The page lays out at the display's device pixel ratio (2 on a Retina display) while the PNG is 1280x800 pixels. A window creation that never returns keeps the window until the app exits.
- The product UI comes from `build/ui`, which `npm run prepare-bundle` fills.
  `loader/index.html` is the embedded startup page, the only document allowed to
  call `restart_core`. The product UI restarts the service through the service's
  `restart_service` shell action instead. A service that crashes is started again
  once by itself (`src/restart_policy.rs`).

## Saving a Crew run page

Built on both the host and web sides: Save as file, Show in folder and the error line
(frames `runpage-publish-menu`, `runpage-published`, `runpage-publish-error`) are built and
tested in `web/src/features/crew/runpage/`. The page builds the HTML text; the shell shows the system save
dialog and writes it. Only the product document's main window may call either command, and a page reaches a save dialog or
the file manager through these two commands only (no dialog or opener capability is granted).

`save_run_page` takes `{ name: string, contents: string }`:

- The dialog is titled "Save run page", filters to HTML, pre-fills nothing but a plain suggested file name made from
  `name` (separators, `..`, control characters and Windows-reserved characters removed, at most 100 characters, `.html`
  forced; an empty name becomes `run-page.html`), and remembers the last folder.
- Answers `"<chosen absolute path>"` once the file is written, or `null` when the person cancelled (nothing written).
  A path chosen without an extension gets `.html`.
- `contents` is UTF-8 text of at most 8 MiB (8388608 bytes), else `too_large` before any dialog opens.
- The write goes to a temporary file beside the target and is renamed into place, so a failure leaves any older file as it
  was and no partial file.
- A failure rejects with `{ "code": "forbidden" | "unavailable" | "too_large" | "write_failed", "reason": string }`.
  `forbidden`: not the product main window. `unavailable`: the dialog could not open. `write_failed`: `reason` is the
  operating system's text (for example `Permission denied (os error 13)`), one line, at most 200 characters, with the
  chosen path, its folder and the file name replaced by `…`, so no username or folder leaks; the page already knows the path
  it chose. Reasons for the other codes are fixed English sentences.

`reveal_saved_run_page` takes `{ path: string }` and answers `null` after showing the file in Finder, Explorer or the
file manager. Only a path this process returned from `save_run_page` (the last 16) is accepted. It rejects with one of the
bare strings `"forbidden"`, `"unknown_path"` (never saved by this process, or evicted), `"missing"` (the file is gone) or
`"unavailable"` (the file manager did not open). The page can never reveal a path it names itself.

The save dialog and the file-manager reveal cannot run in unit tests; the name, size cap, error shape, path allowlist and
atomic write are unit-tested in `src/run_page_save.rs`, and the dialog and reveal need a by-hand try in a built app.

## Consumers

People, through the installed app. Nothing in this repository imports it.

## Testing

`cargo test` in `src-tauri` runs the shell's unit tests with no window. The approval dialog
itself cannot run there; try it by hand in a built app (`npm run dev` in `desktop`) with a held
command. A fresh checkout needs `build/ui`, `build/library`, `build/sdk` and placeholder
`src-tauri/binaries/orbynd-<target>`, `orbyn-<target>` and `orbyn-engine-host-<target>`
files (all ignored by Git) before it compiles (`tauri.conf.json`,
`scripts/check-desktop-assets.mjs`); `npm run prepare-bundle` makes the real ones. On
Windows the three placeholders end in `.exe` (`orbynd-<target>.exe`, and so on), as
`scripts/prepare-bundle.mjs` stages them; without the suffix the build stops, reporting
that `binaries/orbynd-<target>.exe` does not exist.

Hidden `menubar` and `quick-launcher` overlay WebViews are destroyed 12 minutes after they were
hidden (`OVERLAY_IDLE_TIMEOUT` in `src-tauri/src/quick_launcher/overlays.rs`) and recreated on
the next open. The unit tests cover the hidden-timeout state rules, active-state preservation,
recreation reset and the main-thread dispatch/visibility guard. Live WebView process RSS before
and after eviction needs a built app and was not measured by the unit suite.

### Running the shell unbundled

`npm run dev` in `desktop` prepares the bundle and runs `tauri dev`. To start a
bare binary instead, run `npm run prepare-bundle` first: a debug `cargo run`
finds `build/` by itself, from the executable's ancestors or through
`CARGO_MANIFEST_DIR` when the target directory is outside the repository. A
release binary has no such fallback and must be bundled (`npm run build`).

The page-check rules (`src/browser/`) are tested without a webview: loopback refusal, the
network guard's rule list, the redirect rule, the status read, the image limit and its size,
the profile folder, and the answer's shape. The capture itself needs a real WebView2 or
WKWebView window, so it is checked by hand: serve a loopback page that answers 200, run the app with a
`screenshot_only` page check pointing at it, and read the image the service kept in the
run's evidence. The 200 matters: a 404 is captured too, but the check is `Fail` before the
image is kept, so only a page that answers 2xx shows the success path and the image a
person is meant to inspect. A page that opens a script dialog as it loads (`alert`) is
worth checking the same way: the dialog is accepted rather than shown, so the check still
answers inside its limit. The macOS capture path was run once by hand on a Retina Mac with a stand-in service
(a page answering 200 and one answering 404 each gave a 1280x800 PNG; an off-machine `https` address was
refused). A loopback redirect, a redirect off this machine and an attachment were run too. A dialog, a second navigation and a real Crew run have not been run.

## Known limitations

- `src-tauri` is outside the root Cargo workspace, so the root
  `cargo test --workspace` does not build or test it. `ci.yml`'s desktop jobs would, on
  macOS and Windows, but that workflow is disabled on GitHub
  ([CONTRIBUTING.md](../CONTRIBUTING.md#checks)), so nothing runs these tests
  automatically: run `cargo test` in `src-tauri` yourself.
