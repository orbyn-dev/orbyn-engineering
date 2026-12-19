"""Exercise CI lane selection across workflow_dispatch, push, and pull_request."""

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

    def commit(self, path, executable=False):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text("fixture")
        if executable:
            file.chmod(0o755)
        self.git("add", "-A")
        self.git("commit", "-qm", "fixture")

    def scope(self, mode="affected", ref="refs/heads/topic", event_name="workflow_dispatch",
              pr_base_sha="", full_ci_label=False):
        head = self.git("rev-parse", "HEAD")
        out = self.root / ".git" / "output"
        out.write_text("")
        env = dict(
            os.environ, GITHUB_SHA=head, GITHUB_OUTPUT=str(out), GITHUB_REF=ref,
            GITHUB_EVENT_NAME=event_name, MODE=mode, PR_BASE_SHA=pr_base_sha,
            FULL_CI_LABEL="true" if full_ci_label else "false",
            GITHUB_STEP_SUMMARY=str(self.root / ".git" / "summary"),
        )
        summary = subprocess.check_output([sys.executable, SCRIPT], cwd=self.root, env=env, text=True)
        self.assertIn(head, summary)
        if event_name == "workflow_dispatch" and mode == "diagnose-web":
            self.assertIn("diagnostic only", summary)
        return {key: json.loads(value) for key, value in
                (line.split("=", 1) for line in out.read_text().splitlines())}

    @staticmethod
    def true_lanes(outputs):
        return {k for k, v in outputs.items() if v is True and k not in {"full", "desktop_lint"}}

    def test_union_across_commits_and_full_override(self):
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.commit("web/src/form.test.tsx")
        self.assertEqual(self.true_lanes(self.scope()), {"web"})
        self.commit("web/e2e/form.spec.ts")
        self.commit("engine-host/test/form.test.mjs")
        self.assertEqual(self.true_lanes(self.scope()), {"web", "engine_host", "e2e"})
        for mode in ("", "full", "unknown"):
            full = self.scope(mode)
            self.assertTrue(full["full"])
            self.assertEqual(len(full["desktop_matrix"]["include"]), 2)

    def test_spec_selects_web_and_e2e_and_diagnostic_stays_bounded(self):
        self.assertTrue(self.scope("diagnose-web")["full"])
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")
        self.assertTrue(self.scope("diagnose-web")["full"])
        self.commit("web/e2e/form.spec.ts")
        self.assertEqual(self.true_lanes(self.scope()), {"web", "e2e"})
        self.commit("Cargo.toml")
        self.assertTrue(self.scope()["full"])
        self.assertEqual(self.true_lanes(self.scope("diagnose-web")), {"web", "e2e"})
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

    def test_push_to_main_runs_full_suite(self):
        pushed = self.scope(mode="", ref="refs/heads/main", event_name="push")
        self.assertTrue(pushed["full"])
        self.assertFalse(pushed["desktop_lint"])
        self.assertEqual(len(pushed["desktop_matrix"]["include"]), 2)
        self.assertEqual(
            self.true_lanes(pushed),
            {"rust", "web", "engine_host", "e2e", "desktop", "windows", "windows_rust", "rust_macos"},
        )

    def test_pull_request_light_lanes_and_docs_skip(self):
        base = self.git("rev-parse", "HEAD")
        self.commit("docs/setup.md")
        self.commit("CONTRIBUTING.md")
        self.commit(".github/ISSUE_TEMPLATE/bug.yml")
        pr_docs = self.scope(mode="", ref="refs/pull/42/merge", event_name="pull_request", pr_base_sha=base)
        self.assertFalse(pr_docs["full"])
        self.assertFalse(pr_docs["desktop_lint"])
        self.assertEqual(self.true_lanes(pr_docs), set())
        self.assertEqual(len(pr_docs["desktop_matrix"]["include"]), 1)

        self.commit("crates/orbyn-core/src/lib.rs")
        self.commit("scripts/check.sh", executable=True)
        self.commit("docs/crew/protocol/schema.json")
        pr_rust = self.scope(mode="", ref="refs/pull/42/merge", event_name="pull_request", pr_base_sha=base)
        self.assertFalse(pr_rust["full"])
        self.assertFalse(pr_rust["desktop_lint"])
        self.assertEqual(self.true_lanes(pr_rust), {"rust"})

        self.commit("desktop/src-tauri/src/lib.rs")
        pr_tauri = self.scope(mode="", ref="refs/pull/42/merge", event_name="pull_request", pr_base_sha=base)
        self.assertFalse(pr_tauri["full"])
        self.assertTrue(pr_tauri["desktop_lint"])
        self.assertEqual(self.true_lanes(pr_tauri), {"rust"})

    def test_pull_request_web_e2e_engine_host_and_full_ci_fallbacks(self):
        base = self.git("rev-parse", "HEAD")
        self.commit("web/src/App.tsx")
        self.assertEqual(self.true_lanes(self.scope("", "refs/pull/42/merge", "pull_request", base)), {"web"})
        self.commit("web/src/styles/main.css")
        self.assertEqual(self.true_lanes(self.scope("", "refs/pull/42/merge", "pull_request", base)), {"web", "e2e"})

        base2 = self.git("rev-parse", "HEAD")
        self.commit("web/e2e/perf-baseline.spec.ts")
        self.assertEqual(self.true_lanes(self.scope("", "refs/pull/42/merge", "pull_request", base2)), {"web"})
        self.commit("web/e2e/thread.spec.ts")
        self.assertEqual(self.true_lanes(self.scope("", "refs/pull/42/merge", "pull_request", base2)), {"web", "e2e"})

        base3 = self.git("rev-parse", "HEAD")
        self.commit("engine-host/src/index.mjs")
        self.assertEqual(self.true_lanes(self.scope("", "refs/pull/42/merge", "pull_request", base3)), {"engine_host"})
        self.commit("web/src/generated/wire.ts")
        self.assertEqual(self.true_lanes(self.scope("", "refs/pull/42/merge", "pull_request", base3)), {"engine_host", "web", "rust"})

        base4 = self.git("rev-parse", "HEAD")
        self.commit(".github/workflows/ci.yml")
        pr_wf = self.scope("", "refs/pull/42/merge", "pull_request", base4)
        self.assertFalse(pr_wf["full"])
        self.assertEqual(self.true_lanes(pr_wf), {"rust", "web", "engine_host"})

        pr_labeled = self.scope("", "refs/pull/42/merge", "pull_request", base4, full_ci_label=True)
        self.assertTrue(pr_labeled["full"])
        self.assertFalse(pr_labeled["desktop_lint"])
        self.assertEqual(len(pr_labeled["desktop_matrix"]["include"]), 2)

        self.assertTrue(self.scope("", "refs/pull/42/merge", "pull_request")["full"])
        self.commit(".nvmrc")
        self.assertTrue(self.scope("", "refs/pull/42/merge", "pull_request", base4)["full"])

    def test_docs_scope_excludes_test_read_crew_doc_and_gitattributes(self):
        base = self.git("rev-parse", "HEAD")
        self.commit("docs/crew.md")
        crew_doc = self.scope(mode="", ref="refs/pull/42/merge", event_name="pull_request", pr_base_sha=base)
        self.assertFalse(crew_doc["full"])
        self.assertEqual(self.true_lanes(crew_doc), {"rust"})

        base2 = self.git("rev-parse", "HEAD")
        self.commit(".gitattributes")
        attributes = self.scope(mode="", ref="refs/pull/42/merge", event_name="pull_request", pr_base_sha=base2)
        self.assertTrue(attributes["full"])


if __name__ == "__main__":
    unittest.main()
