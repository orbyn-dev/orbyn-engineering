import { afterEach, expect, it, vi } from "vitest";
import { serviceUrl } from "../../../api/origin";
import {
  clearReconnectDrafts,
  forget,
  previousMode,
  previousSelection,
  previousView,
  RECONNECT_DRAFT_TTL_MS,
  remember,
  safeDraft,
  saveReconnectDrafts,
  saveView,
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

it("migrates and cleans up legacy v1 port-keyed entries in one shot", () => {
  const id = rootKey(root);
  const legacyModeKey = "orbyn.code.v1:" + JSON.stringify(["http://127.0.0.1:40001", "mode"]);
  const legacyViewKey = "orbyn.code.v1:" + JSON.stringify(["http://127.0.0.1:40001", id]);
  sessionStorage.setItem(legacyModeKey, JSON.stringify("ide"));
  sessionStorage.setItem(legacyViewKey, JSON.stringify({
    tabs: [{ path: "src/main.ts", text: "legacy draft", base: "r1" }],
    active: "src/main.ts",
    second: null,
    width: 252,
    tool: "Explorer",
    terminal: false,
  }));

  expect(previousMode()).toBe("ide");
  expect(previousView(id)?.tabs).toEqual([{ path: "src/main.ts", text: "legacy draft", base: "r1" }]);
  expect(sessionStorage.getItem(legacyModeKey)).toBeNull();
  expect(sessionStorage.getItem(legacyViewKey)).toBeNull();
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
