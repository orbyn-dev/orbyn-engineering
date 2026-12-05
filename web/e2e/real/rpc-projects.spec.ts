import { expect, test } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { startProject, type Service } from "./service";

/**
 * R1 `projects.mutate` against a real service: deleting a clean project folder from disk, and which fields of T3's
 * `ProjectUpdatePayload` our `PATCH /api/projects/{id}` takes. The refusal and keep-the-folder paths of the delete, and the
 * plain rename, are run in `rpc-files.spec.ts`; this file holds only what that spec does not.
 */
test.describe.configure({ mode: "serial" });

let service: Service;
let scratch = "";
interface Project { id: string; path: string; name: string; managed: boolean; metadata_revision?: number }
interface Removal { files_removed: boolean; kept_path?: string | null }

const token = () => new URL(service.page).searchParams.get("token") ?? "";
const raw = (method: string, path: string, body?: unknown) =>
  fetch(`${service.url}${path}`, {
    method,
    headers: { Authorization: `Bearer ${token()}`, ...(body === undefined ? {} : { "Content-Type": "application/json" }) },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
const api = <T,>(method: string, path: string, body?: unknown) => service.api<T>(method, path, body);
const listed = async () => (await api<Project[]>("GET", "/api/projects")).map((project) => project.id);
const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, encoding: "utf8", env: { ...process.env, GIT_AUTHOR_NAME: "Test", GIT_AUTHOR_EMAIL: "test@example.com", GIT_COMMITTER_NAME: "Test", GIT_COMMITTER_EMAIL: "test@example.com" } });

test.beforeAll(async () => {
  scratch = mkdtempSync(join(tmpdir(), "orbyn-rpc-projects-"));
  service = (await startProject({ fakeEngines: true })).service;
});
test.afterAll(async () => {
  await service.stop();
  rmSync(scratch, { recursive: true, force: true });
});

test("projects.mutate: delete_files removes a clean project folder from disk, and only a clean one", async () => {
  // A new project without a README is an empty repository holding nothing to lose.
  const empty = await api<Project>("POST", "/api/projects/create", { name: "rpc-clean-empty" });
  expect(existsSync(empty.path)).toBe(true);
  const gone = await api<Removal>("DELETE", `/api/projects/${empty.id}?delete_files=true`);
  expect(gone.files_removed).toBe(true);
  expect(gone.kept_path ?? null).toBeNull();
  expect(existsSync(empty.path)).toBe(false);
  expect(await listed()).not.toContain(empty.id);

  // A clone of a repository that has its commit on a remote is the clean, pushed case: the folder goes with the project.
  const upstream = join(scratch, "upstream");
  git(scratch, "init", "--quiet", "-b", "main", upstream);
  writeFileSync(join(upstream, "a.txt"), "x\n");
  git(upstream, "add", "-A");
  git(upstream, "commit", "--quiet", "-m", "one");
  const clone = await api<Project>("POST", "/api/projects/clone", { url: upstream, name: "rpc-clean-clone" });
  expect(clone.managed).toBe(true);
  expect(existsSync(join(clone.path, "a.txt"))).toBe(true);
  const removed = await api<Removal>("DELETE", `/api/projects/${clone.id}?delete_files=true`);
  expect(removed.files_removed).toBe(true);
  expect(existsSync(clone.path)).toBe(false);
  expect(await listed()).not.toContain(clone.id);

  // The same clone with one untracked file is refused without confirm, nothing changes, and delete_files without the
  // flag never touches the folder.
  const dirty = await api<Project>("POST", "/api/projects/clone", { url: upstream, name: "rpc-dirty-clone" });
  writeFileSync(join(dirty.path, "notes.txt"), "unsaved\n");
  const refused = await raw("DELETE", `/api/projects/${dirty.id}?delete_files=true`);
  expect(refused.status).toBe(409);
  expect(((await refused.json()) as { code: string }).code).toBe("project_has_work");
  expect(await listed()).toContain(dirty.id);
  expect(existsSync(join(dirty.path, "notes.txt"))).toBe(true);
  const listOnly = await api<Removal>("DELETE", `/api/projects/${dirty.id}`);
  expect(listOnly.files_removed).toBe(false);
  expect(existsSync(join(dirty.path, "notes.txt"))).toBe(true);

  // A folder Orbyn did not make can only leave the list.
  const adopted = await api<Project>("POST", "/api/projects/add", { path: join(scratch, "upstream") });
  const refusedAdopted = await raw("DELETE", `/api/projects/${adopted.id}?delete_files=true`);
  expect(refusedAdopted.status).toBe(400);
  expect(existsSync(join(upstream, "a.txt"))).toBe(true);
  expect(await listed()).toContain(adopted.id);
});

test("projects.update: PATCH /api/projects/{id} takes name, ignores the other fields of T3's payload and refuses a body with no name", async () => {
  const project = await api<Project>("POST", "/api/projects/create", { name: "rpc-update-fields" });
  const before = (await api<Project[]>("GET", "/api/projects")).find((row) => row.id === project.id)!;

  // T3's `title` is our `name`; sent alone it names nothing we know, so the request is refused and the project is unchanged.
  const titleOnly = await raw("PATCH", `/api/projects/${project.id}`, { title: "Renamed by title" });
  expect(titleOnly.status).toBeGreaterThanOrEqual(400);
  expect(titleOnly.status).toBeLessThan(500);
  // An empty or over-long name is refused with the service's sentence.
  expect((await raw("PATCH", `/api/projects/${project.id}`, { name: "   " })).status).toBe(400);
  expect((await raw("PATCH", `/api/projects/${project.id}`, { name: "x".repeat(500) })).status).toBe(400);
  expect((await api<Project[]>("GET", "/api/projects")).find((row) => row.id === project.id)?.name).toBe(before.name);

  // Every other field of T3's `ProjectUpdatePayload` rides along with a name: accepted without error, and none of them
  // moves the folder, changes trust or touches the row beyond the name.
  const payload = {
    name: "Renamed with extras",
    workspaceRoot: join(scratch, "elsewhere"),
    defaultModelSelection: { provider: "codex", model: "gpt-x" },
    autoPull: true,
    projectIcon: null,
    faviconPath: null,
    defaultThreadEnvMode: "worktree",
    scripts: [{ id: "t", name: "t", command: "true" }],
    trackedFolders: [join(scratch, "elsewhere")],
    pinned: true,
    archived: true,
  };
  const response = await raw("PATCH", `/api/projects/${project.id}`, payload);
  expect(response.status).toBe(200);
  const after = (await response.json()) as Project;
  expect(after.name).toBe("Renamed with extras");
  expect(after.path).toBe(before.path);
  expect(existsSync(join(scratch, "elsewhere"))).toBe(false);
  const read = (await api<Project[]>("GET", "/api/projects")).find((row) => row.id === project.id)!;
  // A rename bumps the metadata revision; nothing else on the row moves.
  expect({ ...read, name: before.name, metadata_revision: before.metadata_revision }).toEqual(before);
  await api("DELETE", `/api/projects/${project.id}`);
});
