# Shared preflight for the signer and the standalone release checker.
# Match host-plan.mjs using the app architecture, even when cross-building.
check_release_host() {
  local main="$1" host="$2" arch
  arch="$(lipo -archs "$main")" || return 1
  if [ "$arch" = x86_64 ] && [ ! -s "$host" ] && [ ! -L "$host" ] && { [ ! -e "$host" ] || [ -f "$host" ]; }; then
    return 0 # Intel uses Rust drivers and can have an empty placeholder.
  fi
  if [ -f "$host" ] && [ ! -L "$host" ] && [ -x "$host" ] && [[ "$(file -b "$host")" == *Mach-O*executable* ]]; then
    case " $arch " in
      *" arm64 "*) lipo "$host" -verify_arch arm64 && return 0 ;;
      *" arm64e "*) lipo "$host" -verify_arch arm64e && return 0 ;;
      " x86_64 ") lipo "$host" -verify_arch x86_64 && return 0 ;;
    esac
  fi
  echo "FAIL: expected an executable Mach-O orbyn-engine-host for $arch at $host" >&2
  return 1
}
