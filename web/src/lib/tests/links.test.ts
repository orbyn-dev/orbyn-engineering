import { describe, expect, it } from "vitest";
import { fileLinkTarget, inlineCodeFileTarget, safeHref, threadLinkId } from "../links";

describe("fileLinkTarget", () => {
  it("resolves relative paths with optional line and column suffixes", () => {
    expect(fileLinkTarget("src/app.ts")).toEqual({ path: "src/app.ts", line: null });
    expect(fileLinkTarget("./src/app.ts:42")).toEqual({ path: "src/app.ts", line: 42 });
    expect(fileLinkTarget("././docs/README.md:10:5")).toEqual({ path: "docs/README.md", line: 10 });
    expect(fileLinkTarget("src/app.ts#L12C3")).toEqual({ path: "src/app.ts", line: 12 });
    expect(fileLinkTarget("docs/README.md#section")).toEqual({ path: "docs/README.md", line: null });
  });

  it("relativizes absolute paths inside cwd and preserves bare outside paths", () => {
    expect(fileLinkTarget("/repo/src/app.ts:7", "/repo")).toEqual({ path: "src/app.ts", line: 7 });
    expect(fileLinkTarget("/repo/src/./app.ts", "/repo/")).toEqual({ path: "src/app.ts", line: null });
    expect(fileLinkTarget("/etc/b.ts", "/repo")).toEqual({ path: "/etc/b.ts", line: null });
    expect(fileLinkTarget("/repo-other/a.ts", "/repo")).toEqual({ path: "/repo-other/a.ts", line: null });
    expect(fileLinkTarget("/etc/b.ts")).toEqual({ path: "/etc/b.ts", line: null });
  });

  it("resolves workspace-confined file:// URLs and rejects escaped or missing-cwd file:// URLs", () => {
    expect(fileLinkTarget("file:///repo/src/app.ts#L12C4", "/repo")).toEqual({ path: "src/app.ts", line: 12 });
    expect(fileLinkTarget("FILE://localhost/repo/docs/plan.md:9", "/repo/")).toEqual({ path: "docs/plan.md", line: 9 });
    expect(fileLinkTarget("file:///repo/my%20file.txt", "/repo")).toEqual({ path: "my file.txt", line: null });
    expect(fileLinkTarget("file:///C:/repo/src/a.ts:3", "C:\\repo")).toEqual({ path: "src/a.ts", line: 3 });
    expect(fileLinkTarget("file:///c:/REPO/src/a.ts", "C:/repo")).toEqual({ path: "src/a.ts", line: null });

    expect(fileLinkTarget("file:///repo/src/app.ts")).toBeNull();
    expect(fileLinkTarget("file:///repo/src/app.ts", "")).toBeNull();
    expect(fileLinkTarget("file:///repo", "/repo")).toBeNull();
    expect(fileLinkTarget("file:///repo/", "/repo")).toBeNull();
    expect(fileLinkTarget("file:///repo-other/a.ts", "/repo")).toBeNull();
    expect(fileLinkTarget("file:///etc/passwd", "/repo")).toBeNull();
    expect(fileLinkTarget("file://evil.example/repo/a.ts", "/repo")).toBeNull();
    expect(fileLinkTarget("file:///repo/../etc/passwd", "/repo")).toBeNull();
    expect(fileLinkTarget("file:///repo/%2e%2e/etc/passwd", "/repo")).toBeNull();
    expect(fileLinkTarget("file:///repo/bad%ZZ.ts", "/repo")).toBeNull();
    expect(fileLinkTarget("file:///repo/bad%00.ts", "/repo")).toBeNull();
    expect(fileLinkTarget("file:///repo/has space.ts", "/repo")).toBeNull();
  });

  it("rejects traversal, control characters, zero/invalid lines, and non-file URI schemes", () => {
    expect(fileLinkTarget("")).toBeNull();
    expect(fileLinkTarget("#heading")).toBeNull();
    expect(fileLinkTarget("../etc/passwd")).toBeNull();
    expect(fileLinkTarget("src/../../etc/passwd")).toBeNull();
    expect(fileLinkTarget("/repo/../etc/passwd", "/repo")).toBeNull();
    expect(fileLinkTarget("src/app.ts:0")).toBeNull();
    expect(fileLinkTarget("src/app.ts#L0")).toBeNull();
    expect(fileLinkTarget("src/\u0000a.ts")).toBeNull();
    expect(fileLinkTarget("src/%00a.ts")).toBeNull();
    expect(fileLinkTarget("javascript:alert(1)")).toBeNull();
    expect(fileLinkTarget("data:text/html,hi")).toBeNull();
    expect(fileLinkTarget("mailto:ada@example.com")).toBeNull();
    expect(fileLinkTarget("vscode://file/repo/a.ts")).toBeNull();
  });

  it("keeps threadLinkId and safeHref strict", () => {
    expect(threadLinkId("orbyn://thread/t-1")).toBe("t-1");
    expect(safeHref("https://example.com")).toBe("https://example.com/");
    expect(safeHref("javascript:alert(1)")).toBeNull();
  });

  it("parses #L start-end and :start-end line ranges and rejects inverted ranges", () => {
    expect(fileLinkTarget("src/app.ts#L10-L25")).toEqual({ path: "src/app.ts", line: 10 });
    expect(fileLinkTarget("src/app.ts#L10C2-L25C8")).toEqual({ path: "src/app.ts", line: 10 });
    expect(fileLinkTarget("src/app.ts#L10-25")).toEqual({ path: "src/app.ts", line: 10 });
    expect(fileLinkTarget("src/app.ts:10-25")).toEqual({ path: "src/app.ts", line: 10 });
    expect(fileLinkTarget("src/app.ts:25-10")).toBeNull();
    expect(fileLinkTarget("src/app.ts#L25-L10")).toBeNull();
  });
});

