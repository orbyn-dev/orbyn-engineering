"""Unit tests for qualify-native.py."""

from __future__ import annotations

import importlib.util
import io
import json
import os
import plistlib
import shutil
import stat
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

SCRIPT_DIR = Path(__file__).resolve().parent
QUALIFY_PATH = SCRIPT_DIR / "qualify-native.py"
PACKAGING_DIR = SCRIPT_DIR.parent / "packaging"


def _load_qualify_module():
    spec = importlib.util.spec_from_file_location("qualify_native", QUALIFY_PATH)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


qualify = _load_qualify_module()


class ManifestCheckTests(unittest.TestCase):
    def test_repo_manifests_pass(self) -> None:
        result = qualify.check_manifests(PACKAGING_DIR)
        self.assertTrue(result["passed"], f"Expected repo manifests to pass: {result}")
        for name, detail in result["checks"].items():
            self.assertTrue(detail["passed"], f"{name} failed: {detail['errors']}")

    def test_cli_check_manifests_json_pass(self) -> None:
        buf = io.StringIO()
        with redirect_stdout(buf):
            rc = qualify.main(["--check-manifests", "--json"])
        self.assertEqual(rc, 0)
        payload = json.loads(buf.getvalue())
        self.assertTrue(payload["passed"])
        self.assertTrue(payload["manifests"]["passed"])

    def test_broken_info_plist_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            pkg_dir = Path(tmp) / "packaging"
            shutil.copytree(PACKAGING_DIR, pkg_dir)
            info_path = pkg_dir / "macos" / "Info.plist"
            data = plistlib.loads(info_path.read_bytes())
            data["CFBundleIdentifier"] = "com.example.wrong"
            data["NSHighResolutionCapable"] = False
            info_path.write_bytes(plistlib.dumps(data))

            result = qualify.check_manifests(pkg_dir)
            self.assertFalse(result["passed"])
            errs = result["checks"]["macos_info_plist"]["errors"]
            self.assertTrue(any("CFBundleIdentifier" in e for e in errs))
            self.assertTrue(any("NSHighResolutionCapable" in e for e in errs))

    def test_relaxed_entitlements_fail(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            pkg_dir = Path(tmp) / "packaging"
            shutil.copytree(PACKAGING_DIR, pkg_dir)
            ent_path = pkg_dir / "macos" / "entitlements.plist"
            data = plistlib.loads(ent_path.read_bytes())
            data["com.apple.security.cs.disable-library-validation"] = True
            data["com.apple.security.cs.allow-unsigned-executable-memory"] = True
            ent_path.write_bytes(plistlib.dumps(data))

            result = qualify.check_manifests(pkg_dir)
            self.assertFalse(result["passed"])
            errs = result["checks"]["macos_entitlements_plist"]["errors"]
            self.assertTrue(any("disable-library-validation" in e for e in errs))
            self.assertTrue(any("allow-unsigned-executable-memory" in e for e in errs))

    def test_broken_windows_exe_manifest_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            pkg_dir = Path(tmp) / "packaging"
            shutil.copytree(PACKAGING_DIR, pkg_dir)
            manifest_path = pkg_dir / "windows" / "orbyn-native.exe.manifest"
            manifest_path.write_text(
                '<?xml version="1.0" encoding="UTF-8"?><assembly manifestVersion="1.0" />',
                encoding="utf-8",
            )

            result = qualify.check_manifests(pkg_dir)
            self.assertFalse(result["passed"])
            errs = result["checks"]["windows_exe_manifest"]["errors"]
            self.assertTrue(any("PerMonitorV2" in e for e in errs))
            self.assertTrue(any("longPathAware" in e for e in errs))
            self.assertTrue(any("asInvoker" in e for e in errs))
            self.assertTrue(any("supportedOS" in e for e in errs))

    def test_broken_windows_wxs_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            pkg_dir = Path(tmp) / "packaging"
            shutil.copytree(PACKAGING_DIR, pkg_dir)
            wxs_path = pkg_dir / "windows" / "orbyn-native.wxs"
            wxs_path.write_text(
                '<?xml version="1.0" encoding="UTF-8"?><Wix xmlns="http://example.invalid/wxs" />',
                encoding="utf-8",
            )

            result = qualify.check_manifests(pkg_dir)
            self.assertFalse(result["passed"])
            errs = result["checks"]["windows_wxs"]["errors"]
            self.assertTrue(any("WiX v4 root" in e for e in errs))
            self.assertTrue(any("MajorUpgrade" in e for e in errs))
            self.assertTrue(any("orbyn-native-app.exe" in e for e in errs))


class BudgetEvaluationTests(unittest.TestCase):
    def test_evaluate_budgets_pass(self) -> None:
        metrics = {
            "exit_code": 0,
            "timed_out": False,
            "cold_launch_ms": 120.5,
            "idle_rss_mib": 42.3,
            "binary_mib": 35.0,
        }
        res = qualify.evaluate_budgets(metrics, qualify.BudgetThresholds())
        self.assertTrue(res["passed"])
        self.assertEqual(res["failures"], [])

    def test_evaluate_budgets_fail_on_launch_rss_and_size(self) -> None:
        metrics = {
            "exit_code": 0,
            "timed_out": False,
            "cold_launch_ms": 300.0,
            "idle_rss_mib": 150.0,
            "binary_mib": 95.5,
        }
        res = qualify.evaluate_budgets(metrics, qualify.BudgetThresholds())
        self.assertFalse(res["passed"])
        self.assertEqual(len(res["failures"]), 3)
        self.assertTrue(any("cold_launch_ms" in f for f in res["failures"]))
        self.assertTrue(any("idle_rss_mib" in f for f in res["failures"]))
        self.assertTrue(any("binary_mib" in f for f in res["failures"]))

    def test_evaluate_budgets_fail_on_nonzero_exit(self) -> None:
        metrics = {
            "exit_code": 2,
            "timed_out": False,
            "cold_launch_ms": 10.0,
            "idle_rss_mib": 10.0,
            "binary_mib": 1.0,
        }
        res = qualify.evaluate_budgets(metrics, qualify.BudgetThresholds())
        self.assertFalse(res["passed"])
        self.assertTrue(any("non-zero" in f for f in res["failures"]))

    def test_ru_maxrss_to_mib_darwin_vs_linux(self) -> None:
        with mock.patch.object(qualify.sys, "platform", "darwin"):
            self.assertAlmostEqual(
                qualify._ru_maxrss_to_mib(50 * 1024 * 1024),
                50.0,
            )
        with mock.patch.object(qualify.sys, "platform", "linux"):
            self.assertAlmostEqual(
                qualify._ru_maxrss_to_mib(50 * 1024),
                50.0,
            )


class LiveSubprocessMeasurementTests(unittest.TestCase):
    def _create_standin_executable(self, directory: Path, exit_code: int = 0) -> Path:
        exe_path = directory / "mock-orbyn-native-app"
        exe_path.write_text(
            f"#!{sys.executable}\n"
            "import sys\n"
            f"sys.exit({exit_code})\n",
            encoding="utf-8",
        )
        exe_path.chmod(exe_path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        return exe_path

    def test_live_standin_pass_and_json_output(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            exe = self._create_standin_executable(Path(tmp), exit_code=0)
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = qualify.main(
                    [
                        "--binary",
                        str(exe),
                        "--probe-args=--version",
                        "--max-launch-ms",
                        "5000",
                        "--max-rss-mib",
                        "256",
                        "--max-binary-mib",
                        "10",
                        "--json",
                    ]
                )
            self.assertEqual(rc, 0, f"Expected pass, got output: {buf.getvalue()}")
            payload = json.loads(buf.getvalue())
            self.assertTrue(payload["passed"])
            metrics = payload["performance"]["metrics"]
            self.assertEqual(metrics["exit_code"], 0)
            self.assertFalse(metrics["timed_out"])
            self.assertGreaterEqual(metrics["cold_launch_ms"], 0.0)
            self.assertGreaterEqual(metrics["binary_mib"], 0.0)
            if os.name == "posix":
                self.assertIsNotNone(metrics["idle_rss_mib"])
                self.assertGreater(metrics["idle_rss_mib"], 0.0)

    def test_live_standin_nonzero_exit_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            exe = self._create_standin_executable(Path(tmp), exit_code=3)
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = qualify.main(
                    [
                        "--binary",
                        str(exe),
                        "--max-launch-ms",
                        "5000",
                        "--max-rss-mib",
                        "256",
                        "--json",
                    ]
                )
            self.assertEqual(rc, 1)
            payload = json.loads(buf.getvalue())
            self.assertFalse(payload["passed"])
            self.assertEqual(payload["performance"]["metrics"]["exit_code"], 3)

    def test_measure_binary_timeout_wait4_and_fallback(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            exe_path = Path(tmp) / "slow-orbyn-native-app"
            exe_path.write_text(
                f"#!{sys.executable}\n"
                "import time\n"
                "time.sleep(5)\n",
                encoding="utf-8",
            )
            exe_path.chmod(
                exe_path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH
            )

            metrics = qualify.measure_binary(exe_path, [], timeout_sec=0.15)
            self.assertTrue(metrics["timed_out"])
            self.assertGreaterEqual(metrics["cold_launch_ms"], 100.0)

            orig_hasattr = hasattr

            def _no_wait4(obj: object, name: str) -> bool:
                if obj is qualify.os and name == "wait4":
                    return False
                return orig_hasattr(obj, name)

            with mock.patch("builtins.hasattr", side_effect=_no_wait4):
                fallback_metrics = qualify.measure_binary(exe_path, [], timeout_sec=0.15)
            self.assertTrue(fallback_metrics["timed_out"])
            self.assertIsNone(fallback_metrics["exit_code"])
            self.assertGreaterEqual(fallback_metrics["cold_launch_ms"], 100.0)

    def test_nonexistent_binary_human_report_exits_cleanly(self) -> None:
        buf = io.StringIO()
        with redirect_stdout(buf):
            rc = qualify.main(["--binary", "/nonexistent/orbyn-native-app"])
        self.assertEqual(rc, 1)
        output = buf.getvalue()
        self.assertIn("=== Performance Budgets ===", output)
        self.assertIn("/nonexistent/orbyn-native-app", output)
        self.assertIn("Binary Size: n/a", output)
        self.assertIn("Overall: FAIL", output)


if __name__ == "__main__":
    unittest.main()
