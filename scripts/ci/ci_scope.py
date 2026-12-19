"""Select CI lanes from the event, ref, label, and checked-out diff."""

from __future__ import annotations

import json
import os
from pathlib import Path
import subprocess


LANES = ("rust", "web", "engine_host", "e2e", "desktop", "windows", "windows_rust", "rust_macos")
DESKTOP = [
    {"os": "macos-15", "bundles": "app", "codex": "codex"},
    {"os": "windows-2022", "bundles": "nsis", "codex": "codex.cmd"},
]
MAC_ONLY = [DESKTOP[0]]

DOCS_FILES = frozenset({
    "LICENSE", ".gitignore", ".git-blame-ignore-revs",
    ".github/pull_request_template.md", ".github/CODEOWNERS", ".github/FUNDING.yml",
    ".github/labeler.yml", ".github/labels.json", ".github/dependabot.yml",
})
DOCS_PREFIXES = ("docs/", ".github/ISSUE_TEMPLATE/", ".github/review/", ".opengrep/")
RUST_PREFIXES = ("crates/", "scripts/", ".config/", ".githooks/")
RUST_FILES = frozenset({"Cargo.toml", "Cargo.lock"})
E2E_FILES = frozenset({
    "web/playwright.config.ts", "web/scripts/e2e-shards.mjs", "web/scripts/install-browser.mjs",
    "web/index.html", "web/vite.config.ts", "web/package.json", "web/package-lock.json",
})


def git(*args):
    return subprocess.check_output(["git", *args], stderr=subprocess.PIPE)


def _iter_diff(raw):
    # --no-renames checks both sides of moves. NUL framing preserves odd filenames.
    records = iter(raw.rstrip(b"\0").split(b"\0"))
    for record in records:
        if not record:
            continue
        path = os.fsdecode(next(records))
        before, after = record.split()[:2]
        yield before, after, path


def affected(raw):
    lanes = set()
    for before, after, path in _iter_diff(raw):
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


def _is_docs_path(path):
    if path == "docs/crew.md" or path.startswith("docs/crew/protocol/"):
        return False
    return path in DOCS_FILES or path.startswith(DOCS_PREFIXES) or ("/" not in path and path.endswith(".md"))


def _is_e2e_surface(path):
    if path.startswith("web/e2e/"):
        return "perf-baseline" not in path
    return path.endswith(".css") or path in E2E_FILES or path.startswith("web/mock/")


def pr_lanes(raw):
    lanes = set()
    desktop_lint = False
    for before, after, path in _iter_diff(raw):
        if before not in (b":000000", b":100644", b":100755") or after not in (b"000000", b"100644", b"100755"):
            return None, False
        if _is_docs_path(path):
            continue
        if path.startswith(".github/workflows/"):
            lanes.update(("rust", "web", "engine_host"))
        elif path == "docs/crew.md" or path.startswith("docs/crew/protocol/"):
            lanes.add("rust")
        elif path.startswith("desktop/src-tauri/"):
            lanes.add("rust")
            desktop_lint = True
        elif path.startswith("desktop/"):
            if path != "desktop/README.md":
                lanes.add("rust")
        elif path.startswith(RUST_PREFIXES) or path in RUST_FILES:
            lanes.add("rust")
        elif path.startswith("web/"):
            lanes.add("web")
            if path.startswith("web/src/generated/"):
                lanes.add("rust")
            if _is_e2e_surface(path):
                lanes.add("e2e")
        elif path.startswith("engine-host/"):
            lanes.add("engine_host")
            if path == "engine-host/entitlements.plist":
                lanes.add("rust")
        else:
            return None, False
    return lanes, desktop_lint


def _diff_against_base(base_ref, head):
    try:
        bases = git("merge-base", "--all", base_ref, head).decode().splitlines()
        if len(bases) != 1 or git("rev-parse", "--is-shallow-repository").strip() != b"false":
            return None, "incomplete or ambiguous history"
        raw = git("diff", "--raw", "-z", "--no-renames", bases[0], head, "--")
        reason = f"merge base `{bases[0]}` against {base_ref}"
        if not raw:
            return None, reason + ", empty diff"
        return raw, reason
    except subprocess.CalledProcessError:
        return None, f"cannot compare with {base_ref}"


def select(mode, ref, head, event_name="workflow_dispatch", pr_base_sha="", full_ci_label=False):
    if event_name == "push":
        return None, False, "push to main" if ref == "refs/heads/main" else f"push to {ref}"
    if event_name == "pull_request":
        if full_ci_label:
            return None, False, "full-ci label on pull request"
        raw, reason = _diff_against_base(pr_base_sha or "refs/remotes/origin/main", head)
        if raw is None:
            return None, False, reason
        lanes, desktop_lint = pr_lanes(raw)
        if lanes is None:
            return None, False, reason + ", outside light PR paths"
        return lanes, desktop_lint, reason
    if mode not in ("affected", "diagnose-web"):
        return None, False, "full by default"
    if not ref.startswith("refs/heads/") or ref == "refs/heads/main":
        return None, False, "main or non-branch ref"
    raw, reason = _diff_against_base("refs/remotes/origin/main", head)
    if raw is None:
        return None, False, reason
    if mode == "diagnose-web":
        return {"web", "e2e"}, False, reason
    lanes = affected(raw)
    return lanes, False, reason if lanes else reason + ", outside the narrow allowlist"


def main():
    head = git("rev-parse", "HEAD").decode().strip()
    if head != os.environ["GITHUB_SHA"]:
        raise SystemExit("Checkout does not match the requested revision")
    event_name = os.environ.get("GITHUB_EVENT_NAME") or "workflow_dispatch"
    mode = os.environ.get("MODE", "")
    if mode not in ("affected", "diagnose-web"):
        mode = "full"
    lanes, desktop_lint, reason = select(
        mode, os.environ["GITHUB_REF"], head, event_name=event_name,
        pr_base_sha=os.environ.get("PR_BASE_SHA", "").strip(),
        full_ci_label=os.environ.get("FULL_CI_LABEL", "").strip().lower() == "true",
    )
    full = lanes is None
    active = LANES if full else sorted(lanes)
    # Even a skipped matrix needs a nonempty include list.
    outputs = {key: key in active for key in LANES}
    outputs.update(full=full, desktop_lint=desktop_lint, desktop_matrix={"include": DESKTOP if full else MAC_ONLY})
    with Path(os.environ["GITHUB_OUTPUT"]).open("a") as out:
        for name, value in outputs.items():
            print(f"{name}={json.dumps(value)}", file=out)
    selected_list = ", ".join(active) if active else "none"
    if event_name == "workflow_dispatch":
        summary = f"Requested **{mode}** for `{head}` ({reason}). Selected **{'full' if full else mode}** — {selected_list}."
        if mode == "diagnose-web":
            summary += " **Web diagnostic only.** Do not use this run as full regression or merge evidence."
    else:
        summary = f"Event **{event_name}** for `{head}` ({reason}). Selected **{'full' if full else 'affected'}** — {selected_list}."
    print(summary)
    with Path(os.environ["GITHUB_STEP_SUMMARY"]).open("a") as out:
        print(summary, file=out)


if __name__ == "__main__":
    main()
