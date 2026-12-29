#!/usr/bin/env python3
"""Read-only upstream snapshot fetcher and CLI runner for `crates/orbyn-harness`.

Standard library only. Never executes upstream code, never imports upstream files,
and never mutates `crates/orbyn-harness/UPSTREAM.md`.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import re
import subprocess
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any

CRATE_DIR = Path(__file__).resolve().parent.parent
REPO_ROOT = CRATE_DIR.parent.parent
DEFAULT_REGISTER = CRATE_DIR / "UPSTREAM.md"
DEFAULT_FIXTURE = CRATE_DIR / "fixtures" / "offline_upstream_snapshot.json"

GITHUB_API_BASE = "https://api.github.com"
REPO_URL_RE = re.compile(r"^https://github\.com/([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)/?$")
SHA_RE = re.compile(r"^[0-9a-fA-F]{40}$")


def parse_register_rows(markdown_path: Path) -> list[tuple[str, str]]:
    """Return [(repo_slug, reviewed_commit)] parsed from UPSTREAM.md."""
    rows: list[tuple[str, str]] = []
    in_table = False
    saw_sep = False
    for raw_line in markdown_path.read_text(encoding="utf-8").splitlines():
        line = raw_line.strip()
        if not line.startswith("|"):
            if in_table and saw_sep:
                break
            continue
        cells = [c.strip() for c in line.strip("|").split("|")]
        if len(cells) < 5:
            continue
        if not in_table:
            if cells[0].lower() == "reference" and cells[1].lower() == "repository":
                in_table = True
            continue
        if not saw_sep:
            saw_sep = True
            continue
        url = cells[1].strip("`").strip()
        sha = cells[3].strip("`").strip().lower()
        match = REPO_URL_RE.match(url)
        if not match or not SHA_RE.match(sha):
            raise ValueError(f"invalid upstream row in {markdown_path}: url={url!r} sha={sha!r}")
        rows.append((match.group(1), sha))
    if not rows:
        raise ValueError(f"no upstream rows parsed from {markdown_path}")
    return rows


def github_get(path: str, token: str | None) -> tuple[Any, dict[str, str]]:
    """Perform a read-only GET against the GitHub REST API."""
    url = f"{GITHUB_API_BASE}{path}"
    headers = {
        "Accept": "application/vnd.github+json",
        "User-Agent": "orbyn-harness-upstream-monitor",
        "X-GitHub-Api-Version": "2022-11-28",
    }
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(url, headers=headers, method="GET")
    with urllib.request.urlopen(req, timeout=20) as resp:
        body = json.loads(resp.read().decode("utf-8"))
        resp_headers = {k.lower(): v for k, v in resp.headers.items()}
        return body, resp_headers


def classify_http_error(exc: urllib.error.HTTPError, context: str) -> dict[str, Any]:
    headers = {k.lower(): v for k, v in exc.headers.items()} if exc.headers else {}
    retry_after = headers.get("retry-after")
    retry_secs = int(retry_after) if retry_after and retry_after.isdigit() else None
    remaining = headers.get("x-ratelimit-remaining")

    if exc.code == 429 or (exc.code == 403 and (remaining == "0" or retry_after is not None)):
        return {
            "status": "err",
            "failure": {"kind": "rate_limited", "data": {"retry_after_secs": retry_secs}},
        }
    if exc.code in (404, 422):
        return {
            "status": "err",
            "failure": {"kind": "missing_ref", "data": f"{context} (HTTP {exc.code})"},
        }
    return {
        "status": "err",
        "failure": {
            "kind": "api_error",
            "data": {"status": exc.code, "message": f"{context}: {exc.reason}"},
        },
    }


def fetch_single_upstream(repo_slug: str, reviewed_commit: str, token: str | None) -> dict[str, Any]:
    """Fetch read-only metadata, true branch HEAD, latest release, and compare diff."""
    try:
        repo_data, _ = github_get(f"/repos/{repo_slug}", token)
    except urllib.error.HTTPError as exc:
        return classify_http_error(exc, f"repository {repo_slug}")
    except (urllib.error.URLError, TimeoutError, OSError, ValueError) as exc:
        return {"status": "err", "failure": {"kind": "network_error", "data": str(exc)}}

    default_branch = str(repo_data.get("default_branch") or "main")
    quoted_branch = urllib.parse.quote(default_branch, safe="")
    license_obj = repo_data.get("license") or {}
    spdx_id = license_obj.get("spdx_id")
    observed_license = str(spdx_id) if isinstance(spdx_id, str) and spdx_id.strip() else None

    try:
        head_data, _ = github_get(f"/repos/{repo_slug}/commits/{quoted_branch}", token)
        head_commit = head_data.get("sha")
        if not isinstance(head_commit, str) or not SHA_RE.match(head_commit):
            raise ValueError(f"invalid HEAD commit SHA for {repo_slug}:{default_branch}")
    except urllib.error.HTTPError as exc:
        return classify_http_error(exc, f"HEAD commit {repo_slug}@{default_branch}")
    except (urllib.error.URLError, TimeoutError, OSError, ValueError) as exc:
        return {"status": "err", "failure": {"kind": "network_error", "data": str(exc)}}

    latest_release_tag: str | None = None
    try:
        release_data, _ = github_get(f"/repos/{repo_slug}/releases/latest", token)
        tag = release_data.get("tag_name")
        if isinstance(tag, str) and tag.strip():
            latest_release_tag = tag.strip()
    except urllib.error.HTTPError as exc:
        if exc.code != 404:
            return classify_http_error(exc, f"latest release for {repo_slug}")
    except (urllib.error.URLError, TimeoutError, OSError, ValueError) as exc:
        return {"status": "err", "failure": {"kind": "network_error", "data": str(exc)}}

    try:
        # The branch can move after the HEAD lookup. Keep counts and paths on the recorded SHA.
        compare_data, compare_headers = github_get(
            f"/repos/{repo_slug}/compare/{reviewed_commit}...{head_commit}", token
        )
    except urllib.error.HTTPError as exc:
        return classify_http_error(exc, f"compare {reviewed_commit[:12]}...{head_commit[:12]}")
    except (urllib.error.URLError, TimeoutError, OSError, ValueError) as exc:
        return {"status": "err", "failure": {"kind": "network_error", "data": str(exc)}}

    commits = compare_data.get("commits") or []
    ahead_by = int(compare_data.get("ahead_by") or 0)
    files = compare_data.get("files") or []
    changed_paths = [
        f["filename"] for f in files if isinstance(f, dict) and isinstance(f.get("filename"), str)
    ]
    link_header = compare_headers.get("link", "")
    total_commits = int(compare_data.get("total_commits") or ahead_by)
    truncated_pagination = (
        'rel="next"' in link_header or len(files) >= 300 or total_commits > len(commits)
    )

    return {
        "status": "ok",
        "observed": {
            "observed_commit": head_commit.lower(),
            "default_branch": default_branch,
            "observed_license": observed_license,
            "latest_release_tag": latest_release_tag,
            "ahead_by": ahead_by,
            "changed_paths": changed_paths,
            "truncated_pagination": truncated_pagination,
        },
    }


def build_live_snapshot(register_path: Path) -> dict[str, Any]:
    token = os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN") or None
    rows = parse_register_rows(register_path)
    entries: dict[str, Any] = {}
    for repo_slug, reviewed_commit in rows:
        entries[repo_slug] = fetch_single_upstream(repo_slug, reviewed_commit, token)
    return {
        "generated_at": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "entries": entries,
    }


def resolve_opt(path: Path | None) -> Path | None:
    return path.resolve() if path is not None else None


def run_rust_cli(
    *,
    register_path: Path,
    snapshot_path: Path,
    state_path: Path | None,
    write_state_path: Path | None,
    out_path: Path | None,
    json_summary_path: Path | None,
    bin_path: Path | None,
) -> int:
    if bin_path is not None:
        cmd = [str(bin_path)]
    else:
        cmd = [
            "cargo",
            "run",
            "--quiet",
            "-p",
            "orbyn-harness",
            "--bin",
            "orbyn-harness-upstream",
            "--",
        ]
    cmd.extend(["--register", str(register_path), "--snapshot", str(snapshot_path)])
    if state_path is not None:
        cmd.extend(["--state", str(state_path)])
    if write_state_path is not None:
        cmd.extend(["--write-state", str(write_state_path)])
    if out_path is not None:
        cmd.extend(["--out", str(out_path)])
    if json_summary_path is not None:
        cmd.extend(["--json-summary", str(json_summary_path)])

    completed = subprocess.run(cmd, cwd=REPO_ROOT, check=False)
    return completed.returncode


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Read-only upstream snapshot fetcher and monitor runner for orbyn-harness."
    )
    parser.add_argument("--register", type=Path, default=DEFAULT_REGISTER)
    parser.add_argument(
        "--offline-fixture",
        action="store_true",
        help="Use deterministic offline fixture instead of querying GitHub.",
    )
    parser.add_argument("--fixture", type=Path, default=DEFAULT_FIXTURE)
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Do not write deduplication state; print review record only.",
    )
    parser.add_argument("--snapshot-out", type=Path, default=None)
    parser.add_argument("--snapshot-only", action="store_true")
    parser.add_argument("--state", type=Path, default=None)
    parser.add_argument("--write-state", type=Path, default=None)
    parser.add_argument("--out", type=Path, default=None)
    parser.add_argument("--json-summary", type=Path, default=None)
    parser.add_argument("--bin-path", type=Path, default=None)
    args = parser.parse_args()

    register_path = args.register.resolve()
    fixture_path = args.fixture.resolve()
    snapshot_out = resolve_opt(args.snapshot_out)
    state_path = resolve_opt(args.state)
    write_state_path = resolve_opt(args.write_state)
    out_path = resolve_opt(args.out)
    json_summary_path = resolve_opt(args.json_summary)
    bin_path = resolve_opt(args.bin_path)

    temp_dir: tempfile.TemporaryDirectory[str] | None = None
    try:
        if args.offline_fixture:
            snapshot_path = fixture_path
            if snapshot_out is not None:
                snapshot_out.parent.mkdir(parents=True, exist_ok=True)
                snapshot_out.write_text(
                    fixture_path.read_text(encoding="utf-8"), encoding="utf-8"
                )
                snapshot_path = snapshot_out
        else:
            snapshot = build_live_snapshot(register_path)
            if snapshot_out is not None:
                snapshot_path = snapshot_out
                snapshot_path.parent.mkdir(parents=True, exist_ok=True)
            else:
                temp_dir = tempfile.TemporaryDirectory(prefix="orbyn-harness-upstream-")
                snapshot_path = Path(temp_dir.name) / "snapshot.json"
            snapshot_path.write_text(json.dumps(snapshot, indent=2) + "\n", encoding="utf-8")

        if args.snapshot_only:
            return 0

        effective_write_state = None if args.dry_run else write_state_path
        return run_rust_cli(
            register_path=register_path,
            snapshot_path=snapshot_path,
            state_path=state_path,
            write_state_path=effective_write_state,
            out_path=out_path,
            json_summary_path=json_summary_path,
            bin_path=bin_path,
        )
    finally:
        if temp_dir is not None:
            temp_dir.cleanup()


if __name__ == "__main__":
    sys.exit(main())
