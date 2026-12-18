#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

DEST_DIR="${REPO_ROOT}/desktop/src-tauri/resources/models/voice"
MANIFEST_PATH="${SCRIPT_DIR}/voice-models-manifest.json"
INCLUDE_BILINGUAL=0
VERIFY_ONLY=0

usage() {
  cat <<EOF
Usage: $(basename "$0") [OPTIONS]

Downloads and SHA-256 verifies offline voice model packs for Orbyn.
Binary .onnx weights are never committed to Git.

Options:
  --dest <dir>        Destination directory for voice models
                      (default: ${DEST_DIR})
  --manifest <path>   Path to voice-models-manifest.json
                      (default: ${MANIFEST_PATH})
  --bilingual         Also download/verify optional ZH+EN bilingual pack
  --verify-only       Verify existing files against manifest SHA-256 without downloading
  -h, --help          Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dest)
      [[ $# -ge 2 ]] || { echo "Error: --dest requires an argument" >&2; exit 2; }
      DEST_DIR="$2"
      shift 2
      ;;
    --manifest)
      [[ $# -ge 2 ]] || { echo "Error: --manifest requires an argument" >&2; exit 2; }
      MANIFEST_PATH="$2"
      shift 2
      ;;
    --bilingual)
      INCLUDE_BILINGUAL=1
      shift
      ;;
    --verify-only)
      VERIFY_ONLY=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Error: unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ -z "${DEST_DIR}" ]]; then
  echo "Error: --dest must not be empty" >&2
  exit 2
fi
if [[ -z "${MANIFEST_PATH}" ]]; then
  echo "Error: --manifest must not be empty" >&2
  exit 2
fi
if [[ ! -f "${MANIFEST_PATH}" ]]; then
  echo "Error: manifest not found at ${MANIFEST_PATH}" >&2
  exit 1
fi

PYTHON_BIN=""
if command -v python3 >/dev/null 2>&1 && python3 --version >/dev/null 2>&1; then
  PYTHON_BIN="python3"
elif command -v python >/dev/null 2>&1 && python --version >/dev/null 2>&1; then
  PYTHON_BIN="python"
else
  echo "Error: python3 is required" >&2
  exit 1
fi
if [[ "${VERIFY_ONLY}" -eq 0 ]]; then
  command -v curl >/dev/null 2>&1 || { echo "Error: curl is required for downloads" >&2; exit 1; }
fi

to_native_path() {
  if command -v cygpath >/dev/null 2>&1; then
    cygpath -m "$1"
  else
    printf '%s' "$1"
  fi
}

sha256_of() {
  local file="$1"
  local digest=""
  if command -v sha256sum >/dev/null 2>&1; then
    digest="$(sha256sum "${file}" | awk '{print tolower($1)}')"
  elif command -v shasum >/dev/null 2>&1; then
    digest="$(shasum -a 256 "${file}" | awk '{print tolower($1)}')"
  else
    digest="$("${PYTHON_BIN}" -c 'import hashlib, sys; h = hashlib.sha256()
with open(sys.argv[1], "rb") as f:
    for chunk in iter(lambda: f.read(65536), b""):
        h.update(chunk)
sys.stdout.buffer.write((h.hexdigest() + "\n").encode("ascii"))' "$(to_native_path "${file}")")"
  fi
  printf '%s' "${digest%$'\r'}"
}

TMP_DIR="$(mktemp -d)"
cleanup() {
  rm -rf "${TMP_DIR}"
}
trap cleanup EXIT

# Emit tab-separated rows: pack_id \t relative_path \t url \t expected_sha256
PACK_ROWS="$("${PYTHON_BIN}" - "$(to_native_path "${MANIFEST_PATH}")" "${INCLUDE_BILINGUAL}" "$(to_native_path "${DEST_DIR}")" <<'PY'
import json
import os
import re
import sys

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(newline="\n")

manifest_path = sys.argv[1]
include_bilingual = sys.argv[2] == "1"
dest_dir = os.path.realpath(sys.argv[3])
sha256_re = re.compile(r"^[0-9a-f]{64}$")

with open(manifest_path, "r", encoding="utf-8") as fh:
    data = json.load(fh)

if data.get("schema_version") != 1:
    sys.stderr.write(f"Error: unsupported schema_version: {data.get('schema_version')}\n")
    sys.exit(1)

