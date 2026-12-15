#!/usr/bin/env python3
"""CI workflow security, AGENTS.md budget, test-hygiene ratchets, and advisory PR size check.

Standard library only.

Usage:
    python3 scripts/hygiene/check_ci_and_test_hygiene.py
    python3 scripts/hygiene/check_ci_and_test_hygiene.py --update-baseline
    python3 scripts/hygiene/check_ci_and_test_hygiene.py --pr-size BASE HEAD [--max-prod-lines 500]
"""

from __future__ import annotations

import argparse
import fnmatch
import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
DEFAULT_BASELINE = Path(__file__).resolve().parent / "test-hygiene-baseline.json"

AGENTS_MAX_LINES = 150
AGENTS_MAX_BYTES = 8192
CONCURRENCY_EXEMPT = frozenset({"release.yml", "release.yaml"})

SKIP_DIRS = frozenset({
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".turbo",
    "__pycache__",
})

PKILL_SCAN_DIRS = ("scripts", "web", "engine-host", "crates", ".github")
PKILL_EXCLUDED_FILES = frozenset({
    "scripts/hygiene/check_ci_and_test_hygiene.py",
    "scripts/hygiene/test_check_ci_and_test_hygiene.py",
})

JS_TS_EXTS = frozenset({".js", ".jsx", ".ts", ".tsx", ".mjs", ".cjs"})

TOP_LEVEL_PERMISSIONS_RE = re.compile(r"^permissions:", re.MULTILINE)
TOP_LEVEL_CONCURRENCY_RE = re.compile(r"^concurrency:", re.MULTILINE)
RUN_BLOCK_RE = re.compile(r"^(\s*)(-\s+)?run:\s*[|>](?:[+-]\d?|\d[+-]?)?\s*(?:#.*)?$")
USES_RE = re.compile(r"^\s*(?:-\s+)?uses:\s*([^\s#]+)")
PINNED_SHA_RE = re.compile(r"@[0-9a-f]{40}$")

PKILL_F_RE = re.compile(r"\bpkill\b[^;&|\n]*(?:\s-[a-zA-Z0-9]*f\b|\s--full\b)")
JS_ONLY_RE = re.compile(r"\b(?:it|test|describe)\.only\(")
# Match unconditional JS/TS test skips:
#   - it.skip(..., describe.skip(..., test.describe.skip(...
#   - test.skip("...", test.skip('...', test.skip(`...`, test.skip()
# Playwright's conditional runtime guard `test.skip(condition, reason)` is allowed.
JS_SKIP_RE = re.compile(r"\b(?:it|describe)\.skip\(|\btest\.skip\(\s*(?:[\"'`]|\))")
ISSUE_REF_RE = re.compile(r"#\d+")

RUST_IGNORE_RE = re.compile(r"#\[ignore\b")
WAIT_FOR_TIMEOUT_RE = re.compile(r"\bwaitForTimeout\(")
PROMISE_SETTIMEOUT_RE = re.compile(r"new\s+Promise\(.*?setTimeout")
RUST_SLEEP_RE = re.compile(r"(?:tokio::time::sleep|thread::sleep)\(")


def _walk_files(base: Path, root: Path):
    """Yield (rel_posix, Path) under `base`, pruning build/dependency directories."""
    if not base.exists():
        return
    for dirpath, dirnames, filenames in os.walk(base):
        dirnames[:] = sorted(d for d in dirnames if d not in SKIP_DIRS)
        dp = Path(dirpath)
        for name in sorted(filenames):
            path = dp / name
            yield path.relative_to(root).as_posix(), path


def _read_text_safe(path: Path) -> str | None:
    """Read UTF-8 text, returning None for binary files."""
    try:
        raw = path.read_bytes()
    except OSError:
        return None
    if b"\x00" in raw:
        return None
    return raw.decode("utf-8", errors="replace")


def _has_issue_ref_nearby(lines: list[str], idx: int, lookback: int = 2) -> bool:
    start = max(0, idx - lookback)
    return any(ISSUE_REF_RE.search(lines[i]) for i in range(start, idx + 1))


