"""Check GitHub's rendered PR body without fetching contributor-supplied URLs."""

import json
import re
import sys
from html.parser import HTMLParser


def visible_change(body):
    body = re.sub(r"<!--.*?-->", "", body, flags=re.S).replace("\r", "")
    if re.search(r"^[-*] \[x\] Visible UI change\b", body, re.I | re.M):
        return True
    for frame in re.findall(r"^Frames built:[ \t]*(.*)$", body, re.I | re.M):
        if frame.strip() and not re.match(r"none\b", frame, re.I):
            return True
    match = re.search(r"^## Before / After \(UI/UX\)[ \t]*$(.*?)(?=^## |\Z)", body, re.I | re.M | re.S)
    section = match[1].strip() if match else ""
    section = re.sub(r"^[-*] \[ \] Visible UI change\s*", "", section, flags=re.I)
    return bool(section and not re.match(r"(?:n/?a|none)\b", section, re.I)
                and "Base app screenshot required | Changed app screenshot required" not in section
                and "Paste base screenshot here | Paste PR screenshot here" not in section)


class Comparison(HTMLParser):
    """Inspect only images inside data cells of a Before / After table."""

    def __init__(self):
        super().__init__()
        self.headers = []
        self.rows = []
        self.row = []
        self.cell = None

    def handle_starttag(self, tag, attrs):
        if tag == "table":
            self.headers = []
        elif tag == "th":
            self.headers.append("")
            self.cell = tag
        elif tag == "tr":
            self.row = []
        elif tag == "td":
            self.row.append(set())
            self.cell = tag
        elif tag == "img" and self.cell == "td" and self.row:
            src = dict(attrs).get("src") or ""
            if re.match(r"https://[^/\s]+/.+", src):
                self.row[-1].add(src)

    def handle_data(self, data):
        if self.cell == "th" and self.headers:
            self.headers[-1] += data

    def handle_endtag(self, tag):
        if tag in ("td", "th"):
            self.cell = None
        elif tag == "tr" and self.row and len(self.headers) == 2:
            before, after = self.headers
            if before.lower().startswith("before") and after.lower().startswith("after"):
                self.rows.append(self.row)


def has_screenshots(html):
    section = re.search(r"<h2\b[^>]*>Before / After \(UI/UX\)</h2>(.*?)(?=<h2\b|\Z)", html, re.S | re.I)
    if not section:
        return False
    table = Comparison()
    table.feed(section[1])
    return bool(table.rows) and all(
        len(row) == 2 and all(row) and row[0].isdisjoint(row[1]) for row in table.rows
    )


if __name__ == "__main__":
    pr = json.load(sys.stdin)
    if visible_change(pr["body"] or ""):
        if not has_screenshots(pr["body_html"] or ""):
            sys.exit("Embed distinct Before and After screenshots in each UI/UX table row. "
                     "Paste images into the PR editor, save and verify the rendered description.")
        print("Before and After images found.")
    else:
        print("No visible change declared. Screenshots skipped.")
