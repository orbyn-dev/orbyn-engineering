import { afterEach, expect, it, vi } from "vitest";
import { serviceUrl } from "../../../api/origin";
import {
  clearReconnectDrafts,
  forget,
  forgetReconnectDrafts,
  previousMode,
  previousSelection,
  previousView,
  purgeExpiredReconnectDrafts,
  RECONNECT_DRAFT_TTL_MS,
  remember,
  safeDraft,
  saveReconnectDrafts,
  saveView,
  stageForgetReconnectDrafts,
  stageReconnectDrafts,
  takeReconnectDrafts,
} from "./codeRecovery";
import { rootKey, type Document } from "./codeSession";
import type { FileContent } from "../../../api/types";

const root = { projectId: "project", repoId: "repo", worktreeId: "checkout", revision: "revision" };
function edited(path: string, text: string, content = "base"): Document {
  const file: FileContent = { path, content, revision: "original", read_only: false,
    binary: false, truncated: false, size: content.length, max_bytes: 1_024 };
  return { file, text, pinned: true };
}
function clean(path: string, content = "base"): Document {
  return edited(path, content, content);
}
afterEach(() => {
  sessionStorage.clear();
  vi.unstubAllGlobals();
});

it("restores only the captured folder, root identity, editor position and pending text", () => {
  const selection = { project: root.projectId, repo: root.repoId, worktree: root.worktreeId, revision: root.revision };
  remember("root", selection);
  const view = { docs: [edited("src/app.ts", "pending")], active: "src/app.ts", second: null, width: 252, tool: null, terminal: true };
  expect(saveView(rootKey(root), view, new Map([["src/app.ts", { line: 7, column: 5 }]]))).toBe(true);
  expect(previousSelection()).toEqual(selection);
  expect(previousView(rootKey(root))?.tabs).toEqual([{ path: "src/app.ts", text: "pending", base: "original", point: { line: 7, column: 5 } }]);
  expect(previousView(rootKey({ ...root, revision: "replacement" }))).toBeNull();
  expect(previousView(rootKey({ ...root, repoId: "another" }))).toBeNull();
});

it("keeps credential file draft contents, sensitive text and oversized buffers out of recovery while preserving tab restore", () => {
  for (const path of [".env", ".env.local", "keys/client.pem", "certs/server.key", ".ssh/id_rsa", "nested/credentials.json"]) {
    expect(safeDraft(path, "private text")).toBe(false);
  }
  expect(safeDraft("config.ts", "TOKEN = 'test-value'")).toBe(false);
  expect(safeDraft("big.txt", "x".repeat(131073))).toBe(false);
  const view = { docs: [edited(".env", "private text")], active: ".env", second: null, width: 252, tool: null, terminal: false };
  expect(saveView(rootKey(root), view, new Map())).toBe(false);
  // Clean tab metadata is preserved while secret draft text is never stored.
  expect(previousView(rootKey(root))).toMatchObject({ tabs: [{ path: ".env" }], active: ".env" });
  expect(JSON.stringify(sessionStorage)).not.toContain("private text");
});

it("leaves prefixed credentials in memory, including when only the baseline contains one", () => {
  const docs = [
    "const SERVICE_API_KEY = 'synthetic'",
    "DATABASE_PASSWORD=synthetic",
    "export DEPLOY_TOKEN=synthetic",
    '{ "clientSecret": "synthetic" }',
    "awsAccessKeyId: synthetic",
    "const authToken = 'synthetic'",
  ].map((text, i) => edited("config-" + i + ".ts", text));
  const baseline = edited("settings.ts", "new value");
  baseline.file.content = "export DEPLOY_TOKEN=synthetic";
  const view = { docs: [...docs, baseline], active: null, second: null, width: 252, tool: null, terminal: false };
  expect(saveView(rootKey(root), view, new Map())).toBe(false);
  expect(previousView(rootKey(root))?.tabs).toEqual(view.docs.map(({ file }) => ({ path: file.path })));
  expect(JSON.stringify(sessionStorage)).not.toContain("synthetic");
  expect(safeDraft("config.ts", "const compass = 'north'")).toBe(true);
});

