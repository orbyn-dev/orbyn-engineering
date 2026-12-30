"""Check GitHub's rendered PR body without fetching contributor-supplied URLs."""

import json
import os
import re
import subprocess
import sys
from collections import Counter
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


# Compare actual changed values so an aria-label edit on an otherwise identical
# button does not count as new text. A path alone cannot prove a visual change.
STYLE = re.compile(
    r"(?:^|[;{])\s*((?:display|position|flex(?:-[\w-]+)?|grid(?:-[\w-]+)?|"
    r"(?:min-|max-)?(?:width|height)|margin[\w-]*|padding[\w-]*|gap|overflow[\w-]*|"
    r"color|background[\w-]*|font[\w-]*|white-space|text-align|visibility)\s*:[^;}]+)"
)
TEXT = re.compile(r"<[A-Za-z][\w.:-]*\b[^<>]*>\s*([^<>\s][^<>]*)</")
STYLING = re.compile(r"\b(?:style|className|placeholder|title|href)\s*=|<(?:button|a|input|img|nav)\b")


def assistive_only(removed, added):
    # Both versions hide the same text, but one leaves it available to screen readers.
    old = "".join("".join(removed).split()).rstrip(";")
    new = "".join("".join(added).split()).rstrip(";")
    hidden = {"position:absolute", "width:1px", "height:1px", "overflow:hidden", "clip-path:inset(50%)"}
    return (old == "display:none" and
            hidden <= set(new.split(";")) <= hidden | {"padding:0", "margin:-1px", "white-space:nowrap"})


def file_signal(item):
    path = item["filename"]
    if not (path.startswith("web/src/") and path.endswith((".tsx", ".jsx", ".css"))
            or path == "web/index.html"):
        return "none"
    if re.search(r"/(?:__tests__|tests?|generated)/|\.(?:test|spec|stories)\.", path):
        return "none"
    if item.get("status") == "renamed" and item["additions"] == item["deletions"] == 0:
        return "none"
    patch = item.get("patch")
    if not patch:
        return "incomplete"
    lines = patch.split("\n")
    removed = [line[1:] for line in lines if line.startswith("-")]
    added = [line[1:] for line in lines if line.startswith("+")]
    if (len(removed), len(added)) != (item["deletions"], item["additions"]):
        return "incomplete"
    if path.endswith(".css"):
        if assistive_only(removed, added):
            return "none"
        def values(changes):
            return Counter(value.strip() for line in changes for value in STYLE.findall(line))
        return "visible" if values(removed) != values(added) else "ambiguous"

    # Context includes the surrounding tags when only a multiline label changed.
    def labels(sign):
        markup = "\n".join(line[1:] for line in lines if line.startswith((" ", sign)))
        return Counter(" ".join(value.split()) for value in TEXT.findall(markup))

    if labels("-") != labels("+"):
        # Extracting a dynamic label into a named variable can preserve the text.
        # Adding a new element or replacing literal text is a stronger signal.
        def inline_shape(changes):
            return [re.sub(r">\s*\{\s*[\w$.]+\s*\}\s*<", ">{binding}<", line) for line in changes]

        if inline_shape(removed) == inline_shape(added):
            return "ambiguous"
        if (removed and all(line.strip().startswith("{") for line in removed if line.strip())
                and any(line.strip().startswith("{") for line in added)
                and not any(re.search(r"<[A-Za-z]", line) for line in added)):
            return "ambiguous"
        return "visible"
    if any(STYLING.search(line) for line in removed + added):
        def markup(changes):
            return [re.sub(r'\s+aria-[\w-]+=(?:"[^"]*"|\{[^}]*\})', "", line).strip() for line in changes]
        if markup(removed) != markup(added):
            return "ambiguous"
    return "none"


def classify(files):
    signals = {file_signal(item) for item in files}
    return next((name for name in ("visible", "incomplete", "ambiguous") if name in signals), "none")


def evaluate(pr, signal):
    if pr["draft"]:
        return "skipped", "Draft. Check again when ready."
    body = re.sub(r"<!--.*?-->", "", pr["body"] or "", flags=re.S)
    if visible_change(body) or signal == "visible":
        if has_screenshots(pr["body_html"] or ""):
            return "success", "Distinct before and after images found."
        return "failure", ("Visible change detected. Embed distinct screenshots in every Before / After row, "
                           "save the PR description and verify both images render.")
    if signal == "incomplete":
        return "failure", "Incomplete UI patch. Supply the visual comparison or split the change."
    if signal == "ambiguous" and not re.search(r"^Nonvisual reason:[ \t]*\S[^\r\n]{12,}", body, re.M):
        return "failure", ("Check the styling or control change. Add screenshots or explain why nothing "
                           "visible changed on a 'Nonvisual reason: ...' line.")
    return "skipped", "No visible change identified."


def inspect_pr(repo, pr):
    if pr["draft"] or visible_change(pr["body"] or ""):
        return evaluate(pr, "none")
    endpoint = f"{repo}/pulls/{int(pr['number'])}"
    pages = json.loads(subprocess.check_output(
        ["gh", "api", "--paginate", "--slurp", endpoint + "/files?per_page=100"]))
    files = [item for page in pages for item in page]
    current = json.loads(subprocess.check_output(["gh", "api", endpoint]))
    if (any(pr[side]["sha"] != current[side]["sha"] for side in ("head", "base"))
            or pr["body"] != current["body"] or pr["draft"] != current["draft"]):
        return "failure", "PR changed during inspection. Recheck the current revision."
    if len(files) != pr["changed_files"] or len({f["filename"] for f in files}) != len(files):
        return "failure", "GitHub returned an incomplete file list. Recheck or split the PR."
    return evaluate(pr, classify(files))


if __name__ == "__main__":
    pr = json.load(sys.stdin)
    if pr["head"]["sha"] != os.environ["PR_HEAD"]:
        sys.exit("The PR revision changed. Check the latest run.")
    result, reason = inspect_pr("repos/" + os.environ["GITHUB_REPOSITORY"], pr)
    if result == "failure":
        sys.exit(reason)
    print(reason)
