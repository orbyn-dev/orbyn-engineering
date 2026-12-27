import { execFileSync } from "node:child_process";
import { expect } from "@playwright/test";
import { settled, type Service } from "../service";

export const scopedAccount = "octo";
export const accountLookup = ["auth", "token", "--hostname", "github.com", "--user", scopedAccount];

// Scoped writes and tracker discovery require a supported remote. The stand-in
// gh serves this origin locally, without contacting GitHub.
export function useGitHubOrigin(service: Service): void {
  execFileSync("git", ["remote", "set-url", "origin", "https://github.com/o/r.git"], { cwd: service.repo });
}

interface ThreadMessage {
  role: string;
  text: string;
}

export const mcpToolPrompt = (tool: string, args: Record<string, unknown>) =>
  `[mcp-call:${tool}]${JSON.stringify(args)}[/mcp-call]`;

// The service checks CLI readiness and the signed-in viewer independently of
// repository tools. Only these exact argument lists are unrelated to tool effects.
export function repositoryCallsSince(service: Pick<Service, "ghCalls">, offset: number): string[][] {
  return service.ghCalls().slice(offset).filter((args) => {
    if (args.length === 1 && args[0] === "--version") return false;
    if (args.length !== 2) return true;
    return !(args[0] === "auth" && args[1] === "status") && !(args[0] === "api" && args[1] === "user");
  });
}

export const forgeWrites = (service: Service) =>
  service.ghCalls().filter((call) => call.includes("POST") || call.includes("PATCH"));

export async function createIssueToolThread(
  service: Service,
  projectId: string,
  title: string,
  permission: "supervised" | "full_access" = "supervised",
): Promise<string> {
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title,
  });
  await service.api("PATCH", `/api/threads/${thread.id}`, { permission_mode: permission });
  return thread.id;
}

async function assistantReplySince(service: Service, threadId: string, before: number): Promise<string> {
  const messages = await service.api<ThreadMessage[]>("GET", `/api/threads/${threadId}/messages`);
  return messages
    .slice(before)
    .filter((message) => message.role === "assistant")
    .map((message) => message.text)
    .join("\n");
}

async function messageCount(service: Service, threadId: string): Promise<number> {
  return (await service.api<ThreadMessage[]>("GET", `/api/threads/${threadId}/messages`)).length;
}

/** Runs one unheld MCP issue tool call on `threadId` and returns the assistant text from that turn. */
export async function runIssueTool(
  service: Service,
  threadId: string,
  tool: string,
  args: Record<string, unknown>,
): Promise<string> {
  const before = await messageCount(service, threadId);
  await service.api("POST", `/api/threads/${threadId}/runs`, { prompt: mcpToolPrompt(tool, args) });
  await settled(service, threadId);
  return assistantReplySince(service, threadId, before);
}

/** Check that the supervised operation waits for approval without making a repository call. */
export async function runDecidedIssueTool(
  service: Service,
  threadId: string,
  tool: string,
  args: Record<string, unknown>,
  allow: boolean,
): Promise<string> {
  const before = await messageCount(service, threadId);
  const calls = service.ghCalls().length;
  await service.api("POST", `/api/threads/${threadId}/runs`, { prompt: mcpToolPrompt(tool, args) });
  let approvalId = "";
  await expect
    .poll(
      async () => {
        const pending = await service.api<{ id: string; thread_id: string }[]>("GET", "/api/approvals?state=pending");
        approvalId = pending.find((approval) => approval.thread_id === threadId)?.id ?? "";
        return approvalId;
      },
      { timeout: 30_000 },
    )
    .not.toBe("");
  expect(repositoryCallsSince(service, calls)).toHaveLength(0);
  await service.api("POST", `/api/approvals/${approvalId}/decide`, { allow, remember: false });
  await settled(service, threadId);
  return assistantReplySince(service, threadId, before);
}

export function parseToolAnswer<T>(text: string): T {
  const marker = "tool error=false ";
  const at = text.indexOf(marker);
  if (at < 0) throw new Error(`the tool did not answer: ${text}`);
  return JSON.parse(text.slice(at + marker.length)) as T;
}
