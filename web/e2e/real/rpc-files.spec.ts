import { expect, test } from "@playwright/test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { startProject, type Service } from "./service";

/**
 * R1 Projects (10) and the file half of R2, through the real service routes: file listing, ignored
 * files, read/write with a revision, name and content search, mutate (create, move, delete), new
 * project creation, a scratch thread and its adopt, the folder browser, file metadata, the editor
 * list, open-in-editor refusals and the attachment upload/read/delete routes.
 */
test.describe.configure({ mode: "serial" });

let service: Service;
let projectId = "";
let threadId = "";
let engineId = "";
/** A folder ahead of PATH holding the stand-in `code`, which records its arguments instead of opening a window. */
let bin = "";
const recorded = () => join(bin, "opened.txt");

interface FileContent { path: string; content: string; revision: string; size: number; binary: boolean; truncated: boolean }
interface ExplorerEntry { name: string; path: string; is_dir: boolean }
interface Project { id: string; path: string; name: string }
interface Attachment { id: string; thread_id: string; name: string; mime: string; size: number }

const token = () => new URL(service.page).searchParams.get("token") ?? "";
async function raw(method: string, path: string, body?: BodyInit, headers: Record<string, string> = {}): Promise<Response> {
  return fetch(`${service.url}${path}`, { method, headers: { Authorization: `Bearer ${token()}`, ...headers }, body });
}
const api = <T,>(method: string, path: string, body?: unknown) => service.api<T>(method, path, body);
const createThread = (body: Record<string, unknown>) => api<{ id: string }>("POST", "/api/threads", { model: null, title: "RPC files", worktree: null, skill_profile: null, options: {}, ...body });

test.beforeAll(async () => {
  bin = mkdtempSync(join(tmpdir(), "orbyn-rpc-files-"));
  mkdirSync(bin, { recursive: true });
  const code = join(bin, "code");
  // One argument per line, then a marker, so a reader never takes a half-written record for the whole call.
  writeFileSync(code, `#!/bin/sh\nfor a in "$@"; do printf '%s\\n' "$a" >> '${recorded()}'; done\nprintf '%s\\n' '--end--' >> '${recorded()}'\n`);
  chmodSync(code, 0o755);
  const started = await startProject({ fakeEngines: true, path: [bin] });
  service = started.service;
  projectId = started.projectId;
  engineId = started.engines[0]!.id;
  threadId = (await createThread({ project_id: projectId, engine: engineId })).id;
});
test.afterAll(async () => {
  await service.stop();
  rmSync(bin, { recursive: true, force: true });
});

test("the files routes list, read, write, search and mutate the thread's checkout", async () => {
  const tree = await api<ExplorerEntry[]>("GET", `/api/threads/${threadId}/files`);
  expect(Array.isArray(tree)).toBe(true);
  expect(tree.some((entry) => entry.name === "README.md" && !entry.is_dir)).toBe(true);
  const ignored = await api<unknown[]>("GET", `/api/threads/${threadId}/files/ignored`);
  expect(Array.isArray(ignored)).toBe(true);

  const read = await api<FileContent>("GET", `/api/threads/${threadId}/files/content?path=README.md`);
  expect(read).toMatchObject({ path: "README.md", content: "# Repo\n", binary: false });
  expect(read.revision).not.toBe("");

  const written = await api<FileContent>("PUT", `/api/threads/${threadId}/files/content`, { path: "README.md", content: "# Repo\nEdited by rpc-files\n", base_revision: read.revision });
  expect(written.content).toContain("Edited by rpc-files");
  expect(readFileSync(join(service.repo, "README.md"), "utf8")).toContain("Edited by rpc-files");

  const contentHits = await api<{ path: string; line: number; text: string }[]>("GET", `/api/threads/${threadId}/files/search?q=Edited&content=true`);
  expect(contentHits.some((hit) => hit.path === "README.md" && hit.text.includes("Edited"))).toBe(true);
  const nameHits = await api<{ path: string }[]>("GET", `/api/threads/${threadId}/files/search?q=READ`);
  expect(nameHits.some((hit) => hit.path === "README.md")).toBe(true);

  expect(await api<void>("POST", `/api/threads/${threadId}/files/mutate`, { action: "create_file", path: "rpc-created.txt" })).toBeUndefined();
  expect(existsSync(join(service.repo, "rpc-created.txt"))).toBe(true);
  await api<void>("POST", `/api/threads/${threadId}/files/mutate`, { action: "move", path: "rpc-created.txt", destination: "rpc-moved.txt" });
  expect(existsSync(join(service.repo, "rpc-moved.txt"))).toBe(true);
  expect(existsSync(join(service.repo, "rpc-created.txt"))).toBe(false);
  await api<void>("POST", `/api/threads/${threadId}/files/mutate`, { action: "delete", path: "rpc-moved.txt" });
  expect(existsSync(join(service.repo, "rpc-moved.txt"))).toBe(false);
});