it("recovers tabs, cursors, selection, mode and drafts across two different ephemeral serviceUrl ports", () => {
  const realLocation = window.location;
  const mockDesktopLocation = (port: number) => ({
    ...realLocation,
    protocol: "tauri:",
    hostname: "localhost",
    port: "",
    origin: "tauri://localhost",
    href: `tauri://localhost/?service_origin=http://127.0.0.1:${port}`,
    search: `?service_origin=http://127.0.0.1:${port}`,
  });

  // Daemon launch #1 on ephemeral port 41234
  vi.stubGlobal("location", mockDesktopLocation(41234));
  expect(serviceUrl("/")).toBe("http://127.0.0.1:41234/");
  const selection = { project: root.projectId, repo: root.repoId, worktree: root.worktreeId, revision: root.revision };
  remember("root", selection);
  remember("mode", "ide");
  const view = {
    docs: [edited("src/app.ts", "survives port change"), clean("README.md")],
    active: "src/app.ts",
    second: "README.md",
    width: 280,
    tool: "Search" as const,
    terminal: true,
  };
  expect(saveView(rootKey(root), view, new Map([["src/app.ts", { line: 12, column: 4 }]]))).toBe(true);

  // Daemon restart #2 on a completely different ephemeral port 52345
  vi.stubGlobal("location", mockDesktopLocation(52345));
  expect(serviceUrl("/")).toBe("http://127.0.0.1:52345/");
  expect(previousSelection()).toEqual(selection);
  expect(previousMode()).toBe("ide");
  expect(previousView(rootKey(root))).toEqual({
    tabs: [
      { path: "src/app.ts", text: "survives port change", base: "original", point: { line: 12, column: 4 } },
      { path: "README.md" },
    ],
    active: "src/app.ts",
    second: "README.md",
    width: 280,
    tool: "Search",
    terminal: true,
  });
});

it("preserves dotfiles and legitimate token/secret source files in clean and dirty tab recovery", () => {
  const paths = [
    ".gitignore",
    ".github/workflows/ci.yml",
    ".eslintrc",
    "src/styles/tokens.css",
    "src/api/token.ts",
    "src/secrets.test.ts",
  ];
  for (const path of paths) {
    expect(safeDraft(path, "export const value = 1;")).toBe(true);
  }
  const cleanView = {
    docs: paths.map(path => clean(path)),
    active: ".github/workflows/ci.yml",
    second: "src/styles/tokens.css",
    width: 252,
    tool: "Explorer" as const,
    terminal: false,
  };
  expect(saveView(rootKey(root), cleanView, new Map([[".gitignore", { line: 3, column: 2 }]]))).toBe(true);
  expect(previousView(rootKey(root))).toMatchObject({
    active: ".github/workflows/ci.yml",
    second: "src/styles/tokens.css",
    tabs: [
      { path: ".gitignore", point: { line: 3, column: 2 } },
      { path: ".github/workflows/ci.yml" },
      { path: ".eslintrc" },
      { path: "src/styles/tokens.css" },
      { path: "src/api/token.ts" },
      { path: "src/secrets.test.ts" },
    ],
  });

  const dirtyView = {
    docs: [
      edited(".gitignore", "dist/\n"),
      edited(".github/workflows/ci.yml", "name: CI\n"),
      edited("src/styles/tokens.css", ":root { --accent: blue; }"),
      edited("src/api/token.ts", "export function readHeader() { return null; }"),
    ],
    active: "src/api/token.ts",
    second: null,
    width: 252,
    tool: "Explorer" as const,
    terminal: false,
  };
  expect(saveView(rootKey(root), dirtyView, new Map())).toBe(true);
  expect(previousView(rootKey(root))?.tabs).toEqual([
    { path: ".gitignore", text: "dist/\n", base: "original" },
    { path: ".github/workflows/ci.yml", text: "name: CI\n", base: "original" },
    { path: "src/styles/tokens.css", text: ":root { --accent: blue; }", base: "original" },
    { path: "src/api/token.ts", text: "export function readHeader() { return null; }", base: "original" },
  ]);
});

it("stores and consumes all staged reconnect drafts without truncating past 20 files", () => {
  const id = rootKey(root);
  const many = Array.from({ length: 25 }, (_, i) => ({
    path: i === 0 ? ".env" : `src/file-${i}.ts`,
    text: `draft-${i}`,
    base: `rev-${i}`,
  }));
  expect(saveReconnectDrafts({ [id]: many })).toBe(true);
  expect(takeReconnectDrafts(id)).toEqual(many);
  expect(takeReconnectDrafts(id)).toEqual([]);
  clearReconnectDrafts();
});

