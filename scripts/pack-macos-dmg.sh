#!/bin/bash
# Packages an already-signed macOS .app bundle into a compressed read-only .dmg
# without invoking Tauri's DMG bundler (which recreates and re-signs the .app,
# stripping engine-host entitlements; see #2418).
#
# Usage: scripts/pack-macos-dmg.sh <path/to/App.app> <path/to/out.dmg>
set -euo pipefail

usage="Usage: scripts/pack-macos-dmg.sh <path/to/App.app> <path/to/out.dmg>"
if [ "$#" -ne 2 ]; then
  echo "$usage" >&2
  exit 2
fi

app="$1"
dmg="$2"

if [ ! -d "$app" ]; then
  echo "pack-macos-dmg: not a directory: $app" >&2
  exit 2
fi

app_name="$(basename "$app")"
vol_name="${app_name%.app}"
staging="$(mktemp -d)"
cleanup() {
  rm -rf "$staging"
}
trap cleanup EXIT

# ditto preserves symlinks, extended attributes, and code signatures verbatim.
ditto "$app" "$staging/$app_name"
ln -s /Applications "$staging/Applications"

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
if [ -f "$repo_root/LICENSE" ]; then
  cp "$repo_root/LICENSE" "$staging/LICENSE"
fi

mkdir -p "$(dirname "$dmg")"
rm -f "$dmg"
hdiutil create \
  -volname "$vol_name" \
  -srcfolder "$staging" \
  -ov \
  -format UDZO \
  "$dmg"

echo "Packed DMG: $dmg"
