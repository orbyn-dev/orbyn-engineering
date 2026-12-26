#!/bin/bash
# Release check for docs/account-threat-model.md controls 6 and 7: the entitlements and hardened runtime of every
# binary in a macOS app bundle. Fails on anything not listed here.
#
#   orbyn-engine-host (a Node single executable): may carry only allow-jit, allow-unsigned-executable-memory and
#     disable-library-validation. V8 needs the first two to run; the third lets the injected Node runtime load its own
#     code. Without them the host crashes at start (engine-host/README.md).
#   the main app executable (CFBundleExecutable): may carry only com.apple.security.device.audio-input so macOS
#     hardened runtime permits Microphone TCC prompts and audio capture.
#   every other Mach-O (orbynd, orbyn, frameworks, and the native files of the engine SDKs under
#     Contents/Resources/sdk): no entitlement at all. Above all not
#     get-task-allow or disable-library-validation, which would let a same-user process read orbynd's memory.
#   get-task-allow: never, on any binary.
#
# It also verifies the bundle's signature as a whole (control 7).
# --release requires the hardened runtime flag on every binary and all three host permissions set to true.
# Only Intel-only apps can omit the host or ship its empty placeholder.
# Usage: scripts/check-macos-entitlements.sh [--release] <path/to/App.app>
set -euo pipefail

release=0
if [ "${1:-}" = "--release" ]; then release=1; shift; fi
app="${1:-}"
[ -d "$app" ] || { echo "usage: $0 [--release] <App.app>" >&2; exit 2; }

host_allowed="com.apple.security.cs.allow-jit com.apple.security.cs.allow-unsigned-executable-memory com.apple.security.cs.disable-library-validation"
app_allowed="com.apple.security.device.audio-input"
main_executable="$(plutil -extract CFBundleExecutable raw -o - "$app/Contents/Info.plist")"
host="$app/Contents/MacOS/orbyn-engine-host"
if [ "$release" = 1 ]; then
  source "$(dirname "$0")/macos/release-host.sh"
  check_release_host "$app/Contents/MacOS/$main_executable" "$host"
fi
host_checked=0
failures=0
checked=0

fail() { echo "FAIL: $1" >&2; failures=$((failures + 1)); }

check_entitlements() {
  # Empty output is valid for a signed helper. A failed extraction or malformed
  # plist must propagate through pipefail even if codesign emitted some data.
  codesign -d --entitlements :- "$1" 2>/dev/null | python3 -c '
import plistlib, sys
name, permitted, required = sys.argv[1:]
data = sys.stdin.buffer.read()
start = data.find(b"<?xml")
entries = plistlib.loads(data[start:] if start >= 0 else data) if data else {}
if not isinstance(entries, dict):
    sys.exit("invalid entitlement dictionary")
allowed = set(permitted.split())
for key in entries:
    if key not in allowed:
        sys.exit(f"{name} carries {key}, which is not allowed for it")
if required == "1":
    for key in allowed:
        if entries.get(key) is not True:
            sys.exit(f"{name} requires {key} set to true")
' "$2" "$3" "$4"
}

while IFS= read -r -d '' file; do
  case "$(file -b "$file")" in
    *Mach-O*) ;;
    *) continue ;;
  esac
  checked=$((checked + 1))
  name="$(basename "$file")"
  allowed=""
  required=0
  if [ "$file" = "$host" ]; then
    allowed="$host_allowed"
    required="$release"
    host_checked=1
  elif [ -n "$main_executable" ] && [ "$file" = "$app/Contents/MacOS/$main_executable" ]; then
    allowed="$app_allowed"
  fi
  check_entitlements "$file" "$name" "$allowed" "$required" || fail "cannot verify entitlements for $file"
  if [ "$release" = 1 ]; then
    # Captured first: grep -q closing a pipe early would make codesign fail under pipefail.
    details="$(codesign -dv "$file" 2>&1 || true)"
    grep -Eq 'flags=0x[0-9a-f]+\(([a-z,]*,)?runtime(,[a-z,]*)?\)' <<<"$details" \
      || fail "$name has no hardened runtime flag"
  fi
done < <(find "$app/Contents/MacOS" "$app/Contents/Frameworks" "$app/Contents/Helpers" "$app/Contents/Resources/sdk" "$app/Contents/Resources/models" "$app/Contents/Resources/helpers" -type f -print0 2>/dev/null)

if [ "$release" = 1 ] && [ -s "$host" ] && [ "$host_checked" = 0 ]; then
  fail "orbyn-engine-host was not inspected"
fi

# Control 7: the bundle's signature must verify as a whole, so a replaced or edited binary fails. Where the app sits
# (not a folder a process of the same user can rewrite) is the OS's rule, App Management, and is not checked here.
codesign --verify --deep --strict "$app" 2>/dev/null || fail "the app's signature does not verify (codesign --verify --deep --strict)"
for helper_dir in "$app/Contents/Helpers" "$app/Contents/Resources/helpers"; do
  [ -d "$helper_dir" ] || continue
  while IFS= read -r -d '' helper_app; do
    codesign --verify --deep --strict "$helper_app" 2>/dev/null \
      || fail "nested helper signature does not verify (codesign --verify --deep --strict): $helper_app"
  done < <(find "$helper_dir" -maxdepth 1 -type d -name '*.app' -print0 2>/dev/null)
done

[ "$checked" -gt 0 ] || { echo "FAIL: no Mach-O binary found in $app" >&2; exit 1; }
if [ "$release" = 0 ]; then echo "Hardened runtime: not checked (no --release; an ad hoc build has none)."; fi
if [ "$failures" -gt 0 ]; then
  echo "$failures problem(s) in $checked binaries." >&2
  exit 1
fi
echo "Entitlements ok: $checked binaries checked."
