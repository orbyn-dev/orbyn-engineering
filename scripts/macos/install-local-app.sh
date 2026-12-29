#!/bin/bash
# Installs a freshly built local macOS `Orbyn Engineering.app` into `/Applications/Orbyn Engineering.app`
# without replacing the destination directory inode. Keeping the directory inode stable ensures macOS Dock
# `persistent-apps` bookmarks stay valid and never spawn duplicate Dock icons across rebuilds.
#
# A signed Computer Use helper is mirrored beside the desktop app.
# Usage:
#   scripts/macos/install-local-app.sh [options] [src_app] [dest_app]
#
# Options:
#   --src <path>       Source .app bundle (default: desktop/src-tauri/target/release/bundle/macos/Orbyn Engineering.app)
#   --dest <path>      Destination .app bundle (default: /Applications/Orbyn Engineering.app)
#   --restart-helper   Also gracefully quit any running Orbyn Computer Use helper app
#   --launch           Open the installed .app after verification passes
#   --no-quit          Skip quitting running app/helper processes (useful for temp-dir testing)
#   -h, --help         Show this help text
set -euo pipefail

APP_BUNDLE_ID="com.kinqsradio.orbyn.engineering"
HELPER_BUNDLE_ID="com.kinqsradio.orbyn.computer-use"
HELPER_APP_NAME="Orbyn Computer Use.app"

SCRIPT_DIR="$(cd -- "$(dirname "$0")" && pwd -P)"
DEFAULT_SRC="${SCRIPT_DIR}/../../desktop/src-tauri/target/release/bundle/macos/Orbyn Engineering.app"
DEFAULT_DEST="/Applications/Orbyn Engineering.app"

usage() {
  cat <<EOF
Usage: scripts/macos/install-local-app.sh [options] [src_app] [dest_app]

Options:
  --src <path>       Source .app bundle (default: ${DEFAULT_SRC})
  --dest <path>      Destination .app bundle (default: ${DEFAULT_DEST})
  --restart-helper   Also gracefully quit any running Orbyn Computer Use helper app
  --launch           Open the installed .app after verification passes
  --no-quit          Skip quitting running app/helper processes
  -h, --help         Show this help text
EOF
}

if [ "$(uname -s)" != "Darwin" ]; then
  echo "install-local-app: macOS only (requires codesign, ditto, rsync, stat -f)" >&2
  exit 1
fi

src=""
dest=""
restart_helper=0
launch_after=0
no_quit=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --src)
      [ "$#" -ge 2 ] || { echo "install-local-app: --src requires a path" >&2; exit 2; }
      src="$2"
      shift 2
      ;;
    --dest)
      [ "$#" -ge 2 ] || { echo "install-local-app: --dest requires a path" >&2; exit 2; }
      dest="$2"
      shift 2
      ;;
    --restart-helper)
      restart_helper=1
      shift
      ;;
    --launch)
      launch_after=1
      shift
      ;;
    --no-quit)
      no_quit=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    -*)
      echo "install-local-app: unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
    *)
      if [ -z "$src" ]; then
        src="$1"
      elif [ -z "$dest" ]; then
        dest="$1"
      else
        echo "install-local-app: unexpected positional argument: $1" >&2
        usage >&2
        exit 2
      fi
      shift
      ;;
  esac
done

src="${src:-$DEFAULT_SRC}"
dest="${dest:-$DEFAULT_DEST}"

strip_trailing_slashes() {
  local p="$1"
  while [ "$p" != "/" ] && [ "${p%/}" != "$p" ]; do
    p="${p%/}"
  done
  printf '%s' "$p"
}

src="$(strip_trailing_slashes "$src")"
dest="$(strip_trailing_slashes "$dest")"

if [ -z "$src" ] || [ "$src" = "/" ] || [[ "$src" != *.app ]]; then
  echo "install-local-app: source path must end with .app: ${src:-<empty>}" >&2
  exit 1
fi

if [ -z "$dest" ] || [ "$dest" = "/" ] || [[ "$dest" != *.app ]]; then
  echo "install-local-app: destination path must end with .app (refusing unsafe path): ${dest:-<empty>}" >&2
  exit 1
fi

if [ ! -d "$src" ]; then
  echo "install-local-app: source app bundle not found: $src" >&2
  exit 1
fi