it("purges expired reconnect drafts after TTL and removes staged drafts on forget(id)", () => {
  const idA = rootKey(root);
  const idB = rootKey({ ...root, worktreeId: "other" });
  const now = 1_700_000_000_000;

  // forget(idA) removes only idA's staged drafts while keeping idB's intact.
  expect(saveReconnectDrafts({
    [idA]: [{ path: ".env", text: "SECRET=1", base: "r1" }],
    [idB]: [{ path: "b.ts", text: "keep", base: "r2" }],
  })).toBe(true);
  forget(idA);
  expect(takeReconnectDrafts(idA)).toEqual([]);
  expect(takeReconnectDrafts(idB)).toEqual([{ path: "b.ts", text: "keep", base: "r2" }]);
  expect(sessionStorage.getItem("orbyn:code-reconnect-drafts:v1")).toBeNull();

  // Expired envelopes (> 5 min TTL) are automatically purged on takeReconnectDrafts and recovery loads.
  expect(saveReconnectDrafts({ [idA]: [{ path: ".env", text: "EXPIRED_SECRET=1", base: "r1" }] }, now)).toBe(true);
  expect(takeReconnectDrafts(idA, now + RECONNECT_DRAFT_TTL_MS + 1)).toEqual([]);
  expect(sessionStorage.getItem("orbyn:code-reconnect-drafts:v1")).toBeNull();

  // Opportunistic purge via previousView() removes stale expired envelopes even for unrelated checkouts.
  const expiredAt = Date.now() - RECONNECT_DRAFT_TTL_MS - 1_000;
  expect(saveReconnectDrafts({ [idA]: [{ path: ".env", text: "STALE=1", base: "r1" }] }, expiredAt)).toBe(true);
  expect(previousView(idB)).toBeNull();
  expect(sessionStorage.getItem("orbyn:code-reconnect-drafts:v1")).toBeNull();
});

it("preserves unopened oversized drafts across a second handoff with their original expiry", () => {
  const idA = rootKey(root);
  const idB = rootKey({ ...root, worktreeId: "other" });
  const t0 = 1_700_000_000_000;
  const oversizedText = "x".repeat(131_073);

  // Confirm B is excluded from ordinary saveView persistence.
  expect(saveView(idB, { docs: [edited("huge.txt", oversizedText)], active: "huge.txt", second: null, width: 252, tool: null, terminal: false }, new Map())).toBe(false);
  expect(previousView(idB)?.tabs).toEqual([{ path: "huge.txt" }]);

  // Stage A & B -> consume A -> stage updated A before B's 5-min expiry -> B survives up to t0 + TTL.
  expect(saveReconnectDrafts({
    [idA]: [{ path: "a.ts", text: "first", base: "r1" }],
    [idB]: [{ path: "huge.txt", text: oversizedText, base: "r2" }],
  }, t0)).toBe(true);
  expect(takeReconnectDrafts(idA, t0 + 60_000)).toEqual([{ path: "a.ts", text: "first", base: "r1" }]);
  expect(saveReconnectDrafts({ [idA]: [{ path: "a.ts", text: "updated", base: "r1" }] }, t0 + 120_000)).toBe(true);
  purgeExpiredReconnectDrafts(t0 + RECONNECT_DRAFT_TTL_MS);
  expect(takeReconnectDrafts(idB, t0 + RECONNECT_DRAFT_TTL_MS)).toEqual([{ path: "huge.txt", text: oversizedText, base: "r2" }]);

  // Repeat to verify B expires strictly after its own 5-min window while newer A remains valid.
  expect(saveReconnectDrafts({
    [idA]: [{ path: "a.ts", text: "first", base: "r1" }],
    [idB]: [{ path: "huge.txt", text: oversizedText, base: "r2" }],
  }, t0)).toBe(true);
  expect(takeReconnectDrafts(idA, t0 + 60_000)).toEqual([{ path: "a.ts", text: "first", base: "r1" }]);
  expect(saveReconnectDrafts({ [idA]: [{ path: "a.ts", text: "updated", base: "r1" }] }, t0 + 120_000)).toBe(true);
  expect(takeReconnectDrafts(idB, t0 + RECONNECT_DRAFT_TTL_MS + 1)).toEqual([]);
  expect(takeReconnectDrafts(idA, t0 + RECONNECT_DRAFT_TTL_MS + 1)).toEqual([{ path: "a.ts", text: "updated", base: "r1" }]);
});

