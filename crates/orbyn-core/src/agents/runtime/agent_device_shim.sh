#!/bin/sh
# Orbyn's agent-device gate (H27). See docs/devices.md, "Agent device access".
#
# The script reads ORBYN_AGENT_TOKEN_FILE, ORBYN_SERVICE_URL and ORBYN_THREAD_ID
# from the engine's environment. It asks the service about the one device named
# by --device, waits for the person's answer, and runs the real agent-device only
# after a once or thread answer. The token is read from its owner-only file and
# sent through a curl config on stdin, never in argv.
#
# Exit codes: 0 the real CLI ran; 1 the setup is missing; 2 a device is
# required; 3 no answer in 10 minutes; 4 denied; 5 the service answer could not
# be used. The read-only invocations that need no device are exactly: help,
# --help, -h, --version, -V and device status.

set -u

orbyn_fail_check() {
    printf '%s\n' "Orbyn could not check device access. The device CLI was not run." >&2
    exit 5
}

# The real CLI is a later PATH entry; never this shim's own folder.
find_real_cli() {
    orbyn_want=$1
    orbyn_found=
    orbyn_old_ifs=$IFS
    IFS=:
    set -f
    for orbyn_entry in ${PATH:-}; do
        [ -n "$orbyn_entry" ] || continue
        orbyn_dir=$(CDPATH= cd "$orbyn_entry" 2>/dev/null && pwd -P) || continue
        [ "$orbyn_dir" = "$orbyn_want" ] && continue
        orbyn_candidate=$orbyn_dir/agent-device
        if [ -f "$orbyn_candidate" ] && [ -x "$orbyn_candidate" ]; then
            orbyn_found=$orbyn_candidate
            break
        fi
    done
    set +f
    IFS=$orbyn_old_ifs
    [ -n "$orbyn_found" ] || return 1
    printf '%s\n' "$orbyn_found"
}

run_real_cli() {
    orbyn_real=$(find_real_cli "$orbyn_shim_dir") || {
        printf '%s\n' "Orbyn could not find the real agent-device CLI." >&2
        exit 1
    }
    # exec does not run the exit trap, so the temp folder goes first.
    [ -z "${orbyn_tmp:-}" ] || rm -rf "$orbyn_tmp"
    exec "$orbyn_real" "$@"
}

is_read_only_invocation() {
    case "${1:-}" in
        help|--help|-h|--version|-V) return 0 ;;
    esac
    if [ "${1:-}" = device ] && [ "${2:-}" = status ]; then
        return 0
    fi
    return 1
}

# One header line for curl's config reader. The token is never an argument.
curl_config() {
    printf 'header = "x-orbyn-agent-token: %s"\n' "$orbyn_token_config"
}

looks_like_json() {
    orbyn_compact=$(tr -d '[:space:]' < "$1" 2>/dev/null) || return 1
    case "$orbyn_compact" in
        '{'*'}') return 0 ;;
    esac
    return 1
}

status_field() {
    sed -n 's/.*"status"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$1" | head -n 1
}

id_field() {
    sed -n 's/.*"id"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$1" | head -n 1
}

reply_field() {
    sed -n 's/.*"reply"[[:space:]]*:[[:space:]]*"\(.*\)".*/\1/p' "$1" | head -n 1
}

unescape_reply() {
    printf '%s' "$1" | sed -e 's/\\n/\
/g' -e 's/\\r//g' -e 's/\\"/"/g' -e 's/\\\\/\\/g'
}

deny() {
    orbyn_words=$(reply_field "$orbyn_body")
    if [ -n "$orbyn_words" ]; then
        orbyn_words=$(unescape_reply "$orbyn_words")
    fi
    if [ -n "$orbyn_words" ]; then
        printf '%s\n' "$orbyn_words" >&2
    else
        printf '%s\n' "Orbyn denied device access." >&2
    fi
    exit 4
}

