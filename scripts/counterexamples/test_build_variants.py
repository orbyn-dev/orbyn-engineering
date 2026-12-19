#!/usr/bin/env python3
"""Tests for scripts/counterexamples/build_variants.py (Git fixture and source transforms)."""
import importlib.util
import subprocess
import tempfile
import unittest
from pathlib import Path

BUILDER = Path(__file__).resolve().parent / "build_variants.py"
REPO = Path(__file__).resolve().parents[2]


def load_builder():
    spec = importlib.util.spec_from_file_location("build_variants", BUILDER)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def git(root, *args):
    return subprocess.run(["git", "-C", str(root), *args], check=True, capture_output=True, text=True).stdout.strip()


class BuildVariantsTests(unittest.TestCase):
    def setUp(self):
        self.builder = load_builder()
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.source = self.root / "source"
        self.source.mkdir()
        git(self.source, "init", "-q", "-b", "main")
        git(self.source, "config", "user.email", "t@example.com")
        git(self.source, "config", "user.name", "Tester")
        for rel in (self.builder.PARTS, self.builder.DETAIL):
            target = self.source / rel
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text((REPO / rel).read_text(encoding="utf-8"), encoding="utf-8")
        (self.source / "README.md").write_text("base\n", encoding="utf-8")
        git(self.source, "add", "-A")
        git(self.source, "commit", "-q", "-m", "source")

    def tearDown(self):
        self.temp.cleanup()

    def build_repo(self, name="out"):
        out = self.root / name
        out.mkdir()
        project, commits = self.builder.create_repository(self.source, out)
        return out, project, commits

    def test_four_distinct_clean_variants_and_a_then_b_merge(self):
        out, project, commits = self.build_repo()
        self.assertEqual(len(set(commits.values())), 4)
        trees = {slot: git(project, "rev-parse", f"{commit}^{{tree}}") for slot, commit in commits.items()}
        self.assertEqual(len(set(trees.values())), 4)
        self.assertEqual(trees["b"], git(self.source, "rev-parse", "HEAD^{tree}"))
        for ref, commit in (("HEAD", commits["base"]), ("refs/heads/main", commits["base"]),
                            ("refs/heads/reality/candidate-a", commits["a"]), ("refs/heads/reality/candidate-b", commits["b"])):
            self.assertEqual(git(project, "rev-parse", ref), commit)
        self.assertEqual(git(project, "status", "--porcelain"), "")
        merge = git(project, "rev-list", "--first-parent", "--merges", "-n", "1", commits["combined"])
        self.assertNotEqual(merge, commits["combined"])
        self.assertEqual(git(project, "show", "-s", "--format=%P", merge).split(), [commits["a"], commits["b"]])
        base = git(project, "show", f"{commits['base']}:{self.builder.PARTS}")
        blank = git(project, "show", f"{commits['a']}:{self.builder.DETAIL}")
        labelled = git(project, "show", f"{commits['b']}:{self.builder.DETAIL}")
        combined = git(project, "show", f"{commits['combined']}:{self.builder.DETAIL}")
        self.assertIn('role="status">Loading pull request…', base)
        self.assertNotIn("pull-title-skel", base)
        self.assertNotIn("pull-summary", blank)
        self.assertIn("pull-summary", labelled)
        self.assertIn("Combined variant resolution", combined)
        for slot in self.builder.SLOTS:
            path = out / slot
            git(project, "worktree", "add", "-q", "--detach", str(path), commits[slot])
            self.assertEqual(git(path, "rev-parse", "HEAD"), commits[slot])
            self.assertEqual(git(path, "status", "--porcelain"), "", slot)

    def test_build_is_reproducible_and_refuses_stale_source(self):
        _, _, commits = self.build_repo("first")
        _, _, commits2 = self.build_repo("second")
        self.assertEqual(commits, commits2)
        detail = self.source / self.builder.DETAIL
        detail.write_text(detail.read_text(encoding="utf-8").replace("pull-summary", "pull-other"), encoding="utf-8")
        git(self.source, "add", "-A")
        git(self.source, "commit", "-q", "-m", "break transform")
        with self.assertRaises(self.builder.BuildError):
            self.build_repo("stale")


if __name__ == "__main__":
    unittest.main()
