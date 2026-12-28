import json
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import overlay_rss as rss
else:
    import overlay_rss as rss


def process(pid, parent, born, role, size=42):
    return {"pid": pid, "parent": parent, "born": born, "role": role, "bytes": size}


SHELL = process(1, 0, 10, "shell")
BROWSER = process(2, 1, 20, "other")
MAIN = process(3, 2, 30, "renderer")
OVERLAY = process(4, 2, 40, "renderer", 128)
BASE = [SHELL, BROWSER, MAIN]


class RendererTests(unittest.TestCase):
    def setUp(self):
        self.session = rss.Session(1)

    @unittest.skipUnless(sys.platform == "win32", "requires Windows CIM")
    def test_native_snapshot_returns_only_projected_fields(self):
        rows = rss.snapshot()
        self.assertIsInstance(rows, list)
        for row in rows:
            self.assertEqual(set(row), {"pid", "parent", "born", "role", "bytes"})
            self.assertIn(row["role"], ("shell", "renderer", "other", "unknown"))

    def test_only_renderers_in_shell_tree_even_when_children_listed_first(self):
        rows = [
            process(12, 11, 30, "renderer"), process(11, 0, 1, "shell"),
            process(13, 1, 1, "renderer"),  # Stale parent ID predates this shell.
            process(14, 11, None, "unknown"), process(15, 2, 32, "other"),
            {**OVERLAY, "irrelevant": "private value"}, *reversed(BASE),
        ]
        sample = self.session.measure(rows)
        self.assertEqual([r["pid"] for r in sample["renderers"]], [3, 4])
        self.assertEqual(sample["sum_working_set_bytes"], 170)
        self.assertNotIn("private value", json.dumps(sample))

    def test_lost_parent_and_reused_pid_after_quit(self):
        self.session.measure(BASE + [OVERLAY])
        sample = self.session.measure([MAIN, {**OVERLAY, "born": 45}], quit_sample=True)
        self.assertEqual(sample["sum_working_set_bytes"], 42)
        self.assertEqual(self.session.measure([], quit_sample=True)["renderers"], [])

    def test_new_renderer_for_surviving_browser_is_counted_after_quit(self):
        self.session.measure(BASE)
        sample = self.session.measure([OVERLAY, BROWSER], quit_sample=True)
        self.assertEqual(sample["sum_working_set_bytes"], 128)

    def test_incomplete_and_ambiguous_snapshots_fail(self):
        self.session.measure(BASE)
        for rows in ([], [SHELL], BASE + [MAIN], [{**SHELL, "born": 11}, BROWSER, MAIN],
                     BASE + [{**OVERLAY, "role": "unknown"}], BASE + [{**OVERLAY, "born": None}],
                     BASE + [{**OVERLAY, "bytes": None}]):
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                self.session.measure(rows)
        with self.assertRaisesRegex(ValueError, "still running"):
            self.session.measure(BASE, quit_sample=True)

    def test_full_capture_observes_real_sample_values_and_delay(self):
        clock = 0

        def wait(seconds):
            nonlocal clock
            clock += seconds

        wide = BASE + [OVERLAY]
        rows = [BASE, wide, wide, BASE, wide, []]
        with patch.object(rss, "snapshot", side_effect=rows), patch.object(rss, "prompt"), \
                patch.object(rss.time, "monotonic", side_effect=lambda: clock), \
                patch.object(rss.time, "sleep", side_effect=wait):
            report = rss.capture(1, "quick-launcher")
        samples = report["samples"]
        self.assertEqual([s["stage"] for s in samples],
                         ["baseline", "before_hide", "hidden", "idle", "reopened", "quit"])
        self.assertEqual([s["sum_working_set_bytes"] for s in samples], [42, 170, 170, 42, 170, 0])
        self.assertGreaterEqual(samples[3]["elapsed_seconds"] - report["hide_confirmed_seconds"], 720)

    def test_short_wait_cannot_produce_an_idle_sample(self):
        with patch.object(rss, "snapshot", return_value=BASE) as snapshot, patch.object(rss, "prompt"), \
                patch.object(rss.time, "sleep"), self.assertRaisesRegex(ValueError, "too short"):
            rss.capture(1, "menubar")
        self.assertEqual(snapshot.call_count, 3)