def check_workflows(root: Path) -> list[str]:
    """Check .github/workflows/*.yml and *.yaml for permissions, pinned uses, and concurrency."""
    violations: list[str] = []
    wf_dir = root / ".github" / "workflows"
    if not wf_dir.is_dir():
        return violations

    files = sorted(
        p for p in wf_dir.iterdir()
        if p.is_file() and p.suffix in (".yml", ".yaml")
    )
    for path in files:
        rel = path.relative_to(root).as_posix()
        text = path.read_text(encoding="utf-8")

        if not TOP_LEVEL_PERMISSIONS_RE.search(text):
            violations.append(f"{rel}: missing top-level `permissions:` declaration")

        if path.name not in CONCURRENCY_EXEMPT and not TOP_LEVEL_CONCURRENCY_RE.search(text):
            violations.append(f"{rel}: missing top-level `concurrency:` declaration")

        run_block_indent: int | None = None
        for lineno, line in enumerate(text.splitlines(), start=1):
            if run_block_indent is not None:
                if not line.strip():
                    continue
                indent = len(line) - len(line.lstrip())
                if indent > run_block_indent:
                    continue
                run_block_indent = None

            stripped = line.lstrip()
            if stripped.startswith("#"):
                continue

            run_match = RUN_BLOCK_RE.match(line)
            if run_match:
                run_block_indent = len(run_match.group(1)) + len(run_match.group(2) or "")
                continue

            m = USES_RE.match(line)
            if not m:
                continue
            ref = m.group(1).strip("\"'")
            if ref.startswith("./") or ref.startswith("docker://"):
                continue
            if not PINNED_SHA_RE.search(ref):
                violations.append(
                    f"{rel}:{lineno}: unpinned `uses: {ref}` (must pin to a 40-char lowercase hex SHA)"
                )

    return violations


def check_agents_md(root: Path) -> list[str]:
    """Check that AGENTS.md stays within the line and byte budget."""
    path = root / "AGENTS.md"
    if not path.is_file():
        return ["AGENTS.md: file is missing"]
    raw = path.read_bytes()
    text = raw.decode("utf-8", errors="replace")
    line_count = len(text.splitlines())
    byte_count = len(raw)
    violations: list[str] = []
    if line_count > AGENTS_MAX_LINES:
        violations.append(f"AGENTS.md: {line_count} lines exceeds budget of {AGENTS_MAX_LINES}")
    if byte_count > AGENTS_MAX_BYTES:
        violations.append(f"AGENTS.md: {byte_count} bytes exceeds budget of {AGENTS_MAX_BYTES}")
    return violations


def check_hard_bans(root: Path) -> list[str]:
    """Enforce zero-tolerance bans: pkill -f, .only(, and unquarantined .skip(."""
    violations: list[str] = []

    # 1. pkill -f anywhere in scripts/, web/, engine-host/, crates/, .github/
    for top in PKILL_SCAN_DIRS:
        for rel, path in _walk_files(root / top, root):
            if rel in PKILL_EXCLUDED_FILES:
                continue
            text = _read_text_safe(path)
            if text is None:
                continue
            for lineno, line in enumerate(text.splitlines(), start=1):
                if PKILL_F_RE.search(line):
                    violations.append(f"{rel}:{lineno}: banned `pkill -f` invocation")

    # 2. JS/TS .only( and unquarantined .skip( in web/ and engine-host/test/
    for base in (root / "web", root / "engine-host" / "test"):
        for rel, path in _walk_files(base, root):
            if path.suffix not in JS_TS_EXTS:
                continue
            text = _read_text_safe(path)
            if text is None:
                continue
            lines = text.splitlines()
            for idx, line in enumerate(lines):
                if JS_ONLY_RE.search(line):
                    violations.append(f"{rel}:{idx + 1}: banned `.only(` in test")
                if JS_SKIP_RE.search(line) and not _has_issue_ref_nearby(lines, idx):
                    violations.append(
                        f"{rel}:{idx + 1}: `.skip(` without quarantine issue reference (#<number>) on line or within 2 preceding lines"
                    )

    return violations


def _is_rust_test_file(rel: str) -> bool:
    if not rel.startswith("crates/") or not rel.endswith(".rs"):
        return False
    parts = rel.split("/")
    return (
        "tests" in parts
        or rel.endswith("tests.rs")
        or rel.endswith("_test.rs")
    )


