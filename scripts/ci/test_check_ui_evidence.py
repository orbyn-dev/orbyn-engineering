import unittest

from check_ui_evidence import has_screenshots, visible_change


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
