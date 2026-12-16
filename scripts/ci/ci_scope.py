"""Select manual CI lanes from the checked-out branch, falling back to full."""

import json
import os
from pathlib import Path
import subprocess


LANES = ("rust", "web", "engine_host", "e2e", "desktop", "windows", "windows_rust", "rust_macos")
DESKTOP = [
    {"os": "macos-15", "bundles": "app", "codex": "codex"},
    {"os": "windows-2022", "bundles": "nsis", "codex": "codex.cmd"},
]


def git(*args):
    return subprocess.check_output(["git", *args], stderr=subprocess.PIPE)


def affected(raw):
    # --no-renames checks both sides of moves. NUL framing preserves odd filenames.
    records = iter(raw.rstrip(b"\0").split(b"\0"))
    lanes = set()
    for record in records:
        path = os.fsdecode(next(records))
        before, after = record.split()[:2]
        if before not in (b":000000", b":100644") or after not in (b"000000", b"100644"):
            return None
        if path.startswith("web/src/") and path.endswith(".css"):
            lanes.update(("web", "e2e"))
        elif path.startswith("web/src/") and path.endswith((".test.ts", ".test.tsx")):
            lanes.add("web")
        elif path.startswith("web/e2e/") and path.endswith(".spec.ts") and "perf-baseline" not in path:
            lanes.update(("web", "e2e"))
        elif path.startswith("engine-host/test/") and path.endswith(".test.mjs"):
            lanes.add("engine_host")
        else:
            return None
    return lanes or None


def select(mode, ref, head):
    if mode not in ("affected", "diagnose-web"):
        return None, "full by default"
    if not ref.startswith("refs/heads/") or ref == "refs/heads/main":
        return None, "main or non-branch ref"
    try:
        bases = git("merge-base", "--all", "refs/remotes/origin/main", head).decode().splitlines()
        if len(bases) != 1 or git("rev-parse", "--is-shallow-repository").strip() != b"false":
            return None, "incomplete or ambiguous history"
        raw = git("diff", "--raw", "-z", "--no-renames", bases[0], head, "--")
        reason = f"merge base `{bases[0]}` against origin/main"
        if not raw:
            return None, reason + ", empty diff"
        if mode == "diagnose-web":
            return {"web", "e2e"}, reason
        lanes = affected(raw)
        return lanes, reason if lanes else reason + ", outside the narrow allowlist"
    except subprocess.CalledProcessError:
        return None, "cannot compare with origin/main"


def main():
    head = git("rev-parse", "HEAD").decode().strip()
    if head != os.environ["GITHUB_SHA"]:
        raise SystemExit("Checkout does not match the dispatched revision")
    mode = os.environ["MODE"]
    if mode not in ("affected", "diagnose-web"):
        mode = "full"
    lanes, reason = select(mode, os.environ["GITHUB_REF"], head)
    full = lanes is None
    active = LANES if full else sorted(lanes)
    # Even a skipped matrix needs a nonempty include list.
    outputs = {key: key in active for key in LANES}
    outputs.update(full=full, desktop_lint=False, desktop_matrix={"include": DESKTOP})
    with Path(os.environ["GITHUB_OUTPUT"]).open("a") as out:
        for name, value in outputs.items():
            print(f"{name}={json.dumps(value)}", file=out)
    summary = (f"Requested **{mode}** for `{head}` ({reason}). "
               f"Selected **{'full' if full else mode}** — {', '.join(active)}.")
    if mode == "diagnose-web":
        summary += " **Web diagnostic only.** Do not use this run as full regression or merge evidence."
    print(summary)
    with Path(os.environ["GITHUB_STEP_SUMMARY"]).open("a") as out:
        print(summary, file=out)


if __name__ == "__main__":
    main()
