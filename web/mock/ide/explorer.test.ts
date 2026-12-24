import { afterEach, describe, expect, it, vi } from "vitest";
import type { FileContent } from "../../src/api/types.ts";
import { checkoutApi, codeRoots } from "../../src/features/ide/api.ts";
import type { CheckoutSearchResults } from "../../src/generated/CheckoutSearchResults.ts";
import type { ExplorerFile } from "../../src/generated/ExplorerFile.ts";
import type { ExplorerTree } from "../../src/generated/ExplorerTree.ts";
import type { ExplorerWorktrees } from "../../src/generated/ExplorerWorktrees.ts";
import type { FileDiff } from "../../src/generated/FileDiff.ts";
import type { TerminalInfo } from "../../src/generated/TerminalInfo.ts";
import type { TerminalScrollback } from "../../src/generated/TerminalScrollback.ts";
import { installMockFetch } from "../../src/test-support.ts";
import { createMockApi } from "../api.ts";
import { MAX_FULL_READ_BYTES, MAX_HITS, MAX_READ_BYTES } from "./checkoutFiles.ts";

const MAIN = "/api/projects/p-app/worktrees/p-app-main";
const MAIN_REV = "checkout_revision=mock-p-app-main";
const APPROVAL = "/api/projects/p-app/worktrees/p-app-approval";
const APPROVAL_REV = "checkout_revision=mock-p-app-approval";
const LOCKED = "/api/projects/p-app/worktrees/p-app-locked";
const LOCKED_REV = "checkout_revision=mock-p-app-locked";

