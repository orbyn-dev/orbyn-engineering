#!/usr/bin/env python3
"""Independent security gate for a Counterexamples candidate diff.

This is a bounded, deterministic reviewer aid for the Counterexamples/Reality integration demo:
it scans lines ADDED between the frozen base commit and the candidate commit for secret-like
literals, unsafe DOM/JS sinks and newly introduced external URLs. It is not a full security
audit and does not replace the project's security review. Exit 0 = clean, 1 = findings,
2 = usage/git error; the JSON summary goes to stdout. Raw diff text is never printed.
"""
import json
import re
import subprocess
import sys
import threading

SHA = re.compile(r"^[0-9a-f]{40}([0-9a-f]{24})?$")
SECRETS = [
    ("private-key", re.compile(r"-----BEGIN [A-Z ]*PRIVATE KEY-----")),
    ("aws-access-key", re.compile(r"\bAKIA[0-9A-Z]{16}\b")),
    ("github-token", re.compile(r"\bgh[pousr]_[A-Za-z0-9]{20,}\b")),
    ("api-key", re.compile(r"\bsk-[A-Za-z0-9_-]{20,}\b")),
    ("slack-token", re.compile(r"\bxox[baprs]-[A-Za-z0-9-]{10,}\b")),
    (
        "credential-assignment",
        re.compile(
            r"(?i)\b(password|passwd|secret|api[_-]?key|auth[_-]?token)\b\s*[:=]\s*[\"'][^\"']{6,}[\"']"
        ),
    ),
]
SINKS = [
    ("dangerous-html", re.compile(r"dangerouslySetInnerHTML")),
    ("inner-html", re.compile(r"\b(innerHTML|outerHTML)\s*=")),
    ("document-write", re.compile(r"\bdocument\.write\s*\(")),
    ("dynamic-code", re.compile(r"(\beval\s*\(|\bnew\s+Function\s*\()")),
]
URL = re.compile(r"https?://[^\s\"'<>)]+")


MAX_DIFF_BYTES = 4 * 1024 * 1024
DIFF_TIMEOUT_SECS = 30


def bounded_diff(base: str, commit: str):
    """Runs git diff with a hard time and output bound; kills it at either limit."""
    process = subprocess.Popen(
        ["git", "diff", "--unified=0", base, commit, "--", "."],
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
    )
    chunks = []
    state = {"total": 0, "too_large": False}

    def reader() -> None:
        while True:
            chunk = process.stdout.read(65536)
            if not chunk:
                return
            state["total"] += len(chunk)
            if state["total"] > MAX_DIFF_BYTES:
                state["too_large"] = True
                process.kill()
                return
            chunks.append(chunk)

    thread = threading.Thread(target=reader, daemon=True)
    thread.start()
    timed_out = False
    try:
        process.wait(timeout=DIFF_TIMEOUT_SECS)
    except subprocess.TimeoutExpired:
        timed_out = True
        process.kill()
        process.wait()
    thread.join(timeout=5)
    if process.stdout is not None:
        process.stdout.close()
    if state["too_large"]:
        return None, "the candidate diff exceeds the gate's 4 MiB bound; the diff process was stopped"
    if timed_out:
        return None, "the candidate diff exceeded the gate's 30 s time bound; the diff process was stopped"
    if process.returncode != 0:
        return None, f"git diff failed (exit {process.returncode})"
    return b"".join(chunks).decode("utf-8", "replace"), None


def main() -> int:
    if len(sys.argv) != 3:
        print(json.dumps({"gate": "security", "error": "usage: security_gate.py <base> <commit>"}))
        return 2
    base, commit = sys.argv[1].strip(), sys.argv[2].strip()
    if not SHA.match(base) or not SHA.match(commit):
        print(json.dumps({"gate": "security", "error": "base and commit must be full object ids"}))
        return 2
    diff, error = bounded_diff(base, commit)
    if error is not None:
        print(json.dumps({"gate": "security", "error": error}))
        return 2
    findings = []
    files = set()
    added = 0
    current = ""
    for line in diff.splitlines():
        if line.startswith("+++ b/"):
            current = line[6:]
            continue
        if line.startswith("+++") or not line.startswith("+"):
            continue
        content = line[1:]
        added += 1
        for kind, pattern in SECRETS:
            if pattern.search(content):
                findings.append({"file": current, "kind": kind})
                files.add(current)
        for kind, pattern in SINKS:
            if pattern.search(content):
                findings.append({"file": current, "kind": kind})
                files.add(current)
        for match in URL.finditer(content):
            findings.append({"file": current, "kind": "new-external-url", "host": match.group(0).split("/")[2]})
            files.add(current)
    for entry in findings:
        entry["file"] = entry["file"][:200]
    summary = {
        "gate": "security",
        "base": base,
        "commit": commit,
        "addedLines": added,
        "files": sorted(files)[:16],
        "findings": findings[:32],
        "clean": len(findings) == 0,
    }
    print(json.dumps(summary, sort_keys=True))
    return 0 if not findings else 1


if __name__ == "__main__":
    sys.exit(main())
