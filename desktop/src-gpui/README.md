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

## Local RSCode Linking Prerequisites

Building and running the standalone `orbyn-gpui-host` crate requires only Rust
1.90+. Linking against a full local `rokartur/rscode` checkout (pinned reference
revision `1a82b327c26ce46cacb1a2ed9abfacde41ff2999`, Apache-2.0 + MIT, zero GPL)
additionally requires:

- Zig `0.17`
- Bun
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
