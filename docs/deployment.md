# Deployment

> Public product-line documentation lives at [orbyn-doc](https://github.com/orbyn-dev/orbyn-doc), and open-source UI design frames and briefs live at [orbyn-designs](https://github.com/orbyn-dev/orbyn-designs).

This guide covers how Orbyn Engineering (`orbyn-dev/orbyn-engineering`) is built, configured, served, and packaged across its web surface (`engineer.orbyn.dev`), the `orbynd` daemon, the Tauri 2 desktop shell, and the `orbyn-engine` account/sync backend.

## 1. Domain and deployment model

Orbyn Engineering is local-first with one core service (`orbynd`) shared by all clients ([architecture.md](architecture.md)):

| Component | Path | Role |
| --- | --- | --- |
| Core service & CLI | [`crates/orbynd`](../crates/orbynd/README.md) | `orbynd` HTTP/SSE/WebSocket server and static UI host; `orbyn` CLI client |
| Web UI | [`web`](../web/README.md) | React UI (`web/dist`), served by `orbynd --ui-dir` or embedded in the desktop app |
| Desktop shell | [`desktop/src-tauri`](../desktop/src-tauri/tauri.conf.json) | Thin Tauri 2 shell (`com.kinqsradio.orbyn.engineering`) that spawns `orbynd --parent-stdin` |
| Engine host sidecar | [`engine-host`](../engine-host/README.md) | Node 22 single executable (`orbyn-engine-host`) running engine SDKs over stdio |
| Hosted web surface | `engineer.orbyn.dev` | Public web/hosted deployment surface proxying to `orbynd` (with TLS and access control) |
| Account & sync backend | `orbyn-engine` (`orbyn-device-client`) | Optional account and settings sync: `http://127.0.0.1:8080` (local staging) / `https://api-staging.orbyn.dev` (staging) / `https://api.orbyn.dev` (prod) |

Key boundaries:

- **Account gate:** The [default daemon build](../crates/orbynd/Cargo.toml) includes `engine-client`.
  In release builds, [startup](../crates/orbynd/src/core_config.rs) sets `AccountGate::On` and selects
  [the default Engine](../crates/orbyn-core/src/account/mod.rs) at `https://api.orbyn.dev` unless overridden.
  Signing in is optional. A release built without `engine-client` keeps the gate off and rejects a nonempty
  `ORBYN_ENGINE_URL`. Debug builds start with the gate off unless a developer selects a local backend
  (see [local staging](#local-orbyn-engine-staging) and the [sign-in gate](account.md#sign-in-gate)).
- **Desktop vs. browser permissions:** Routes classified as `Person` in `crates/orbynd/src/routes/classes/mod.rs` require the per-launch `x-orbyn-person` key held only by the Tauri desktop shell and return `403 desktop_required` in browser/headless `orbynd` deployments.

## 2. Local and staging setup

Prerequisites: Rust `>= 1.90`, Node.js 22 (`>=22.22.2 <23`, matching `.nvmrc`), `npm@11.4.0`, and Git ([setup.md](setup.md)). Keep Cargo artifacts isolated to the checkout ([private Cargo target](../CONTRIBUTING.md#keep-cargo-artifacts-private-to-each-worktree)):

```bash
export CARGO_TARGET_DIR="$(git rev-parse --show-toplevel)/target"
```

### Web UI dev server (mock or proxied)

```bash
cd web && npm ci
npm run dev
```

- Vite listens on port `5273` by default (`web/vite.config.ts`) and serves the mock API when `ORBYN_API` is unset.
- To proxy `/api`, `/auth`, and `/ws` to a running `orbynd` instance:

```bash
ORBYN_API="http://127.0.0.1:PORT" npm run dev
```

Open Vite's printed URL with `?token=TOKEN` from `orbynd` startup output.

### `orbynd` service (loopback default)

```bash
cd web && npm ci && npm run build
cargo run -p orbynd --bin orbynd -- serve --ui-dir web/dist --data-dir target/setup-data
```

- `orbynd serve` binds `127.0.0.1:0` (ephemeral free loopback port) unless `--port <PORT>` is passed.
- At startup it prints one JSON ready line (`{"url":"http://127.0.0.1:PORT","token":"..."}`) and writes `service.json` inside `--data-dir` (or `ORBYN_DATA_DIR`).

### Local `orbyn-engine` staging

Start the `orbyn-engine` local compose stack (`scripts/local.sh up`, listening on `http://127.0.0.1:8080`, see [account.md](account.md#testing)), then launch a debug `orbynd` build with `--features engine-client`:

```bash
ORBYN_ENGINE_URL="http://127.0.0.1:8080" \
  cargo run -p orbynd --features engine-client --bin orbynd -- serve \
  --data-dir target/setup-data \
  --ui-dir web/dist
```

### Tauri desktop dev and local build

```bash
cd desktop && npm ci
npm run dev    # runs prepare-bundle -- --dev, then tauri dev
npm run build  # runs prepare-bundle, then tauri build
```

## 3. Production web and Docker deployment

### Web build and `orbynd` static serving

Build the production frontend (`web/package.json`):

```bash
cd web && npm ci && npm run build
```

`npm run build` executes:

1. `tsc --noEmit` and `vite build` (sets `__ORBYN_PREVIEWS__` to `false` in `production` mode).
2. `node scripts/assert-no-mock.mjs` — fails if dev mock markers appear in `web/dist`.
3. `node scripts/assert-no-previews.mjs` — fails if preview-only screens (`#/preview/*`) appear in `web/dist`.
4. `node scripts/assert-no-inlined-fonts.mjs` — fails if fonts are inlined as `data:` URIs (blocked by `font-src 'self'`).
5. `node scripts/third-party-notices.mjs` — writes third-party notice artifacts.
6. `node scripts/precompress.mjs` — writes `.br` (Brotli quality 10) and `.gz` (gzip level 9) siblings beside compressible files (`>= 512` bytes).

Build and serve with the release `orbynd` binary:

```bash
cargo build --release --locked -p orbynd --bin orbynd --bin orbyn
./target/release/orbynd serve \
  --ui-dir /app/web/dist \
  --data-dir /var/lib/orbyn \
  --port 3000
```

`crates/orbynd/src/routes/system/ui.rs` and `precompressed.rs` negotiate `.br`/`.gz` siblings from `Accept-Encoding` and emit:

- `Content-Security-Policy`: `default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'`
- `Cache-Control: public, max-age=31536000, immutable` for `/assets/*` and `no-cache` for `index.html` and other root files
- `X-Content-Type-Options: nosniff` and `Referrer-Policy: no-referrer`

### Docker deployment

> [!NOTE]
> No `Dockerfile` or Compose definition is currently tracked in `orbyn-dev/orbyn-engineering`.

When containerizing `orbynd` + `web/dist` yourself, follow the verified build and runtime contract:

1. **Builder stages (Node 22 + Rust `>= 1.90`):**
   - Stage 1 (Node 22, `npm@11.4.0`): `cd web && npm ci && npm run build` to produce `web/dist` (including `.br`/`.gz` siblings).
   - Stage 2 (Rust `>= 1.90`): `cargo build --release --locked -p orbynd --bin orbynd --bin orbyn`. (Note: Linux worker confinement uses Landlock / `bwrap` when running confined Crew workers.)
2. **Runtime stage:**
   - Run as a dedicated non-root user (never `root`).
   - Copy `orbynd`, `orbyn`, `web/dist`, and optionally a pre-fetched skills snapshot (`--library-bundle` / `ORBYN_LIBRARY_BUNDLE`).
   - Mount a persistent volume at `ORBYN_DATA_DIR` / `--data-dir` (for example `/var/lib/orbyn`), as `orbynd` holds a per-data-directory file lock, SQLite database, and `remote_key_sha256` hash there.
3. **Container bind and auth flags:**
   - Binding `0.0.0.0` inside a container requires `--remote` **and** `--tls-terminated` (enforced in `crates/orbynd/src/main.rs`), plus `--allowed-host` for every hostname clients send:

   ```bash
   orbynd serve \
     --remote \
     --tls-terminated \
     --port 3000 \
     --allowed-host engineer.orbyn.dev \
     --data-dir /var/lib/orbyn \
     --ui-dir /app/web/dist
   ```

   - **Auth token & session security:** On first `--remote` start, `orbynd` generates a random `access_key`, stores only its SHA-256 digest (`remote_key_sha256` in SQLite), and prints `access_key` once on stdout (`crates/orbynd/src/main.rs`). Browsers exchange that key at `POST /auth/session` for an `HttpOnly; SameSite=Strict` `orbyn_session` cookie (12-hour lifetime; `Secure` when `X-Forwarded-Proto: https` is present). Capture `access_key` securely from initial logs and never commit or bake tokens into images.

### Cloudflare (`engineer.orbyn.dev`)

When fronting `orbynd` with Cloudflare (either directly to an origin reverse proxy or via Cloudflare Tunnel):

- **DNS & TLS:** Point `engineer.orbyn.dev` (proxied) to the origin or Tunnel. Use **Full (strict)** SSL/TLS and ensure the edge/reverse proxy sends `X-Forwarded-Proto: https` so `POST /auth/session` marks `orbyn_session` `Secure`.
- **Host & Origin headers:** `guard_origin` (`crates/orbynd/src/http/access/mod.rs`) rejects requests whose `Host` is not loopback or listed via `--allowed-host` (`403 host_not_allowed`), and rejects browser `Origin` headers whose authority does not match `Host` (`403 origin_not_allowed`). Preserve `Host: engineer.orbyn.dev` through the proxy/tunnel and pass `--allowed-host engineer.orbyn.dev`.
- **WebSockets & SSE streams:**
  - Enable **WebSockets** for `/ws/terminal/{thread_id}`, `/ws/terminal/{thread_id}/{terminal}`, `/ws/preview/{id}/{tab}`, and `/ws/preview/{id}/{tab}/pointer`.
  - Keep **Server-Sent Events** unbuffered and long-lived for `GET /api/stream` (multiplexed window stream) and `/api/shell/events`, `/api/updates/events`, `/api/environment/events`, `/api/threads/{id}/events`, `/api/engines/update-events` (`orbynd` emits 15-second keep-alives).
- **CSP compatibility & caching:**
  - `orbynd` sets `script-src 'self'` and `frame-ancestors 'none'`. Disable Cloudflare **Rocket Loader** and **Email Address Obfuscation** (and any HTML rewriting) on `engineer.orbyn.dev` so injected inline scripts are not blocked by CSP.
  - Respect origin `Cache-Control` headers (`immutable` on `/assets/*`, `no-cache` on `index.html`) and bypass edge caching for `/api/*`, `/auth/*`, `/agui/*`, `/ws/*`, and `/mcp/*`.
- **Cloudflare Tunnel & Cloudflare Access:**
  - Running `cloudflared` on the same host allows keeping `orbynd` bound to loopback (`127.0.0.1:<port>` without `--remote`), passing `--allowed-host engineer.orbyn.dev` and authenticating with the per-launch `Bearer` token; if using browser login via `POST /auth/session`, run with `--remote --tls-terminated --allowed-host engineer.orbyn.dev` behind TLS/tunnel termination.
  - Place **Cloudflare Access** in front of `engineer.orbyn.dev` whenever `orbynd` is reachable remotely so unauthenticated users cannot reach `POST /auth/session` or static assets.

## 4. Desktop release packaging

Desktop bundles are built manually via [`.github/workflows/release.yml`](../.github/workflows/release.yml) (`workflow_dispatch`, `release` environment). The workflow uploads 14-day `bundle-<target>` artifacts for human review and does not auto-publish ([releasing.md](releasing.md), [open-source-release.md](open-source-release.md)).

- **Targets & bundles:**
  - macOS (`macos-15`): `aarch64-apple-darwin` and `x86_64-apple-darwin` (`app,dmg`)
  - Windows (`windows-2022`): `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc` (`nsis`)
  - Linux runs `orbynd`, `orbyn`, and Landlock/`bwrap` worker confinement, with no desktop installer in `release.yml`.
- **Sidecars & resources (`desktop/src-tauri/tauri.conf.json`, `scripts/prepare-bundle.mjs`):**
  - `externalBin`: `binaries/orbynd`, `binaries/orbyn`, `binaries/orbyn-engine-host`
  - `orbyn-engine-host` (Node 22 SEA) and `build/sdk` (`@cursor/sdk`) are built only on native `aarch64-apple-darwin` and `x86_64-pc-windows-msvc` hosts (`scripts/host-plan.mjs`); other targets stage empty placeholders and use Rust drivers.
  - Bundled `resources`: `build/ui` -> `ui`, `build/library` (pinned by `scripts/library.lock`) -> `library`, `build/sdk` -> `sdk`.
  - Release artifacts include CLI tarballs (`scripts/pack-cli.mjs`), checksums/inventory (`scripts/release-evidence.mjs`), and Syft `v1.57.2` BOM scans (`scripts/installer-scan.mjs`).
- **Signing & updater:**
  - **macOS:** `package-macos` splits `.app` packaging (`--bundles app`, `createUpdaterArtifacts: false`) from DMG assembly (`scripts/pack-macos-dmg.sh`) and updater archiving (#2418). With all six Apple secrets set (`APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`), it imports the certificate into a temporary keychain, signs per binary via `scripts/sign-macos-release.sh` (engine-host entitlements only), notarizes and staples the `.app`, then packs, signs, and notarizes the `.dmg`. Partial Apple secrets fail fast before building; with no Apple secrets it ad-hoc signs (`"-"`, `hardenedRuntime: false`) and verifies with `codesign --verify --deep --strict`.
  - **Windows:** NSIS (`-setup.exe`) installer is Authenticode signed through Azure Artifact Signing when the release environment has all six signing values (`AZURE_CODESIGN_ENDPOINT`, `AZURE_CODESIGN_ACCOUNT`, `AZURE_CODESIGN_PROFILE` repository variables and `AZURE_TENANT_ID`, `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET` secrets). Partial configuration fails fast; absent values build an unsigned installer with a warning. Credentials are not provisioned yet, so current builds are unsigned.
  - **Updater:** Compile-time variables `ORBYN_UPDATE_PUBKEY` and `ORBYN_UPDATE_ENDPOINT` (read via `option_env!` in `desktop/src-tauri/src/app_update.rs`), paired with `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` in `release.yml`. `createUpdaterArtifacts` is enabled only when both `ORBYN_UPDATE_PUBKEY` and `TAURI_SIGNING_PRIVATE_KEY` are set, and `tauri.conf.json` enforces `requireSignedVersion: true`.

## 5. Environment variables

### Service, CLI, and engine/account configuration

| Variable | Component | Purpose / Default |
| --- | --- | --- |
| `ORBYN_DATA_DIR` | `orbynd`, `orbyn` | Overrides default app-data dir (`~/Library/Application Support/Orbyn` on macOS, `%LOCALAPPDATA%\Orbyn` on Windows, `$XDG_DATA_HOME/orbyn` / `~/.local/share/orbyn` on Linux) |
| `ORBYN_LOG` | `orbynd` | `tracing` `EnvFilter` directive (default: `info`) |
| `ORBYN_OFFLINE` | `orbynd` | `1` or `true` disables outbound version/dependency checks |
| `ORBYN_ENGINE_URL` | `orbynd` with `engine-client` | Release overrides the default with an HTTPS origin or HTTP on a loopback IP literal. Debug requires a loopback IP literal (e.g. `http://127.0.0.1:8080`, not `localhost`) and selects `LocalOnly`. Omit credentials, paths and queries. |
| `ORBYN_ACCOUNT_DEV` | `orbynd` (debug only) | `1` or `true` enables in-memory account stand-in (`AccountGate::LocalOnly`; mutually exclusive with `ORBYN_ENGINE_URL`) |
| `ORBYN_DEV_DISABLE_PERSON_KEY` | `orbynd` (debug only) | `1` or `true` bypasses `x-orbyn-person` enforcement for local dev/tests |
| `ORBYN_LIBRARY_BUNDLE` | `orbynd` (`--library-bundle`) | Path to bundled skills library snapshot |
| `ORBYN_WORKSPACE_URL` | `orbynd` (`--workspace-url`) | Skills library Git URL (default: `https://github.com/orbyn-dev/orbyn-fullstack-skills`) |
| `ORBYN_UPDATE_MANIFEST` | `orbynd` (`--update-manifest`) | Release manifest URL for headless update checks |
| `ORBYN_TELEMETRY_INTERVAL_MS` | `orbynd` | Positive integer telemetry export interval in milliseconds |
| `ORBYN_APPROVAL_TIMEOUT_SECS` | `orbynd` | Approval wait timeout in seconds (default: `1800`) |
| `ORBYN_ACP_REGISTRY_URL` | `orbynd` | Overrides ACP agent registry URL |
| `ORBYN_KNOWN_ENGINE_IDS` | `orbynd` | JSON array of engine IDs for discovery (e.g. `[]`) |
| `ORBYN_CLAUDE_BIN`, `ORBYN_CODEX_BIN` | `orbynd` | Override `claude` / `codex` executable names or paths |
| `ORBYN_CODEX_SANDBOX` | `orbynd` | `read-only`, `workspace-write`, or `danger-full-access` |
| `ORBYN_CLAUDE_TASK_TOOLS` | `orbynd` | `1` or `true` enables Claude task tools |
| `ORBYN_ENGINE_HOST` | `orbynd` | Path to `orbyn-engine-host` executable |
| `ORBYN_ENGINE_HOST_ACP` | `orbynd` | Default on (`0` or `false` opts out) |
| `ORBYN_ENGINE_HOST_CURSOR`, `ORBYN_ENGINE_HOST_PI` | `orbynd`, `engine-host` | `1` opts in to Cursor / Pi host families |
| `ORBYN_CURSOR_SDK_MODULE` | `engine-host` | Override dynamic import path for the Cursor SDK |
| `ORBYN_CODE_MODE`, `ORBYN_CREW_PREVIEW`, `ORBYN_ISSUES`, `ORBYN_MULTI_REPO` | `orbynd` | Default-on feature flags (`0` or `false` opts out) |
| `ORBYN_KERNEL_READS` | `orbynd` | Trusted local Kernel read selector: `legacy`/`0`/`false`/`off` or blank keeps original paths; `registered`/`1`/`true`/`on`/`*` routes registered pilot reads through the Kernel; comma-separated query keys select exact reads (mixing a keyword with keys is refused at startup); unset keeps the compiled default (both pilot reads) |
| `ORBYN_KERNEL_CONTEXT` | `orbynd` | Turn-context selector: `contributors`/`1`/`true`/`on` enables ordered contributors; `legacy`/`0`/`false`/`off` keeps legacy context even under `ORBYN_KERNEL_READS=*`; unset follows the read selector |
| `ORBYN_KERNEL_DRIVERS`, `ORBYN_KERNEL_PROVIDERS` | `orbynd` | Compiled driver-factory / provider-adapter selectors: `legacy`/`0`/`false`/`off`/unset keeps legacy paths; `registered`/`1`/`true`/`on`/`*` selects all compiled families; comma list selects exact families |
| `ORBYN_CREW_REQUIRED_CHECKS` | `orbynd` | JSON array of required check names (max 128) |
| `ORBYN_CREW_WATCH_INTERVAL_SECS`, `ORBYN_CREW_BACKGROUND_WATCH_INTERVAL_SECS` | `orbynd` | Watch intervals in seconds (`60`–`86400`; unset disables) |
| `ORBYN_BROWSER`, `ORBYN_BROWSER_HEADLESS`, `ORBYN_BROWSER_IN_PROCESS_GPU`, `ORBYN_AGENT_DESKTOP` | `orbynd` | Managed browser path/flags and optional desktop helper binary |
| `ORBYN_OPENER`, `ORBYN_APP_ACK_WAIT_MS` | `orbyn` CLI | URL opener (`-` prints target) and deep-link ack timeout (default `5000` ms) |

### Web (`web/`), desktop packaging, and updates

| Variable | Component | Purpose / Default |
| --- | --- | --- |
| `ORBYN_API` | `web/vite.config.ts` | Dev-server proxy target URL (`http://127.0.0.1:PORT`); when unset, `npm run dev` serves the mock API |
| `VITE_*` | `web/` | **None.** `web/` uses no `VITE_*` variables; production builds strip previews via Vite `mode` (`__ORBYN_PREVIEWS__`) |
| `ORBYN_UPDATE_PUBKEY` | Desktop build / `release.yml` | Compile-time Tauri updater public key |
| `ORBYN_UPDATE_ENDPOINT` | Desktop build / `release.yml` | Compile-time Tauri updater `latest.json` endpoint URL |
| `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | `release.yml` | Signing key for updater artifacts (`.tar.gz` / `-setup.exe`) |
| `ORBYN_TARGET`, `ORBYN_CARGO_PROFILE`, `ORBYN_NO_ENGINE_HOST` | `scripts/prepare-bundle.mjs` | Target triple override, Cargo profile (`release` or `ci-release`), and `--dev` host opt-out (`1`) |

## 6. Health checks and smoke verification

### `orbynd` health and readiness endpoints

Verified against [`crates/orbynd/src/routes/system/settings.rs`](../crates/orbynd/src/routes/system/settings.rs), [`crates/orbynd/src/routes/system/ui.rs`](../crates/orbynd/src/routes/system/ui.rs), and [`crates/orbynd/tests/routes.json`](../crates/orbynd/tests/routes.json):

- There is **no** unauthenticated `/health` or `/api/health` route.
- **`GET /`** (unauthenticated when `--ui-dir` is set): returns `200 OK` with `index.html` (or `404 no_ui` if no UI directory is configured).
- **`GET /api/info`** (`local` protected — requires `Authorization: Bearer <token>` or valid `orbyn_session` cookie; unauthenticated returns `401`): returns `ServerInfo` JSON (`version`, `remote`, `platform`, `environment_label`, `channel`, `database_upgrade`, `crew_preview`, `stream`).
- **`GET /api/health/dependencies`** (`local` protected; optional `?refresh=1` or `?refresh=true`): returns `DependencyHealth` JSON probing `api.github.com` and installed Claude/Codex provider hosts (cached 60 s / 10 min; returns `checked: false` under `ORBYN_OFFLINE=1`).
- **`GET /api/diagnostics`** (`local` protected): returns service diagnostics JSON.

Note: every route passes `guard_origin`, so probes must send an accepted `Host` header (`127.0.0.1`, `localhost`, `[::1]`, or a configured `--allowed-host`).

### Build and smoke verification commands

```bash
# Rust workspace checks
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace

# Web typecheck, lint, unit tests, and production build + asset guards
cd web && npm run check && npm test && npm run build

# Desktop staging + asset verification + live orbynd smoke check
cd desktop && npm run prepare-bundle
cd .. && node scripts/check-desktop-assets.mjs && node scripts/smoke-package.mjs
```

`scripts/smoke-package.mjs` starts the staged `orbynd` binary against `build/ui` and `build/library`, verifies `GET /api/info` returns `401` without a token and `200` with `Authorization: Bearer <token>`, and verifies `GET /` serves the UI HTML. Against an already-running instance, `orbyn status --json` checks `service.json` discovery and service status.
