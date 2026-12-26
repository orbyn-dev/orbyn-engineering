#!/usr/bin/env python3
"""Build the four clean variant trees and built UIs used by Counterexamples variant CI.

Creates <out>/project on main at the base commit with reality/candidate-a, reality/candidate-b and
an A-then-B merge plus resolution commit, and four clean detached worktrees (base, a, b, combined).
The variants differ only in the Reviews loading UI: base shows heading only while checking, A a
blank loading page, B the labelled body while checking, and combined resolves to B's labelled
loading with A's blank fallback. Each UI is built into <out>/ui-<slot>, stamped with variants.mjs
and named in <out>/variants.json.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

PARTS = "web/src/features/pulls/detail/PullDetailParts.tsx"
DETAIL = "web/src/features/pulls/detail/PullDetail.tsx"
SLOTS = ("base", "a", "b", "combined")
GIT_ENV = {
    "GIT_AUTHOR_NAME": "Orbyn Counterexamples",
    "GIT_AUTHOR_EMAIL": "counterexamples@orbyn.invalid",
    "GIT_COMMITTER_NAME": "Orbyn Counterexamples",
    "GIT_COMMITTER_EMAIL": "counterexamples@orbyn.invalid",
    "GIT_AUTHOR_DATE": "2026-01-01T00:00:00Z",
    "GIT_COMMITTER_DATE": "2026-01-01T00:00:00Z",
}
SKELETON_TITLE = '{pageHead(<i className="pull-title-skel" aria-hidden />)}'
HEADING_TITLE = '{pageHead(<h1 data-page-title>Pull request #{number}</h1>)}'
SKELETON_BODY = '<PullDetailBlocksSkeleton />'
LOADING_BODY = '<div className="pull-page-body"><div role="status">Loading pull request…</div></div>'
VALIDATED_BODY = '                {loaded.body ? <MarkdownPreview text={loaded.body} /> : <p className="muted">No description provided.</p>}\n'
CHECKING_STATUS = '<span role="status">Checking for updates…</span>'
CHECKING_DECLARATION = f"  const checking = {CHECKING_STATUS};\n"
CHECKING_FALLBACK = "    ) : checking;\n"
VALIDATED_START = "  if (page && !validated) {\n"
VALIDATED_END = "  const link = hostLink(current);\n"
VALIDATED_NOTICE = "    const notice = failed ? (\n"
BLANK_FALLBACK = (
    "    // Combined variant resolution: keep B's labelled loading with A's blank fallback.\n"
    "    if (!failed && !loaded.body?.trim()) return pullDetailLoading({ page, number, pageHead });\n"
)
VALIDATED_BLANK = "  if (page && !validated) return pullDetailLoading({ page, number, pageHead });\n\n"


class BuildError(Exception):
    pass


def run(args, cwd=None, check=True):
    env = {**os.environ, **GIT_ENV}
    done = subprocess.run([str(arg) for arg in args], cwd=cwd, env=env, text=True, capture_output=True)
    if check and done.returncode != 0:
        detail = (done.stderr or done.stdout).strip()
        raise BuildError(f"{' '.join(str(arg) for arg in args[:3])} failed ({done.returncode}): {detail}")
    return done


def git(root, *args, check=True):
    return run(["git", "-C", root, *args], check=check).stdout.strip()


def mismatch(label):
    return BuildError(
        f"the source {label} no longer matches the variant builder; update scripts/counterexamples/build_variants.py"
    )


def replace_once(text, old, new, label):
    if text.count(old) != 1:
        raise mismatch(label)
    return text.replace(old, new)


def replace_between(text, start, end, replacement, label):
    if text.count(start) != 1 or text.count(end) != 1 or text.index(start) >= text.index(end):
        raise mismatch(label)
    return text[:text.index(start)] + replacement + text[text.index(end):]


def variant_sources(parts, detail):
    parts_base = replace_once(parts, SKELETON_TITLE, HEADING_TITLE, "reviews loading title")
    parts_base = replace_once(parts_base, SKELETON_BODY, LOADING_BODY, "reviews loading body")
    if detail.count(VALIDATED_START) != 1 or detail.count(VALIDATED_END) != 1:
        raise mismatch("validated loading page")
    first, last = detail.index(VALIDATED_START), detail.index(VALIDATED_END)
    if detail.count(CHECKING_STATUS) != 1 or not detail[:first].endswith(CHECKING_DECLARATION):
        raise mismatch("shared checking status")
    checking = detail[first:last]
    notice_start = VALIDATED_NOTICE + '      <span role="alert">'
    notice_end = "Retry</button></span>\n" + CHECKING_FALLBACK
    if (detail.count(CHECKING_FALLBACK) != 1 or notice_start not in checking
            or notice_end not in checking or checking.index(notice_start) >= checking.index(notice_end)):
        raise mismatch("validated checking fallback")
    if not checking.endswith("      </article>\n    );\n  }\n"):
        raise mismatch("validated loading page")
    for marker in ('data-page-title>{pull.title}</h1>', '{notice}</PullsBanner>', '{!banner && notice}',
                   '<div className="pull-card pull-summary">', VALIDATED_BODY):
        if checking.count(marker) != 1:
            raise mismatch("validated loading body")
    heading = replace_between(checking, '        <PullPageTabs tab="summary"', "      </article>",
                              "        {!banner && notice}\n", "validated loading summary")
    combined = replace_once(checking, VALIDATED_NOTICE, BLANK_FALLBACK + VALIDATED_NOTICE, "validated notice")
    return {
        "base": (parts_base, detail[:first] + heading + detail[last:]),
        "a": (parts, detail[:first] + VALIDATED_BLANK + detail[last:]),
        "b": (parts, detail),
        "combined": (parts, detail[:first] + combined + detail[last:]),
    }


def write_files(root, files):
    for rel, text in files.items():
        path = Path(root) / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")


def commit(root, message):
    git(root, "add", "-A")
    git(root, "commit", "-q", "-m", message)
    return git(root, "rev-parse", "HEAD")


def create_repository(source, out):
    source = Path(source)
    if git(source, "status", "--porcelain", "--untracked-files=no"):
        raise BuildError("the source checkout has uncommitted tracked changes; commit them first")
    sources = variant_sources((source / PARTS).read_text(encoding="utf-8"), (source / DETAIL).read_text(encoding="utf-8"))
    project = Path(out) / "project"
    run(["git", "clone", "--quiet", "--shared", "--no-checkout", source, project])
    git(project, "config", "user.name", "Orbyn Counterexamples")
    git(project, "config", "user.email", "counterexamples@orbyn.invalid")
    git(project, "checkout", "-q", "-B", "main", git(source, "rev-parse", "HEAD"))
    write_files(project, {PARTS: sources["base"][0], DETAIL: sources["base"][1]})
    commits = {"base": commit(project, "base: heading-only review loading")}
    for slot, branch, message in (
        ("a", "reality/candidate-a", "candidate a: blank review loading"),
        ("b", "reality/candidate-b", "candidate b: labelled review loading"),
    ):
        git(project, "checkout", "-q", "-B", branch, "main")
        write_files(project, {PARTS: sources[slot][0], DETAIL: sources[slot][1]})
        commits[slot] = commit(project, message)
    git(project, "checkout", "-q", "-B", "reality/combined", "reality/candidate-a")
    run(["git", "-C", project, "merge", "--no-ff", "--no-commit", "reality/candidate-b"], check=False)
    write_files(project, {PARTS: sources["a"][0], DETAIL: sources["a"][1]})
    git(project, "add", "-A")
    git(project, "commit", "-q", "-m", "merge candidate b into candidate a")
    if git(project, "show", "-s", "--format=%P", "HEAD").split() != [commits["a"], commits["b"]]:
        raise BuildError("the combined history is not an A-then-B merge")
    write_files(project, {PARTS: sources["combined"][0], DETAIL: sources["combined"][1]})
    commits["combined"] = commit(project, "resolve A and B: labelled loading with blank fallback")
    git(project, "checkout", "-q", "main")
    return project, commits


def add_worktrees(project, out, commits):
    worktrees = {}
    for slot in SLOTS:
        path = Path(out) / slot
        git(project, "worktree", "add", "-q", "--detach", path, commits[slot])
        worktrees[slot] = path
    return worktrees


def link_node_modules(source, worktree):
    src = Path(source) / "web" / "node_modules"
    if not src.is_dir():
        raise BuildError("web/node_modules is missing; run npm ci in web before building variants")
    dst = Path(worktree) / "web" / "node_modules"
    dst.mkdir(parents=True, exist_ok=True)
    for entry in src.iterdir():
        link = dst / entry.name
        if not (link.exists() or link.is_symlink()):
            os.symlink(entry.resolve(), link, target_is_directory=entry.is_dir())


def build_ui(node, source, worktree, ui):
    link_node_modules(source, worktree)
    web = Path(worktree) / "web"
    vite = Path(source) / "web" / "node_modules" / "vite" / "bin" / "vite.js"
    if not vite.is_file():
        raise BuildError(f"vite is missing at {vite}; run npm ci in web first")
    run([node, vite, "build"], cwd=web)
    notices = web / "scripts" / "third-party-notices.mjs"
    if notices.is_file():
        run([node, notices], cwd=web)
    dist = web / "dist"
    if not (dist / "index.html").is_file():
        raise BuildError(f"the UI build produced no index.html in {web}")
    if ui.exists():
        shutil.rmtree(ui)
    shutil.move(str(dist), str(ui))


def stamp_and_map(node, source, out, worktrees, uis, orbynd):
    helper = Path(source) / "web" / "e2e" / "counterexamples" / "runner" / "variants.mjs"
    for slot in SLOTS:
        run([node, helper, "stamp", "--root", worktrees[slot], "--ui", uis[slot]])
    mapping = Path(out) / "variants.json"
    args = [node, helper, "map", "--orbynd", orbynd, "--out", mapping]
    for slot in SLOTS:
        args += [f"--{slot}-root", worktrees[slot], f"--{slot}-ui", uis[slot]]
    run(args)
    return mapping


def build(source, out, orbynd, node):
    source, out = Path(source).resolve(), Path(out).resolve()
    if out.exists():
        raise BuildError(f"the output directory already exists: {out}")
    orbynd, node = Path(orbynd).resolve(), Path(node).resolve()
    for name, path in (("orbynd", orbynd), ("node", node)):
        if not path.is_file():
            raise BuildError(f"the {name} binary does not exist: {path}")
    out.mkdir(parents=True)
    project, commits = create_repository(source, out)
    worktrees = add_worktrees(project, out, commits)
    uis = {}
    for slot in SLOTS:
        ui = out / f"ui-{slot}"
        build_ui(node, source, worktrees[slot], ui)
        uis[slot] = ui
    mapping = stamp_and_map(node, source, out, worktrees, uis, orbynd)
    return {"project": str(project), "variants": str(mapping), "commits": commits}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--source", default=str(Path(__file__).resolve().parents[2]))
    parser.add_argument("--out", required=True)
    parser.add_argument("--orbynd", required=True)
    parser.add_argument("--node", default=shutil.which("node") or "")
    args = parser.parse_args(argv)
    if not args.node:
        print("build-variants: node was not found; pass --node", file=sys.stderr)
        return 2
    try:
        result = build(args.source, args.out, args.orbynd, args.node)
    except BuildError as error:
        print(f"build-variants: {error}", file=sys.stderr)
        return 1
    print(json.dumps(result, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
