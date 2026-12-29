#!/bin/sh
# Installs the `orbyn` command on macOS from a GitHub release, without the desktop app.
#
#   curl -fsSL https://raw.githubusercontent.com/orbyn-dev/orbyn-engineering/main/scripts/install.sh | sh
#
# ORBYN_VERSION=1.2.3 pins an exact release; ORBYN_CHANNEL=nightly takes the nightly
# release instead of the latest stable one. The command and its service go to
# ~/.local/share/orbyn/cli and a small launcher to ~/.local/bin/orbyn
# (ORBYN_INSTALL_DIR and ORBYN_HOME move them). The archive must match its .sha256.
# On Windows, use install.ps1.
set -eu

repo="orbyn-dev/orbyn-engineering"
base="${ORBYN_INSTALL_BASE:-https://github.com/$repo/releases}"
bin="${ORBYN_INSTALL_DIR:-$HOME/.local/bin}"
home="${ORBYN_HOME:-$HOME/.local/share/orbyn}"
channel="${ORBYN_CHANNEL:-stable}"
version="${ORBYN_VERSION:-}"

fail() {
  echo "orbyn install: $*" >&2
  exit 1
}

if [ -n "$version" ]; then
  # A version names one release folder: digits first, then letters, digits, dots, plus and hyphen only, so it cannot
  # carry a path, a query or a space into the download address.
  case "${version#v}" in
    [0-9]*) ;;
    *) fail "ORBYN_VERSION must look like 1.2.3 or v1.2.3-beta.1, not '$version'." ;;
  esac
  case "${version#v}" in
    *[!0-9A-Za-z.+-]*) fail "ORBYN_VERSION must look like 1.2.3 or v1.2.3-beta.1, not '$version'." ;;
  esac
  url="$base/download/v${version#v}"
else
  case "$channel" in
    stable) url="$base/latest/download" ;;
    nightly) url="$base/download/nightly" ;;
    *) fail "ORBYN_CHANNEL must be stable or nightly, not '$channel'." ;;
  esac
fi

case "$(uname -s)/$(uname -m)" in
  Darwin/arm64) target="aarch64-apple-darwin" ;;
  Darwin/x86_64) target="x86_64-apple-darwin" ;;
  Darwin/*) fail "this Mac's processor ($(uname -m)) has no build." ;;
  *) fail "this script installs on macOS; on Windows run install.ps1." ;;
esac

asset="orbyn-cli-$target.tar.gz"
work="$(mktemp -d "${TMPDIR:-/tmp}/orbyn-install.XXXXXX")"
stage=
launcher=
activating=
cleanup() {
  # A pending launcher and a consumed stage mean the new package is in place
  # but the entry point was not published. Put it back in our private stage.
  if [ -n "$activating" ] && [ -f "$launcher" ] && [ ! -e "$stage/cli" ]; then
    mv "$home/cli" "$stage/cli" || echo "orbyn install: could not undo package switch" >&2
  fi
  if [ -n "$stage" ]; then
    if [ ! -e "$home/cli" ] && [ ! -L "$home/cli" ] && { [ -e "$stage.old" ] || [ -L "$stage.old" ]; }; then
      mv "$stage.old" "$home/cli" ||
        echo "orbyn install: restore the previous command from $stage.old" >&2
    fi
    rm -rf "$stage"
  fi
  # Restoring cli can make a symlink to the launcher directory reachable again.
  if [ -n "$launcher" ]; then rm -f "$launcher"; fi
  rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 1' INT TERM

echo "Downloading $url/$asset"
curl -fsSL --proto '=https,http' -o "$work/$asset" "$url/$asset" ||
  fail "could not download $asset. Is there a release for this channel or version?"
curl -fsSL --proto '=https,http' -o "$work/$asset.sha256" "$url/$asset.sha256" ||
  fail "could not download $asset.sha256."

expected="$(cut -d ' ' -f 1 < "$work/$asset.sha256" | tr -d '\r\n')"
actual="$(shasum -a 256 "$work/$asset" | cut -d ' ' -f 1)"
[ -n "$expected" ] && [ "$expected" = "$actual" ] ||
  fail "$asset does not match its checksum; nothing was installed."

mkdir -p "$work/cli"
tar -xzf "$work/$asset" -C "$work/cli"
[ -x "$work/cli/orbyn" ] && [ -x "$work/cli/orbynd" ] ||
  fail "$asset does not hold orbyn and orbynd; nothing was installed."
[ ! -L "$work/cli/ui/index.html" ] && [ -f "$work/cli/ui/index.html" ] && [ -s "$work/cli/ui/index.html" ] ||
  fail "$asset needs a nonempty ui/index.html. Nothing was installed."
# The launcher must also work when called from a different directory.
case "$home" in
  /*) ;;
  *) home="$PWD/$home" ;;
esac
mkdir -p "$home" "$bin"
# Neither the launcher nor its temporary file can move with the package.
bin_path="$(CDPATH= cd -P "$bin" && pwd -P)"
for folder in "$home/cli" "$home/cli.old"; do
  [ -d "$folder" ] || continue
  package_path="$(CDPATH= cd -P "$folder" && pwd -P)"
  case "$bin_path/" in
    "$package_path/"*) fail "ORBYN_INSTALL_DIR must be outside cli and cli.old." ;;
  esac
done
# Finish any cross-volume copy while the old command is still usable.
stage="$(mktemp -d "$home/.orbyn-install.XXXXXX")"
mv "$work/cli" "$stage/cli"
# A launcher rather than a link, so `orbyn` finds `orbynd` and the UI beside itself.
[ ! -d "$bin/orbyn" ] || fail "the launcher path is a directory."
launcher="$(mktemp "$bin/.orbyn.XXXXXX")"
# Quote the program path as one literal shell word.
program="$(printf '%s\n' "$home/cli/orbyn" | sed "s/'/'\\\\''/g")"
cat > "$launcher" <<EOF
#!/bin/sh
exec '$program' "\$@"
EOF
chmod 755 "$launcher"

if [ -e "$home/cli" ] || [ -L "$home/cli" ]; then
  mv "$home/cli" "$stage.old"
fi
# A symlink inside the old package may have pointed to an external bin.
[ -f "$launcher" ] || fail "ORBYN_INSTALL_DIR must stay reachable without the old cli."
activating=1
mv "$stage/cli" "$home/cli" || fail "could not activate the new command."
mv -f "$launcher" "$bin/orbyn" || fail "could not publish the launcher."
rm -rf "$stage.old"

echo "Installed $("$bin/orbyn" --version 2>/dev/null || echo orbyn) to $bin/orbyn"
case ":$PATH:" in
  *":$bin:"*) ;;
  *) echo "Add $bin to your PATH to run orbyn from any folder." ;;
esac