for pack in data.get("packs", []):
    is_default = bool(pack.get("default", False))
    pack_id = pack["id"]
    if not is_default and not (include_bilingual and pack_id == "sherpa-zipformer-bilingual-zh-en-int8"):
        continue
    for f in pack.get("files", []):
        rel_path = f.get("relative_path", "")
        if (
            not isinstance(rel_path, str)
            or not rel_path
            or "\\" in rel_path
            or rel_path.startswith("/")
            or "\n" in rel_path
            or "\r" in rel_path
            or "\t" in rel_path
        ):
            sys.stderr.write(f"Error: invalid relative_path for {pack_id}: {rel_path!r}\n")
            sys.exit(1)
        parts = rel_path.split("/")
        if any(part in ("", ".", "..") for part in parts):
            sys.stderr.write(f"Error: unsafe relative_path for {pack_id}: {rel_path!r}\n")
            sys.exit(1)
        resolved = os.path.realpath(os.path.join(dest_dir, rel_path))
        if os.path.commonpath([dest_dir, resolved]) != dest_dir or resolved == dest_dir:
            sys.stderr.write(f"Error: relative_path escapes dest_dir for {pack_id}: {rel_path!r}\n")
            sys.exit(1)

        url = f.get("url", "")
        if not isinstance(url, str) or not url.startswith("https://") or any(c in url for c in ("\n", "\r", "\t")):
            sys.stderr.write(f"Error: invalid https url for {pack_id}/{rel_path}: {url!r}\n")
            sys.exit(1)

        sha256 = f.get("sha256", "")
        if not isinstance(sha256, str) or not sha256_re.match(sha256):
            sys.stderr.write(f"Error: invalid lowercase hex sha256 for {pack_id}/{rel_path}: {sha256!r}\n")
            sys.exit(1)

        print("\t".join([pack_id, rel_path, url, sha256]))
PY
)"

if [[ -z "${PACK_ROWS}" ]]; then
  echo "Error: no model files selected from ${MANIFEST_PATH}" >&2
  exit 1
fi

FAILURES=0
VERIFIED=0

while IFS=$'\t' read -r pack_id rel_path url expected_sha; do
  expected_sha="${expected_sha%$'\r'}"
  target_path="${DEST_DIR}/${rel_path}"

  if [[ -f "${target_path}" ]]; then
    actual_sha="$(sha256_of "${target_path}")"
    actual_sha="${actual_sha%$'\r'}"
    if [[ "${actual_sha}" == "${expected_sha}" ]]; then
      echo "[ok] ${pack_id}: ${rel_path}"
      VERIFIED=$((VERIFIED + 1))
      continue
    fi
    if [[ "${VERIFY_ONLY}" -eq 1 ]]; then
      echo "[fail] ${pack_id}: checksum mismatch for ${target_path}" >&2
      echo "       expected: ${expected_sha}" >&2
      echo "       actual:   ${actual_sha}" >&2
      FAILURES=$((FAILURES + 1))
      continue
    fi
    echo "[warn] ${pack_id}: stale/corrupt ${rel_path}, re-downloading..."
  elif [[ "${VERIFY_ONLY}" -eq 1 ]]; then
    echo "[fail] ${pack_id}: missing ${target_path}" >&2
    FAILURES=$((FAILURES + 1))
    continue
  fi

  mkdir -p "$(dirname "${target_path}")"
  staged_path="${TMP_DIR}/${pack_id}-$(basename "${rel_path}").part"
  echo "[fetch] ${pack_id}: ${rel_path}"
  curl --proto '=https' --proto-redir '=https' -fL --retry 3 --retry-delay 2 --progress-bar "${url}" -o "${staged_path}"

  actual_sha="$(sha256_of "${staged_path}")"
  actual_sha="${actual_sha%$'\r'}"
  if [[ "${actual_sha}" != "${expected_sha}" ]]; then
    echo "[fail] ${pack_id}: downloaded file failed SHA-256 check for ${rel_path}" >&2
    echo "       expected: ${expected_sha}" >&2
    echo "       actual:   ${actual_sha}" >&2
    rm -f "${staged_path}"
    FAILURES=$((FAILURES + 1))
    continue
  fi

  mv -f "${staged_path}" "${target_path}"
  echo "[ok] ${pack_id}: ${rel_path} (verified)"
  VERIFIED=$((VERIFIED + 1))
done <<< "${PACK_ROWS}"

if [[ "${FAILURES}" -gt 0 ]]; then
  echo "Voice model verification failed with ${FAILURES} error(s)." >&2
  exit 1
fi

echo "All ${VERIFIED} voice model file(s) verified in ${DEST_DIR}."
