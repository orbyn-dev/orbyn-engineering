#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$NATIVE_DIR/../.." && pwd)"

NATIVE_MANIFEST="$NATIVE_DIR/Cargo.toml"
INFO_PLIST_SRC="$NATIVE_DIR/packaging/macos/Info.plist"
ENTITLEMENTS_PLIST="$NATIVE_DIR/packaging/macos/entitlements.plist"
ICON_ICNS_SRC="$REPO_ROOT/desktop/src-tauri/icons/icon.icns"

PRODUCT_NAME="Orbyn Engineering"
APP_BINARY_NAME="orbyn-native-app"

OUT_DIR="$NATIVE_DIR/target/package"
VERSION=""
SIGN_IDENTITY="${APPLE_SIGNING_IDENTITY:--}"
NOTARIZE=0
SKIP_BUILD=0
ORBYND_BIN=""
NO_DMG=0

usage() {
  cat <<'EOF'
Usage: package-macos.sh [OPTIONS]

Build, sign, and package Orbyn Engineering (.app + .dmg) for macOS.

Options:
  --product-name <name>   App bundle & artifact display name (default: "Orbyn Engineering")
  --out-dir <dir>         Output directory (default: desktop/orbyn-native/target/package)
  --version <ver>         Bundle version (default: read from desktop/orbyn-native/Cargo.toml)
  --sign-identity <id>    Codesign identity (default: $APPLE_SIGNING_IDENTITY or "-" ad-hoc)
  --notarize              Notarize and staple via xcrun notarytool + stapler
  --skip-build            Reuse already built release binary instead of running cargo build
  --orbynd-bin <path>     Explicit path to orbynd binary to bundle in Contents/Resources/bin/
  --no-dmg                Skip creating the compressed UDZO .dmg image
  -h, --help              Show this help text

Notarization environment variables (when --notarize is set):
  APPLE_NOTARY_PROFILE    Keychain profile created with `xcrun notarytool store-credentials`
  or:
  APPLE_ID, APPLE_TEAM_ID, APPLE_APP_PASSWORD
EOF
}

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

require_tool() {
  command -v "$1" >/dev/null 2>&1 || die "required tool not found in PATH: $1"
}

