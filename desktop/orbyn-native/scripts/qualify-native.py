#!/usr/bin/env python3
"""Packaging manifest validator and performance qualification harness for Orbyn Native.

Standard library only.

Usage:
    python3 desktop/orbyn-native/scripts/qualify-native.py --check-manifests
    python3 desktop/orbyn-native/scripts/qualify-native.py --binary path/to/orbyn-native-app --json
"""

from __future__ import annotations

import argparse
import dataclasses
import json
import os
import plistlib
import shlex
import subprocess
import sys
import tempfile
import threading
import time
import xml.etree.ElementTree as ET
from pathlib import Path
from typing import Any

DEFAULT_PACKAGING_DIR = Path(__file__).resolve().parent.parent / "packaging"

EXPECTED_BUNDLE_ID = "com.kinqsradio.orbyn.engineering"
EXPECTED_EXECUTABLE = "orbyn-native-app"
EXPECTED_PRODUCT_NAME = "Orbyn Engineering"
WIN10_11_SUPPORTED_OS_GUID = "{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"
WIX_V4_NS = "http://wixtoolset.org/schemas/v4/wxs"

FORBIDDEN_TRUE_ENTITLEMENTS = (
    "com.apple.security.cs.disable-library-validation",
    "com.apple.security.cs.allow-unsigned-executable-memory",
    "com.apple.security.cs.allow-jit",
)

REQUIRED_TRUE_ENTITLEMENTS = (
    "com.apple.security.network.client",
    "com.apple.security.network.server",
    "com.apple.security.files.user-selected.read-write",
)


@dataclasses.dataclass(frozen=True)
class BudgetThresholds:
    max_launch_ms: float = 250.0
    max_rss_mib: float = 100.0
    max_binary_mib: float = 80.0


def _local_name(tag: str) -> str:
    if "}" in tag:
        return tag.split("}", 1)[1]
    return tag


def check_macos_info_plist(path: Path) -> list[str]:
    errors: list[str] = []
    if not path.is_file():
        return [f"missing macOS Info.plist: {path}"]
    try:
        data = plistlib.loads(path.read_bytes())
    except Exception as exc:  # noqa: BLE001
        return [f"invalid plist XML in {path}: {exc}"]
    if not isinstance(data, dict):
        return [f"Info.plist root must be a dictionary: {path}"]

    if data.get("CFBundleIdentifier") != EXPECTED_BUNDLE_ID:
        errors.append(
            f"CFBundleIdentifier expected {EXPECTED_BUNDLE_ID!r}, got {data.get('CFBundleIdentifier')!r}"
        )
    if data.get("CFBundleExecutable") != EXPECTED_EXECUTABLE:
        errors.append(
            f"CFBundleExecutable expected {EXPECTED_EXECUTABLE!r}, got {data.get('CFBundleExecutable')!r}"
        )
    if data.get("CFBundleName") != EXPECTED_PRODUCT_NAME:
        errors.append(
            f"CFBundleName expected {EXPECTED_PRODUCT_NAME!r}, got {data.get('CFBundleName')!r}"
        )
    if data.get("CFBundleDisplayName") != EXPECTED_PRODUCT_NAME:
        errors.append(
            f"CFBundleDisplayName expected {EXPECTED_PRODUCT_NAME!r}, got {data.get('CFBundleDisplayName')!r}"
        )
    if data.get("CFBundlePackageType") != "APPL":
        errors.append(f"CFBundlePackageType expected 'APPL', got {data.get('CFBundlePackageType')!r}")
    if data.get("NSHighResolutionCapable") is not True:
        errors.append("NSHighResolutionCapable must be boolean true")
    min_sys = data.get("LSMinimumSystemVersion")
    if not isinstance(min_sys, str) or not min_sys.strip():
        errors.append("LSMinimumSystemVersion must be a non-empty string")
    return errors


def check_macos_entitlements_plist(path: Path) -> list[str]:
    errors: list[str] = []
    if not path.is_file():
        return [f"missing macOS entitlements.plist: {path}"]
    try:
        data = plistlib.loads(path.read_bytes())
    except Exception as exc:  # noqa: BLE001
        return [f"invalid plist XML in {path}: {exc}"]
    if not isinstance(data, dict):
        return [f"entitlements.plist root must be a dictionary: {path}"]

    for key, value in data.items():
        if not isinstance(value, bool):
            errors.append(f"entitlement {key!r} must be a boolean, got {type(value).__name__}")

    for key in REQUIRED_TRUE_ENTITLEMENTS:
        if data.get(key) is not True:
            errors.append(f"required entitlement {key!r} must be true")

    for key in FORBIDDEN_TRUE_ENTITLEMENTS:
        if data.get(key) is True:
            errors.append(f"relaxed hardened-runtime entitlement {key!r} must not be true")

    return errors


