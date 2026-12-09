/**
 * Every repository path a tracked Markdown file names must exist.
 *
 * WHY: dead references were found by hand, after the fact, in docs/crew.md (9),
 * docs/design-inventory.md (2), 77 files holding 4,412 path tokens of which 11 were dead,
 * 39 wrong error-code claims and 5 capabilities documented as unbuilt that had shipped.
 * docs/ holds 19,491 lines of Markdown and had no test at all, so nothing noticed.
 *
 * The contract is narrow so that it needs no allow-list of exceptions. The two rules that
 * do the narrowing are structural:
 *
 *  1. A code span or fenced line is a citation only when it names a path in a source tree
 *     (`SOURCE_TREES`). This repository's docs also cite another repository by bare path —
 *     "The Engine's `scripts/local.sh`" and "The Engine's `docs/engineering.md`" in
 *     docs/account.md, the `orbyn-engine` compose stack's `scripts/local.sh` in
 *     docs/deployment.md, and a read-only checkout's `docs/ipc.md` in
 *     docs/research/pandacode-findings.md — and `scripts/` is also how a subproject's own
 *     command is written (`web/package.json` runs `scripts/assert-no-mock.mjs`, tracked as
 *     web/scripts/assert-no-mock.mjs). A bare `docs/…` or `scripts/…` is therefore not
 *     reliably a path in this repository, while a path into a source tree is.
 *  2. A Markdown link is a citation wherever it points, resolved against the file that
 *     holds it or against the repository root. Docs reference docs through links, so the
 *     `docs/` and root pages stay covered that way.
 *
 * It checks the path, not the line number: `crates/orbyn-core/src/lib.rs:999` passes
 * because the file resolves. A line number that drifted is invisible to this check.
 */
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { posix } from "node:path";

/**
 * The trees this contract covers: the code the docs claim exists. `docs/` and `scripts/`
 * are named by other repositories as well, so they are covered through Markdown links.
 */
export const SOURCE_TREES = new Set(["crates", "desktop", "engine-host", "web"]);

