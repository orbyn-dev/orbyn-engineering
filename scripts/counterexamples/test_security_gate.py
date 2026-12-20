#!/usr/bin/env python3
"""Tests for scripts/counterexamples/security_gate.py."""

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

GATE = Path(__file__).resolve().parent / "security_gate.py"


def load_gate():
    spec = importlib.util.spec_from_file_location("security_gate", GATE)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def git(root: Path, *args: str) -> str:
    done = subprocess.run(
        ["git", "-C", str(root), *args],
        check=True,
        capture_output=True,
        text=True,
    )
    return done.stdout.strip()


def write(root: Path, files: dict) -> None:
    for rel, content in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")


def commit(root: Path, files: dict, remove=()) -> str:
    write(root, files)
    for rel in remove:
        (root / rel).unlink()
    git(root, "add", "-A")
    git(root, "commit", "-q", "-m", "change")
    return git(root, "rev-parse", "HEAD")


class SecurityGateTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        git(self.root, "init", "-q", "-b", "main")
        git(self.root, "config", "user.email", "t@example.com")
        git(self.root, "config", "user.name", "Tester")
        write(self.root, {"src/app.ts": "export const value = 1;\n"})
        git(self.root, "add", "-A")
        git(self.root, "commit", "-q", "-m", "base")
        self.base = git(self.root, "rev-parse", "HEAD")

    def tearDown(self) -> None:
        self.temp.cleanup()

    def gate(self, *args: str):
        done = subprocess.run(
            [sys.executable, str(GATE), *args],
            cwd=self.root,
            capture_output=True,
            text=True,
            check=False,
        )
        payload = json.loads(done.stdout) if done.stdout.strip() else None
        return done.returncode, payload, done.stdout, done.stderr

    def test_clean_added_lines_pass(self) -> None:
        head = commit(self.root, {"src/app.ts": "export const value = 2;\nexport const other = value + 1;\n"})
        code, payload, _, _ = self.gate(self.base, head)
        self.assertEqual(code, 0, payload)
        self.assertTrue(payload["clean"])
        self.assertEqual(payload["findings"], [])
        self.assertEqual(payload["files"], [])
        self.assertGreaterEqual(payload["addedLines"], 2)

    def test_removed_secret_lines_are_not_findings(self) -> None:
        secret = "password = '" + "hunter" + "2secret'\n"
        base = commit(self.root, {"src/old.ts": secret})
        head = commit(self.root, {"src/old.ts": "export const clean = true;\n"})
        code, payload, _, _ = self.gate(base, head)
        self.assertEqual(code, 0, payload)
        self.assertTrue(payload["clean"])

    def test_secret_literals_fail_without_echoing_raw_diff(self) -> None:
        secret = "const password = '" + "hunter" + "2secret';\n"
        head = commit(self.root, {"src/app.ts": secret})
        code, payload, stdout, _ = self.gate(self.base, head)
        self.assertEqual(code, 1)
        self.assertFalse(payload["clean"])
        kinds = {finding["kind"] for finding in payload["findings"]}
        self.assertIn("credential-assignment", kinds)
        self.assertNotIn("hunter2secret", stdout)
        self.assertIn("src/app.ts", payload["files"])

    def test_private_key_token_is_reported(self) -> None:
        marker = "-----BEGIN RSA " + "PRIVATE KEY-----"
        head = commit(self.root, {"src/key.txt": marker + "\n"})
        code, payload, _stdout, _ = self.gate(self.base, head)
        self.assertEqual(code, 1)
        self.assertIn("private-key", {finding["kind"] for finding in payload["findings"]})

    def test_unsafe_dom_and_code_sinks_are_reported(self) -> None:
        source = (
            "el.innerHTML = text;\n"
            "const run = new Function('return 1');\n"
            "const view = <div dangerouslySetInnerHTML={{ __html: body }} />;\n"
            "document.write('x');\n"
        )
        head = commit(self.root, {"src/app.tsx": source})
        code, payload, _, _ = self.gate(self.base, head)
        self.assertEqual(code, 1)
        kinds = {finding["kind"] for finding in payload["findings"]}
        self.assertTrue({"inner-html", "dynamic-code", "dangerous-html", "document-write"} <= kinds, kinds)

    def test_new_external_url_reports_only_the_host(self) -> None:
        head = commit(self.root, {"src/net.ts": "export const url = 'https://example.com/data.json?token=abc';\n"})
        code, payload, stdout, _ = self.gate(self.base, head)
        self.assertEqual(code, 1)
        finding = next(one for one in payload["findings"] if one["kind"] == "new-external-url")
        self.assertEqual(finding["host"], "example.com")
        self.assertNotIn("/data.json", stdout)
        self.assertNotIn("token=abc", stdout)

    def test_usage_and_revision_errors_exit_two(self) -> None:
        code, payload, _, _ = self.gate()
        self.assertEqual(code, 2)
        self.assertIn("usage", payload["error"])
        code, payload, _, _ = self.gate("abc", self.base)
        self.assertEqual(code, 2)
        self.assertIn("full object ids", payload["error"])
        missing = "0" * 40
        code, payload, _, _ = self.gate(missing, self.base)
        self.assertEqual(code, 2)
        self.assertIn("git diff failed", payload["error"])

    def test_bounded_diff_refuses_an_oversized_diff(self) -> None:
        gate = load_gate()
        head = commit(self.root, {"src/big.ts": "x\n" * 200})
        gate.MAX_DIFF_BYTES = 32
        previous = os.getcwd()
        os.chdir(self.root)
        try:
            diff, error = gate.bounded_diff(self.base, head)
        finally:
            os.chdir(previous)
        self.assertIsNone(diff)
        self.assertIn("exceeds", error)
        self.assertIn("bound", error)


if __name__ == "__main__":
    unittest.main()