describe("mock Code checkout parity", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("keeps primary p-app-main editable while preserving running-thread and locked checkouts", () => {
    const api = createMockApi();
    const res = api.handle("GET", "/api/projects/p-app/worktrees");
    expect(res.status).toBe(200);
    const { worktrees } = res.body as ExplorerWorktrees;
    const main = worktrees.find((row) => row.id === "p-app-main")!;
    const approval = worktrees.find((row) => row.id === "p-app-approval")!;
    const locked = worktrees.find((row) => row.id === "p-app-locked")!;
    const gone = worktrees.find((row) => row.id === "p-app-gone")!;

    expect(main.read_only).toBe(false);
    expect(main.threads.some((thread) => thread.running)).toBe(false);
    expect(main.threads.some((thread) => thread.id === "t-done")).toBe(true);
    expect(main.checkout_revision).toBe("mock-p-app-main");

    expect(approval.threads.some((thread) => thread.id === "t-approval" && thread.running)).toBe(true);
    expect(locked.read_only).toBe(true);
    expect(locked.read_only_reason).toBe("locked");
    expect(gone.read_only_reason).toBe("missing");
    expect(gone.checkout_revision).toBeUndefined();
  });

  it("returns max_bytes and accurate read_only on GET files/content and persists PUT saves with 409 conflict checks", () => {
    const api = createMockApi();

    const read = api.handle("GET", `${MAIN}/files/content?path=README.md&${MAIN_REV}`);
    expect(read.status).toBe(200);
    const initial = read.body as FileContent;
    expect(initial.max_bytes).toBe(MAX_READ_BYTES);
    expect(initial.read_only).toBe(false);
    expect(initial.binary).toBe(false);
    expect(initial.truncated).toBe(false);
    expect(initial.content).toContain("// main");

    const fullRead = api.handle("GET", `${MAIN}/files/content?path=README.md&full=true&${MAIN_REV}`);
    expect((fullRead.body as FileContent).max_bytes).toBe(MAX_FULL_READ_BYTES);

    const lockedRead = api.handle("GET", `${LOCKED}/files/content?path=README.md&${LOCKED_REV}`);
    expect((lockedRead.body as FileContent).read_only).toBe(true);

    const approvalRead = api.handle("GET", `${APPROVAL}/files/content?path=README.md&${APPROVAL_REV}`);
    expect((approvalRead.body as FileContent).read_only).toBe(true);

    const binaryRead = api.handle("GET", `${MAIN}/files/content?path=src/renders/frame-0001.png&${MAIN_REV}`);
    expect(binaryRead.status).toBe(200);
    expect((binaryRead.body as FileContent).binary).toBe(true);

    // Save with current revision succeeds and bumps revision.
    const saved = api.handle("PUT", `${MAIN}/files/content?${MAIN_REV}`, {
      path: "README.md",
      content: "# Updated README\n",
      base_revision: initial.revision,
    });
    expect(saved.status).toBe(200);
    const updated = saved.body as FileContent;
    expect(updated.content).toBe("# Updated README\n");
    expect(updated.revision).not.toBe(initial.revision);
    expect(updated.size).toBe("# Updated README\n".length);
    expect(updated.max_bytes).toBe(MAX_FULL_READ_BYTES);

    // Re-reading reflects saved content, while other checkouts remain isolated.
    expect((api.handle("GET", `${MAIN}/files/content?path=README.md&${MAIN_REV}`).body as FileContent).content).toBe(
      "# Updated README\n",
    );
    expect(
      (api.handle("GET", `${APPROVAL}/files/content?path=README.md&${APPROVAL_REV}`).body as FileContent).content,
    ).toContain("// approval-timeout");

    // Stale base_revision returns 409 file_conflict with current revision detail.
    const conflict = api.handle("PUT", `${MAIN}/files/content?${MAIN_REV}`, {
      path: "README.md",
      content: "stale edit",
      base_revision: initial.revision,
    });
    expect(conflict).toEqual({
      status: 409,
      body: { code: "file_conflict", message: "The file changed on disk.", detail: { revision: updated.revision } },
    });

    // Locked checkout refuses writes.
    expect(
      api.handle("PUT", `${LOCKED}/files/content?${LOCKED_REV}`, {
        path: "README.md",
        content: "blocked",
        base_revision: (lockedRead.body as FileContent).revision,
      }).status,
    ).toBe(403);

    // Missing or stale checkout_revision returns 404 not_found (matching checkout.rs).
    expect(api.handle("GET", `${MAIN}/files/content?path=README.md&checkout_revision=stale`)).toEqual({
      status: 404,
      body: { code: "not_found", message: "Checkout not found." },
    });
    expect(api.handle("GET", `${MAIN}/files/content?path=README.md`).status).toBe(404);

    // Reset discards saved edits.
    api.reset();
    expect((api.handle("GET", `${MAIN}/files/content?path=README.md&${MAIN_REV}`).body as FileContent).content).toContain(
      "// main",
    );
  });

  it("supports create_file, create_directory, move (file & folder), and delete via POST file-actions", () => {
    const api = createMockApi();

    expect(api.handle("POST", `${MAIN}/file-actions?${MAIN_REV}`, { action: "create_directory", path: "notes" })).toEqual({
      status: 204,
    });
    expect(
      api.handle("POST", `${MAIN}/file-actions?${MAIN_REV}`, { action: "create_file", path: "notes/todo.md" }),
    ).toEqual({ status: 204 });

    const created = api.handle("GET", `${MAIN}/files/content?path=notes/todo.md&${MAIN_REV}`);
    expect(created.status).toBe(200);
    expect((created.body as FileContent).content).toBe("");

    // Rename file inside folder.
    expect(
      api.handle("POST", `${MAIN}/file-actions?${MAIN_REV}`, {
        action: "move",
        path: "notes/todo.md",
        destination: "notes/tasks.md",
      }),
    ).toEqual({ status: 204 });
    expect(api.handle("GET", `${MAIN}/files/content?path=notes/todo.md&${MAIN_REV}`).status).toBe(404);
    expect(api.handle("GET", `${MAIN}/files/content?path=notes/tasks.md&${MAIN_REV}`).status).toBe(200);

    // Move folder with nested file, and reject moving folder into itself.
    expect(
      api.handle("POST", `${MAIN}/file-actions?${MAIN_REV}`, {
        action: "move",
        path: "notes",
        destination: "notes/nested",
      }).status,
    ).toBe(400);
    expect(
      api.handle("POST", `${MAIN}/file-actions?${MAIN_REV}`, {
        action: "move",
        path: "notes",
        destination: "archive",
      }),
    ).toEqual({ status: 204 });
    expect(api.handle("GET", `${MAIN}/files/content?path=archive/tasks.md&${MAIN_REV}`).status).toBe(200);

    // Non-empty folder cannot be deleted until its file is removed.
    expect(api.handle("POST", `${MAIN}/file-actions?${MAIN_REV}`, { action: "delete", path: "archive" }).status).toBe(
      400,
    );
    expect(
      api.handle("POST", `${MAIN}/file-actions?${MAIN_REV}`, { action: "delete", path: "archive/tasks.md" }),
    ).toEqual({ status: 204 });
    expect(api.handle("POST", `${MAIN}/file-actions?${MAIN_REV}`, { action: "delete", path: "archive" })).toEqual({
      status: 204,
    });
    const rootTree = api.handle("GET", `${MAIN}/tree?path=&${MAIN_REV}`).body as ExplorerTree;
    expect(rootTree.entries.some((entry) => entry.path === "archive")).toBe(false);

    // Locked checkout refuses file actions.
    expect(
      api.handle("POST", `${LOCKED}/file-actions?${LOCKED_REV}`, { action: "create_file", path: "blocked.md" }).status,
    ).toBe(403);
  });

  it("supports both filename and content search on GET files/search", () => {
    const api = createMockApi();

    // Filename search (content=0 and omitted) returns line: 0 and empty text.
    const byName = api.handle("GET", `${MAIN}/files/search?q=redirect&content=0&${MAIN_REV}`);
    expect(byName.status).toBe(200);
    const nameResults = byName.body as CheckoutSearchResults;
    expect(nameResults.truncated).toBe(false);
    expect(nameResults.hits.map((hit) => hit.path)).toEqual(["src/auth/redirect.test.ts", "src/auth/redirect.ts"]);
    expect(nameResults.hits.every((hit) => hit.line === 0 && hit.text === "")).toBe(true);

    // Filename search when query matches > MAX_HITS reports truncated: true.
    const capped = api.handle("GET", `${MAIN}/files/search?q=frame-&${MAIN_REV}`).body as CheckoutSearchResults;
    expect(capped.hits).toHaveLength(MAX_HITS);
    expect(capped.truncated).toBe(true);

    // Content search (content=1 and content=true) finds matching lines with 1-based line numbers.
    const byContent = api.handle("GET", `${MAIN}/files/search?q=stale_owner&content=1&${MAIN_REV}`);
    expect(byContent.status).toBe(200);
    const contentResults = byContent.body as CheckoutSearchResults;
    expect(contentResults.truncated).toBe(false);
    expect(contentResults.hits).toEqual([
      {
        path: "crates/orbyn-core/src/runs/owner/fencing/compare_and_set_previous_state_transition.rs",
        line: 15,
        text: '        return Err("stale_owner");',
      },
    ]);

    // Empty query returns empty results cleanly.
    expect(api.handle("GET", `${MAIN}/files/search?q=&content=true&${MAIN_REV}`)).toEqual({
      status: 200,
      body: { hits: [], truncated: false },
    });
  });

  it("returns 204 on POST stage and updates staged vs worktree diffs", async () => {
    const api = createMockApi();
    const res = api.handle("POST", `${MAIN}/stage?${MAIN_REV}`, { path: "README.md", staged: true });
    expect(res).toEqual({ status: 204 });
    expect(res.body).toBeUndefined();

    const staged = api.handle("GET", `${MAIN}/diff?scope=staged&${MAIN_REV}`).body as FileDiff[];
    const worktree = api.handle("GET", `${MAIN}/diff?scope=worktree&${MAIN_REV}`).body as FileDiff[];
    expect(staged.some((file) => file.path === "README.md")).toBe(true);
    expect(worktree.some((file) => file.path === "README.md")).toBe(false);

    // Verify 204 works cleanly through real Fetch + checkoutApi().stage().
    installMockFetch();
    const roots = await codeRoots("p-app");
    const main = roots.worktrees.find((row) => row.id === "p-app-main")!;
    const checkout = checkoutApi({ projectId: "p-app", worktreeId: main.id, revision: main.checkout_revision! });
    await expect(checkout.stage({ path: "README.md", staged: true })).resolves.toBeUndefined();
  });

  it("supports all 5 checkout terminal HTTP routes and resets cleanly", async () => {
    const api = createMockApi();

    expect(api.handle("GET", `${MAIN}/terminals?${MAIN_REV}`)).toEqual({ status: 200, body: [] });

    const opened = api.handle("POST", `${MAIN}/terminals?${MAIN_REV}`, { title: "cargo" });
    expect(opened.status).toBe(201);
    const first = opened.body as TerminalInfo;
    expect(first.title).toBe("cargo");
    expect(first.alive).toBe(true);

    const split = api.handle("POST", `${MAIN}/terminals?${MAIN_REV}`, {
      split_of: first.id,
      direction: "horizontal",
    });
    expect(split.status).toBe(201);
    const second = split.body as TerminalInfo;
    expect(second.group).toBe(first.group);
    expect(second.direction).toBe("horizontal");

    expect(api.handle("POST", `${MAIN}/terminals?${MAIN_REV}`, { split_of: "missing" }).status).toBe(404);
    expect(api.handle("POST", `${LOCKED}/terminals?${LOCKED_REV}`, {}).status).toBe(403);

    const renamed = api.handle("PATCH", `${MAIN}/terminals/${first.id}?${MAIN_REV}`, { title: "tests" });
    expect(renamed.status).toBe(200);
    expect((renamed.body as TerminalInfo).title).toBe("tests");

    const scroll = api.handle("GET", `${MAIN}/terminals/${first.id}/scrollback?${MAIN_REV}`);
    expect(scroll.status).toBe(200);
    expect((scroll.body as TerminalScrollback).text).toContain("orbyn-engineering-app");

    expect(api.handle("DELETE", `${MAIN}/terminals/${first.id}?${MAIN_REV}`)).toEqual({ status: 204 });
    const remaining = api.handle("GET", `${MAIN}/terminals?${MAIN_REV}`).body as TerminalInfo[];
    expect(remaining.map((term) => term.id)).toEqual([second.id]);
    expect(api.handle("DELETE", `${MAIN}/terminals/${first.id}?${MAIN_REV}`).status).toBe(404);

    // Other worktrees stay isolated and reset clears all terminals.
    expect(api.handle("GET", `${APPROVAL}/terminals?${APPROVAL_REV}`).body).toEqual([]);
    api.reset();
    expect(api.handle("GET", `${MAIN}/terminals?${MAIN_REV}`).body).toEqual([]);

    // Verify full client round-trip via checkoutApi + installMockFetch.
    installMockFetch();
    const roots = await codeRoots("p-app");
    const main = roots.worktrees.find((row) => row.id === "p-app-main")!;
    const checkout = checkoutApi({ projectId: "p-app", worktreeId: main.id, revision: main.checkout_revision! });
    const created = await checkout.openTerminal({ title: "shell" });
    expect(created.title).toBe("shell");
    expect((await checkout.renameTerminal(created.id, { title: "dev" })).title).toBe("dev");
    expect((await checkout.scrollback(created.id)).text).toContain("orbyn-engineering-app");
    await expect(checkout.closeTerminal(created.id)).resolves.toBeUndefined();
    expect(await checkout.terminals()).toEqual([]);
  });

  it("aligns t-done mock thread file links with the p-app-main mock checkout store and tree", () => {
    const api = createMockApi();
    const path = "crates/orbyn-core/src/runs/owner/fencing/compare_and_set_previous_state_transition.rs";

    const resolved = api.handle("POST", "/api/threads/t-done/paths/resolve", {
      cwd: "/Users/dev/code/orbyn-engineering-app",
      path,
      basis: "thread",
    });
    expect(resolved.status).toBe(200);
    expect((resolved.body as { checkout_path: string }).checkout_path).toBe(path);

    const content = api.handle("GET", `${MAIN}/files/content?path=${encodeURIComponent(path)}&${MAIN_REV}`);
    expect(content.status).toBe(200);
    const file = content.body as FileContent;
    expect(file.path).toBe(path);
    expect(file.read_only).toBe(false);
    expect(file.content).toContain("pub fn compare_and_set_previous_state_transition");

    const fencingTree = api.handle(
      "GET",
      `${MAIN}/tree?path=${encodeURIComponent("crates/orbyn-core/src/runs/owner/fencing")}&${MAIN_REV}`,
    );
    expect(fencingTree.status).toBe(200);
    expect((fencingTree.body as ExplorerTree).entries.map((entry) => entry.path)).toContain(path);
  });

  it("enforces 403 folder_untrusted, 404 missing/stale checkout_revision, and 400 non-Git diff/stage", () => {
    const api = createMockApi();
    const UNTRUSTED = "/api/projects/p-new/worktrees/p-new-folder";
    const UNTRUSTED_REV = "checkout_revision=mock-p-new-folder";

    // Legacy worktrees listing stays accessible before trust.
    expect(api.handle("GET", "/api/projects/p-new/worktrees").status).toBe(200);

    // Every CodeCheckout route refuses untrusted projects with 403 folder_untrusted.
    for (const [method, url, body] of [
      ["GET", `${UNTRUSTED}/files/content?path=index.html&${UNTRUSTED_REV}`, undefined],
      ["PUT", `${UNTRUSTED}/files/content?${UNTRUSTED_REV}`, { path: "index.html", content: "x", base_revision: null }],
      ["GET", `${UNTRUSTED}/files/search?q=index&${UNTRUSTED_REV}`, undefined],
      ["GET", `${UNTRUSTED}/diff?scope=worktree&${UNTRUSTED_REV}`, undefined],
      ["POST", `${UNTRUSTED}/stage?${UNTRUSTED_REV}`, { path: "index.html", staged: true }],
      ["GET", `${UNTRUSTED}/terminals?${UNTRUSTED_REV}`, undefined],
      ["POST", `${UNTRUSTED}/terminals?${UNTRUSTED_REV}`, {}],
      ["GET", `${UNTRUSTED}/tree?path=&${UNTRUSTED_REV}`, undefined],
      ["POST", `${UNTRUSTED}/file-actions?${UNTRUSTED_REV}`, { action: "create_file", path: "a.txt" }],
      ["POST", `${UNTRUSTED}/file-actions`, { action: "create_file", path: "a.txt" }],
    ] as const) {
      expect(api.handle(method, url, body), `${method} ${url}`).toMatchObject({
        status: 403,
        body: { code: "folder_untrusted" },
      });
    }

    // Once trusted, non-Git diff and stage return 400 invalid_input (matching checkout.rs).
    expect(api.handle("POST", "/api/projects/p-new/trust").status).toBe(200);
    expect(api.handle("GET", `${UNTRUSTED}/diff?scope=worktree&${UNTRUSTED_REV}`)).toEqual({
      status: 400,
      body: { code: "invalid_input", message: "Open a Git checkout to use source control." },
    });
    expect(api.handle("POST", `${UNTRUSTED}/stage?${UNTRUSTED_REV}`, { path: "index.html", staged: true })).toEqual({
      status: 400,
      body: { code: "invalid_input", message: "Open a Git checkout to use source control." },
    });

    // Missing or stale checkout_revision returns 404 not_found across all checkout.rs routes.
    for (const [method, url, body] of [
      ["GET", `${MAIN}/files/search?q=README`, undefined],
      ["GET", `${MAIN}/diff?scope=worktree`, undefined],
      ["POST", `${MAIN}/stage`, { path: "README.md", staged: true }],
      ["GET", `${MAIN}/terminals`, undefined],
      ["POST", `${MAIN}/terminals`, {}],
      ["GET", `${MAIN}/tree?path=&checkout_revision=stale`, undefined],
      ["POST", `${MAIN}/file-actions?checkout_revision=stale`, { action: "create_file", path: "x.txt" }],
    ] as const) {
      expect(api.handle(method, url, body).status, `${method} ${url}`).toBe(404);
    }
  });

  it("validates paths strictly, returns 404 for missing tree dirs, and matches legacy/binary/repo_id parity", () => {
    const api = createMockApi();

    for (const bad of ["../secret", ".GIT/config", "src/.git/hooks", "src/bad\u0007.rs", "src/bad\n.rs", "a".repeat(4097)]) {
      const q = encodeURIComponent(bad);
      expect(api.handle("GET", `${MAIN}/files/content?path=${q}&${MAIN_REV}`).status, `content ${bad}`).toBe(400);
      expect(api.handle("GET", `${MAIN}/file?path=${q}`).status, `legacy file ${bad}`).toBe(400);
      expect(api.handle("GET", `${MAIN}/tree?path=${q}&${MAIN_REV}`).status, `tree ${bad}`).toBe(400);
      expect(
        api.handle("POST", `${MAIN}/file-actions?${MAIN_REV}`, { action: "create_file", path: bad }).status,
        `action ${bad}`,
      ).toBe(400);
    }

    // Missing directory in tree returns 404 not_found.
    expect(api.handle("GET", `${MAIN}/tree?path=does/not/exist&${MAIN_REV}`).status).toBe(404);

    // Legacy /file returns 404 for deleted files and revision: null for binary files.
    expect(api.handle("GET", `${MAIN}/file?path=src/auth/legacy.ts`).status).toBe(404);
    const legacyBinary = api.handle("GET", `${MAIN}/file?path=src/renders/frame-0001.png`);
    expect(legacyBinary.status).toBe(200);
    expect((legacyBinary.body as ExplorerFile).revision).toBeNull();
    expect((legacyBinary.body as ExplorerFile).kind).toBe("binary");

    // Brand-new empty file starts binary: false and size: 0 regardless of extension.
    expect(
      api.handle("POST", `${MAIN}/file-actions?${MAIN_REV}`, { action: "create_file", path: "empty.png" }),
    ).toEqual({ status: 204 });
    const emptyPng = api.handle("GET", `${MAIN}/files/content?path=empty.png&${MAIN_REV}`).body as FileContent;
    expect(emptyPng.binary).toBe(false);
    expect(emptyPng.size).toBe(0);

    // Per-repo_id store isolation and save repo_id mismatch rejection.
    const repoARead = api.handle("GET", `${MAIN}/files/content?path=README.md&repo_id=repo-a&${MAIN_REV}`)
      .body as FileContent;
    expect(
      api.handle("PUT", `${MAIN}/files/content?repo_id=repo-a&${MAIN_REV}`, {
        path: "README.md",
        content: "wrong repo",
        base_revision: repoARead.revision,
        repo_id: "repo-b",
      }),
    ).toEqual({
      status: 400,
      body: { code: "invalid_input", message: "The edit names another repository." },
    });
    expect(
      api.handle("PUT", `${MAIN}/files/content?repo_id=repo-a&${MAIN_REV}`, {
        path: "README.md",
        content: "repo-a only",
        base_revision: repoARead.revision,
        repo_id: "repo-a",
      }).status,
    ).toBe(200);
    expect(
      (api.handle("GET", `${MAIN}/files/content?path=README.md&${MAIN_REV}`).body as FileContent).content,
    ).toContain("// main");
  });
});