orbyn_token_file=${ORBYN_AGENT_TOKEN_FILE:-}
orbyn_service_url=${ORBYN_SERVICE_URL:-}
orbyn_thread_id=${ORBYN_THREAD_ID:-}
if [ -z "$orbyn_token_file" ] || [ -z "$orbyn_service_url" ] || [ -z "$orbyn_thread_id" ]; then
    printf '%s\n' "Orbyn did not set up agent-device access for this terminal." >&2
    exit 1
fi

orbyn_shim_dir=$(CDPATH= cd "$(dirname "$0")" 2>/dev/null && pwd -P) || {
    printf '%s\n' "Orbyn could not find its agent-device folder." >&2
    exit 1
}

# Parse only --device <id> and --device=<id>; keep the original argv for the CLI.
orbyn_device=
orbyn_want_device=0
orbyn_after_end=0
for orbyn_arg in "$@"; do
    if [ "$orbyn_after_end" -eq 1 ]; then
        continue
    fi
    case "$orbyn_arg" in
        --) orbyn_after_end=1 ;;
        --device)
            orbyn_want_device=1
            ;;
        --device=*)
            orbyn_device=${orbyn_arg#--device=}
            orbyn_want_device=0
            ;;
        -*)
            orbyn_want_device=0
            ;;
        *)
            if [ "$orbyn_want_device" -eq 1 ]; then
                orbyn_device=$orbyn_arg
                orbyn_want_device=0
            fi
            ;;
    esac
done

if [ -z "$orbyn_device" ]; then
    if is_read_only_invocation "$@"; then
        run_real_cli "$@"
    fi
    printf '%s\n' "A device is required. Pass --device <id> to agent-device." >&2
    exit 2
fi

# A device name has spaces and may hold quotes or backslashes. Only control characters
# are refused here; the value is JSON-escaped below and never interpolated into a command.
orbyn_plain=$(printf '%s' "$orbyn_device" | LC_ALL=C tr -d '\000-\037\177')
if [ "$orbyn_plain" != "$orbyn_device" ] || [ "${#orbyn_device}" -gt 256 ]; then
    printf '%s\n' "The device name or id is not valid. Use --device <name or id>." >&2
    exit 2
fi
orbyn_device_json=$(printf '%s' "$orbyn_device" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g') || orbyn_fail_check

orbyn_token=$(tr -d '\r\n' < "$orbyn_token_file" 2>/dev/null) || orbyn_token=
if [ -z "$orbyn_token" ]; then
    printf '%s\n' "Orbyn could not read the agent token for this terminal." >&2
    exit 1
fi
orbyn_token_config=$(printf '%s' "$orbyn_token" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g') || orbyn_fail_check

# The service accepts a short display name. Anything else becomes the plain label.
orbyn_agent=${ORBYN_AGENT_NAME:-agent}
case "$orbyn_agent" in
    ''|*[!A-Za-z0-9._:-]*) orbyn_agent=agent ;;
esac

# Ten minutes in all from here, counted before the first request. Each request is
# bounded by what is left, and an allowed answer that arrives after the deadline
# does not run the CLI. The server long-polls each GET for up to 60 s.
# ORBYN_AGENT_WAIT_SECS can only shorten the wait (a test uses 0).
orbyn_wait=600
case "${ORBYN_AGENT_WAIT_SECS:-}" in
    ''|*[!0-9]*) ;;
    *) [ "${ORBYN_AGENT_WAIT_SECS}" -lt 600 ] && orbyn_wait=$ORBYN_AGENT_WAIT_SECS ;;
esac
orbyn_started=$(date +%s 2>/dev/null) || orbyn_started=
if [ -n "$orbyn_started" ]; then
    orbyn_deadline=$((orbyn_started + orbyn_wait))
else
    orbyn_deadline=
fi
orbyn_polls=0

orbyn_timed_out() {
    printf '%s\n' "Orbyn did not answer the device request in time. The device CLI was not run." >&2
    exit 3
}

# Seconds left before the deadline, or -1 when there is no clock.
orbyn_left() {
    if [ -z "$orbyn_deadline" ]; then
        printf '%s' -1
        return
    fi
    orbyn_now=$(date +%s 2>/dev/null) || orbyn_now=
    if [ -z "$orbyn_now" ]; then
        printf '%s' -1
        return
    fi
    orbyn_remaining=$((orbyn_deadline - orbyn_now))
    [ "$orbyn_remaining" -gt 0 ] || orbyn_remaining=0
    printf '%s' "$orbyn_remaining"
}