def check_windows_exe_manifest(path: Path) -> list[str]:
    errors: list[str] = []
    if not path.is_file():
        return [f"missing Windows exe manifest: {path}"]
    try:
        root = ET.fromstring(path.read_bytes())
    except ET.ParseError as exc:
        return [f"invalid XML in {path}: {exc}"]

    if _local_name(root.tag) != "assembly":
        errors.append(f"expected root <assembly>, got <{_local_name(root.tag)}>")

    dpi_awareness = [
        (el.text or "").strip()
        for el in root.iter()
        if _local_name(el.tag) == "dpiAwareness"
    ]
    if "PerMonitorV2" not in dpi_awareness:
        errors.append("missing <dpiAwareness>PerMonitorV2</dpiAwareness>")

    long_path = [
        (el.text or "").strip().lower()
        for el in root.iter()
        if _local_name(el.tag) == "longPathAware"
    ]
    if "true" not in long_path:
        errors.append("missing <longPathAware>true</longPathAware>")

    exec_levels = [
        (el.attrib.get("level"), el.attrib.get("uiAccess"))
        for el in root.iter()
        if _local_name(el.tag) == "requestedExecutionLevel"
    ]
    if ("asInvoker", "false") not in exec_levels:
        errors.append('missing <requestedExecutionLevel level="asInvoker" uiAccess="false" />')

    supported_os_ids = {
        el.attrib.get("Id", "").lower()
        for el in root.iter()
        if _local_name(el.tag) == "supportedOS"
    }
    if WIN10_11_SUPPORTED_OS_GUID.lower() not in supported_os_ids:
        errors.append(f"missing Windows 10/11 supportedOS GUID {WIN10_11_SUPPORTED_OS_GUID}")

    return errors


def check_windows_wxs(path: Path) -> list[str]:
    errors: list[str] = []
    if not path.is_file():
        return [f"missing WiX installer definition: {path}"]
    try:
        root = ET.fromstring(path.read_bytes())
    except ET.ParseError as exc:
        return [f"invalid XML in {path}: {exc}"]

    expected_root_tag = f"{{{WIX_V4_NS}}}Wix"
    if root.tag != expected_root_tag:
        errors.append(f"expected WiX v4 root {expected_root_tag!r}, got {root.tag!r}")

    packages = [el for el in root.iter() if el.tag == f"{{{WIX_V4_NS}}}Package"]
    if not packages:
        errors.append("missing WiX v4 <Package> element")
    else:
        pkg = packages[0]
        if pkg.attrib.get("Name") != EXPECTED_PRODUCT_NAME:
            errors.append(
                f"<Package Name> expected {EXPECTED_PRODUCT_NAME!r}, got {pkg.attrib.get('Name')!r}"
            )
        if not pkg.attrib.get("UpgradeCode"):
            errors.append("<Package> missing UpgradeCode attribute")

    major_upgrades = [el for el in root.iter() if el.tag == f"{{{WIX_V4_NS}}}MajorUpgrade"]
    if not major_upgrades:
        errors.append("missing <MajorUpgrade> element")

    file_sources = [
        el.attrib.get("Source", "")
        for el in root.iter()
        if el.tag == f"{{{WIX_V4_NS}}}File"
    ]
    if not any("orbyn-native-app.exe" in src for src in file_sources):
        errors.append("no <File> element references orbyn-native-app.exe")

    return errors


def check_manifests(packaging_dir: Path) -> dict[str, Any]:
    checks = {
        "macos_info_plist": check_macos_info_plist(packaging_dir / "macos" / "Info.plist"),
        "macos_entitlements_plist": check_macos_entitlements_plist(
            packaging_dir / "macos" / "entitlements.plist"
        ),
        "windows_exe_manifest": check_windows_exe_manifest(
            packaging_dir / "windows" / "orbyn-native.exe.manifest"
        ),
        "windows_wxs": check_windows_wxs(packaging_dir / "windows" / "orbyn-native.wxs"),
    }
    passed = all(not errs for errs in checks.values())
    return {
        "passed": passed,
        "packaging_dir": str(packaging_dir),
        "checks": {
            name: {"passed": len(errs) == 0, "errors": errs}
            for name, errs in checks.items()
        },
    }


