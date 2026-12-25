#!/usr/bin/env python3
"""Rust architecture guardrails (docs/refactor.md). Standard library only.

    python3 scripts/check_rust_arch.py            fail on NEW violations only
    python3 scripts/check_rust_arch.py --update   rewrite scripts/rust-arch-baseline.json

Rules (the baseline may only shrink):
  * a .rs file in crates/ or desktop/src-tauri/src/ over 1500 lines may not appear, and a
    baselined one may not grow;
  * non-test crates/orbynd/src/ files may not gain a `Command::new("git")` (including aliased
    `std::process::Command as <Alias>` / `tokio::process::Command as <Alias>`) call, nor more
    `crate::store` / `orbyn_core::store` / `.store.` references than their baseline, including
    grouped imports such as `use orbyn_core::{Core, store::Store}`, multiline `.store\\n.`, and
    `&state.core.store` (the service is transport only; git and persistence belong to orbyn-core);
  * every `Command::new`, aliased `Command`, and `CommandBuilder::new` in non-test code (across
    crates/ and desktop/src-tauri/src/) must sit in a function that routes through
    `host::child_env` (`for_tool`, `for_engine` or `for_terminal`), the one place that scrubs
    what a child inherits (account secrets among it, docs/account-threat-model.md control 2), unless
    it is one of the audited `SPAWN_EXCEPTIONS` below, each with its reason. An exception that no
    longer applies fails, so the list only shrinks;
  * inside crates/orbyn-core/src/, FORBIDDEN_GROUP_IMPORTS blocks a group from importing
    the domain groups it must not depend on (redaction, the leaf groups, crew, agents,
    conversation and plugins); the thin desktop shell under desktop/src-tauri/src/ may
    not import backend product crates except orbyn_voice and shared leaf orbyn_contracts,
    or SQLite, nor spawn git;
  * a baselined item that no longer exists (file gone or under the limit, reference
    removed) fails, so re-run `--update` and the baseline shrinks. A file that shrinks
    but stays long only prints a notice.

Heuristic gaps: this is text matching, not a parser. It misses a git spawn whose
program name sits in a const or variable (`Command::new(GIT)`), a spawn through a
helper, a `use` that renames the module, and `store` reached through a glob import.
Comments are stripped first, and `#[cfg(test)] mod x { ... }` blocks and test files are dropped
(a test fixture spawns and inspects store as it likes). The routing check is per function: it
finds the function around a spawn by indentation and looks for the routing call in its text, so a
spawn that is routed by a helper in another function needs an exception or a rewrite. CI runs it on
Ubuntu only; it uses only the standard library.
"""

import json
import re
import sys
from pathlib import Path