# The curl budget for one request: 70 s at most, never more than what is left.
orbyn_budget() {
    orbyn_remaining=$(orbyn_left)
    if [ "$orbyn_remaining" = 0 ]; then
        orbyn_timed_out
    fi
    if [ "$orbyn_remaining" = -1 ] || [ "$orbyn_remaining" -gt 70 ]; then
        orbyn_remaining=70
    fi
    printf '%s' "$orbyn_remaining"
}

# An allowed answer runs the CLI only inside the deadline.
orbyn_allowed() {
    if [ "$(orbyn_left)" = 0 ]; then
        orbyn_timed_out
    fi
    run_real_cli "$@"
}

orbyn_tmp=$(mktemp -d "${TMPDIR:-/tmp}/orbyn-agent-device.XXXXXX") || orbyn_fail_check
trap 'rm -rf "$orbyn_tmp"' 0
trap 'exit 1' HUP INT TERM
orbyn_body=$orbyn_tmp/body
orbyn_json=$orbyn_tmp/request.json
printf '{"device":"%s","agent":"%s"}' "$orbyn_device_json" "$orbyn_agent" > "$orbyn_json" || orbyn_fail_check

orbyn_base=${orbyn_service_url%/}
# The budget runs in a subshell, so its timeout exit is passed on here.
orbyn_post_budget=$(orbyn_budget) || exit 3
orbyn_code=$(curl_config | curl --disable --config - --silent --show-error \
    --connect-timeout 10 --max-time "$orbyn_post_budget" \
    --request POST \
    --header 'content-type: application/json' \
    --header 'accept: application/json' \
    --data-binary "@$orbyn_json" \
    --output "$orbyn_body" \
    --write-out '%{http_code}' \
    "$orbyn_base/api/devices/agent-access/requests" 2>/dev/null) || orbyn_fail_check

case "$orbyn_code" in
    2[0-9][0-9]) ;;
    409)
        # The person has taken the device over: a fixed sentence, then the same exit as a denial.
        printf '%s\n' "The person is using this device. Wait for them to hand it back." >&2
        exit 4
        ;;
    *) orbyn_fail_check ;;
esac
looks_like_json "$orbyn_body" || orbyn_fail_check
orbyn_status=$(status_field "$orbyn_body")
orbyn_id=$(id_field "$orbyn_body")
case "$orbyn_status" in
    waiting|once|thread|denied) ;;
    *) orbyn_fail_check ;;
esac
case "$orbyn_id" in
    ''|*[!A-Za-z0-9._:-]*) orbyn_fail_check ;;
esac

if [ "$orbyn_status" = denied ]; then
    deny
fi
if [ "$orbyn_status" = once ] || [ "$orbyn_status" = thread ]; then
    orbyn_allowed "$@"
fi

while :; do
    orbyn_polls=$((orbyn_polls + 1))
    if [ "$(orbyn_left)" = -1 ] && [ "$orbyn_polls" -gt 10 ]; then
        orbyn_timed_out
    fi
    orbyn_poll_budget=$(orbyn_budget) || exit 3

    orbyn_code=$(curl_config | curl --disable --config - --silent --show-error \
        --connect-timeout 10 --max-time "$orbyn_poll_budget" \
        --header 'accept: application/json' \
        --output "$orbyn_body" \
        --write-out '%{http_code}' \
        "$orbyn_base/api/devices/agent-access/requests/$orbyn_id" 2>/dev/null) || orbyn_fail_check

    case "$orbyn_code" in
        2[0-9][0-9]) ;;
        *) orbyn_fail_check ;;
    esac
    looks_like_json "$orbyn_body" || orbyn_fail_check
    orbyn_status=$(status_field "$orbyn_body")
    case "$orbyn_status" in
        waiting) ;;
        once|thread) orbyn_allowed "$@" ;;
        denied) deny ;;
        *) orbyn_fail_check ;;
    esac
done