def _ru_maxrss_to_mib(ru_maxrss: int) -> float:
    if sys.platform == "darwin":
        return ru_maxrss / (1024.0 * 1024.0)
    return ru_maxrss / 1024.0


def measure_binary(
    binary_path: Path,
    probe_args: list[str],
    timeout_sec: float = 10.0,
) -> dict[str, Any]:
    if not binary_path.is_file():
        raise FileNotFoundError(f"binary not found: {binary_path}")

    binary_mib = binary_path.stat().st_size / (1024.0 * 1024.0)
    cmd = [str(binary_path), *probe_args]

    timed_out = threading.Event()
    stderr_snippet = ""
    rss_mib: float | None = None
    exit_code: int | None = None

    with tempfile.TemporaryFile() as stderr_file:
        start = time.perf_counter()
        proc = subprocess.Popen(
            cmd,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=stderr_file,
        )

        def _on_timeout() -> None:
            timed_out.set()
            try:
                proc.kill()
            except OSError:
                pass

        timer: threading.Timer | None = None
        try:
            if hasattr(os, "wait4"):
                timer = threading.Timer(timeout_sec, _on_timeout)
                timer.daemon = True
                timer.start()
                _, status, rusage = os.wait4(proc.pid, 0)
                elapsed_ms = (time.perf_counter() - start) * 1000.0
                exit_code = os.waitstatus_to_exitcode(status)
                proc.returncode = exit_code
                rss_mib = _ru_maxrss_to_mib(rusage.ru_maxrss)
            else:
                try:
                    exit_code = proc.wait(timeout=timeout_sec)
                except subprocess.TimeoutExpired:
                    timed_out.set()
                elapsed_ms = (time.perf_counter() - start) * 1000.0
        finally:
            if timer is not None:
                timer.cancel()
            if proc.returncode is None:
                try:
                    proc.kill()
                except OSError:
                    pass
                try:
                    proc.wait(timeout=2.0)
                except subprocess.TimeoutExpired:
                    pass

        stderr_file.seek(0)
        stderr_snippet = stderr_file.read(2048).decode("utf-8", errors="replace").strip()

    return {
        "binary": str(binary_path),
        "probe_args": probe_args,
        "exit_code": exit_code,
        "timed_out": timed_out.is_set(),
        "cold_launch_ms": round(elapsed_ms, 2),
        "idle_rss_mib": round(rss_mib, 2) if rss_mib is not None else None,
        "binary_mib": round(binary_mib, 2),
        "stderr": stderr_snippet,
    }


def evaluate_budgets(
    metrics: dict[str, Any],
    budgets: BudgetThresholds,
) -> dict[str, Any]:
    failures: list[str] = []

    if metrics.get("timed_out"):
        failures.append("probe process timed out before exiting")

    exit_code = metrics.get("exit_code")
    if exit_code != 0:
        failures.append(f"probe exited with non-zero status: {exit_code}")

    launch_ms = metrics.get("cold_launch_ms")
    if launch_ms is None or launch_ms >= budgets.max_launch_ms:
        failures.append(
            f"cold_launch_ms={launch_ms} exceeds budget (< {budgets.max_launch_ms} ms)"
        )

    rss_mib = metrics.get("idle_rss_mib")
    if rss_mib is not None and rss_mib >= budgets.max_rss_mib:
        failures.append(
            f"idle_rss_mib={rss_mib} exceeds budget (< {budgets.max_rss_mib} MiB)"
        )

    binary_mib = metrics.get("binary_mib")
    if binary_mib is None or binary_mib > budgets.max_binary_mib:
        failures.append(
            f"binary_mib={binary_mib} exceeds budget (<= {budgets.max_binary_mib} MiB)"
        )

    return {
        "passed": len(failures) == 0,
        "budgets": dataclasses.asdict(budgets),
        "metrics": metrics,
        "failures": failures,
    }


