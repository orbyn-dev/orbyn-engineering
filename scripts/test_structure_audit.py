#!/usr/bin/env python3
"""Tests for scripts/structure_audit.py."""

import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from structure_audit import UsageError, baseline_of, compare, load_baseline, main


def init_repo(root: Path, files: dict[str, str]) -> None:
    subprocess.run(["git", "init", "-q", "-b", "main", str(root)], check=True)
    subprocess.run(["git", "-C", str(root), "config", "user.email", "t@example.com"], check=True)
    subprocess.run(["git", "-C", str(root), "config", "user.name", "Tester"], check=True)
    for rel, content in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
    subprocess.run(["git", "-C", str(root), "add", "-A"], check=True)
    subprocess.run(["git", "-C", str(root), "commit", "-q", "-m", "init"], check=True)


def commit_files(root: Path, files: dict[str, str], delete: tuple[str, ...] = ()) -> None:
    for rel, content in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
    for rel in delete:
        (root / rel).unlink()
    subprocess.run(["git", "-C", str(root), "add", "-A"], check=True)
    subprocess.run(["git", "-C", str(root), "commit", "-q", "-m", "update"], check=True)


class StructureAuditUnitTests(unittest.TestCase):
    def test_baseline_of_and_compare_detect_regressions_and_improvements(self):
        report = {
            "cap": 600,
            "max_flat": 15,
            "exclude": ["target/*"],
            "oversized": [{"path": "src/a.rs", "lines": 700, "test": False}],
            "flat": [{"folder": "src/flat", "files": 17}],
        }
        base = baseline_of(report)
        self.assertEqual(base, {
            "cap": 600,
            "max_flat": 15,
            "exclude": ["target/*"],
            "files": {"src/a.rs": 700},
            "folders": {"src/flat": 17},
        })
        self.assertEqual(compare(base, report), ([], []))

        regressed = {
            "oversized": [
                {"path": "src/a.rs", "lines": 710, "test": False},
                {"path": "src/new.rs", "lines": 605, "test": False},
            ],
            "flat": [
                {"folder": "src/flat", "files": 18},
                {"folder": "src/other", "files": 16},
            ],
        }
        bad, good = compare(base, regressed)
        self.assertEqual(good, [])
        self.assertEqual(len(bad), 4)
        self.assertTrue(any("new file over the cap: src/new.rs" in m for m in bad))
        self.assertTrue(any("file grew: src/a.rs 700 -> 710" in m for m in bad))
        self.assertTrue(any("new flat folder: src/other" in m for m in bad))
        self.assertTrue(any("folder gained files: src/flat 17 -> 18" in m for m in bad))

        improved = {"oversized": [{"path": "src/a.rs", "lines": 650, "test": False}], "flat": []}
        bad, good = compare(base, improved)
        self.assertEqual(bad, [])
        self.assertEqual(len(good), 2)
        self.assertTrue(any("file shrank or fixed: src/a.rs 700 -> 650" in m for m in good))
        self.assertTrue(any("folder shrank or fixed: src/flat 17 -> under limit" in m for m in good))

    def test_load_baseline_validation(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "baseline.json"
            path.write_text(json.dumps({"cap": 600, "max_flat": 15, "exclude": [], "files": {"a.rs": 610}, "folders": {}}), encoding="utf-8")
            self.assertEqual(load_baseline(path)["files"], {"a.rs": 610})

            for invalid in (
                {"files": "not-a-dict", "folders": {}},
                {"files": {"a.rs": True}, "folders": {}},
                {"files": {}, "folders": {}, "cap": 0},
                {"files": {}, "folders": {}, "exclude": [123]},
            ):
                path.write_text(json.dumps(invalid), encoding="utf-8")
                with self.assertRaises(UsageError):
                    load_baseline(path)

    def test_cli_write_baseline_check_regressions_and_stale(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            baseline = Path(tmp) / "structure-baseline.json"
            files = {
                "src/big.rs": "x\n" * 605,
                **{f"src/flat/f{i}.rs": "fn f() {}\n" for i in range(16)},
            }
            init_repo(root, files)

            self.assertEqual(main(["--root", str(root), "--write-baseline", str(baseline)]), 0)
            self.assertEqual(main(["--root", str(root), "--check", str(baseline)]), 0)

            # New >600L file fails --check and refuses --write-baseline without --accept-regressions.
            commit_files(root, {"src/new_big.rs": "x\n" * 601})
            self.assertEqual(main(["--root", str(root), "--check", str(baseline)]), 1)
            self.assertEqual(main(["--root", str(root), "--write-baseline", str(baseline)]), 1)

            # Grown baselined file fails --check.
            commit_files(root, {"src/big.rs": "x\n" * 610}, delete=("src/new_big.rs",))
            self.assertEqual(main(["--root", str(root), "--check", str(baseline)]), 1)

            # Gained flat-folder file and new flat folder fail --check.
            commit_files(root, {
                "src/big.rs": "x\n" * 605,
                "src/flat/f16.rs": "fn f() {}\n",
                **{f"src/newflat/g{i}.rs": "fn g() {}\n" for i in range(16)},
            })
            self.assertEqual(main(["--root", str(root), "--check", str(baseline)]), 1)

            # Shrink / fix fails --check as stale until --write-baseline refreshes it.
            commit_files(
                root,
                {"src/big.rs": "x\n" * 500},
                delete=("src/flat/f16.rs", "src/flat/f15.rs", *(f"src/newflat/g{i}.rs" for i in range(16))),
            )
            self.assertEqual(main(["--root", str(root), "--check", str(baseline)]), 1)
            self.assertEqual(main(["--root", str(root), "--write-baseline", str(baseline)]), 0)
            self.assertEqual(main(["--root", str(root), "--check", str(baseline)]), 0)

    def test_write_baseline_preserves_omitted_flags_and_honors_explicit_overrides(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            baseline = Path(tmp) / "structure-baseline.json"
            init_repo(root, {
                "src/a.rs": "x\n" * 520,
                "gen/b.rs": "x\n" * 700,
                "vendor/c.rs": "x\n" * 700,
            })

            self.assertEqual(
                main(["--root", str(root), "--cap", "600", "--max-flat", "15", "--exclude", "gen/*", "--write-baseline", str(baseline)]),
                0,
            )
            data = json.loads(baseline.read_text(encoding="utf-8"))
            self.assertEqual((data["cap"], data["max_flat"], data["exclude"]), (600, 15, ["gen/*"]))

            # Flag-less refresh preserves recorded baseline settings.
            self.assertEqual(main(["--root", str(root), "--write-baseline", str(baseline)]), 0)
            data = json.loads(baseline.read_text(encoding="utf-8"))
            self.assertEqual((data["cap"], data["max_flat"], data["exclude"]), (600, 15, ["gen/*"]))

            # Explicit flags override the existing baseline settings.
            self.assertEqual(
                main([
                    "--root", str(root),
                    "--cap", "500",
                    "--max-flat", "10",
                    "--exclude", "vendor/*",
                    "--write-baseline", str(baseline),
                    "--accept-regressions",
                ]),
                0,
            )
            data = json.loads(baseline.read_text(encoding="utf-8"))
            self.assertEqual((data["cap"], data["max_flat"], data["exclude"]), (500, 10, ["vendor/*"]))
            self.assertIn("src/a.rs", data["files"])
            self.assertIn("gen/b.rs", data["files"])
            self.assertNotIn("vendor/c.rs", data["files"])

            # Overriding only --cap preserves the previously recorded --max-flat and --exclude.
            self.assertEqual(
                main(["--root", str(root), "--cap", "450", "--write-baseline", str(baseline), "--accept-regressions"]),
                0,
            )
            data = json.loads(baseline.read_text(encoding="utf-8"))
            self.assertEqual((data["cap"], data["max_flat"], data["exclude"]), (450, 10, ["vendor/*"]))


if __name__ == "__main__":
    unittest.main()
