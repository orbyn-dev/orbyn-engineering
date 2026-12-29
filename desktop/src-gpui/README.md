# `desktop/src-gpui` — Opt-in GPUI Desktop Host

`desktop/src-gpui` is an independent, opt-in GPUI / RSCode desktop host crate
living beside `desktop/src-tauri` for Orbyn Engineering ADE ↔ IDE mode (`#3335`).
`desktop/src-tauri` remains the default desktop shell and is not modified by this
crate.

## Architecture

- **Workspace switching (`src/layout.rs`)**. Chat occupies the content area below
  the 38 px title bar. Code parks Chat at zero size with the same webview ID.
  The host ignores legacy dock requests and leaves Mod+L to the editor.
  Mod+Alt+E switches workspaces.
- **Origin-guarded 2-command bridge (`src/bridge.rs`)**: `OrbynOriginGuard`
  accepts only exact loopback `http` origins (`127.0.0.1`, `localhost`, `[::1]`)
  on `orbynd`'s port, replacing RSCode's Windows `HOST_SITE` filter for
  `OrbynWebview` and blocking external or `vscode-webview://` origins.
  `BridgeDispatcher` exposes strictly `"person_key"` and `"crew_presence"`.
- **Loopback `orbynd` IDE client (`src/orbynd_client.rs`)**: Calls
  `/api/ide/{status,mode,open,handoff}` over loopback `http` with
  `Authorization: Bearer <token>` and never sends `x-orbyn-person`.
- **Launch environment (`src/config.rs`)**: Passes only
  `ORBYN_IDE_MODE=1` and `ORBYN_IDE_HOST=rscode-gpui` to `orbynd`; `person_key`
  never enters environment variables.

## Regenerating Canonical Orbyn IDE Themes

`themes/orbyn-{light,dark,dim}.json` are generated directly from
`web/src/styles/tokens.css` (paired with `Geist` UI and `JetBrains Mono` code
typography):

```bash
node web/scripts/ide/export-ide-themes.mjs --out desktop/src-gpui/themes
```

## Self-Contained macOS Bundle (`Orbyn IDE.app`)

End users launch `Orbyn IDE.app` directly with **zero manual installs** — no
Zig, Bun, or VS Code installation is required on the user's machine. Zig, Bun,
and the VS Code `1.150.0` checkout are build-time and packaging inputs only;
`bundle-macos.sh` embeds `rscode`, `orbynd`, `bun`, the ADE web bundle, Orbyn
IDE themes, `NOTICE.txt`, and runtime extension-host assets into a single
self-contained macOS `.app` bundle.

Package `Orbyn IDE.app` in one command from the repository root using a built
[`orbyn-dev/rscode` (`feat/orbyn-ade-ide-host`)](https://github.com/orbyn-dev/rscode/tree/feat/orbyn-ade-ide-host)
checkout:

```bash
RSCODE_DIR=/path/to/rscode \
VSCODE_SRC=/path/to/vscode-1.150.0 \
desktop/src-gpui/scripts/bundle-macos.sh
```

The script writes `Orbyn IDE.app` to `desktop/src-gpui/target/bundle` (override
with `OUT_DIR` or `--out-dir`), builds `target/debug/orbynd` or `web/dist` if
missing (override with `ORBYND_BIN` / `WEB_DIST` / `BUN_BIN`), and prints the
exact path to the finished `.app` bundle.

## Build-Time & Packaging Prerequisites

Building and running the standalone `orbyn-gpui-host` crate requires only Rust
1.90+. Building [`orbyn-dev/rscode` (`feat/orbyn-ade-ide-host`)](https://github.com/orbyn-dev/rscode/tree/feat/orbyn-ade-ide-host)
(based on `rokartur/rscode`, pinned reference revision
`1a82b327c26ce46cacb1a2ed9abfacde41ff2999`, Apache-2.0 + MIT, zero GPL) and
packaging `Orbyn IDE.app` additionally requires (at build/packaging time only):

- Zig `0.17`
- Bun (bundled inside `Orbyn IDE.app/Contents/Resources/bin/bun` for end users)
- Visual Studio Code `1.150.0` source tree pointed to by `$VSCODE_SRC`

## Stage Windows inputs locally

For #3350, use the extracted Windows package produced by `bun port/tools/package-windows`
in the Orbyn RSCode fork at `967a4884cf59e0a18d7802316b37229eee20ddc1`.
Use VS Code 1.150.0 and the same source trees for both notice files. From this
directory, point the script at trusted, prepared build outputs and a new folder
under an existing parent. Only use a clean UI distribution directory.

```powershell
node --test scripts/stage-windows.test.mjs
node scripts/stage-windows.mjs --rscode D:\build\RSCode-win32-x64 `
  --orbynd D:\build\orbynd.exe --ui D:\build\dist --library D:\build\library `
  --vscodeNotices D:\vscode\ThirdPartyNotices.txt `
  --ghosttyNotices D:\rscode\native\crates\ghostty_vt\NOTICES.txt `
  --output D:\build\Orbyn-IDE-stage
```

Staging checks both product and package versions, RSCode license and notice
files, third-party notices and the PE machine headers of RSCode, Bun and orbynd.
The fork's `port/tools/package-windows` validates nested native modules before
staging. Staging does not authenticate binaries, sign or launch anything. The fork's
`native/crates/app/src/orbyn.rs` still reads the person key from the environment.
A private Windows handoff is required before launch integration. WebView2,
ConPTY and the complete installer still need verification.

## Workspace, CI and release decision

`desktop/src-gpui` stays outside the root Cargo workspace (`Cargo.toml` excludes it
alongside `desktop/src-tauri`) and keeps its own `Cargo.lock` and release profile, so
adding the opt-in host cannot change Tauri's resolved dependencies or release build.
It is also not built, tested or packaged by `ci.yml` or `release.yml` yet: the
workspace guard would only grow build time without covering the Windows WebView2/ConPTY
or signed-installer work that blocks shipping it. Switching the default desktop shell
or bundling `Orbyn IDE.app` remains tracked by issue #3350; verify the crate locally
with the commands below, and add CI/release wiring as part of #3350 when RSCode, Zig,
Bun and VS Code provisioning is settled.

## Verification

```bash
cd desktop/src-gpui
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -- --check
cargo run -- --print-themes
```
