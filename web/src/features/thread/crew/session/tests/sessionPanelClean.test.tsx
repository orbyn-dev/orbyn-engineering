import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../../../api/types";
import type { SessionTask } from "../../../../../generated/SessionTask";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import type { ThreadSessionView } from "../../../../../generated/ThreadSessionView";
import { useConnection } from "../../../../../product/state/connection";
import { useThreadLogs } from "../../../../../product/state/threadLogs";
import { useUi } from "../../../../../product/state/ui";
import { SessionPanel } from "../SessionPanel";

const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const worker = (over: Partial<SessionWorker> & Pick<SessionWorker, "bot_id" | "bot_name">): SessionWorker => ({
  group: "settled",
  status_label: "Idle",
  queue_depth: 0,
  source: "goal",
  ...over,
});

const task = (over: Partial<SessionTask> & Pick<SessionTask, "id" | "title">): SessionTask => ({
  kind: "work",
  state: "pending",
  depends_on: [],
  blocked_by: [],
  verification: "not_required",
  attempts: [],
  ...over,
});

const thread = (): Thread => ({
  id: "lead",
  project_id: "p1",
  title: "Remember notifications",
  engine: "claude",
  model: "sonnet-4-6",
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  scratch: false,
  created_at: ago(60),
  updated_at: ago(1),
  active_run: null,
  last_run_state: null,
});

function sampleView(): ThreadSessionView {
  return {
    thread_id: "lead",
    project_id: "p1",
    generated_at: ago(0),
    environment: { project_name: "Atlas", trusted: true, branch: "main" },
    workers: [worker({ bot_id: "U2", bot_name: "U2", role: "builder", worker_thread_id: "w2", group: "running", status_label: "Working", last_activity_at: ago(1), context_percent: 51, cumulative_tokens: 5_800_000 as unknown as bigint })],
    shared_tasks: [task({ id: "T1", title: "Shared controls", state: "in_progress" })],
    background_jobs: [],
    notices: [],
    questions: [],
    deliverables: [],
  };
}

let requests: Array<{ url: string; method: string; body?: unknown }>;

function installFetch(handler: (url: string, method: string, body?: unknown) => Promise<Response> | Response | null) {
  requests = [];
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
    requests.push({ url: input, method, body });
    const handled = handler(input, method, body);
    if (handled) return handled;
    if (input === "/api/crew/threads/lead/session") return new Response(JSON.stringify(sampleView()), { status: 200 });
    if (/^\/api\/threads\/[^/]+\/diff(?:\?.*)?$/.test(input)) return new Response(JSON.stringify([]), { status: 200 });
    return new Response(JSON.stringify({ code: "not_found", message: "Not found" }), { status: 404 });
  }));
}

beforeEach(() => {
  installFetch(() => null);
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: true });
  useUi.setState({ panelOpen: true, panelTab: null });
  useThreadLogs.setState({ logs: {} });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const panel = () => render(<SessionPanel thread={thread()} goal={null} />);

describe("SessionPanel worker disclosure", () => {
  it("keeps Continue reachable in a click-expanded worker disclosure without hover unmounting", async () => {
    const view = sampleView();
    view.workers = [worker({
      bot_id: "U2", bot_name: "U2", role: "builder", worker_thread_id: "w2", group: "waiting",
      status_label: "Stopped · Stopped by you", stop_code: "stopped_by_you", turns_used: 20,
      last_activity_at: ago(1), context_percent: 51, cumulative_tokens: 5_800_000 as unknown as bigint,
      policy: {
        saved_policy: { mode: "finite", version: 1 },
        effective_policy: { mode: "finite", version: 1 },
        fallback: false,
        turn_budget: 20,
        chief_wake_ceiling: 4,
      } as SessionWorker["policy"],
    })];
    installFetch((url, method) => {
      if (url === "/api/crew/threads/lead/session") return new Response(JSON.stringify(view), { status: 200 });
      if (method === "POST" && url === "/api/crew/threads/lead/bots/U2/messages") {
        return new Response(JSON.stringify({ message: { status: "queued" } }), { status: 200 });
      }
      return null;
    });
    const user = userEvent.setup();
    panel();
    const workers = await screen.findByRole("region", { name: "Workers" });
    const row = within(workers).getByRole("button", { name: /U2 · Builder/ });
    await user.hover(row);
    expect(within(workers).queryByRole("note")).toBeNull();
    await user.click(row);
    expect(row).toHaveAttribute("aria-expanded", "true");
    const detail = await within(workers).findByRole("note", { name: "Details for U2 · Builder" });
    const cont = within(detail).getByRole("button", { name: /Continue/ });
    // Hovering the detail or moving the pointer away never unmounts it or the Continue control.
    await user.hover(cont);
    await user.unhover(cont);
    expect(within(workers).getByRole("note", { name: "Details for U2 · Builder" })).toBeInTheDocument();
    await user.click(within(detail).getByRole("button", { name: /Continue/ }));
    await waitFor(() => expect(requests.some((request) => request.method === "POST" && request.url === "/api/crew/threads/lead/bots/U2/messages")).toBe(true));
  });
});