def scan_ratchets(root: Path) -> dict[str, dict[str, int]]:
    """Measure per-file counts for shrinking test-hygiene ratchets."""
    unquarantined_rust_ignore: dict[str, int] = {}
    test_sleeps: dict[str, int] = {}

    # 1. Unquarantined #[ignore in crates/
    for rel, path in _walk_files(root / "crates", root):
        if path.suffix != ".rs":
            continue
        text = _read_text_safe(path)
        if text is None:
            continue
        lines = text.splitlines()
        ignore_count = 0
        for idx, line in enumerate(lines):
            if RUST_IGNORE_RE.search(line) and not _has_issue_ref_nearby(lines, idx):
                ignore_count += 1
        if ignore_count > 0:
            unquarantined_rust_ignore[rel] = ignore_count

        if _is_rust_test_file(rel):
            sleep_count = sum(len(RUST_SLEEP_RE.findall(line)) for line in lines)
            if sleep_count > 0:
                test_sleeps[rel] = sleep_count

    # 2. waitForTimeout( in web/e2e/
    for rel, path in _walk_files(root / "web" / "e2e", root):
        if path.suffix not in JS_TS_EXTS:
            continue
        text = _read_text_safe(path)
        if text is None:
            continue
        count = sum(len(WAIT_FOR_TIMEOUT_RE.findall(line)) for line in text.splitlines())
        if count > 0:
            test_sleeps[rel] = test_sleeps.get(rel, 0) + count

    # 3. new Promise(.*setTimeout in web/src/**/*.test.{ts,tsx}
    for rel, path in _walk_files(root / "web" / "src", root):
        if not (rel.endswith(".test.ts") or rel.endswith(".test.tsx")):
            continue
        text = _read_text_safe(path)
        if text is None:
            continue
        count = sum(len(PROMISE_SETTIMEOUT_RE.findall(line)) for line in text.splitlines())
        if count > 0:
            test_sleeps[rel] = test_sleeps.get(rel, 0) + count

    # 4. new Promise(.*setTimeout in engine-host/test/**/*.mjs
    for rel, path in _walk_files(root / "engine-host" / "test", root):
        if not rel.endswith(".mjs"):
            continue
        text = _read_text_safe(path)
        if text is None:
            continue
        count = sum(len(PROMISE_SETTIMEOUT_RE.findall(line)) for line in text.splitlines())
        if count > 0:
            test_sleeps[rel] = test_sleeps.get(rel, 0) + count

    return {
        "unquarantined_rust_ignore": dict(sorted(unquarantined_rust_ignore.items())),
        "test_sleeps": dict(sorted(test_sleeps.items())),
    }


def compare_ratchets(
    current: dict[str, dict[str, int]],
    baseline: dict[str, dict[str, int]],
) -> tuple[list[str], list[str]]:
    """Compare current counts against baseline. Only growth or new files fail; shrinking emits notices."""
    failures: list[str] = []
    notices: list[str] = []

    for metric, label in (
        ("unquarantined_rust_ignore", "unquarantined #[ignore]"),
        ("test_sleeps", "test sleep"),
    ):
        cur_map = current.get(metric, {})
        base_map = baseline.get(metric, {})

        for rel, count in sorted(cur_map.items()):
            allowed = base_map.get(rel, 0)
            if count > allowed:
                failures.append(
                    f"{rel}: {metric} count {count} exceeds baseline {allowed} ({label})"
                )
            elif count < allowed:
                notices.append(
                    f"{rel}: {metric} shrank from {allowed} to {count}; run --update-baseline to ratchet down"
                )

        for rel, allowed in sorted(base_map.items()):
            if rel not in cur_map and allowed > 0:
                notices.append(
                    f"{rel}: {metric} shrank from {allowed} to 0; run --update-baseline to ratchet down"
                )

    return failures, notices


def write_baseline(baseline_path: Path, current: dict[str, dict[str, int]]) -> None:
    payload = {
        "_note": (
            "Recorded test-hygiene debt. Only shrink it; regenerate with: "
            "python3 scripts/hygiene/check_ci_and_test_hygiene.py --update-baseline"
        ),
        "unquarantined_rust_ignore": current["unquarantined_rust_ignore"],
        "test_sleeps": current["test_sleeps"],
    }
    baseline_path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")


def _is_excluded_from_pr_size(rel: str) -> bool:
    """Return True if `rel` is a test, generated, lock, docs, or baseline file."""
    name = Path(rel).name
    parts = rel.split("/")

    # Test files
    if ".test." in name or ".spec." in name:
        return True
    if _is_rust_test_file(rel):
        return True
    if "tests" in parts:
        return True
    if rel.startswith("web/e2e/") or rel.startswith("engine-host/test/"):
        return True
    if fnmatch.fnmatch(rel, "scripts/test_*.py"):
        return True

    # Generated / lock / docs / baseline files
    if name in ("Cargo.lock", "package-lock.json"):
        return True
    if name.endswith(".snap") or name.endswith(".md"):
        return True
    if rel.startswith("docs/"):
        return True
    if fnmatch.fnmatch(rel, "scripts/*-baseline.json"):
        return True
    if rel == "crates/orbynd/tests/routes.json" or rel.startswith("crates/orbynd/tests/fixtures/"):
        return True

    return False


def _normalize_numstat_path(raw_path: str) -> str:
    """Handle git numstat rename syntax like `a/{old => new}/b` or `old => new`."""
    if "=>" not in raw_path:
        return raw_path
    brace = re.search(r"\{[^{}]*=>\s*([^{}]*)\}", raw_path)
    if brace:
        resolved = raw_path[: brace.start()] + brace.group(1) + raw_path[brace.end() :]
        return re.sub(r"//+", "/", resolved).lstrip("/")
    return raw_path.split("=>", 1)[1].strip()