MAX_LINES = 1500
ROOT = Path(__file__).resolve().parent.parent
BASELINE = Path(__file__).resolve().parent / "rust-arch-baseline.json"
STORE_USE = re.compile(
    r"\b(?:crate|orbyn_core)::store\b|\b(?:crate|orbyn_core)::\{[^;]*?\bstore\b|\borbyn_store\b",
    re.S,
)
STORE_ATTR = re.compile(r"\.\s*store\b(?!\s*\()")
COMMENTS = re.compile(r"/\*.*?\*/|(?<!:)//[^\n]*", re.S)
ORBYN_CORE = "crates/orbyn-core/src/"
ORBYND = "crates/orbynd/src/"
CRATE_GROUP_REF = re.compile(r"\bcrate::([a-z_]+)\b")
CRATE_BRACE_USE = re.compile(r"\bcrate::\{")
FORBIDDEN_GROUP_IMPORTS = {
    "redaction": {
        "account",
        "agents",
        "browser",
        "conversation",
        "crew",
        "devices",
        "governance",
        "issues",
        "library",
        "memory",
        "operations",
        "profiles",
        "project",
        "repos",
        "settings",
        "source_control",
        "tools",
        "vcs",
    },
    "source_control": {"crew", "conversation", "agents", "account"},
    "issues": {"crew", "conversation", "agents", "account"},
    "devices": {"crew", "conversation", "agents", "account"},
    "vcs": {"crew", "conversation", "agents", "account"},
    "crew": {
        "browser",
        "credentials",
        "devices",
        "library",
        "memory",
        "operations",
        "profiles",
        "repos",
        "vcs",
    },
    "agents": {
        "browser",
        "devices",
        "library",
        "memory",
        "profiles",
        "repos",
        "vcs",
    },
    "conversation": {
        "account",
        "credentials",
        "devices",
        "issues",
        "library",
        "memory",
        "operations",
        "profiles",
        "vcs",
    },
    "plugins": {
        "account",
        "browser",
        "conversation",
        "crew",
        "credentials",
        "devices",
        "library",
        "memory",
        "operations",
        "profiles",
        "repos",
        "vcs",
    },
}
DESKTOP_SHELL = "desktop/src-tauri/src/"
DESKTOP_FORBIDDEN_IDENTIFIER = re.compile(
    r"\b(?:orbyn_core|orbyn_store|orbyn_host|orbyn_crew|orbyn_scm|orbyn_issues|"
    r"orbyn_devices|orbyn_redaction|orbyn_util|orbyn_computer|"
    r"orbyn_code_sandbox|rusqlite)\b"
)
COMMAND_ALIAS = re.compile(
    r"\buse\s+[^;]*\b(?:std|tokio)::process::(?:\{[^;]*\bCommand\s+as\s+([A-Za-z_][A-Za-z0-9_]*)\b[^;]*\}|Command\s+as\s+([A-Za-z_][A-Za-z0-9_]*)\b)",
    re.S,
)
ROUTED = re.compile(r"\bfor_(?:tool|engine|terminal)\b")
FN = re.compile(r"^(\s*)(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?(?:const\s+)?fn\s")
TEST_MOD = re.compile(r"#\[cfg\([^\]]*\btest\b[^\]]*\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*\{")
# Audited spawns that do not go through `host::child_env`, by path prefix: (how many, why). A new one is
# a decision, not a convenience; a path that no longer spawns must be removed from here.
SPAWN_EXCEPTIONS = {
    "crates/orbyn-host/src/child_env/mod.rs": (
        1,
        "the login-shell PATH probe starts from a cleared environment so the service's tokens and ORBYN_* settings never reach a person's rc files; every routed helper widens PATH through this same probe, so routing it would recurse",
    ),
    "crates/orbynd/src/bin/orbyn_fake_engine/": (
        3,
        "the fake engine binary used by tests, never shipped: the ACP bridge it starts and the one tool call it makes (acp.rs), and the stand-in `git` (main.rs) that forwards its arguments to the real Git named by ORBYN_FAKE_GIT_REAL; none takes user text",
    ),
    "crates/orbyn-computer/src/macos/apps.rs": (
        1,
        "leaf crate without orbyn-host dependency; invokes /usr/bin/open with env_clear() and minimal safe POSIX vars (HOME/USER/LOGNAME/PATH/LANG/TMPDIR) so no ORBYN_* or account secrets reach launched GUI apps",
    ),
}


def count_lines(text):
    return text.count("\n") + (1 if text and not text.endswith("\n") else 0)


def strip_test_modules(text):
    """Drops every `#[cfg(test)] mod x { ... }` block (braces counted; strings with braces are rare here)."""
    while match := TEST_MOD.search(text):
        depth, i = 1, match.end()
        while i < len(text) and depth:
            depth += {"{": 1, "}": -1}.get(text[i], 0)
            i += 1
        text = text[: match.start()] + text[i:]
    return text


def enclosing_function(lines, at):
    """The text of the function around line `at`, by indentation, or None outside any function."""
    indent = len(lines[at]) - len(lines[at].lstrip())
    start = at
    while start >= 0:
        found = FN.match(lines[start])
        if found and len(found.group(1)) < indent:
            break
        start -= 1
    if start < 0:
        return None
    base = len(FN.match(lines[start]).group(1))
    end = start + 1
    while end < len(lines) and not (lines[end].startswith(" " * base + "}") and len(lines[end]) - len(lines[end].lstrip()) == base):
        end += 1
    return "\n".join(lines[start : end + 1])


def is_test_file(rel):
    return (
        "/src/" not in rel
        or any(part in ("tests", "testing") for part in rel.split("/"))
        or rel.endswith(("/tests.rs", "/testing.rs", "_tests.rs", "/fixtures.rs", "/fixture.rs"))
    )


def command_aliases(text):
    seen = []
    for match in COMMAND_ALIAS.finditer(text):
        alias = match.group(1) or match.group(2)
        if alias and alias not in seen:
            seen.append(alias)
    return seen


