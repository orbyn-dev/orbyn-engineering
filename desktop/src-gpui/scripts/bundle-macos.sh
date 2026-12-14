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

usage() {
  cat <<'EOF'
Usage: bundle-macos.sh [options]

Packages a self-contained Orbyn IDE.app bundle for macOS.

Options (or matching env vars):
  --rscode-dir PATH   Path to orbyn-dev/rscode checkout (RSCODE_DIR)
  --vscode-src PATH   Path to VS Code 1.150.0 checkout (VSCODE_SRC)
  --out-dir PATH      Output directory (OUT_DIR, default: desktop/src-gpui/target/bundle)
  --bun-bin PATH      Path to bun binary to bundle (BUN_BIN, default: $(command -v bun))
  --orbynd-bin PATH   Path to orbynd binary (ORBYND_BIN, default: target/debug/orbynd)
  --web-dist PATH     Path to built ADE web assets (WEB_DIST, default: web/dist)
  -h, --help          Show this help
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
mkdir -p "$MACOS_DIR" "$RES_DIR/bin" "$RES_DIR/ui" "$RES_DIR/orbyn-themes" "$RES_DIR/app"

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
cleanup() {
  exec 3>&- 2>/dev/null || true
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

ORBYN_IDE_MODE=1 ORBYN_IDE_HOST=rscode-gpui \
  "$RES_DIR/bin/orbynd" serve --ui-dir "$RES_DIR/ui" --parent-stdin <&3 >&4 &
ORBYND_PID=$!

IFS= read -r READY_LINE <&4 || { echo "orbynd exited before readiness" >&2; exit 1; }
cat <&4 >/dev/null &
DRAIN_PID=$!

PARSED="$(printf '%s' "$READY_LINE" | "$RES_DIR/bin/bun" -e '
  const d = JSON.parse(await Bun.stdin.text());
  console.log([d.url ?? "", d.token ?? "", d.person_key ?? ""].join("\t"));
')"
IFS=$'\t' read -r ORBYN_ADE_URL ORBYN_API_TOKEN ORBYN_PERSON_KEY <<<"$PARSED"
[[ -n "$ORBYN_ADE_URL" ]] || { echo "orbynd readiness line missing url" >&2; exit 1; }

export ORBYN_ADE_URL
export ORBYN_API_URL="$ORBYN_ADE_URL"
export ORBYN_API_TOKEN
export ORBYN_PERSON_KEY
export ORBYN_THEMES_DIR="$RES_DIR/orbyn-themes"

"$MACOS_DIR/rscode" "$@"
EOF
chmod +x "$MACOS_DIR/orbyn-ide"

ABS_BUNDLE="$(cd "$OUT_DIR" && pwd)/Orbyn IDE.app"
printf '%s\n' "$ABS_BUNDLE"