it("supports legacy envelope timestamps and prunes invalid per-root entries without dropping valid ones", () => {
  const idA = rootKey(root);
  const idB = rootKey({ ...root, worktreeId: "other" });
  const t0 = 1_700_000_000_000;

  sessionStorage.setItem("orbyn:code-reconnect-drafts:v1", JSON.stringify({
    savedAt: t0,
    drafts: {
      [idA]: [{ path: "a.ts", text: "legacy-a", base: "r1" }],
      [idB]: [{ path: "b.ts", text: "legacy-b", base: "r2" }],
    },
  }));
  expect(takeReconnectDrafts(idA, t0 + 10_000)).toEqual([{ path: "a.ts", text: "legacy-a", base: "r1" }]);
  expect(saveReconnectDrafts({ [idA]: [{ path: "a.ts", text: "fresh-a", base: "r1" }] }, t0 + 100_000)).toBe(true);
  // B keeps legacy t0 expiry while A keeps t0 + 100_000 expiry.
  expect(takeReconnectDrafts(idB, t0 + RECONNECT_DRAFT_TTL_MS + 1)).toEqual([]);
  expect(takeReconnectDrafts(idA, t0 + RECONNECT_DRAFT_TTL_MS + 1)).toEqual([{ path: "a.ts", text: "fresh-a", base: "r1" }]);

  // Future timestamp > 60s ahead is pruned per root without losing valid roots.
  sessionStorage.setItem("orbyn:code-reconnect-drafts:v1", JSON.stringify({
    drafts: {
      [idA]: { savedAt: t0 + 60_001, tabs: [{ path: "a.ts", text: "future", base: "r1" }] },
      [idB]: { savedAt: t0, tabs: [{ path: "b.ts", text: "valid", base: "r2" }] },
    },
  }));
  expect(takeReconnectDrafts(idA, t0)).toEqual([]);
  expect(takeReconnectDrafts(idB, t0)).toEqual([{ path: "b.ts", text: "valid", base: "r2" }]);
});

it("rolls back only staged roots on undo while preserving untouched roots and supporting explicit forget", () => {
  const idA = rootKey(root);
  const idB = rootKey({ ...root, worktreeId: "other" });
  const t0 = 1_700_000_000_000;

  expect(saveReconnectDrafts({ [idB]: [{ path: "b.ts", text: "unopened", base: "r2" }] }, t0)).toBe(true);
  const undo = stageReconnectDrafts({ [idA]: [{ path: "a.ts", text: "temp", base: "r1" }] }, t0 + 1_000);
  expect(undo).not.toBeNull();
  undo!();
  expect(takeReconnectDrafts(idA, t0 + 2_000)).toEqual([]);
  expect(takeReconnectDrafts(idB, t0 + 2_000)).toEqual([{ path: "b.ts", text: "unopened", base: "r2" }]);

  expect(saveReconnectDrafts({
    [idA]: [{ path: "a.ts", text: "a", base: "r1" }],
    [idB]: [{ path: "b.ts", text: "b", base: "r2" }],
  }, t0)).toBe(true);
  forgetReconnectDrafts(idA, t0 + 1_000);
  expect(takeReconnectDrafts(idA, t0 + 2_000)).toEqual([]);
  expect(takeReconnectDrafts(idB, t0 + 2_000)).toEqual([{ path: "b.ts", text: "b", base: "r2" }]);

  expect(saveReconnectDrafts({
    [idA]: [{ path: "a.ts", text: "a", base: "r1" }],
    [idB]: [{ path: "b.ts", text: "b", base: "r2" }],
  }, t0)).toBe(true);
  const undoForget = stageForgetReconnectDrafts([idA], t0 + 1_000);
  expect(takeReconnectDrafts(idA, t0 + 2_000)).toEqual([]);
  undoForget();
  undoForget();
  expect(takeReconnectDrafts(idA, t0 + 3_000)).toEqual([{ path: "a.ts", text: "a", base: "r1" }]);
  expect(takeReconnectDrafts(idB, t0 + 3_000)).toEqual([{ path: "b.ts", text: "b", base: "r2" }]);
});