def command_pattern(names, suffix):
    escaped = "|".join(re.escape(name) for name in names)
    return re.compile(rf"\b(?:{escaped})::{suffix}")


def unrouted_spawns(rel, text, prod_text=None):
    """The line numbers of spawns in this non-test file whose function never calls `child_env`."""
    if is_test_file(rel):
        return []
    if prod_text is None:
        prod_text = strip_test_modules(text)
    spawn_re = command_pattern(["Command", "CommandBuilder", *command_aliases(prod_text)], r"new\(")
    lines = prod_text.split("\n")
    found = []
    for at, line in enumerate(lines):
        if spawn_re.search(line):
            body = enclosing_function(lines, at)
            if body is None or not ROUTED.search(body):
                found.append(at + 1)
    return found


def exception_for(rel):
    return next((key for key in SPAWN_EXCEPTIONS if rel.startswith(key)), None)


def core_group(rel):
    """Top-level `orbyn-core` module group for `rel`, or None outside `crates/orbyn-core/src/`."""
    if not rel.startswith(ORBYN_CORE):
        return None
    head = rel[len(ORBYN_CORE) :].split("/", 1)[0]
    return head[:-3] if head.endswith(".rs") else head


def forbidden_group_imports(rel, prod_text):
    """Sorted forbidden target groups referenced by `crate::...` in this non-test `orbyn-core` file."""
    group = core_group(rel)
    forbidden = FORBIDDEN_GROUP_IMPORTS.get(group)
    if not forbidden:
        return []
    found = set()
    for match in CRATE_GROUP_REF.finditer(prod_text):
        target = match.group(1)
        if target in forbidden:
            found.add(target)
    for match in CRATE_BRACE_USE.finditer(prod_text):
        i, depth = match.end(), 1
        item_start = i
        while i < len(prod_text) and depth:
            ch = prod_text[i]
            if ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
                if depth == 0:
                    if m := re.match(r"\s*([a-z_]+)\b", prod_text[item_start:i]):
                        if m.group(1) in forbidden:
                            found.add(m.group(1))
                    break
            elif ch == "," and depth == 1:
                if m := re.match(r"\s*([a-z_]+)\b", prod_text[item_start:i]):
                    if m.group(1) in forbidden:
                        found.add(m.group(1))
                item_start = i + 1
            i += 1
    return sorted(found)


def desktop_boundary(rel, prod_text):
    """Sorted product/store/git breaks in a `desktop/src-tauri` source file, or empty."""
    if not rel.startswith(DESKTOP_SHELL):
        return []
    found = set(DESKTOP_FORBIDDEN_IDENTIFIER.findall(prod_text))
    git_re = command_pattern(["Command", *command_aliases(prod_text)], r'new\(\s*"git"\s*\)')
    if git_re.search(prod_text):
        found.add('Command::new("git")')
    return sorted(found)

def scan(files):
    """files: {relative posix path: text}. Returns the current measurements."""
    long_files, git, store, spawns, group_imports, desktop = {}, {}, {}, {}, {}, {}
    for rel, raw in sorted(files.items()):
        if not rel.endswith(".rs"):
            continue
        n = count_lines(raw)
        if n > MAX_LINES:
            long_files[rel] = n
        if is_test_file(rel):
            continue
        text = COMMENTS.sub("", raw)
        prod_text = strip_test_modules(text)
        if found := unrouted_spawns(rel, text, prod_text):
            spawns[rel] = len(found)
        if found := forbidden_group_imports(rel, prod_text):
            group_imports[rel] = found
        if found := desktop_boundary(rel, prod_text):
            desktop[rel] = found
        if rel.startswith(ORBYND):
            git_re = command_pattern(["Command", *command_aliases(prod_text)], r'new\(\s*"git"\s*\)')
            if found := len(git_re.findall(prod_text)):
                git[rel] = found
            if found := len(STORE_USE.findall(prod_text)) + len(STORE_ATTR.findall(prod_text)):
                store[rel] = found
    return {
        "long_files": long_files,
        "orbynd_git_spawns": git,
        "orbynd_store_refs": store,
        "unrouted_spawns": spawns,
        "forbidden_group_imports": group_imports,
        "desktop_boundary": desktop,
    }


