"""Offline checks for the harness monitor's GitHub snapshot."""

import unittest
from unittest.mock import patch

import fetch_upstream_snapshot as snapshot


class SnapshotTests(unittest.TestCase):
    def test_compare_uses_observed_sha_even_if_branch_advances(self) -> None:
        base = "a" * 40
        observed = "b" * 40
        repo = "/repos/example/project"
        responses = {
            repo: {"default_branch": "main"},
            f"{repo}/commits/main": {"sha": observed},
            f"{repo}/releases/latest": {"tag_name": "v1"},
            f"{repo}/compare/{base}...{observed}": {
                "ahead_by": 1,
                "commits": [{"sha": observed}],
                "files": [{"filename": "original.rs"}],
            },
            # By compare time the branch includes another commit.
            f"{repo}/compare/{base}...main": {
                "ahead_by": 2,
                "files": [{"filename": "original.rs"}, {"filename": "later.rs"}],
            },
        }
        with patch.object(snapshot, "github_get", side_effect=lambda path, token: (responses[path], {})):
            result = snapshot.fetch_single_upstream("example/project", base, None)

        record = result["observed"]
        self.assertEqual(record["observed_commit"], observed)
        self.assertEqual(record["default_branch"], "main")
        self.assertEqual(record["ahead_by"], 1)
        self.assertEqual(record["changed_paths"], ["original.rs"])


if __name__ == "__main__":
    unittest.main()