def parse_numstat(numstat_output: str) -> list[tuple[str, int]]:
    """Parse `git diff --numstat` output into [(rel_path, added + deleted)] for non-excluded prod files."""
    prod_files: list[tuple[str, int]] = []
    for line in numstat_output.splitlines():
        if not line.strip():
            continue
        cols = line.split("\t", 2)
        if len(cols) != 3:
            continue
        added_s, deleted_s, raw_path = cols
        if added_s == "-" or deleted_s == "-":
            continue
        try:
            churn = int(added_s) + int(deleted_s)
        except ValueError:
            continue
        rel = _normalize_numstat_path(raw_path)
        if _is_excluded_from_pr_size(rel):
            continue
        prod_files.append((rel, churn))
    return prod_files


def check_pr_size(root: Path, base: str, head: str, max_prod_lines: int = 500) -> int:
    """Advisory PR size check. Always exits 0."""
    proc = subprocess.run(
        ["git", "diff", "--numstat", "--diff-filter=ACMRT", base, head],
        cwd=root,
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        msg = (proc.stderr.strip() or proc.stdout.strip() or "git diff failed").splitlines()[0]
        print(f"::warning::Advisory PR size check skipped (git diff failed: {msg})")
        return 0

    prod_files = parse_numstat(proc.stdout)
    total = sum(churn for _, churn in prod_files)
    if total > max_prod_lines:
        top5 = sorted(prod_files, key=lambda item: (-item[1], item[0]))[:5]
        summary = ", ".join(f"{path} ({churn})" for path, churn in top5)
        print(
            f"::warning::PR touches {total} non-generated production lines "
            f"(advisory threshold: {max_prod_lines}). Top files: {summary}"
        )
    else:
        print(
            f"pr-size: {total} non-generated production lines "
            f"(advisory threshold: {max_prod_lines})"
        )
    return 0


def run_all_checks(root: Path, baseline_path: Path) -> tuple[list[str], list[str]]:
    violations: list[str] = []
    notices: list[str] = []

    violations.extend(check_workflows(root))
    violations.extend(check_agents_md(root))
    violations.extend(check_hard_bans(root))

    current = scan_ratchets(root)
    if not baseline_path.is_file():
        violations.append(
            f"{baseline_path}: baseline file missing; run --update-baseline to create it"
        )
    else:
        baseline = json.loads(baseline_path.read_text(encoding="utf-8"))
        ratchet_failures, ratchet_notices = compare_ratchets(current, baseline)
        violations.extend(ratchet_failures)
        notices.extend(ratchet_notices)

    return violations, notices


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="CI workflow security, AGENTS.md budget, test-hygiene ratchets, and advisory PR size check."
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=ROOT,
        help="Repository root directory (default: repo root)",
    )
    parser.add_argument(
        "--baseline",
        type=Path,
        default=None,
        help="Path to test-hygiene-baseline.json (default: <root>/scripts/hygiene/test-hygiene-baseline.json)",
    )
    parser.add_argument(
        "--update-baseline",
        action="store_true",
        help="Regenerate scripts/hygiene/test-hygiene-baseline.json from the current tree.",
    )
    parser.add_argument(
        "--pr-size",
        nargs=2,
        metavar=("BASE", "HEAD"),
        help="Run advisory PR size check between BASE and HEAD (always exits 0).",
    )
    parser.add_argument(
        "--max-prod-lines",
        type=int,
        default=500,
        help="Advisory threshold for non-generated production lines in --pr-size (default: 500).",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    root = args.root.resolve()
    baseline_path = args.baseline or (root / "scripts" / "hygiene" / "test-hygiene-baseline.json")

    if args.pr_size is not None:
        base, head = args.pr_size
        return check_pr_size(root, base, head, max_prod_lines=args.max_prod_lines)

    if args.update_baseline:
        current = scan_ratchets(root)
        write_baseline(baseline_path, current)
        print(
            f"test-hygiene baseline written: "
            f"{sum(current['unquarantined_rust_ignore'].values())} unquarantined #[ignore] in "
            f"{len(current['unquarantined_rust_ignore'])} file(s), "
            f"{sum(current['test_sleeps'].values())} test sleep(s) in "
            f"{len(current['test_sleeps'])} file(s)"
        )
        return 0

    violations, notices = run_all_checks(root, baseline_path)
    for notice in notices:
        print(f"notice: {notice}")
    if violations:
        print("ci & test hygiene: violation(s):", file=sys.stderr)
        for v in violations:
            print(f"  {v}", file=sys.stderr)
        return 1

    print("ci & test hygiene: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
