#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
GPUI_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$GPUI_DIR/../.." && pwd)"

RSCODE_DIR="${RSCODE_DIR:-}"
VSCODE_SRC="${VSCODE_SRC:-}"
OUT_DIR="${OUT_DIR:-$GPUI_DIR/target/bundle}"
BUN_BIN="${BUN_BIN:-$(command -v bun || true)}"
ORBYND_BIN="${ORBYND_BIN:-$REPO_ROOT/target/debug/orbynd}"
WEB_DIST="${WEB_DIST:-$REPO_ROOT/web/dist}"
LIBRARY_BUNDLE_EXPLICIT=0
if [[ -n "${LIBRARY_BUNDLE:-}" ]]; then
  LIBRARY_BUNDLE_EXPLICIT=1
fi
LIBRARY_BUNDLE="${LIBRARY_BUNDLE:-$REPO_ROOT/build/library}"

usage() {
  cat <<'EOF'
Usage: bundle-macos.sh [options]

Packages a self-contained Orbyn IDE.app bundle for macOS.

Options (or matching env vars):
  --rscode-dir PATH      Path to orbyn-dev/rscode checkout (RSCODE_DIR)
  --vscode-src PATH      Path to VS Code 1.150.0 checkout (VSCODE_SRC)
  --out-dir PATH         Output directory (OUT_DIR, default: desktop/src-gpui/target/bundle)
  --bun-bin PATH         Path to bun binary to bundle (BUN_BIN, default: $(command -v bun))
  --orbynd-bin PATH      Path to orbynd binary (ORBYND_BIN, default: target/debug/orbynd)
  --web-dist PATH        Path to built ADE web assets (WEB_DIST, default: web/dist)
  --library-bundle PATH  Path to bundled library snapshot (LIBRARY_BUNDLE, default: build/library)
  -h, --help             Show this help
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --rscode-dir) RSCODE_DIR="$2"; shift 2 ;;
    --vscode-src) VSCODE_SRC="$2"; shift 2 ;;
    --out-dir) OUT_DIR="$2"; shift 2 ;;
    --bun-bin) BUN_BIN="$2"; shift 2 ;;
    --orbynd-bin) ORBYND_BIN="$2"; shift 2 ;;
    --web-dist) WEB_DIST="$2"; shift 2 ;;
    --library-bundle) LIBRARY_BUNDLE="$2"; LIBRARY_BUNDLE_EXPLICIT=1; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done

die() { echo "error: $*" >&2; exit 1; }

[[ -n "$RSCODE_DIR" ]] || die "RSCODE_DIR (or --rscode-dir) is required"
[[ -d "$RSCODE_DIR" ]] || die "RSCODE_DIR not found: $RSCODE_DIR"
[[ -n "$BUN_BIN" && -x "$BUN_BIN" ]] || die "bun binary not found; set BUN_BIN or install bun for packaging"

RSCODE_BIN=""
for candidate in "$RSCODE_DIR/native/target/release/rscode" "$RSCODE_DIR/native/target/debug/rscode"; do
  if [[ -x "$candidate" ]]; then
    RSCODE_BIN="$candidate"
    break
  fi
done
[[ -n "$RSCODE_BIN" ]] || die "rscode binary not found under $RSCODE_DIR/native/target/{release,debug}/rscode"

if [[ ! -x "$ORBYND_BIN" ]]; then
  [[ "$ORBYND_BIN" == "$REPO_ROOT/target/debug/orbynd" ]] || die "ORBYND_BIN not found or not executable: $ORBYND_BIN"
  (cd "$REPO_ROOT" && cargo build -p orbynd --bin orbynd)
fi

if [[ ! -f "$WEB_DIST/index.html" ]]; then
  [[ "$WEB_DIST" == "$REPO_ROOT/web/dist" ]] || die "WEB_DIST missing index.html: $WEB_DIST"
  (cd "$REPO_ROOT/web" && npm run build)
fi

APP_BUNDLE="$OUT_DIR/Orbyn IDE.app"
CONTENTS="$APP_BUNDLE/Contents"
MACOS_DIR="$CONTENTS/MacOS"
RES_DIR="$CONTENTS/Resources"

rm -rf "$APP_BUNDLE"
mkdir -p "$MACOS_DIR" "$RES_DIR/bin" "$RES_DIR/ui" "$RES_DIR/library" "$RES_DIR/orbyn-themes" "$RES_DIR/app"

cat >"$CONTENTS/Info.plist" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Orbyn IDE</string>
  <key>CFBundleExecutable</key>
  <string>orbyn-ide</string>
  <key>CFBundleIdentifier</key>
  <string>dev.orbyn.engineering.ide</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Orbyn IDE</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>0.1.0</string>
  <key>CFBundleVersion</key>
  <string>0.1.0</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