test("a new project is created and a scratch thread is adopted into a project", async () => {
  const created = await api<Project>("POST", "/api/projects/create", { name: "rpc-created-project", readme: true });
  expect(basename(created.path)).toBe("rpc-created-project");
  expect(existsSync(join(created.path, "README.md"))).toBe(true);
  expect(existsSync(join(created.path, ".git"))).toBe(true);

  const scratch = await createThread({ engine: engineId, title: "RPC scratch thread" });
  expect(scratch.id).not.toBe("");
  const adopted = await api<Project>("POST", `/api/threads/${scratch.id}/adopt`, { name: "RPC adopted project" });
  expect(adopted.name).toBe("RPC adopted project");
  const thread = await api<{ project_id?: string }>("GET", `/api/threads/${scratch.id}`);
  expect(thread.project_id).toBe(adopted.id);
});

test("the browser, metadata, editors and attachments routes answer", async () => {
  const browsing = await api<{ path: string; parent: string | null; entries: { name: string; is_git: boolean }[] }>("GET", `/api/fs/browse?path=${encodeURIComponent(dirname(service.repo))}`);
  expect(browsing.entries.some((entry) => entry.name === basename(service.repo) && entry.is_git)).toBe(true);
  expect(browsing.parent).not.toBeNull();
  expect(readdirSync(dirname(service.repo)).length).toBeGreaterThan(0);

  const metadata = await api<{ exists: boolean; kind: string | null; read_only: boolean }>("GET", `/api/threads/${threadId}/files/metadata?path=README.md`);
  expect(metadata.exists).toBe(true);
  expect(metadata.kind).not.toBeNull();
  expect(typeof metadata.read_only).toBe("boolean");
  const missing = await api<{ exists: boolean }>("GET", `/api/threads/${threadId}/files/metadata?path=rpc-missing.txt`);
  expect(missing.exists).toBe(false);
  const editors = await api<unknown[]>("GET", "/api/editors");
  expect(Array.isArray(editors)).toBe(true);
  const refused = await raw("POST", `/api/threads/${threadId}/files/open`, JSON.stringify({ path: "README.md", editor: "definitely-not-installed" }), { "Content-Type": "application/json" });
  // An unknown editor is an invalid request from Core, not a missing route.
  expect(refused.status).toBe(400);

  const uploaded = await raw("POST", `/api/threads/${threadId}/attachments?name=rpc.txt`, "hello rpc", { "Content-Type": "text/plain" });
  expect(uploaded.status).toBe(201);
  const attachment = (await uploaded.json()) as Attachment;
  expect(attachment.name).toBe("rpc.txt");
  expect(attachment.size).toBe(9);
  const bytes = await raw("GET", `/api/attachments/${attachment.id}/content`);
  expect(await bytes.text()).toBe("hello rpc");
  const listed = await api<Attachment[]>("GET", `/api/threads/${threadId}/attachments`);
  expect(listed.some((entry) => entry.id === attachment.id)).toBe(true);
  const removed = await raw("DELETE", `/api/attachments/${attachment.id}`);
  expect(removed.status).toBe(204);
  const gone = await raw("GET", `/api/attachments/${attachment.id}/content`);
  expect(gone.status).toBe(404);
});

