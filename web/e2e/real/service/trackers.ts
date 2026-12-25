import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { dirname, join } from "node:path";
import type { Page, Response } from "@playwright/test";
import type { LinearIssueFixture, LinearStandIn, RecordedRequest } from "../tracker-standin";
import type { Service } from "../service";

/** Calls `service.api` expecting failure and returns the thrown error message (or `""` if it succeeded). */
export async function apiFailureMessage(service: Service, method: string, path: string, body?: unknown): Promise<string> {
  try {
    await service.api(method, path, body);
    return "";
  } catch (error) {
    return (error as Error).message;
  }
}

/** Awaits the page's response to `(method, pathname)`, optionally narrowed by `match`. */
export const waitForRouteResponse = (
  page: Page,
  method: string,
  path: string,
  match: (response: Response) => boolean = () => true,
): Promise<Response> =>
  page.waitForResponse(
    (response) => response.request().method() === method && new URL(response.url()).pathname === path && match(response),
  );

/** Counts the page's requests to `(method, pathname)` starting from now. */
export function countRouteRequests(page: Page, method: string, path: string): () => number {
  let count = 0;
  page.on("request", (request) => {
    if (request.method() === method && new URL(request.url()).pathname === path) count += 1;
  });
  return () => count;
}

export interface LinearIssueAnswer {
  tracker: string;
  scope: string;
  key: string;
  title: string;
  comments: { id: string; body: string; author?: { login: string } | null; created_at: string }[];
  reactions?: { content: string; count: number }[] | null;
}

export interface LinearCommentAnswer {
  id: string;
  body: string;
  author?: { login: string } | null;
  created_at: string;
}

let uniqueSeq = 0;
export const uniqueLabel = (label: string) => `${label} ${Date.now().toString(36)}-${++uniqueSeq}`;

export const linearSince = (linear: LinearStandIn, from: number): RecordedRequest[] => linear.requests.slice(from);
export const linearOperationsSince = (linear: LinearStandIn, from: number) =>
  linearSince(linear, from).map((request) => request.operation);
export const linearWithOperation = (linear: LinearStandIn, from: number, operation: string) =>
  linearSince(linear, from).filter((request) => request.operation === operation);

/** Seeds one fresh issue in the Linear stand-in, numbered sequentially under `scope`. */
export function seedLinearIssue(
  linear: LinearStandIn,
  scope: string,
  author: string,
  options: { comments?: LinearIssueFixture["comments"]; reactions?: LinearIssueFixture["reactions"]; body?: string } = {},
): LinearIssueFixture {
  const next =
    linear.state.issues.reduce((max, issue) => Math.max(max, Number(/-(\d+)$/.exec(issue.key)?.[1] ?? 0)), 0) + 1;
  const issue: LinearIssueFixture = {
    id: randomUUID(),
    key: `${scope}-${next}`,
    title: uniqueLabel("Seeded"),
    body: options.body ?? "Seeded for a write failure test.",
    state: "Todo",
    labels: [],
    assignee: null,
    author,
    createdAt: "2026-11-10T00:00:00Z",
    updatedAt: "2026-11-10T00:00:00Z",
    comments: options.comments ?? [],
    reactions: options.reactions ?? [],
  };
  linear.state.issues.push(issue);
  return issue;
}

export const storedLinearIssue = (linear: LinearStandIn, key: string) =>
  linear.state.issues.find((issue) => issue.key === key);

export const gitTracker = (cwd: string, ...args: string[]) =>
  execFileSync("git", ["-c", "user.name=Test", "-c", "user.email=test@example.com", ...args], { cwd, stdio: "ignore" });

/** Adds a fresh git project beside `service.folder` with `origin = remote` and registers it with the service. */
export async function addRemoteProject(service: Service, name: string, remote: string): Promise<string> {
  const folder = join(dirname(service.folder), name);
  execFileSync("git", ["init", "-q", "-b", "main", folder], { stdio: "ignore" });
  gitTracker(folder, "remote", "add", "origin", remote);
  gitTracker(folder, "commit", "--allow-empty", "-qm", "First");
  const added = await service.api<{ id: string }>("POST", "/api/projects/add", { path: folder });
  return added.id;
}

/** Registers `count` remote projects in batches of `batchSize` so the service is not flooded at once. */
export async function addBatchedRemoteProjects(
  service: Service,
  count: number,
  nameAt: (index: number) => string,
  remoteAt: (index: number) => string,
  batchSize = 10,
): Promise<void> {
  for (let start = 1; start <= count; start += batchSize) {
    const batch = Array.from({ length: Math.min(batchSize, count - start + 1) }, (_, offset) => start + offset);
    await Promise.all(batch.map((index) => addRemoteProject(service, nameAt(index), remoteAt(index))));
  }
}