describe("inlineCodeFileTarget", () => {
  it("matches relative file paths, line suffixes, dotfiles, and extensionless build files", () => {
    expect(inlineCodeFileTarget("lib/markdown.ts")).toEqual({ path: "lib/markdown.ts", line: null });
    expect(inlineCodeFileTarget("crates/orbyn-core/src/agents/usage.rs:42")).toEqual({
      path: "crates/orbyn-core/src/agents/usage.rs",
      line: 42,
    });
    expect(inlineCodeFileTarget("crew-ui-session-plan-and-docs-plan.md")).toEqual({
      path: "crew-ui-session-plan-and-docs-plan.md",
      line: null,
    });
    expect(inlineCodeFileTarget("./src/app.tsx#L15C2")).toEqual({ path: "src/app.tsx", line: 15 });
    expect(inlineCodeFileTarget("Dockerfile")).toEqual({ path: "Dockerfile", line: null });
    expect(inlineCodeFileTarget(".gitignore")).toEqual({ path: ".gitignore", line: null });
    expect(inlineCodeFileTarget(".env.example")).toEqual({ path: ".env.example", line: null });
    expect(inlineCodeFileTarget("src/main.c")).toEqual({ path: "src/main.c", line: null });
    expect(inlineCodeFileTarget("main.c:12")).toEqual({ path: "main.c", line: 12 });
    expect(inlineCodeFileTarget("src/app.ts:10-25")).toEqual({ path: "src/app.ts", line: 10 });
    expect(inlineCodeFileTarget("src/app.ts#L10-L25")).toEqual({ path: "src/app.ts", line: 10 });
    expect(inlineCodeFileTarget("src/app.ts#L10C2-L25C8")).toEqual({ path: "src/app.ts", line: 10 });
  });

  it("confines absolute paths and file:// URLs to cwd", () => {
    expect(inlineCodeFileTarget("/repo/src/app.ts:9", "/repo")).toEqual({ path: "src/app.ts", line: 9 });
    expect(inlineCodeFileTarget("file:///repo/README.md#L4", "/repo")).toEqual({ path: "README.md", line: 4 });
    expect(inlineCodeFileTarget("/etc/passwd", "/repo")).toBeNull();
    expect(inlineCodeFileTarget("/var/log/app.log", "/repo")).toBeNull();
    expect(inlineCodeFileTarget("/repo/src/app.ts")).toBeNull();
    expect(inlineCodeFileTarget("file:///etc/passwd", "/repo")).toBeNull();
    expect(inlineCodeFileTarget("//evil/share/a.ts", "/repo")).toBeNull();
  });

  it("rejects non-file code expressions, flags, versions, traversal, and single-letter prose", () => {
    expect(inlineCodeFileTarget("")).toBeNull();
    expect(inlineCodeFileTarget("cancelled")).toBeNull();
    expect(inlineCodeFileTarget("v1.2.3")).toBeNull();
    expect(inlineCodeFileTarget("wasm-tools@latest")).toBeNull();
    expect(inlineCodeFileTarget("@scope/pkg.ts")).toBeNull();
    expect(inlineCodeFileTarget("--config=a.json")).toBeNull();
    expect(inlineCodeFileTarget("foo.bar()")).toBeNull();
    expect(inlineCodeFileTarget("src/a.ts && rm -rf")).toBeNull();
    expect(inlineCodeFileTarget("a.c")).toBeNull();
    expect(inlineCodeFileTarget("x.h")).toBeNull();
    expect(inlineCodeFileTarget(".secret.json")).toBeNull();
    expect(inlineCodeFileTarget("...md")).toBeNull();
    expect(inlineCodeFileTarget("src/a.ts#section")).toBeNull();
    expect(inlineCodeFileTarget("../secret.ts")).toBeNull();
    expect(inlineCodeFileTarget("src/a.ts:0")).toBeNull();
    expect(inlineCodeFileTarget("https://example.com/a.ts")).toBeNull();
  });
});
