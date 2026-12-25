#!/bin/bash
# Signs a local macOS bundle with APPLE_SIGNING_IDENTITY (when explicitly set), else auto-detects the local
# "Orbyn Local Dev" codesigning certificate (by SHA-1 hash) to preserve macOS TCC grants across rebuilds, falling
# back to ad-hoc "-" (like release.yml when it has no Apple identity, hardenedRuntime false): the whole bundle gets
# one seal, so `codesign --verify --deep --strict` passes. Run it after `tauri build` (npm run build in desktop/).
# Usage: scripts/sign-adhoc-macos.sh [path/to/Orbyn Engineering.app]
set -euo pipefail
if [ -n "${APPLE_SIGNING_IDENTITY+x}" ] && [ -n "$APPLE_SIGNING_IDENTITY" ]; then
  identity="$APPLE_SIGNING_IDENTITY"
elif [ "${APPLE_SIGNING_IDENTITY+set}" = "set" ]; then
  identity="-"
else
  identities="$(security find-identity -v -p codesigning 2>/dev/null || true)"
  dev_hash="$(printf '%s\n' "$identities" | awk '/"Orbyn Local Dev"/ { print $2; exit }')"
  if [ -n "$dev_hash" ]; then
    identity="$dev_hash"
  else
    identity="-"
  fi
fi
app="${1:-$(dirname "$0")/../desktop/src-tauri/target/release/bundle/macos/Orbyn Engineering.app}"
[ -d "$app" ] || { echo "sign-adhoc-macos: no app bundle at $app" >&2; exit 1; }
# No hardened runtime: ad hoc builds are not notarized, and the engine host (a Node executable) needs
# entitlements only under the hardened runtime. Sidecars are signed inside-out by --deep.
# The engine SDKs' native files (Contents/Resources/sdk) and any native libraries under Contents/Resources/models
# are resources to --deep, so they are signed first, one by one, with no entitlements; the bundle seal then covers them.
while IFS= read -r -d '' file; do
  case "$(file -b "$file")" in
    *Mach-O*) codesign --force --sign "$identity" "$file" ;;
  esac
done < <(find "$app/Contents/Resources/sdk" "$app/Contents/Resources/models" -type f -print0 2>/dev/null)

# Sign nested helper .app bundles inside-out (e.g., Orbyn Computer Use.app) BEFORE sealing the outer bundle.
# Tauri's `bundle.resources` stages helpers under Contents/Resources/helpers (where `codesign --deep` does not
# recurse), and Contents/Helpers is also covered if a helper bundle is placed in Apple's standard Helpers folder.
# Signing each helper's Mach-O binaries and .app wrapper first preserves its bundle seal and designated requirement.
helper_apps=()
for helper_dir in "$app/Contents/Helpers" "$app/Contents/Resources/helpers"; do
  [ -d "$helper_dir" ] || continue
  while IFS= read -r -d '' helper_app; do
    helper_apps+=("$helper_app")
    while IFS= read -r -d '' helper_bin; do
      case "$(file -b "$helper_bin")" in
        *Mach-O*) codesign --force --sign "$identity" "$helper_bin" ;;
      esac
    done < <(find "$helper_app/Contents" -type f -print0 2>/dev/null)
    codesign --force --sign "$identity" "$helper_app"
    codesign --verify --deep --strict "$helper_app"
    echo "Signed ($identity) and verified nested helper: $helper_app"
  done < <(find "$helper_dir" -maxdepth 1 -type d -name '*.app' -print0 2>/dev/null)
done

codesign --force --deep --sign "$identity" "$app"
codesign --verify --deep --strict --verbose=2 "$app"
if [ "${#helper_apps[@]}" -gt 0 ]; then
  for helper_app in "${helper_apps[@]}"; do
    codesign --verify --deep --strict "$helper_app"
  done
fi
echo "Signed ($identity) and verified: $app"