read_version_from_cargo_toml() {
  local manifest="$1"
  awk '
    /^\[workspace\.package\]/ { in_section = 1; next }
    /^\[/ { in_section = 0 }
    in_section && /^version[[:space:]]*=[[:space:]]*"/ {
      sub(/^version[[:space:]]*=[[:space:]]*"/, "")
      sub(/".*$/, "")
      print
      exit
    }
  ' "$manifest"
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --product-name)
      [[ $# -ge 2 ]] || die "--product-name requires a value"
      PRODUCT_NAME="$2"
      shift 2
      ;;
    --out-dir)
      [[ $# -ge 2 ]] || die "--out-dir requires a value"
      OUT_DIR="$2"
      shift 2
      ;;
    --version)
      [[ $# -ge 2 ]] || die "--version requires a value"
      VERSION="$2"
      shift 2
      ;;
    --sign-identity)
      [[ $# -ge 2 ]] || die "--sign-identity requires a value"
      SIGN_IDENTITY="$2"
      shift 2
      ;;
    --notarize)
      NOTARIZE=1
      shift
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --orbynd-bin)
      [[ $# -ge 2 ]] || die "--orbynd-bin requires a value"
      ORBYND_BIN="$2"
      shift 2
      ;;
    --no-dmg)
      NO_DMG=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      die "unknown option: $1 (use --help for usage)"
      ;;
  esac
done

[[ "$(uname -s)" == "Darwin" ]] || die "package-macos.sh must be run on macOS (Darwin)"
[[ -n "${PRODUCT_NAME//[[:space:]]/}" ]] || die "--product-name must not be empty or whitespace-only"
[[ "$PRODUCT_NAME" != */* ]] || die "--product-name must not contain '/' path separators"
[[ "$PRODUCT_NAME" != *:* ]] || die "--product-name must not contain ':' path separators"
[[ -f "$NATIVE_MANIFEST" ]] || die "missing Cargo manifest: $NATIVE_MANIFEST"
[[ -f "$INFO_PLIST_SRC" ]] || die "missing Info.plist: $INFO_PLIST_SRC"
[[ -f "$ENTITLEMENTS_PLIST" ]] || die "missing entitlements.plist: $ENTITLEMENTS_PLIST"
[[ -f "$ICON_ICNS_SRC" ]] || die "missing icon.icns: $ICON_ICNS_SRC"

if [[ -z "$VERSION" ]]; then
  VERSION="$(read_version_from_cargo_toml "$NATIVE_MANIFEST")"
  [[ -n "$VERSION" ]] || die "could not determine version from $NATIVE_MANIFEST"
fi

NOTARY_ARGS=()
if [[ "$NOTARIZE" -eq 1 ]]; then
  [[ "$SIGN_IDENTITY" != "-" ]] || die "--notarize requires a Developer ID signing identity (not ad-hoc '-')"
  require_tool xcrun
  if [[ "$NO_DMG" -eq 1 ]]; then
    require_tool ditto
  fi
  if [[ -n "${APPLE_NOTARY_PROFILE:-}" ]]; then
    NOTARY_ARGS=(--keychain-profile "$APPLE_NOTARY_PROFILE")
  elif [[ -n "${APPLE_ID:-}" && -n "${APPLE_TEAM_ID:-}" && -n "${APPLE_APP_PASSWORD:-}" ]]; then
    NOTARY_ARGS=(--apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD")
  else
    die "--notarize requires APPLE_NOTARY_PROFILE or APPLE_ID + APPLE_TEAM_ID + APPLE_APP_PASSWORD"
  fi
fi

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  require_tool cargo
  if [[ -z "${RUSTC_WRAPPER+x}" ]] && command -v sccache >/dev/null 2>&1; then
    export RUSTC_WRAPPER="sccache"
  fi
  printf '==> Building %s (release)...\n' "$APP_BINARY_NAME"
  cargo build --manifest-path "$NATIVE_MANIFEST" --release
fi

APP_BINARY_SRC="$NATIVE_DIR/target/release/$APP_BINARY_NAME"
[[ -x "$APP_BINARY_SRC" ]] || die "built binary not found or not executable: $APP_BINARY_SRC"

if [[ -n "$ORBYND_BIN" ]]; then
  [[ -x "$ORBYND_BIN" ]] || die "--orbynd-bin not found or not executable: $ORBYND_BIN"
else
  if [[ -x "$REPO_ROOT/target/release/orbynd" ]]; then
    ORBYND_BIN="$REPO_ROOT/target/release/orbynd"
  elif [[ -x "$REPO_ROOT/target/debug/orbynd" ]]; then
    ORBYND_BIN="$REPO_ROOT/target/debug/orbynd"
  fi
fi

mkdir -p "$OUT_DIR"
OUT_DIR="$(cd "$OUT_DIR" && pwd)"

APP_BUNDLE="$OUT_DIR/$PRODUCT_NAME.app"
CONTENTS_DIR="$APP_BUNDLE/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RESOURCES_DIR="$CONTENTS_DIR/Resources"

printf '==> Assembling %s...\n' "$APP_BUNDLE"
rm -rf "$APP_BUNDLE"
mkdir -p "$MACOS_DIR" "$RESOURCES_DIR"

cp "$APP_BINARY_SRC" "$MACOS_DIR/$APP_BINARY_NAME"
chmod 755 "$MACOS_DIR/$APP_BINARY_NAME"
cp "$INFO_PLIST_SRC" "$CONTENTS_DIR/Info.plist"
cp "$ICON_ICNS_SRC" "$RESOURCES_DIR/icon.icns"

if [[ -x /usr/bin/plutil ]]; then
  /usr/bin/plutil -replace CFBundleShortVersionString -string "$VERSION" "$CONTENTS_DIR/Info.plist"
  /usr/bin/plutil -replace CFBundleVersion -string "$VERSION" "$CONTENTS_DIR/Info.plist"
  /usr/bin/plutil -replace CFBundleName -string "$PRODUCT_NAME" "$CONTENTS_DIR/Info.plist"
  /usr/bin/plutil -replace CFBundleDisplayName -string "$PRODUCT_NAME" "$CONTENTS_DIR/Info.plist"
else
  die "plutil not found at /usr/bin/plutil"
fi

BUNDLED_ORBYND=""
if [[ -n "$ORBYND_BIN" ]]; then
  mkdir -p "$RESOURCES_DIR/bin"
  BUNDLED_ORBYND="$RESOURCES_DIR/bin/orbynd"
  cp "$ORBYND_BIN" "$BUNDLED_ORBYND"
  chmod 755 "$BUNDLED_ORBYND"
  printf '==> Bundled orbynd from %s\n' "$ORBYND_BIN"
else
  printf 'note: orbynd binary not found (checked target/release/orbynd and target/debug/orbynd); skipping Contents/Resources/bin/orbynd\n'
fi

require_tool codesign

sign_binary() {
  local target="$1"
  if [[ "$SIGN_IDENTITY" == "-" ]]; then
    codesign --force --sign - --entitlements "$ENTITLEMENTS_PLIST" "$target"
  else
    codesign --force --sign "$SIGN_IDENTITY" --options runtime --timestamp --entitlements "$ENTITLEMENTS_PLIST" "$target"
  fi
}

printf '==> Signing bundle with identity: %s\n' "$SIGN_IDENTITY"
if [[ -n "$BUNDLED_ORBYND" ]]; then
  sign_binary "$BUNDLED_ORBYND"
fi
sign_binary "$MACOS_DIR/$APP_BINARY_NAME"
sign_binary "$APP_BUNDLE"

printf '==> Verifying bundle signature...\n'
codesign --verify --deep --strict --verbose=2 "$APP_BUNDLE"

TMP_DIRS=()
cleanup() {
  local d
  if ((${#TMP_DIRS[@]} > 0)); then
    for d in "${TMP_DIRS[@]}"; do
      if [[ -n "$d" && -d "$d" ]]; then
        rm -rf "$d"
      fi
    done
  fi
}
trap cleanup EXIT

ARCH="$(uname -m)"
ARTIFACT_BASE="${PRODUCT_NAME// /-}"
DMG_PATH="$OUT_DIR/${ARTIFACT_BASE}-${VERSION}-${ARCH}.dmg"
NOTARIZE_ARTIFACT=""

if [[ "$NO_DMG" -eq 0 ]]; then
  require_tool hdiutil
  TMP_ROOT="${TMPDIR:-/tmp}"
  DMG_STAGE="$(mktemp -d "${TMP_ROOT%/}/orbyn-dmg-stage.XXXXXX")"
  TMP_DIRS+=("$DMG_STAGE")

  cp -R "$APP_BUNDLE" "$DMG_STAGE/"
  ln -s /Applications "$DMG_STAGE/Applications"

  rm -f "$DMG_PATH"
  printf '==> Creating DMG at %s...\n' "$DMG_PATH"
  hdiutil create \
    -volname "$PRODUCT_NAME" \
    -srcfolder "$DMG_STAGE" \
    -ov \
    -format UDZO \
    "$DMG_PATH"

  if [[ "$SIGN_IDENTITY" != "-" ]]; then
    printf '==> Signing DMG...\n'
    codesign --force --sign "$SIGN_IDENTITY" --timestamp "$DMG_PATH"
  fi
  NOTARIZE_ARTIFACT="$DMG_PATH"
fi

if [[ "$NOTARIZE" -eq 1 ]]; then
  STAPLE_TARGET="$APP_BUNDLE"
  if [[ -z "$NOTARIZE_ARTIFACT" ]]; then
    TMP_ROOT="${TMPDIR:-/tmp}"
    ZIP_STAGE="$(mktemp -d "${TMP_ROOT%/}/orbyn-notary-zip.XXXXXX")"
    TMP_DIRS+=("$ZIP_STAGE")
    NOTARIZE_ARTIFACT="$ZIP_STAGE/${ARTIFACT_BASE}-${VERSION}-${ARCH}.zip"
    ditto -c -k --keepParent "$APP_BUNDLE" "$NOTARIZE_ARTIFACT"
  else
    STAPLE_TARGET="$NOTARIZE_ARTIFACT"
  fi

  printf '==> Submitting %s for notarization...\n' "$NOTARIZE_ARTIFACT"
  xcrun notarytool submit "$NOTARIZE_ARTIFACT" "${NOTARY_ARGS[@]}" --wait

  printf '==> Stapling notarization ticket to %s...\n' "$STAPLE_TARGET"
  xcrun stapler staple "$STAPLE_TARGET"
fi

printf '==> Packaging complete:\n'
printf '    App: %s\n' "$APP_BUNDLE"
if [[ "$NO_DMG" -eq 0 ]]; then
  printf '    DMG: %s\n' "$DMG_PATH"
fi
