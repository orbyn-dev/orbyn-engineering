#!/usr/bin/env python3
"""Syncs one deduplicated GitHub tracking issue for `orbyn-harness` upstream reviews.

Standard library only. Never modifies repository contents or advances pins.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

GITHUB_API_BASE = "https://api.github.com"
ISSUE_TITLE = "Harness upstream review record"
ISSUE_MARKER = "<!-- orbyn-harness-upstream-monitor -->"
STATE_RE = re.compile(r"<!-- orbyn-harness-dedup-state: (\{.*?\}) -->", re.DOTALL)
NEXT_LINK_RE = re.compile(r'<([^>]+)>;\s*rel="next"')
TRUSTED_ASSOCIATIONS = frozenset({"OWNER", "MEMBER", "COLLABORATOR"})
MAX_ISSUE_PAGES = 50


def api_request(
    method: str, url_or_path: str, token: str, payload: dict[str, Any] | None = None
) -> tuple[Any, dict[str, str]]:
    url = url_or_path if url_or_path.startswith("https://") else f"{GITHUB_API_BASE}{url_or_path}"
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    headers = {
        "Accept": "application/vnd.github+json",
        "Authorization": f"Bearer {token}",
        "User-Agent": "orbyn-harness-upstream-monitor",
        "X-GitHub-Api-Version": "2022-11-28",
    }
    if data is not None:
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=20) as resp:
        body = json.loads(resp.read().decode("utf-8"))
        resp_headers = {k.lower(): v for k, v in resp.headers.items()}
        return body, resp_headers


def is_trusted_issue_author(issue: dict[str, Any]) -> bool:
    login = ((issue.get("user") or {}).get("login") or "").strip()
    if login == "github-actions[bot]":
        return True
    association = (issue.get("author_association") or "").strip().upper()
    return association in TRUSTED_ASSOCIATIONS


def find_tracking_issue(repo: str, token: str) -> dict[str, Any] | None:
    next_url: str | None = f"/repos/{repo}/issues?state=open&per_page=100"
    for _ in range(MAX_ISSUE_PAGES):
        if not next_url:
            break
        issues, headers = api_request("GET", next_url, token)
        for issue in issues:
            if "pull_request" in issue:
                continue
            if not is_trusted_issue_author(issue):
                continue
            body = issue.get("body") or ""
            if ISSUE_MARKER in body:
                return issue
        match = NEXT_LINK_RE.search(headers.get("link", ""))
        next_url = match.group(1) if match else None
    return None


def extract_state(repo: str, token: str, out_path: Path) -> int:
    issue = find_tracking_issue(repo, token)
    state: dict[str, Any] = {}
    if issue is not None:
        match = STATE_RE.search(issue.get("body") or "")
        if match:
            try:
                parsed = json.loads(match.group(1))
                if isinstance(parsed, dict):
                    state = parsed
            except json.JSONDecodeError:
                state = {}
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(state, indent=2) + "\n", encoding="utf-8")
    return 0


def encode_state_comment(next_state: dict[str, Any]) -> str:
    compact = json.dumps(next_state, separators=(",", ":"), sort_keys=True)
    # Escape HTML comment delimiters so upstream strings like `-->` cannot break STATE_RE.
    safe = compact.replace("<", "\\u003c").replace(">", "\\u003e")
    return f"<!-- orbyn-harness-dedup-state: {safe} -->"


def sync_issue(
    repo: str,
    token: str,
    report_path: Path,
    state_path: Path,
    summary_path: Path,
    dry_run: bool,
) -> int:
    report_md = report_path.read_text(encoding="utf-8").strip()
    next_state = json.loads(state_path.read_text(encoding="utf-8"))
    summary = json.loads(summary_path.read_text(encoding="utf-8"))

    alert_required = bool(summary.get("alert_required"))
    has_failures = bool(summary.get("has_failures"))

    if dry_run:
        print(
            f"[dry-run] alert_required={alert_required} has_failures={has_failures}; "
            "skipping GitHub issue mutation."
        )
        return 0

    if not alert_required and not has_failures:
        print("No new upstream drift or failures; skipping tracking issue update.")
        return 0

    state_comment = encode_state_comment(next_state)
    body = f"{ISSUE_MARKER}\n{state_comment}\n\n{report_md}\n"

    existing = find_tracking_issue(repo, token)
    if existing is not None:
        number = existing["number"]
        api_request(
            "PATCH",
            f"/repos/{repo}/issues/{number}",
            token,
            {"title": ISSUE_TITLE, "body": body},
        )
        print(f"Updated deduplicated tracking issue #{number}.")
    else:
        created, _ = api_request(
            "POST",
            f"/repos/{repo}/issues",
            token,
            {"title": ISSUE_TITLE, "body": body},
        )
        print(f"Created tracking issue #{created['number']}.")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Sync harness upstream review tracking issue.")
    sub = parser.add_subparsers(dest="command", required=True)

    p_extract = sub.add_parser("extract-state")
    p_extract.add_argument("--out", type=Path, required=True)

    p_sync = sub.add_parser("sync")
    p_sync.add_argument("--report", type=Path, required=True)
    p_sync.add_argument("--state", type=Path, required=True)
    p_sync.add_argument("--summary", type=Path, required=True)
    p_sync.add_argument("--dry-run", action="store_true")

    args = parser.parse_args()
    repo = os.environ.get("GITHUB_REPOSITORY", "").strip()
    token = (os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN") or "").strip()
    if not repo or not token:
        print("GITHUB_REPOSITORY and GITHUB_TOKEN are required.", file=sys.stderr)
        return 1

    try:
        if args.command == "extract-state":
            return extract_state(repo, token, args.out)
        return sync_issue(repo, token, args.report, args.state, args.summary, args.dry_run)
    except urllib.error.HTTPError as exc:
        print(f"GitHub API HTTP {exc.code}: {exc.reason}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