def _print_human_report(report: dict[str, Any]) -> None:
    if "manifests" in report:
        print("=== Manifest Integrity ===")
        for name, detail in report["manifests"]["checks"].items():
            status = "PASS" if detail["passed"] else "FAIL"
            print(f"  [{status}] {name}")
            for err in detail["errors"]:
                print(f"         - {err}")

    if "performance" in report:
        perf = report["performance"]
        metrics = perf.get("metrics", {})
        budgets = perf.get("budgets", {})
        binary_display = metrics.get("binary", "n/a")
        size_val = metrics.get("binary_mib")
        size_display = f"{size_val} MiB" if size_val is not None else "n/a"
        launch_val = metrics.get("cold_launch_ms")
        launch_display = f"{launch_val} ms" if launch_val is not None else "n/a"
        rss_val = metrics.get("idle_rss_mib")
        rss_display = f"{rss_val} MiB" if rss_val is not None else "n/a"
        exit_val = metrics.get("exit_code")
        exit_display = str(exit_val) if exit_val is not None else "n/a"

        print("=== Performance Budgets ===")
        print(f"  Binary:      {binary_display}")
        print(
            f"  Binary Size: {size_display} "
            f"(budget <= {budgets.get('max_binary_mib', 'n/a')} MiB)"
        )
        print(
            f"  Cold Launch: {launch_display} "
            f"(budget < {budgets.get('max_launch_ms', 'n/a')} ms)"
        )
        print(f"  Peak RSS:    {rss_display} (budget < {budgets.get('max_rss_mib', 'n/a')} MiB)")
        print(f"  Exit Code:   {exit_display}")
        for fail in perf.get("failures", []):
            print(f"  [FAIL] {fail}")

    overall = "PASS" if report["passed"] else "FAIL"
    print(f"Overall: {overall}")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Validate Orbyn Native packaging manifests and performance budgets."
    )
    parser.add_argument(
        "--check-manifests",
        action="store_true",
        help="Validate macOS plist/entitlements and Windows manifest/WiX files.",
    )
    parser.add_argument(
        "--packaging-dir",
        type=Path,
        default=DEFAULT_PACKAGING_DIR,
        help="Path to desktop/orbyn-native/packaging directory.",
    )
    parser.add_argument(
        "--binary",
        type=Path,
        help="Path to built orbyn-native-app binary to measure.",
    )
    parser.add_argument(
        "--probe-args",
        default="--version",
        help="Shell-quoted arguments passed to the binary during launch measurement (default: --version).",
    )
    parser.add_argument(
        "--timeout-sec",
        type=float,
        default=10.0,
        help="Maximum seconds to wait for binary probe (default: 10.0).",
    )
    parser.add_argument(
        "--max-launch-ms",
        type=float,
        default=250.0,
        help="Cold launch budget in milliseconds (strictly less than, default: 250).",
    )
    parser.add_argument(
        "--max-rss-mib",
        type=float,
        default=100.0,
        help="Peak/idle RSS budget in MiB (strictly less than, default: 100).",
    )
    parser.add_argument(
        "--max-binary-mib",
        type=float,
        default=80.0,
        help="Binary file size budget in MiB (less than or equal, default: 80).",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit machine-readable JSON output.",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)

    if not args.check_manifests and args.binary is None:
        parser.error("specify at least one of --check-manifests or --binary")

    report: dict[str, Any] = {"passed": True}

    if args.check_manifests:
        manifest_result = check_manifests(args.packaging_dir)
        report["manifests"] = manifest_result
        if not manifest_result["passed"]:
            report["passed"] = False

    if args.binary is not None:
        budgets = BudgetThresholds(
            max_launch_ms=args.max_launch_ms,
            max_rss_mib=args.max_rss_mib,
            max_binary_mib=args.max_binary_mib,
        )
        try:
            metrics = measure_binary(
                binary_path=args.binary,
                probe_args=shlex.split(args.probe_args),
                timeout_sec=args.timeout_sec,
            )
            perf_result = evaluate_budgets(metrics, budgets)
        except OSError as exc:
            perf_result = {
                "passed": False,
                "budgets": dataclasses.asdict(budgets),
                "metrics": {
                    "binary": str(args.binary),
                    "probe_args": shlex.split(args.probe_args),
                    "exit_code": None,
                    "timed_out": False,
                    "cold_launch_ms": None,
                    "idle_rss_mib": None,
                    "binary_mib": None,
                    "stderr": "",
                },
                "failures": [str(exc)],
            }
        report["performance"] = perf_result
        if not perf_result["passed"]:
            report["passed"] = False

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_human_report(report)

    return 0 if report["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