cp "$RSCODE_BIN" "$MACOS_DIR/rscode"
cp "$ORBYND_BIN" "$RES_DIR/bin/orbynd"
cp "$BUN_BIN" "$RES_DIR/bin/bun"
chmod +x "$MACOS_DIR/rscode" "$RES_DIR/bin/orbynd" "$RES_DIR/bin/bun"

cp -R "$WEB_DIST/." "$RES_DIR/ui/"
if [[ -d "$LIBRARY_BUNDLE" ]]; then
  cp -R "$LIBRARY_BUNDLE/." "$RES_DIR/library/"
elif [[ "$LIBRARY_BUNDLE_EXPLICIT" -eq 1 ]]; then
  die "LIBRARY_BUNDLE not found: $LIBRARY_BUNDLE"
else
  echo "warning: LIBRARY_BUNDLE not found at $LIBRARY_BUNDLE; bundling empty Resources/library" >&2
fi
for theme in orbyn-light.json orbyn-dark.json orbyn-dim.json; do
  [[ -f "$GPUI_DIR/themes/$theme" ]] || die "missing theme: $GPUI_DIR/themes/$theme"
  cp "$GPUI_DIR/themes/$theme" "$RES_DIR/orbyn-themes/$theme"
done
cp "$GPUI_DIR/NOTICE.txt" "$RES_DIR/NOTICE.txt"

for exthost_dir in out-exthost out; do
  if [[ -d "$RSCODE_DIR/$exthost_dir" ]]; then
    cp -R "$RSCODE_DIR/$exthost_dir" "$RES_DIR/app/$exthost_dir"
  fi
done
if [[ -n "$VSCODE_SRC" && -d "$VSCODE_SRC" ]]; then
  for asset in extensions resources; do
    [[ -d "$VSCODE_SRC/$asset" ]] && cp -R "$VSCODE_SRC/$asset" "$RES_DIR/app/$asset"
  done
  [[ -f "$VSCODE_SRC/product.json" ]] && cp "$VSCODE_SRC/product.json" "$RES_DIR/app/product.json"
fi

cat >"$MACOS_DIR/orbyn-ide" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail

MACOS_DIR="$(cd "$(dirname "$0")" && pwd)"
RES_DIR="$(cd "$MACOS_DIR/../Resources" && pwd)"
export PATH="$RES_DIR/bin:$PATH"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/orbyn-ide.XXXXXX")"
chmod 700 "$TMP_DIR"
IN_FIFO="$TMP_DIR/in"
OUT_FIFO="$TMP_DIR/out"
mkfifo "$IN_FIFO" "$OUT_FIFO"
exec 3<>"$IN_FIFO"
exec 4<>"$OUT_FIFO"

