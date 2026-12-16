import { afterEach, expect, it } from "vitest";
import { previousSelection, previousView, remember, safeDraft, saveView } from "./codeRecovery";
import { rootKey, type Document } from "./codeSession";
import type { FileContent } from "../../../api/types";

const root = { projectId: "project", repoId: "repo", worktreeId: "checkout", revision: "revision" };
function edited(path: string, text: string): Document {
  const file: FileContent = { path, content: "base", revision: "original", read_only: false,
    binary: false, truncated: false, size: 4, max_bytes: 1_024 };
  return { file, text, pinned: true };
}
afterEach(() => sessionStorage.clear());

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

it("keeps credential files, sensitive text and oversized buffers out of recovery", () => {
  for (const path of [".env.local", "keys/client.pem", ".ssh/id_rsa", "nested/credentials.json"]) {
    expect(safeDraft(path, "private text")).toBe(false);
  }
  expect(safeDraft("config.ts", "TOKEN = 'test-value'")).toBe(false);
  expect(safeDraft("big.txt", "x".repeat(131073))).toBe(false);
  const view = { docs: [edited(".env", "private text")], active: ".env", second: null, width: 252, tool: null, terminal: false };
  expect(saveView(rootKey(root), view, new Map())).toBe(false);
  expect(previousView(rootKey(root))).toMatchObject({ tabs: [], active: null });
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