/** One `git ls-files`, so the scan never walks an untracked output directory. */
export function trackedPaths(root) {
  const out = spawnSync("git", ["ls-files"], { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
  if (out.error) throw out.error;
  if (out.status !== 0) throw new Error(`git ls-files failed in ${root}: ${out.stderr}`);
  return out.stdout.split("\n").filter(Boolean);
}

/**
 * The tracked Markdown this contract covers: everything under `docs/`, plus the root
 * pages a contributor reads first.
 */
export function isDocPath(path) {
  return (path.startsWith("docs/") && path.endsWith(".md")) || /^[^/]+\.md$/.test(path);
}

/** Files and directories of the tracked tree, from the one listing. */
export function treeOf(tracked) {
  const files = new Set(tracked);
  const dirs = new Set();
  for (const path of tracked) {
    const parts = path.split("/");
    for (let i = 1; i < parts.length; i += 1) dirs.add(parts.slice(0, i).join("/"));
  }
  return { files, dirs };
}

/**
 * A path-shaped token: at least one directory, a name, an optional extension, and the line
 * numbers or test name a citation often carries. Runs over the text of a span or a line, so
 * `a.tsx:260; b.tsx:126 (via ui/Menu.tsx)` yields its own tokens.
 */
const PATH_TOKEN = /(?<![\w/@.-])(?:[\w@.+-]+\/)+[\w@.+-]+(?:\.[\w-]+)?(?::[\d,]+(?:-\d+)?|::[\w:]+)?/g;

/** `path/to/file.rs:123`, `:90-110`, `:L12`, `:43,65` and `::test_name` all name the file. */
function withoutLines(token) {
  return token.replace(/(?::\d+(?:[-,]\d+)*|:L\d+(?:-L\d+)?|::[\w:]+)$/, "");
}

/**
 * The path a token names, or null when it is not shaped like one: the ignore rules that
 * every source shares, before either base is tried. A code span or a fenced line has to name
 * a directory as well, because a bare filename there is a mention (`providers.rs`) rather
 * than a path; a link may name a file beside the document that holds it.
 */
function pathText(raw, { needDir }) {
  const token = withoutLines(raw);
  if (needDir && !token.includes("/")) return null; // bare name: a command, a filename, a branch prefix
  if (token.startsWith("@")) return null; // npm specifier
  if (token.includes("://")) return null; // URL
  if (/^(?:~|\/|\\|[A-Za-z]:[\\/])/.test(token)) return null; // absolute, home, Windows drive
  if (/[*?…]/.test(token) || token.includes("...")) return null; // glob or elision
  if (/[<>{}|$^!`"'\s\\]/.test(token)) return null; // placeholder, shell expansion, quoting
  if (token.startsWith("-")) return null; // a flag

  const parts = token.split("/").filter(Boolean);
  if (!parts.length) return null;
  const dir = token.endsWith("/");
  // No extension and no trailing slash is as likely a directory as a file, and build
  // directories are not tracked: do not guess.
  if (!dir && !/\.[^./]+$/.test(parts[parts.length - 1])) return null;
  return { path: parts.join("/"), dir };
}

/**
 * The repository path a code span or fenced line names, or null.
 * Such a citation must sit in a source tree, so `web/src/x.tsx` counts and `src/x.tsx`,
 * `core/x.rs` and `docs/x.md` do not.
 */
export function asRepoPath(raw) {
  const found = pathText(raw, { needDir: true });
  if (!found) return null;
  return SOURCE_TREES.has(found.path.split("/")[0]) ? found : null;
}

/**
 * The repository paths a Markdown link target could name. A link resolves against the file
 * that holds it, and these docs also write repo-root-relative links, so both are offered.
 */
export function asLinkPath(raw, file) {
  const found = pathText(raw, { needDir: false });
  if (!found) return null;
  const fromRoot = posix.normalize(found.path);
  const fromDoc = posix.normalize(posix.join(posix.dirname(file), found.path));
  const candidates = [fromRoot, fromDoc]
    .filter((path) => !path.startsWith("../") && path !== ".") // must stay inside the repository
    .map((path) => ({ path, dir: found.dir }));
  return candidates.length ? candidates : null;
}

/**
 * The candidate references a Markdown file offers, with the line each sits on.
 * A fenced block prints a command, a config or a tree, so its lines are read the same way a
 * code span is: whatever in them is shaped like a source-tree path is checked.
 */
export function referencesIn(markdown) {
  const references = [];
  let fence = null;
  markdown.split("\n").forEach((line, index) => {
    const marker = line.match(/^\s*(`{3,}|~{3,})/);
    if (marker) {
      const markerChar = marker[1][0];
      if (fence === null) {
        fence = markerChar;
        return;
      }
      if (fence === markerChar) {
        fence = null;
        return;
      }
    }
    const push = (raw, kind) => {
      for (const match of raw.matchAll(PATH_TOKEN)) {
        references.push({ line: index + 1, raw: match[0], kind });
      }
    };
    if (fence !== null) {
      push(line, "fence");
      return;
    }
    for (const span of line.matchAll(/(`+)([^`]+?)\1/g)) push(span[2], "code");
    for (const link of line.matchAll(/\[[^\]]*\]\(\s*([^)\s]+)(?:\s+"[^"]*")?\s*\)/g)) {
      const target = link[1].split("#")[0];
      if (target) references.push({ line: index + 1, raw: target, kind: "link" });
    }
  });
  return references;
}

/**
 * The tracked Markdown this contract covers, and every reference in it that fails to resolve.
 * `tracked` and `readFile` are injectable so the failure path can be tested without a
 * fixture tree on disk.
 */
export function scanDocs({
  root,
  tracked = trackedPaths(root),
  readFile = (file, base) => readFileSync(posix.join(base, file), "utf8"),
}) {
  const { files, dirs } = treeOf(tracked);
  const docs = tracked.filter(isDocPath);
  const dead = [];
  let checked = 0;
  const exists = (candidate) => (candidate.dir ? dirs.has(candidate.path) : files.has(candidate.path));

  for (const file of docs) {
    for (const reference of referencesIn(readFile(file, root))) {
      if (reference.kind === "link") {
        const candidates = asLinkPath(reference.raw, file);
        if (!candidates) continue;
        checked += 1;
        if (candidates.some(exists)) continue;
        dead.push({ file, line: reference.line, raw: reference.raw, path: candidates[0].path });
        continue;
      }
      const resolved = asRepoPath(reference.raw);
      if (!resolved) continue;
      checked += 1;
      if (exists(resolved)) continue;
      dead.push({ file, line: reference.line, raw: reference.raw, path: resolved.path });
    }
  }
  return { docs: docs.length, checked, dead };
}