if [ -L "$dest" ]; then
  echo "install-local-app: refusing to overwrite symlink destination: $dest" >&2
  exit 1
fi

if [ -e "$dest" ] && [ ! -d "$dest" ]; then
  echo "install-local-app: destination exists and is not a directory: $dest" >&2
  exit 1
fi

verify_bundle_id() {
  local bundle="$1"
  local role="$2"
  local plist="${bundle}/Contents/Info.plist"
  if [ ! -f "$plist" ]; then
    echo "install-local-app: ${role} is missing Contents/Info.plist: ${bundle}" >&2
    exit 1
  fi
  local actual_id
  actual_id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$plist" 2>/dev/null || true)"
  if [ "$actual_id" != "$APP_BUNDLE_ID" ]; then
    echo "install-local-app: ${role} CFBundleIdentifier mismatch (expected ${APP_BUNDLE_ID}, got ${actual_id:-<missing>}): ${bundle}" >&2
    exit 1
  fi
}

verify_bundle_id "$src" "source bundle"

src_real="$(cd -- "$src" && pwd -P)"
if [ -d "$dest" ]; then
  verify_bundle_id "$dest" "existing destination bundle"
  dest_real="$(cd -- "$dest" && pwd -P)"
  if [ "$src_real" = "$dest_real" ]; then
    echo "install-local-app: source and destination refer to the same bundle: $dest_real" >&2
    exit 1
  fi
fi

run_jxa_bundle_op() {
  local op="$1"
  local bundle_id="$2"
  local output
  if ! output="$(osascript -l JavaScript - "$op" "$bundle_id" <<'JXA'
ObjC.import("AppKit");
function run(argv) {
  var op = argv[0];
  var bundleId = argv[1];
  var apps = $.NSRunningApplication.runningApplicationsWithBundleIdentifier(bundleId);
  var n = apps.count;
  if (op === "terminate") {
    for (var i = 0; i < n; i++) {
      apps.objectAtIndex(i).terminate;
    }
  }
  return String(n);
}
JXA
)"; then
    echo "install-local-app: osascript failed while querying/terminating ${bundle_id}" >&2
    exit 1
  fi
  if ! [[ "$output" =~ ^[0-9]+$ ]]; then
    echo "install-local-app: unexpected osascript output for ${bundle_id}: ${output}" >&2
    exit 1
  fi
  printf '%s' "$output"
}

quit_bundle_id() {
  local bundle_id="$1"
  local label="$2"
  local count
  count="$(run_jxa_bundle_op terminate "$bundle_id")"
  if [ "$count" -eq 0 ]; then
    return 0
  fi
  echo "Requested graceful quit for ${label} (${bundle_id}, ${count} running instance(s))..."
  local attempt=0
  while [ "$attempt" -lt 20 ]; do
    local remaining
    remaining="$(run_jxa_bundle_op count "$bundle_id")"
    if [ "$remaining" -eq 0 ]; then
      return 0
    fi
    sleep 0.25
    attempt=$((attempt + 1))
  done
  echo "install-local-app: ${label} (${bundle_id}) did not exit cleanly within 5s; aborting before touching ${dest}" >&2
  exit 1
}

verify_bundle() {
  local bundle="$1"
  codesign --verify --deep --strict --verbose=2 "$bundle"
  local helper_app
  for helper_app in \
    "$bundle/Contents/Resources/helpers/${HELPER_APP_NAME}" \
    "$bundle/Contents/Helpers/${HELPER_APP_NAME}"; do
    if [ -d "$helper_app" ]; then
      codesign --verify --deep --strict --verbose=2 "$helper_app"
    fi
  done
}

embedded_helper() {
  local app
  for app in "$1/Contents/Resources/helpers/$HELPER_APP_NAME" "$1/Contents/Helpers/$HELPER_APP_NAME"; do
    if [ -e "$app" ] || [ -L "$app" ]; then
      printf '%s' "$app"
      return
    fi
  done
}

verify_helper() {
  local app="$1" plist="$1/Contents/Info.plist" links
  links="$(find "$app" -type l -print -quit)"
  if [ -n "$links" ] || [ ! -x "$app/Contents/MacOS/orbyn-computer-use" ] ||
     [ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$plist")" != "$HELPER_BUNDLE_ID" ] ||
     [ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$plist")" != "orbyn-computer-use" ]; then
    echo "install-local-app: refusing unrecognized helper: $app" >&2
    exit 1
  fi
  codesign --verify --deep --strict "$app"
}