it("handles storage quota errors, malformed envelopes, CAS undo guards, and partial-take cleanup", () => {
  const idA = rootKey(root);
  const idB = rootKey({ ...root, worktreeId: "other" });
  const t0 = 1_700_000_000_000;

  // Partial take keeps storage key until the final root is consumed.
  expect(saveReconnectDrafts({ [idA]: [{ path: "a.ts", text: "a", base: "r1" }], [idB]: [{ path: "b.ts", text: "b", base: "r2" }] }, t0)).toBe(true);
  expect(takeReconnectDrafts(idA, t0 + 1)).toEqual([{ path: "a.ts", text: "a", base: "r1" }]);
  expect(sessionStorage.getItem("orbyn:code-reconnect-drafts:v1")).not.toBeNull();
  expect(takeReconnectDrafts(idB, t0 + 2)).toEqual([{ path: "b.ts", text: "b", base: "r2" }]);
  expect(sessionStorage.getItem("orbyn:code-reconnect-drafts:v1")).toBeNull();

  // Quota failure during merge preserves existing unopened B.
  expect(saveReconnectDrafts({ [idB]: [{ path: "b.ts", text: "keep-b", base: "r2" }] }, t0)).toBe(true);
  const setSpy = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new DOMException("full", "QuotaExceededError"); });
  expect(saveReconnectDrafts({ [idA]: [{ path: "a.ts", text: "big", base: "r1" }] }, t0 + 10)).toBe(false);
  setSpy.mockRestore();
  expect(takeReconnectDrafts(idB, t0 + 20)).toEqual([{ path: "b.ts", text: "keep-b", base: "r2" }]);

  // Malformed JSON clears storage; corrupted root entries are pruned without dropping valid siblings.
  sessionStorage.setItem("orbyn:code-reconnect-drafts:v1", "{bad-json");
  expect(takeReconnectDrafts(idA, t0)).toEqual([]);
  expect(sessionStorage.getItem("orbyn:code-reconnect-drafts:v1")).toBeNull();
  sessionStorage.setItem("orbyn:code-reconnect-drafts:v1", JSON.stringify({
    drafts: { bad1: null, bad2: { savedAt: t0, tabs: "bad" }, [idB]: { savedAt: t0, tabs: [{ path: "b.ts", text: "ok", base: "r2" }] } },
  }));
  expect(takeReconnectDrafts(idB, t0)).toEqual([{ path: "b.ts", text: "ok", base: "r2" }]);
  expect(sessionStorage.getItem("orbyn:code-reconnect-drafts:v1")).toBeNull();

  // Concurrent write before undo/undoForget preserves the newer write; rollback quota fallback drops restored key to keep B.
  const undoStage = stageReconnectDrafts({ [idA]: [{ path: "a.ts", text: "first", base: "r1" }] }, t0);
  expect(saveReconnectDrafts({ [idA]: [{ path: "a.ts", text: "newer", base: "r1" }] }, t0 + 50)).toBe(true);
  undoStage!();
  expect(takeReconnectDrafts(idA, t0 + 60)).toEqual([{ path: "a.ts", text: "newer", base: "r1" }]);

  expect(saveReconnectDrafts({ [idA]: [{ path: "a.ts", text: "old", base: "r1" }] }, t0)).toBe(true);
  const undoForget = stageForgetReconnectDrafts([idA], t0 + 10);
  expect(saveReconnectDrafts({ [idA]: [{ path: "a.ts", text: "concurrent", base: "r1" }] }, t0 + 20)).toBe(true);
  undoForget();
  expect(takeReconnectDrafts(idA, t0 + 30)).toEqual([{ path: "a.ts", text: "concurrent", base: "r1" }]);

  expect(saveReconnectDrafts({ [idA]: [{ path: "a.ts", text: "prior-a", base: "r1" }], [idB]: [{ path: "b.ts", text: "keep-b", base: "r2" }] }, t0)).toBe(true);
  const undoFallback = stageReconnectDrafts({ [idA]: [{ path: "a.ts", text: "new-a", base: "r1" }] }, t0 + 10);
  const failOnce = vi.spyOn(Storage.prototype, "setItem").mockImplementationOnce(() => { throw new DOMException("full", "QuotaExceededError"); });
  undoFallback!();
  failOnce.mockRestore();
  expect(takeReconnectDrafts(idA, t0 + 20)).toEqual([]);
  expect(takeReconnectDrafts(idB, t0 + 20)).toEqual([{ path: "b.ts", text: "keep-b", base: "r2" }]);
});
