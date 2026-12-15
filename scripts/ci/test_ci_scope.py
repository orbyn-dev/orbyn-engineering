"""Exercise manual CI selection against real branch history."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().with_name("ci_scope.py")


class ScopeTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.git("init", "-q")
        self.git("config", "user.email", "test@example.org")
        self.git("config", "user.name", "Test")
        self.commit("web/src/component.tsx")

    def git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.root, text=True).strip()

    def commit(self, path):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text("fixture")
        self.git("add", "-A")
        self.git("commit", "-qm", "fixture")

    def scope(self, mode="affected", ref="refs/heads/topic"):
        head = self.git("rev-parse", "HEAD")
        out = self.root / ".git" / "output"
        out.write_text("")
        env = dict(os.environ, GITHUB_SHA=head, GITHUB_OUTPUT=str(out), GITHUB_REF=ref,
                   MODE=mode, GITHUB_STEP_SUMMARY=str(self.root / ".git" / "summary"))
        summary = subprocess.check_output([sys.executable, SCRIPT], cwd=self.root, env=env, text=True)
        self.assertIn(head, summary)
        if mode == "diagnose-web":
            self.assertIn("diagnostic only", summary)
        return {key: json.loads(value) for key, value in
                (line.split("=", 1) for line in out.read_text().splitlines())}

    def test_union_across_commits_and_full_override(self):
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.commit("web/src/form.test.tsx")
        scoped = self.scope()
        self.assertEqual([key for key, value in scoped.items() if value is True], ["web"])
        self.commit("web/e2e/form.spec.ts")
        self.commit("engine-host/test/form.test.mjs")
        lanes = self.scope()
        self.assertEqual({k for k, v in lanes.items() if v is True}, {"web", "engine_host", "e2e"})
        for mode in ("", "full", "unknown"):
            full = self.scope(mode)
            self.assertTrue(full["full"])
            self.assertEqual(len(full["desktop_matrix"]["include"]), 2)

    def test_spec_selects_web_and_e2e_and_diagnostic_stays_bounded(self):
        self.assertTrue(self.scope("diagnose-web")["full"])
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.assertTrue(self.scope("diagnose-web")["full"])
        self.commit("web/e2e/form.spec.ts")
        self.assertEqual({k for k, v in self.scope().items() if v is True}, {"web", "e2e"})
        self.commit("Cargo.toml")
        self.assertTrue(self.scope()["full"])
        diagnostic = self.scope("diagnose-web")
        self.assertEqual({k for k, v in diagnostic.items() if v is True}, {"web", "e2e"})
        for ref in ("refs/heads/main", "refs/tags/test"):
            self.assertTrue(self.scope("diagnose-web", ref)["full"])

    def test_unknown_history_and_moves_out_of_shared_code(self):
        self.assertTrue(self.scope()["full"])
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.assertTrue(self.scope()["full"])
        self.commit("web/src/style.css")
        self.assertTrue(self.scope()["e2e"])
        self.assertTrue(self.scope(ref="refs/heads/main")["full"])
        self.assertTrue(self.scope(ref="refs/tags/test")["full"])
        (self.root / "web/src/component.tsx").unlink()
        self.commit("web/src/component.test.tsx")
        self.assertTrue(self.scope()["full"])


if __name__ == "__main__":
    unittest.main()
