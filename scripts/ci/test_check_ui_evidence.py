import json
import unittest
from unittest.mock import patch

from check_ui_evidence import classify, evaluate, has_screenshots, inspect_pr, visible_change


class EvidenceTest(unittest.TestCase):
    def test_visibility(self):
        heading = "## Before / After (UI/UX)\n"
        self.assertFalse(visible_change("<!-- Frames built: example -->\nFrames built: none\n"
                                        + heading + "n/a (no UI changes; tooling only)"))
        self.assertTrue(visible_change("Frames built: chat @ v1\n" + heading + "none"))
        self.assertTrue(visible_change("- [x] Visible UI change"))
        self.assertTrue(visible_change(heading + "Measured 85px"))

    def test_rendered_rows(self):
        start = ('<h2 dir="auto">Before / After (UI/UX)</h2><table>'
                 '<tr><th>Before</th><th>After</th></tr>')
        row = '<tr><td><img src="https://example.org/a"></td><td><img src="https://example.org/b"></td></tr>'
        self.assertTrue(has_screenshots(start + row + '</table>'))
        self.assertFalse(has_screenshots(start + row.replace('/b"', '/a"') + '</table>'))
        self.assertFalse(has_screenshots(start + row + '<tr><td>476px</td><td>561px</td></tr></table>'))
        self.assertFalse(has_screenshots(start + '<!--' + row + '--></table>'))

    def test_diff_overrules_hidden_visual_changes(self):
        for path, line in [
            ("web/src/timeline.tsx", '<span aria-hidden="true">{durationSummary}</span>'),
            ("web/src/review.tsx", '<button onClick={onBack}>Review queue</button>'),
            ("web/src/sheet.css", "  flex-wrap: wrap;"),
        ]:
            with self.subTest(line=line):
                self.assertEqual(classify([change(path, "+" + line)]), "visible")
        for path, patch in [
            ("web/src/label.test.tsx", "+<button>Example</button>"),
            ("web/src/label.tsx", '+  aria-label="Retry"'),
            ("web/src/view.tsx", '-<button>Retry</button>\n+<button aria-label="Try again">Retry</button>'),
            ("web/src/model.ts", "+export const value = 2"),
        ]:
            with self.subTest(path=path):
                self.assertEqual(classify([change(path, patch)]), "none")

    def test_multiline_label_and_assistive_only_style(self):
        label = change("web/src/page.tsx", " <button>\n-  Retry\n+  Continue\n </button>")
        self.assertEqual(classify([label]), "visible")
        binding = change("web/src/page.tsx", " <button>\n-  {n > 0 ? count : text}\n+  {label}\n </button>")
        self.assertEqual(classify([binding]), "ambiguous")
        inline = change("web/src/page.tsx", "-<span>{oldName}</span>\n+<span>{newName}</span>")
        self.assertEqual(classify([inline]), "ambiguous")
        literal = change("web/src/page.tsx", "-<span>Retry</span>\n+<span>Continue</span>")
        self.assertEqual(classify([literal]), "visible")
        css = change("web/src/usage.css", "-  display: none;\n"
                     "+  position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px; "
                     "overflow: hidden; clip-path: inset(50%); white-space: nowrap;")
        self.assertEqual(classify([css]), "none")
        self.assertEqual(classify([{"filename": "web/src/page.tsx", "status": "renamed",
                                    "additions": 0, "deletions": 0}]), "none")

    def test_paginated_snapshot_must_be_complete_and_current(self):
        pr = {"number": 3, "head": {"sha": "h"}, "base": {"sha": "b"}, "changed_files": 2,
              "body": "Frames built: none", "body_html": "", "draft": False}
        pages = [[change("docs/data.md", "+hello")], [change("web/src/example.test.tsx", "+hello")]]

        def run(files, current):
            with patch("subprocess.check_output", side_effect=[json.dumps(files), json.dumps(current)]):
                return inspect_pr("repos/a/b", pr)[0]

        self.assertEqual(run(pages, pr), "skipped")
        self.assertEqual(run(pages[:1], pr), "failure")
        self.assertEqual(run(pages, {**pr, "head": {"sha": "other"}}), "failure")
        self.assertEqual(run(pages, {**pr, "base": {"sha": "other"}}), "failure")
        pages[1] = [change("web/src/page.tsx", "+<b>Price</b>")]
        self.assertEqual(run(pages, pr), "failure")

    def test_ambiguous_reason_cannot_waive_visible_evidence(self):
        body = "Frames built: none\n## Before / After (UI/UX)\nn/a (no UI changes)"
        pr = {"body": body, "body_html": "", "draft": False}
        self.assertEqual(evaluate(pr, "ambiguous")[0], "failure")
        pr["body"] += "\n<!-- Nonvisual reason: hidden template guidance -->"
        self.assertEqual(evaluate(pr, "ambiguous")[0], "failure")
        pr["body"] += "\nNonvisual reason: Renamed an existing style without changing its rules."
        self.assertEqual(evaluate(pr, "ambiguous")[0], "skipped")
        self.assertEqual(evaluate(pr, "visible")[0], "failure")
        pr["draft"] = True
        self.assertEqual(evaluate(pr, "visible")[0], "skipped")

    def test_missing_or_partial_diff_cannot_pass_as_nonvisual(self):
        css = change("web/src/card.css", "+.new { color: green; }")
        self.assertEqual(classify([css]), "visible")
        css["additions"] += 1
        self.assertEqual(classify([css]), "incomplete")
        css.pop("patch")
        self.assertEqual(classify([css, change("web/src/page.tsx", "+<b>Price</b>")]), "visible")
        self.assertEqual(classify([css]), "incomplete")
        self.assertEqual(evaluate({"draft": False, "body": "", "body_html": ""}, "incomplete")[0], "failure")


def change(path, patch):
    lines = patch.splitlines()
    return {"filename": path, "patch": patch, "additions": sum(s.startswith("+") for s in lines),
            "deletions": sum(s.startswith("-") for s in lines)}
