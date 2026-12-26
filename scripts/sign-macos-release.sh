#!/bin/bash
# Signs a built macOS app bundle for release, per binary: orbyn-engine-host gets engine-host/entitlements.plist,
# the main app bundle gets desktop/src-tauri/entitlements.plist (audio-input only for Microphone under hardened runtime),
# and every other binary (orbynd, orbyn, frameworks, SDK/model native files) keeps the default hardened runtime with no entitlements.
#
# Why per binary: Tauri's bundle.macOS.entitlements is one file, so release signing signs every sidecar and native file
# individually before sealing the app bundle with the main app's minimal entitlements.
#
# The order is inside-out: the engine SDK native files, then the other sidecars, then the host, then the bundle itself.
# The bundle seal is made last because it hashes every binary it covers; signing one after it would break the bundle.
#
# Run it on the app-only build (`--bundles app`, `createUpdaterArtifacts: false`), BEFORE the dmg
# (`scripts/pack-macos-dmg.sh`) and the updater archive are made from that app, so both are made from
# the signed bundle without Tauri recreating or re-signing the .app (#2418).
#
# Usage: scripts/sign-macos-release.sh [--identity <name>] <path/to/App.app>
set -euo pipefail

usage="Usage: scripts/sign-macos-release.sh [--identity <name>] <path/to/App.app>"
identity="${APPLE_SIGNING_IDENTITY:--}"
app=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --identity)
      [ "$#" -ge 2 ] || { echo "$usage" >&2; exit 2; }
      identity="$2"
      shift 2
      ;;
    -*)
      echo "$usage" >&2
      exit 2
      ;;
    *)
      [ -z "$app" ] || { echo "$usage" >&2; exit 2; }
      app="$1"
      shift
      ;;
  esac
done

[ -n "$app" ] || { echo "$usage" >&2; exit 2; }
[ -d "$app" ] || { echo "sign-macos-release: not a directory: $app" >&2; echo "$usage" >&2; exit 2; }

source "$(dirname "$0")/macos-release-host.sh"
main_executable="$(plutil -extract CFBundleExecutable raw -o - "$app/Contents/Info.plist")"
host="$app/Contents/MacOS/orbyn-engine-host"
check_release_host "$app/Contents/MacOS/$main_executable" "$host"

# A Developer ID signature needs a secure timestamp; an ad hoc one cannot have a timestamp. Never --timestamp=none.
codesign_args=(--force --options runtime)
if [ "$identity" != "-" ]; then
  codesign_args+=(--timestamp)
fi
codesign_args+=(--sign "$identity")

sign_file() {
  codesign "${codesign_args[@]}" "$@"
}

# a. The engine SDKs' native files and any native libraries under Contents/Resources/models are resources, so the bundle seal does not sign them by itself; frameworks, if any, go first too.
while IFS= read -r -d '' file; do
  case "$(file -b "$file")" in
    *Mach-O*)
      sign_file "$file"
      echo "Signed (no entitlements): $file"
      ;;
  esac
done < <(find "$app/Contents/Resources/sdk" "$app/Contents/Resources/models" "$app/Contents/Frameworks" -type f -print0 2>/dev/null)

# Nested helper .app bundles (e.g., Orbyn Computer Use.app) are signed inside-out with hardened runtime
# and no entitlements before sealing the outer app bundle.
for helper_dir in "$app/Contents/Helpers" "$app/Contents/Resources/helpers"; do
  [ -d "$helper_dir" ] || continue
  while IFS= read -r -d '' helper_app; do
    while IFS= read -r -d '' helper_bin; do
      case "$(file -b "$helper_bin")" in
        *Mach-O*)
          sign_file "$helper_bin"
          echo "Signed (no entitlements): $helper_bin"
          ;;
      esac
    done < <(find "$helper_app/Contents" -type f -print0 2>/dev/null)
    sign_file "$helper_app"
    codesign --verify --deep --strict "$helper_app"
    echo "Signed nested helper (no entitlements): $helper_app"
  done < <(find "$helper_dir" -maxdepth 1 -type d -name '*.app' -print0 2>/dev/null)
done

# b. Every other Mach-O in MacOS except the main executable (the bundle's signature signs it) and the host.
while IFS= read -r -d '' file; do
  if [ "$file" = "$app/Contents/MacOS/$main_executable" ] || [ "$file" = "$host" ]; then
    continue
  fi
  case "$(file -b "$file")" in
    *Mach-O*)
      sign_file "$file"
      echo "Signed (no entitlements): $file"
      ;;
  esac
done < <(find "$app/Contents/MacOS" -type f -print0 2>/dev/null)

# c. The host gets only its three V8/Node entitlements.
if [ -s "$host" ]; then
  sign_file --entitlements "$(dirname "$0")/../engine-host/entitlements.plist" "$host"
  echo "Signed (engine-host entitlements): $host"
fi

# d. The bundle last, with no --deep and only the main app's minimal entitlements (audio-input):
# its seal covers the binaries signed above without changing sidecar signatures.
codesign "${codesign_args[@]}" --entitlements "$(dirname "$0")/../desktop/src-tauri/entitlements.plist" "$app"
echo "Signed bundle (main app entitlements): $app"

# e. Verify the seal before executing anything. Developer ID releases also
# exercise Node/V8 startup with the offline fake family and no inherited secrets.
"$(dirname "$0")/check-macos-entitlements.sh" --release "$app"
if [ "$identity" != "-" ] && [ -s "$host" ]; then
  python3 - "$host" <<'PY'
import json, subprocess, sys
try:
    result = subprocess.run([sys.argv[1], "fake"], env={}, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                            timeout=10, check=True)
    hello = json.loads(result.stdout)
    if not isinstance(hello, dict) or hello.get("type") != "hello" or hello.get("family") != "fake":
        sys.exit("FAIL: signed orbyn-engine-host did not send its fake hello")
except (OSError, ValueError, subprocess.SubprocessError):
    sys.exit("FAIL: signed orbyn-engine-host startup failed")
PY
fi