test("files/open runs a known editor on a checkout file and refuses a path outside it", async () => {
  test.skip(process.platform === "win32", "the stand-in editor is a shell script");
  const json = { "Content-Type": "application/json" };
  const open = (body: Record<string, unknown>) => raw("POST", `/api/threads/${threadId}/files/open`, JSON.stringify(body), json);

  // The stand-in `code` is the first program on PATH, so the editor list reports VS Code installed.
  const editors = await api<{ id: string }[]>("GET", "/api/editors");
  expect(editors.some((editor) => editor.id === "vscode")).toBe(true);

  // A path that leaves the checkout is refused, and no editor is started for it.
  const outside = await open({ path: "../../AGENTS.md", editor: "vscode" });
  expect(outside.status).toBe(400);
  expect(existsSync(recorded())).toBe(false);

  const checkout = (await api<{ cwd: string }>("GET", `/api/threads/${threadId}`)).cwd;
  writeFileSync(join(checkout, "open-me.txt"), "x\n");
  const plain = await open({ path: "open-me.txt", editor: "vscode" });
  expect(plain.status).toBe(202);
  // The editor runs detached, so wait for the stand-in's end marker.
  await expect.poll(() => (existsSync(recorded()) ? readFileSync(recorded(), "utf8") : ""), { timeout: 30_000 }).toContain("--end--");
  const real = realpathSync(checkout);
  const norm = (line: string) => (line.startsWith("/") ? join(realpathSync(dirname(line)), basename(line)) : line);
  expect(readFileSync(recorded(), "utf8").trimEnd().split("\n").map(norm)).toEqual([join(real, "open-me.txt"), "--end--"]);

  // With a line, the VS Code launcher passes --goto and the path with the line appended.
  rmSync(recorded());
  const positioned = await open({ path: "open-me.txt", editor: "vscode", line: 3 });
  expect(positioned.status).toBe(202);
  await expect.poll(() => (existsSync(recorded()) ? readFileSync(recorded(), "utf8") : ""), { timeout: 30_000 }).toContain("--end--");
  expect(readFileSync(recorded(), "utf8").trimEnd().split("\n")).toEqual(["--goto", `${join(real, "open-me.txt")}:3`, "--end--"]);

  // Lines start at 1.
  const zero = await open({ path: "open-me.txt", editor: "vscode", line: 0 });
  expect(zero.status).toBe(400);
});

test("projects.mutate: a project is renamed and removed over PATCH and DELETE /api/projects/{id}", async () => {
  const listed = async () => (await api<Project[]>("GET", "/api/projects")).map((project) => project.id);
  const keep = await api<Project>("POST", "/api/projects/create", { name: "rpc-mutate-keep", readme: true });
  const wipe = await api<Project>("POST", "/api/projects/create", { name: "rpc-mutate-wipe", readme: true });
  expect(await listed()).toEqual(expect.arrayContaining([keep.id, wipe.id]));

  // update: the new name is the answer and the next list read.
  const renamed = await api<Project>("PATCH", `/api/projects/${keep.id}`, { name: "RPC renamed project" });
  expect(renamed.id).toBe(keep.id);
  expect(renamed.name).toBe("RPC renamed project");
  expect((await api<Project[]>("GET", "/api/projects")).find((project) => project.id === keep.id)?.name).toBe("RPC renamed project");
  expect((await raw("PATCH", "/api/projects/does-not-exist", JSON.stringify({ name: "x" }), { "Content-Type": "application/json" })).status).toBe(404);

  // delete from the list only: the folder and its Git history stay on disk.
  expect((await raw("DELETE", `/api/projects/${keep.id}`)).status).toBeLessThan(300);
  expect(await listed()).not.toContain(keep.id);
  expect(existsSync(join(keep.path, "README.md"))).toBe(true);
  expect(existsSync(join(keep.path, ".git"))).toBe(true);
  // a second delete of the same id is refused and changes nothing (the service answers 409 here, not 404).
  expect((await raw("DELETE", `/api/projects/${keep.id}`)).status).toBeGreaterThanOrEqual(400);

  // delete with the folder: a new project's first commit is on no remote, so it counts as unsaved work. Without
  // confirm the service refuses (409 project_has_work) and the project stays listed; with confirm it leaves the
  // list but keeps the folder and says so, because only a clean repository is deleted from disk.
  const refused = await raw("DELETE", `/api/projects/${wipe.id}?delete_files=true`);
  expect(refused.status).toBe(409);
  expect(((await refused.json()) as { code: string }).code).toBe("project_has_work");
  expect(await listed()).toContain(wipe.id);
  expect(existsSync(wipe.path)).toBe(true);
  const confirmed = await raw("DELETE", `/api/projects/${wipe.id}?delete_files=true&confirm=true`);
  expect(confirmed.status).toBeLessThan(300);
  expect(await confirmed.json()).toMatchObject({ files_removed: false, kept_path: wipe.path });
  expect(await listed()).not.toContain(wipe.id);
  expect(existsSync(wipe.path)).toBe(true);
  // the service's own project is untouched by either.
  expect(await listed()).toContain(projectId);
});
