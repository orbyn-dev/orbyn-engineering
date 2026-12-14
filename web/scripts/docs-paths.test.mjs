// @vitest-environment node
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { asLinkPath, asRepoPath, referencesIn, scanDocs } from "./docs-paths.mjs";

// Vitest runs from the web folder.
const repoRoot = join(process.cwd(), "..");

describe("docs-paths", () => {
  // The check itself: every repository path a tracked doc names must exist. This is what runs
  // with `npm test`, and it is the only thing that reads the real tree.
  it("every repository path the docs name exists", () => {
    const { docs, checked, dead } = scanDocs({ root: repoRoot });
    // A scan that found no documents or no references would pass while checking nothing.
    expect(docs).toBeGreaterThan(40);
    expect(checked).toBeGreaterThan(400);
    // Fail with the file, the line and the path, so the fix is a one-line edit.
    expect(dead.map((d) => `${d.file}:${d.line}: ${d.path}`)).toEqual([]);
  });

  it("reports a missing path with its file and line", () => {
    const { dead } = scanDocs({
      root: "/unused",
      tracked: ["docs/crew.md", "web/src/keep.ts"],
      readFile: () => "the map (`web/src/keep.ts`) and the tree (`web/src/gone.tsx:12-14`)",
    });
    expect(dead).toEqual([
      { file: "docs/crew.md", line: 1, raw: "web/src/gone.tsx:12-14", path: "web/src/gone.tsx" },
    ]);
  });

  it("reads a citation in a code span, a fenced line and a link", () => {
    const found = referencesIn(
      ["a `web/src/a.ts` b", "```", "crates/orbyn-core/src/lib.rs:40", "```", "[x](../web/src/b.tsx)"].join("\n"),
    );
    expect(found.map((r) => [r.line, r.raw, r.kind])).toEqual([
      [1, "web/src/a.ts", "code"],
      [3, "crates/orbyn-core/src/lib.rs:40", "fence"],
      [5, "../web/src/b.tsx", "link"],
    ]);
  });

  it("reads every path in a span that lists several, with and without line numbers", () => {
    const found = referencesIn(
      "`web/src/features/a/One.tsx:260; web/src/features/b/Two.tsx:126 (via ui/Menu.tsx)`",
    );
    expect(found.map((r) => r.raw)).toEqual([
      "web/src/features/a/One.tsx:260",
      "web/src/features/b/Two.tsx:126",
      "ui/Menu.tsx",
    ]);
  });

  it("reads a Rust test citation as its file", () => {
    expect(asRepoPath("crates/orbynd/tests/agent_device.rs::pending_requests_answer")?.path).toBe(
      "crates/orbynd/tests/agent_device.rs",
    );
    expect(asRepoPath("crates/orbyn-core/src/lib.rs:43,65")?.path).toBe("crates/orbyn-core/src/lib.rs");
  });

  it("does not read prose that is not a repository path", () => {
    for (const token of [
      "https://github.com/orbyn-dev/orbyn-designs/blob/main/artifacts.json", // URL
      "~/orbyn/data", // home directory
      "/etc/hosts", // absolute
      "C:\\Users\\me\\orbyn", // Windows absolute
      "web/src/**/*.test.ts", // glob
      "crates/<name>/src/lib.rs", // placeholder
      "web/src/features/…", // elision
      "docs/engineering.md", // not a source tree: another repository's docs
      "scripts/local.sh", // not a source tree: the Engine's script
      "@anthropic-ai/claude-agent-sdk", // npm specifier
      "feat/crew-review", // branch prefix
      "cargo test -p orbyn-contracts", // a command line
      "web/node_modules", // no extension, not a directory citation
      "core/engine/account.rs", // module-relative, not rooted in a source tree
      "src/main.rs", // not rooted at all
    ]) {
      expect(asRepoPath(token), token).toBeNull();
    }
  });

  it("keeps only the document and the paths whose document was deleted out of scope", () => {
    // docs/… is not a source tree, so a doc naming another doc is not checked here. It is
    // checked when it is a link, which is how the docs reference each other.
    expect(asRepoPath("docs/handoff.md")).toBeNull();
    expect(asLinkPath("handoff.md", "docs/crew.md")).toEqual([
      { path: "handoff.md", dir: false },
      { path: "docs/handoff.md", dir: false },
    ]);
    expect(asLinkPath("../UPSTREAM.md", "docs/crew.md")).toEqual([{ path: "UPSTREAM.md", dir: false }]);
  });

  it("accepts a link written against the repository root as well as one against its own file", () => {
    const { dead } = scanDocs({
      root: "/unused",
      tracked: ["docs/crew.md", "docs/handoff.md", "web/src/x.ts"],
      readFile: (file) => (file === "docs/crew.md" ? "[a](docs/handoff.md) [b](../web/src/x.ts) [c](gone.md)" : ""),
    });
    expect(dead.map((d) => d.path)).toEqual(["gone.md"]);
  });
});
