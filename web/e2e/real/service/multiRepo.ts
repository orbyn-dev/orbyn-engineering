import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Locator, type Page } from "@playwright/test";
import type { Service } from "../service";

export interface RepoRow {
  id: string;
  name: string;
  path: string;
  trusted: boolean;
  branch?: string | null;
}

export interface TaskFolder {
  root: string;
  branch: string;
  repos: { repo_id: string; name: string; branch: string; trusted: boolean }[];
}

export interface FileEntry {
  name: string;
  path: string;
  is_dir: boolean;
  size: number;
  ignored: boolean;
}

export interface FileContent {
  content: string;
  revision: string;
}

export interface PullLink {
  number: number;
}

export interface PullWatchRow {
  repo_id: string;
  number: number;
}

/** Creates a real Git repository with one commit on `main`, optional extra files, and optional bare `origin` remote. */
export function makeRepo(
  parent: string,
  name: string,
  options: { extraFiles?: Record<string, string>; remote?: string } = {},
): string {
  const path = join(parent, name);
  mkdirSync(path);
  writeFileSync(join(path, "README.md"), `# ${name}\n`);
  for (const [file, text] of Object.entries(options.extraFiles ?? {})) {
    writeFileSync(join(path, file), text);
  }
  const runGit = (...args: string[]) => execFileSync("git", args, { cwd: path, stdio: "ignore" });
  runGit("init", "-q", "-b", "main");
  runGit("add", ".");
  runGit("-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "First");
  if (options.remote) {
    runGit("remote", "add", "origin", options.remote);
    runGit("push", "-q", "origin", "main");
  }
  return path;
}

/** Registers and trusts one repository of a project through the real routes; retries find existing entries. */
export async function trustRepository(service: Service, projectId: string, path: string): Promise<RepoRow> {
  const view = await service.api<{ repositories: RepoRow[] }>("GET", `/api/projects/${projectId}/repos`);
  const found = view.repositories.find((entry) => entry.path === path);
  const repository =
    found ?? (await service.api<RepoRow>("POST", `/api/projects/${projectId}/repos/add-folder`, { path }));
  if (!repository.trusted) {
    await service.api("POST", `/api/projects/${projectId}/repos/${encodeURIComponent(repository.id)}/trust`);
  }
  return repository;
}

export const repoQuery = (repoId?: string) => (repoId ? `?repo_id=${encodeURIComponent(repoId)}` : "");

export const linkPull = (service: Service, threadId: string, repoId: string | undefined, number: number) =>
  service.api<void>("POST", `/api/threads/${threadId}/pulls${repoQuery(repoId)}`, { number });

export async function pullLinks(service: Service, threadId: string, repoId?: string): Promise<number[]> {
  const rows = await service.api<PullLink[]>("GET", `/api/threads/${threadId}/pulls${repoQuery(repoId)}`);
  return rows.map((row) => row.number);
}

export async function pullWatches(service: Service, threadId: string, repoId?: string): Promise<PullWatchRow[]> {
  return service.api<PullWatchRow[]>("GET", `/api/threads/${threadId}/watches${repoQuery(repoId)}`);
}

export async function openThreadPullChip(
  page: Page,
  servicePage: string,
  threadId: string,
  viewport: { width: number; height: number },
): Promise<Locator> {
  await page.setViewportSize(viewport);
  await page.goto(`${servicePage}#/threads/${threadId}`);
  const chip = page.locator(".pr-chip");
  await expect(chip).toBeVisible({ timeout: 30_000 });
  return chip;
}

export async function openPullChipDialog(page: Page, chip: Locator): Promise<Locator> {
  await chip.click();
  const dialog = page.getByRole("dialog", { name: "Pull requests" });
  await expect(dialog).toBeVisible();
  return dialog;
}

/** The one `.pr-row` holding the row button with this exact accessible label (the button's parent). */
export const pullRowFor = (dialog: Locator, label: string) =>
  dialog.getByRole("button", { name: label, exact: true }).locator("..");

/** Compare every line of a short fixture, including blank lines and its trailing newline. */
export async function expectFilePreview(scope: Page | Locator, path: string, text: string) {
  const reader = scope.getByRole("region", { name: `Read ${path}`, exact: true });
  await expect(reader).toBeVisible();
  await expect.poll(async () => (await reader.locator(".fv-txt").allTextContents()).join("")).toBe(text);
}
