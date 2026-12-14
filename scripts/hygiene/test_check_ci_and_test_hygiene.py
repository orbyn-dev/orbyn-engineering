#!/usr/bin/env python3
"""Unit tests for scripts/hygiene/check_ci_and_test_hygiene.py."""

from __future__ import annotations

import contextlib
import io
import json
import subprocess
import tempfile
import unittest
from pathlib import Path

import check_ci_and_test_hygiene as hygiene


def _write(root: Path, rel: str, content: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    return path


GOOD_WORKFLOW = """\
name: Sample
on: push
permissions:
  contents: read
concurrency:
  group: sample-${{ github.sha }}
  cancel-in-progress: true
jobs:
  build:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
      - uses: ./local-action
      - uses: docker://alpine:3.20
"""


class WorkflowSecurityTests(unittest.TestCase):
    def test_valid_workflow_passes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(root, ".github/workflows/ci.yml", GOOD_WORKFLOW)
            self.assertEqual(hygiene.check_workflows(root), [])

    def test_missing_permissions_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            text = GOOD_WORKFLOW.replace("permissions:\n  contents: read\n", "")
            _write(root, ".github/workflows/ci.yml", text)
            violations = hygiene.check_workflows(root)
            self.assertTrue(any("permissions:" in v for v in violations), violations)

    def test_unpinned_uses_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            text = GOOD_WORKFLOW.replace(
                "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
                "actions/checkout@v4",
            )
            _write(root, ".github/workflows/ci.yml", text)
            violations = hygiene.check_workflows(root)
            self.assertTrue(any("unpinned `uses: actions/checkout@v4`" in v for v in violations), violations)

    def test_missing_concurrency_fails_except_release(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            no_conc = GOOD_WORKFLOW.replace(
                "concurrency:\n  group: sample-${{ github.sha }}\n  cancel-in-progress: true\n",
                "",
            )
            _write(root, ".github/workflows/other.yml", no_conc)
            _write(root, ".github/workflows/release.yml", no_conc)
            violations = hygiene.check_workflows(root)
            self.assertTrue(any("other.yml" in v and "concurrency:" in v for v in violations), violations)
            self.assertFalse(any("release.yml" in v for v in violations), violations)

    def test_uses_inside_run_block_scalar_ignored(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            workflow = GOOD_WORKFLOW + """\
      - name: Heredoc with uses
        run: |
          cat <<'EOF'
          uses: fake/action@v1
          EOF

          echo "still in block"
          uses: another/fake@main
      - run: >-
          echo "folded block"
          uses: folded/fake@v2
      - uses: actions/setup-node@949feb2413d6458794dcd2491c4babbbce0c15c1 # v7.1.0
"""
            _write(root, ".github/workflows/ci.yml", workflow)
            self.assertEqual(hygiene.check_workflows(root), [])

            # Unpinned uses immediately after a run block is still caught
            bad_workflow = workflow + "      - uses: actions/upload-artifact@v4\n"
            _write(root, ".github/workflows/ci.yml", bad_workflow)
            violations = hygiene.check_workflows(root)
            self.assertEqual(len(violations), 1, violations)
            self.assertIn("actions/upload-artifact@v4", violations[0])


class AgentsMdBudgetTests(unittest.TestCase):
    def test_within_budget_passes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(root, "AGENTS.md", "line\n" * 10)
            self.assertEqual(hygiene.check_agents_md(root), [])

    def test_over_line_cap_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(root, "AGENTS.md", "x\n" * 151)
            violations = hygiene.check_agents_md(root)
            self.assertTrue(any("lines exceeds budget" in v for v in violations), violations)

    def test_over_byte_cap_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(root, "AGENTS.md", ("a" * 100 + "\n") * 82)
            violations = hygiene.check_agents_md(root)
            self.assertTrue(any("bytes exceeds budget" in v for v in violations), violations)


class HardBanTests(unittest.TestCase):
    def test_pkill_f_caught_and_self_excluded(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(root, "scripts/bad.sh", "pkill -f orbynd\n")
            _write(root, "web/scripts/also-bad.sh", "pkill -9f node\n")
            _write(root, "scripts/split-flag.sh", "pkill -9 -f foo\n")
            _write(root, "scripts/long-flag.sh", "pkill --full foo\n")
            _write(root, "scripts/hygiene/check_ci_and_test_hygiene.py", "# pkill -f allowed in checker itself\n")
            _write(root, "scripts/hygiene/test_check_ci_and_test_hygiene.py", "# pkill -f allowed in test\n")
            violations = hygiene.check_hard_bans(root)
            self.assertTrue(any("scripts/bad.sh:1" in v for v in violations), violations)
            self.assertTrue(any("web/scripts/also-bad.sh:1" in v for v in violations), violations)
            self.assertTrue(any("scripts/split-flag.sh:1" in v for v in violations), violations)
            self.assertTrue(any("scripts/long-flag.sh:1" in v for v in violations), violations)
            self.assertFalse(any("check_ci_and_test_hygiene.py" in v for v in violations), violations)

    def test_js_only_caught(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(root, "web/src/a.test.ts", 'it.only("focus", () => {});\n')
            _write(root, "engine-host/test/b.test.mjs", 'describe.only("suite", () => {});\n')
            violations = hygiene.check_hard_bans(root)
            self.assertEqual(len(violations), 2, violations)

    def test_js_skip_requires_issue_reference(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(
                root,
                "web/src/skip.test.ts",
                "\n".join([
                    'test.skip("untracked", () => {});',
                    "// quarantined in #123",
                    'it.skip("tracked on prev line", () => {});',
                    'describe.skip("tracked on same line #456", () => {});',
                    "// quarantined in #789",
                    "// second comment line",
                    'test.skip("tracked 2 lines above", () => {});',
                    'test.skip(process.platform === "win32", "POSIX only");',
                ]) + "\n",
            )
            violations = hygiene.check_hard_bans(root)
            self.assertEqual(len(violations), 1, violations)
            self.assertIn("web/src/skip.test.ts:1:", violations[0])


class RatchetTests(unittest.TestCase):
    def test_rust_ignore_ratchet(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(
                root,
                "crates/demo/src/lib.rs",
                "\n".join([
                    "#[ignore]",
                    "fn old_one() {}",
                    "// tracked in #999",
                    "#[ignore]",
                    "fn quarantined() {}",
                    '#[ignore = "tracked in #1000"]',
                    "fn quarantined_inline() {}",
                ]) + "\n",
            )
            current = hygiene.scan_ratchets(root)
            self.assertEqual(current["unquarantined_rust_ignore"], {"crates/demo/src/lib.rs": 1})

            # At baseline -> passes
            baseline = {"unquarantined_rust_ignore": {"crates/demo/src/lib.rs": 1}, "test_sleeps": {}}
            failures, _ = hygiene.compare_ratchets(current, baseline)
            self.assertEqual(failures, [])

            # Above baseline -> fails
            tighter = {"unquarantined_rust_ignore": {"crates/demo/src/lib.rs": 0}, "test_sleeps": {}}
            failures, _ = hygiene.compare_ratchets(current, tighter)
            self.assertEqual(len(failures), 1, failures)

            # New file not in baseline -> fails
            empty = {"unquarantined_rust_ignore": {}, "test_sleeps": {}}
            failures, _ = hygiene.compare_ratchets(current, empty)
            self.assertEqual(len(failures), 1, failures)

    def test_sleeps_ratchet_shrink_and_grow(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write(root, "web/e2e/flow.spec.ts", "await page.waitForTimeout(100);\n")
            _write(root, "web/src/app.test.tsx", "await new Promise((r) => setTimeout(r, 10));\n")
            _write(root, "engine-host/test/run.test.mjs", "await new Promise((r) => setTimeout(r, 10));\n")
            _write(
                root,
                "crates/demo/tests/integration.rs",
                "tokio::time::sleep(d).await;\nstd::thread::sleep(d);\n",
            )

            current = hygiene.scan_ratchets(root)
            self.assertEqual(
                current["test_sleeps"],
                {
                    "crates/demo/tests/integration.rs": 2,
                    "engine-host/test/run.test.mjs": 1,
                    "web/e2e/flow.spec.ts": 1,
                    "web/src/app.test.tsx": 1,
                },
            )

            # At or below baseline passes (with notice for shrunk entry)
            generous = {
                "unquarantined_rust_ignore": {},
                "test_sleeps": {
                    "crates/demo/tests/integration.rs": 3,
                    "engine-host/test/run.test.mjs": 1,
                    "web/e2e/flow.spec.ts": 1,
                    "web/src/app.test.tsx": 1,
                    "web/e2e/removed.spec.ts": 2,
                },
            }
            failures, notices = hygiene.compare_ratchets(current, generous)
            self.assertEqual(failures, [])
            self.assertEqual(len(notices), 2, notices)

            # Growing or adding a new file fails
            strict = {
                "unquarantined_rust_ignore": {},
                "test_sleeps": {
                    "crates/demo/tests/integration.rs": 1,
                    "engine-host/test/run.test.mjs": 1,
                    "web/e2e/flow.spec.ts": 1,
                },
            }
            failures, _ = hygiene.compare_ratchets(current, strict)
            self.assertEqual(len(failures), 2, failures)


class PrSizeAdvisoryTests(unittest.TestCase):
    def _git(self, cwd: Path, *args: str) -> str:
        proc = subprocess.run(
            ["git", *args],
            cwd=cwd,
            capture_output=True,
            text=True,
            check=True,
        )
        return proc.stdout.strip()

    def test_pr_size_excludes_non_prod_and_warns_above_threshold_with_exit_0(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._git(root, "init", "-q")
            self._git(root, "config", "user.email", "test@example.com")
            self._git(root, "config", "user.name", "Test User")

            _write(root, "src/app.rs", "fn main() {}\n")
            self._git(root, "add", ".")
            self._git(root, "commit", "-q", "-m", "base")
            base_sha = self._git(root, "rev-parse", "HEAD")

            # Add large excluded files (> 600 lines each) + small prod change (10 lines)
            _write(root, "web/src/app.test.ts", "const x = 1;\n" * 600)
            _write(root, "web/e2e/demo.spec.ts", "const y = 2;\n" * 600)
            _write(root, "engine-host/test/foo.mjs", "const z = 3;\n" * 600)
            _write(root, "crates/orbynd/tests/routes.json", "{}\n" * 600)
            _write(root, "crates/orbynd/src/tests.rs", "fn t() {}\n" * 600)
            _write(root, "crates/orbynd/src/foo_tests.rs", "fn t() {}\n" * 600)
            _write(root, "crates/orbynd/src/bar_test.rs", "fn t() {}\n" * 600)
            _write(root, "Cargo.lock", "lock\n" * 600)
            _write(root, "docs/guide.md", "# doc\n" * 600)
            _write(root, "scripts/hygiene/test-hygiene-baseline.json", "{}\n" * 600)
            _write(root, "scripts/test_demo.py", "pass\n" * 600)
            _write(root, "src/app.rs", "fn main() {}\n" + "// line\n" * 10)
            self._git(root, "add", ".")
            self._git(root, "commit", "-q", "-m", "small-prod-large-tests")
            small_sha = self._git(root, "rev-parse", "HEAD")

            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = hygiene.main(["--root", str(root), "--pr-size", base_sha, small_sha])
            self.assertEqual(rc, 0)
            out = buf.getvalue()
            self.assertNotIn("::warning::", out)
            self.assertIn("10 non-generated production lines", out)

            # Now exceed 500 prod lines -> emits ::warning:: and still exits 0
            _write(root, "src/big.rs", "let v = 1;\n" * 510)
            self._git(root, "add", ".")
            self._git(root, "commit", "-q", "-m", "large-prod")
            large_sha = self._git(root, "rev-parse", "HEAD")

            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = hygiene.main(["--root", str(root), "--pr-size", base_sha, large_sha])
            self.assertEqual(rc, 0)
            out = buf.getvalue()
            self.assertIn("::warning::", out)
            self.assertIn("520 non-generated production lines", out)
            self.assertIn("src/big.rs (510)", out)

    def test_pr_size_missing_sha_emits_warning_and_exits_0(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._git(root, "init", "-q")
            self._git(root, "config", "user.email", "test@example.com")
            self._git(root, "config", "user.name", "Test User")
            _write(root, "src/app.rs", "fn main() {}\n")
            self._git(root, "add", ".")
            self._git(root, "commit", "-q", "-m", "base")

            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = hygiene.main(["--root", str(root), "--pr-size", "deadbeef" * 5, "HEAD"])
            self.assertEqual(rc, 0)
            out = buf.getvalue()
            self.assertIn("::warning::", out)
            self.assertIn("git diff failed", out)

    def test_normalize_numstat_path_strips_leading_slash(self):
        self.assertEqual(hygiene._normalize_numstat_path("{old => }/file.rs"), "file.rs")
        self.assertEqual(hygiene._normalize_numstat_path("a/{old => new}/b.rs"), "a/new/b.rs")
        self.assertEqual(hygiene._normalize_numstat_path("old.rs => new.rs"), "new.rs")


if __name__ == "__main__":
    unittest.main()