ORBYND_PID=""
DRAIN_PID=""
KEY_FEEDER_PID=""
KEY_WATCHDOG_PID=""
cleanup() {
  exec 3>&- 2>/dev/null || true
  if [[ -n "$KEY_WATCHDOG_PID" ]]; then
    kill "$KEY_WATCHDOG_PID" 2>/dev/null || true
    wait "$KEY_WATCHDOG_PID" 2>/dev/null || true
  fi
  if [[ -n "$KEY_FEEDER_PID" ]]; then
    kill "$KEY_FEEDER_PID" 2>/dev/null || true
    wait "$KEY_FEEDER_PID" 2>/dev/null || true
  fi
  if [[ -n "$ORBYND_PID" ]]; then
    kill "$ORBYND_PID" 2>/dev/null || true
    wait "$ORBYND_PID" 2>/dev/null || true
  fi
  if [[ -n "$DRAIN_PID" ]]; then
    kill "$DRAIN_PID" 2>/dev/null || true
    wait "$DRAIN_PID" 2>/dev/null || true
  fi
  exec 4<&- 2>/dev/null || true
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

ORBYN_IDE_MODE=1 ORBYN_IDE_HOST=rscode-gpui ORBYN_APP_RESOURCES_DIR="$RES_DIR" \
  "$RES_DIR/bin/orbynd" serve \
  --parent-stdin \
  --ui-dir "$RES_DIR/ui" \
  --library-bundle "$RES_DIR/library" <&3 >&4 &
ORBYND_PID=$!

IFS= read -r READY_LINE <&4 || { echo "orbynd exited before readiness" >&2; exit 1; }

# Drain and preserve post-readiness ServiceMessage NDJSON lines from orbynd stdout
# into a bounded (512 KiB rotating, mode-0600) log instead of discarding to /dev/null.
# READY_LINE (which carries person_key) has already been consumed above, and stderr
# records only the message "type" tag so held commands or URLs never leak to logs.
SERVICE_MSG_LOG="$TMP_DIR/service-messages.ndjson"
(umask 077; : >"$SERVICE_MSG_LOG")
export ORBYN_SERVICE_MESSAGES_LOG="$SERVICE_MSG_LOG"
(
  exec 3>&-
  MAX_LOG_BYTES=524288
  LOG_BYTES=0
  while IFS= read -r SERVICE_LINE <&4; do
    [[ -n "$SERVICE_LINE" ]] || continue
    LINE_BYTES=$(( ${#SERVICE_LINE} + 1 ))
    if (( LOG_BYTES + LINE_BYTES > MAX_LOG_BYTES )); then
      mv -f "$SERVICE_MSG_LOG" "${SERVICE_MSG_LOG}.1" 2>/dev/null || true
      (umask 077; : >"$SERVICE_MSG_LOG")
      LOG_BYTES=0
    fi
    printf '%s\n' "$SERVICE_LINE" >>"$SERVICE_MSG_LOG"
    LOG_BYTES=$(( LOG_BYTES + LINE_BYTES ))
    MSG_TYPE="$(printf '%s' "$SERVICE_LINE" | sed -n 's/.*"type"[[:space:]]*:[[:space:]]*"\([A-Za-z0-9_.-]*\)".*/\1/p')"
    printf '[orbynd:service-message] type=%s\n' "${MSG_TYPE:-unknown}" >&2
  done
) &
DRAIN_PID=$!

ORBYN_ADE_URL=""
ORBYN_API_TOKEN=""
PERSON_KEY=""
{
  IFS= read -r ORBYN_ADE_URL || true
  IFS= read -r ORBYN_API_TOKEN || true
  IFS= read -r PERSON_KEY || true
} < <(printf '%s' "$READY_LINE" | "$RES_DIR/bin/bun" -e '
  const d = JSON.parse(await Bun.stdin.text());
  for (const v of [d.url ?? "", d.token ?? "", d.person_key ?? ""]) {
    console.log(String(v).replace(/[\r\n]/g, ""));
  }
')
unset READY_LINE
[[ -n "$ORBYN_ADE_URL" ]] || { echo "orbynd readiness line missing url" >&2; exit 1; }

# Security: never export ORBYN_PERSON_KEY into the child process environment; any
# integrated terminal, extension host, or subprocess spawned by rscode would inherit it.
# Scrub any inherited ORBYN_PERSON_KEY / ORBYN_PERSON_KEY_FIFO and hand off the
# launch-scoped key strictly via a one-shot mode-0600 FIFO with a bounded startup window.
# Contract: rscode must read ORBYN_PERSON_KEY_FIFO once during startup and immediately
# unset ORBYN_PERSON_KEY_FIFO before spawning child shells or extension hosts.
unset ORBYN_PERSON_KEY ORBYN_PERSON_KEY_FIFO
if [[ -n "$PERSON_KEY" ]]; then
  PERSON_KEY_FIFO="$TMP_DIR/person-key.fifo"
  mkfifo -m 600 "$PERSON_KEY_FIFO"
  (
    exec 3>&- 4<&-
    printf '%s' "$PERSON_KEY" >"$PERSON_KEY_FIFO" 2>/dev/null || true
    rm -f "$PERSON_KEY_FIFO" 2>/dev/null || true
  ) &
  KEY_FEEDER_PID=$!
  (
    exec 3>&- 4<&-
    SLEEP_PID=""
    trap '[[ -n "$SLEEP_PID" ]] && kill "$SLEEP_PID" 2>/dev/null || true; exit 0' INT TERM
    sleep 15 &
    SLEEP_PID=$!
    wait "$SLEEP_PID" 2>/dev/null || true
    if kill -0 "$KEY_FEEDER_PID" 2>/dev/null; then
      kill "$KEY_FEEDER_PID" 2>/dev/null || true
      rm -f "$PERSON_KEY_FIFO" 2>/dev/null || true
    fi
  ) &
  KEY_WATCHDOG_PID=$!
  export ORBYN_PERSON_KEY_FIFO="$PERSON_KEY_FIFO"
fi
unset PERSON_KEY

export ORBYN_ADE_URL
export ORBYN_API_URL="$ORBYN_ADE_URL"
export ORBYN_API_TOKEN
export ORBYN_THEMES_DIR="$RES_DIR/orbyn-themes"

# Close orbynd's stdio FIFO descriptors (3 & 4) so rscode and its children cannot inherit them.
"$MACOS_DIR/rscode" "$@" 3>&- 4>&-
EOF
chmod +x "$MACOS_DIR/orbyn-ide"

ABS_BUNDLE="$(cd "$OUT_DIR" && pwd)/Orbyn IDE.app"
printf '%s\n' "$ABS_BUNDLE"
