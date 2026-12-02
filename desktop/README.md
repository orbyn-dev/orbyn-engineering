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

## Contract

- It runs `orbynd` with `--parent-stdin` and talks to it over that process's
  stdin and stdout. The product UI calls the shell in three places only: `crew_presence`, which
  shows the native dialog for approving one held Crew command
  (`src/presence.rs`); `person_key`; and `pick_folder`, which shows the native folder
  dialog and returns the chosen path or null (`src/folder_picker.rs`).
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

## Consumers

People, through the installed app. Nothing in this repository imports it.

## Testing

`cargo test` in `src-tauri` runs the shell's unit tests with no window. The approval dialog
itself cannot run there; try it by hand in a built app (`npm run dev` in `desktop`) with a held
command. A fresh checkout needs `build/ui`, `build/library` and placeholder
`src-tauri/binaries/orbynd-<target>` and `orbyn-<target>` files (all ignored by Git) before it
compiles; `npm run prepare-bundle` makes the real ones.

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
  `cargo test --workspace` does not build it. CI's desktop jobs do, on macOS and
  Windows.