install_helper() {
  mkdir -p "$(dirname "$dest")"
  stage="$(mktemp -d "$(dirname "$dest")/.orbyn-install.XXXXXXXX")"
  trap 'rm -rf -- "$stage"' EXIT
  ditto "$helper_src" "$stage/$HELPER_APP_NAME"
  verify_helper "$stage/$HELPER_APP_NAME"
  diff -qr "$helper_src" "$stage/$HELPER_APP_NAME"
  # Publish the whole signed bundle. Never merge trees or replace a new arrival.
  /usr/bin/python3 - "$stage/$HELPER_APP_NAME" "$helper_dest" "$previous" <<'PYTHON'
import ctypes, os, subprocess, sys
source, target, previous = sys.argv[1:]
flags = 0x4  # RENAME_EXCL
if previous:
    if os.path.islink(target):
        sys.exit("install-local-app: helper became a symlink")
    subprocess.run(["/usr/bin/diff", "-qr", previous, target], check=True)
    flags = 0x2  # RENAME_SWAP
libc = ctypes.CDLL(None, use_errno=True)
if libc.renamex_np(os.fsencode(source), os.fsencode(target), flags):
    sys.exit("install-local-app: " + os.strerror(ctypes.get_errno()))
PYTHON
  rm -rf -- "$stage"
  trap - EXIT
}

# 1. Verify the source bundle (and nested helper app if present) BEFORE quitting or modifying destination.
echo "Verifying source bundle: $src"
verify_bundle "$src"

helper_src="$(embedded_helper "$src")"
helper_dest="$(dirname "$dest")/$HELPER_APP_NAME"
previous=""
if [ -n "$helper_src" ]; then
  verify_helper "$helper_src"
  if [ "$helper_dest" = "$dest" ] || [ -L "$helper_dest" ]; then
    echo "install-local-app: unsafe helper destination: $helper_dest" >&2
    exit 1
  fi
  if [ -e "$helper_dest" ]; then
    verify_helper "$helper_dest"
    if diff -qr "$helper_src" "$helper_dest" >/dev/null; then
      helper_src=""
    else
      # A matching name or bundle identifier alone does not establish ownership.
      previous="$(embedded_helper "$dest")"
      if [ -z "$previous" ] || ! diff -qr "$previous" "$helper_dest" >/dev/null; then
        echo "install-local-app: refusing to replace unmanaged helper: $helper_dest" >&2
        exit 1
      fi
      verify_bundle "$dest"
      verify_helper "$previous"
    fi
  fi
fi

# 2. Gracefully quit running Orbyn Engineering (and helper if requested).
if [ "$no_quit" -eq 0 ]; then
  quit_bundle_id "$APP_BUNDLE_ID" "Orbyn Engineering"
  if [ "$restart_helper" -eq 1 ]; then
    quit_bundle_id "$HELPER_BUNDLE_ID" "Orbyn Computer Use"
  fi
fi

if [ -n "$helper_src" ]; then
  install_helper
  echo "Installed and verified: $helper_dest"
fi

# 3. Install or update in-place, preserving destination directory inode when updating.
if [ -d "$dest" ]; then
  inode_before="$(stat -f '%i' "$dest")"
  echo "Destination inode before update: ${inode_before} (${dest})"
  rsync -a --checksum --delete "${src}/" "${dest}/"
  touch "$dest"
  inode_after="$(stat -f '%i' "$dest")"
  echo "Destination inode after update:  ${inode_after} (${dest})"
  if [ "$inode_before" != "$inode_after" ]; then
    echo "install-local-app: ERROR: destination inode changed (${inode_before} -> ${inode_after})" >&2
    exit 1
  fi
  echo "Inode preserved: ${inode_before}"
else
  mkdir -p "$(dirname "$dest")"
  echo "Destination inode before install: (none - fresh install)"
  ditto "$src" "$dest"
  inode_after="$(stat -f '%i' "$dest")"
  echo "Destination inode after install:  ${inode_after} (${dest})"
fi

# 4. Re-verify the installed bundle (and nested helper app if present) after copying.
echo "Verifying installed bundle: $dest"
verify_bundle "$dest"

echo "Installed and verified: $dest"

if [ "$launch_after" -eq 1 ]; then
  echo "Launching: $dest"
  open "$dest"
fi
