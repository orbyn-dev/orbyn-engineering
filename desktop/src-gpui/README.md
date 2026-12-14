# `desktop/src-gpui` — Opt-in GPUI Desktop Host

`desktop/src-gpui` is an independent, opt-in GPUI / RSCode desktop host crate
living beside `desktop/src-tauri` for Orbyn Engineering ADE ↔ IDE mode (`#3335`).
`desktop/src-tauri` remains the default desktop shell and is not modified by this
crate.

## Architecture

- **Zero-reload `OrbynWebview` docking (`src/layout.rs`)**: One persistent
  `webview_id` stays alive across every transition so active ADE threads, SSE
  streams, and editor state never reload:
  - `IdeMode::Ade`: full content area below the 38px shared titlebar (`visible: true`).
  - `IdeMode::Ide` + `IdeDockState::Docked`: docked into RSCode's Right Side Bar
    (`Part::AuxiliaryBar`, default `380px`, clamped `320..=560` and `<= 45%` of
    window width, `visible: true`).
  - `IdeMode::Ide` + `IdeDockState::Hidden`: parked in memory (`visible: false`).
  - Shortcuts: `mod+alt+e` toggles `Ade` ↔ `Ide`; `mod+l` toggles `Docked` ↔ `Hidden`
    only while in `Ide` mode.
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

## Verification

```bash
cd desktop/src-gpui
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -- --check
cargo run -- --print-themes
```
