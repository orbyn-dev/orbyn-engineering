import { afterEach, expect, it, vi } from "vitest";
import type { FileContent } from "../../../api/types";
import { previousView, remember } from "./codeRecovery";
import { dirty, rootKey, sessionFor } from "./codeSession";

const api = vi.hoisted(() => ({ read: vi.fn(), save: vi.fn() }));
vi.mock("../api", () => ({ checkoutApi: () => api }));
const file: FileContent = {
  path: "src/a.ts", content: "base", revision: "original", size: 4, max_bytes: 1024,
  read_only: false, binary: false, truncated: false,
};
let revision = 0;
function nextRoot() {
  return { projectId: "app", worktreeId: "main", revision: String(++revision) };
}
afterEach(() => { vi.resetAllMocks(); sessionStorage.clear(); });

it("does not replace an unsaved editor when a link resolves to its canonical path", async () => {
  const session = sessionFor(nextRoot());
  api.read.mockResolvedValue(file);
  await session.open(file.path);
  session.update(file.path, { text: "local edits" });
  await session.open("./src//a.ts", true, { line: 3, column: 1 });
  expect(session.store.getState().docs).toHaveLength(1);
  expect(session.find(file.path)).toMatchObject({ text: "local edits", pinned: true, jump: { line: 3, column: 1 } });
  await session.open(file.path, true, undefined, true);
  expect(session.find(file.path)?.text).toBe("local edits");
});

it.each(["local edits", ""])("keeps a failed recovery read-only through persistence and retries on reopen (%s)", async (text) => {
  const root = nextRoot();
  const id = rootKey(root);
  const tab = { path: file.path, text, base: file.revision };
  remember(id, { tabs: [tab] });
  api.read.mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce({ ...file, content: "on disk", revision: "new" });
  const session = sessionFor(root);
  await session.restore();
  expect(api.read).toHaveBeenCalledWith(file.path, undefined, true);
  const recovered = session.find(file.path)!;
  expect(recovered.file.read_only).toBe(true);
  expect(dirty(recovered)).toBe(true);
  expect(await session.save(file.path)).toBe(false);
  session.persist();
  expect(previousView(id)?.tabs).toEqual([tab]);
  await session.open(file.path);
  expect(session.find(file.path)).toMatchObject({ text, conflict: { revision: "new" } });
  expect(api.save).not.toHaveBeenCalled();
  session.close(file.path);
  session.persist();
  expect(previousView(id)?.tabs).toEqual([]);
});

it("retains the draft if the original file became binary", async () => {
  const root = nextRoot();
  const tab = { path: file.path, text: "unsaved", base: file.revision };
  remember(rootKey(root), { tabs: [tab] });
  api.read.mockResolvedValueOnce({ ...file, binary: true, content: "" });
  const session = sessionFor(root);
  await session.restore();
  session.persist();
  expect(previousView(rootKey(root))?.tabs).toEqual([tab]);
  expect(session.find(file.path)?.file.read_only).toBe(true);
});