def compare(current, baseline):
    """Returns (failures, notices). Stale baseline entries fail; a shrink only notices."""
    failures, notices = [], []
    known = baseline.get("long_files", {})
    for rel, n in current["long_files"].items():
        if rel not in known:
            failures.append(f"{rel} has {n} lines; new Rust files stay under {MAX_LINES}")
        elif n > known[rel]:
            failures.append(f"{rel} grew from {known[rel]} to {n} lines")
        elif n < known[rel]:
            notices.append(f"{rel} shrank from {known[rel]} to {n} lines; run --update to lower it")
    for rel in known:
        if rel not in current["long_files"]:
            failures.append(f"{rel} is gone or under {MAX_LINES} lines; run --update so the baseline shrinks")
    seen = {}
    for rel, n in current.get("unrouted_spawns", {}).items():
        key = exception_for(rel)
        if key is None:
            failures.append(f"{rel} spawns a process ({n}) outside a function that calls host::child_env (for_tool, for_engine or for_terminal); route it, or audit it into SPAWN_EXCEPTIONS")
        else:
            seen[key] = seen.get(key, 0) + n
    for key, (allowed, _why) in SPAWN_EXCEPTIONS.items():
        if seen.get(key, 0) > allowed:
            failures.append(f"{key} has {seen[key]} unrouted spawns ({allowed} audited)")
    for key, what in (("orbynd_git_spawns", 'Command::new("git")'), ("orbynd_store_refs", "a core store reference")):
        known = baseline.get(key, {})
        for rel, n in current[key].items():
            if n > known.get(rel, 0):
                failures.append(f"{rel} gains {what} ({known.get(rel, 0)} allowed, {n} found); move it into orbyn-core")
            elif n < known[rel]:
                notices.append(f"{rel} has fewer {what} ({n} of {known[rel]}); run --update")
        for rel in known:
            if rel not in current[key]:
                failures.append(f"{rel} no longer has {what}; run --update so the baseline shrinks")
    for rel, targets in current.get("forbidden_group_imports", {}).items():
        group = core_group(rel)
        failures.append(
            f"{rel} ({group}) imports forbidden domain group(s): {', '.join(targets)} (FORBIDDEN_GROUP_IMPORTS)"
        )
    for rel, refs in current.get("desktop_boundary", {}).items():
        failures.append(
            f"{rel} breaks the thin desktop shell boundary: {', '.join(refs)} (desktop/src-tauri talks to orbynd; it imports no backend product crate except orbyn_voice and orbyn_contracts, no SQLite, and spawns no git)"
        )
    return failures, notices


def stale_exceptions(current):
    """Audited exceptions that no longer apply. Judged on the whole tree only, so a partial scan does not use it."""
    seen = {}
    for rel, n in current.get("unrouted_spawns", {}).items():
        if (key := exception_for(rel)) is not None:
            seen[key] = seen.get(key, 0) + n
    return [
        f"{key} no longer has {allowed} unrouted spawns ({seen.get(key, 0)} found); remove or lower its SPAWN_EXCEPTIONS entry"
        for key, (allowed, _why) in SPAWN_EXCEPTIONS.items()
        if seen.get(key, 0) < allowed
    ]


def read_tree(root):
    out = {}
    for base in (root / "crates", root / "desktop" / "src-tauri" / "src"):
        if not base.exists():
            continue
        for path in base.rglob("*.rs"):
            if "target" in path.relative_to(root).parts:
                continue
            out[path.relative_to(root).as_posix()] = path.read_text(encoding="utf-8")
    return out


def main(argv):
    current = scan(read_tree(ROOT))
    if "--update" in argv:
        baseline_data = {k: v for k, v in current.items() if k not in ("forbidden_group_imports", "desktop_boundary")}
        body = {"_note": "Recorded Rust architecture debt (docs/refactor.md). Only shrink it.", "max_lines": MAX_LINES, **baseline_data}
        BASELINE.write_text(json.dumps(body, indent=2) + "\n", encoding="utf-8")
        print(f"rust arch baseline written: {len(current['long_files'])} long files")
        return 0
    failures, warnings = compare(current, json.loads(BASELINE.read_text(encoding="utf-8")))
    failures += stale_exceptions(current)
    for w in warnings:
        print(f"notice: {w}")
    if failures:
        print("rust arch: violation(s) (docs/refactor.md):", file=sys.stderr)
        for f in failures:
            print(f"  {f}", file=sys.stderr)
        return 1
    print("rust arch: no new violations")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
