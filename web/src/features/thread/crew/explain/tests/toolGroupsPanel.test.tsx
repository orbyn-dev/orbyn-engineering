import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ThreadItem } from "../../../../../product/timeline/types";
import { ExplainPanel } from "../ExplainPanel";

const at = (hour: number, minute: number, second = 0) => new Date(2026, 11, 16, hour, minute, second).toISOString();

const items: ThreadItem[] = [
  { kind: "tool", key: "t:tc-grep", callId: "tc-grep", seq: 9, ts: at(10, 4), runId: "r1", name: "Grep", args: JSON.stringify({ pattern: "focus" }), output: "", result: "1 match", done: true, exitCode: null },
  { kind: "tool", key: "t:tc-code", callId: "tc-code", seq: 10, ts: at(10, 5), runId: "r1", name: "mcp__orbyn_engineering__orbyn_code_run", args: JSON.stringify({ code: "return 1;" }), output: "", result: JSON.stringify({ runId: "run_7c41e2" }), done: true, exitCode: null },
  { kind: "tool", key: "t:tc-bash", callId: "tc-bash", seq: 12, ts: at(10, 6), runId: "r1", name: "Bash", args: JSON.stringify({ command: "npm test" }), output: "", result: "ok", done: true, exitCode: 0 },
];

const trustedResponse = {
  thread_id: "w2",
  groups: [{
    parent_tool_call_id: "tc-code",
    parent_tool_name: "mcp__orbyn_engineering__orbyn_code_run",
    parent_description: "Code Mode run",
    run_id: "run_7c41e2",
    trusted: true,
    child_count: 3,
    children: [
      { tool_call_id: "code-run:run_7c41e2:1", index: 1, tool: "orbyn_thread_list", status: "ok", duration_ms: 12 },
      { tool_call_id: "code-run:run_7c41e2:2", index: 2, tool: "orbyn_thread_read", status: "failed", duration_ms: 1500 },
      { tool_call_id: "code-run:run_7c41e2:3", index: 3, tool: "orbyn_thread_update", status: "denied", duration_ms: 4 },
    ],
  }],
};

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
interface Call { url: string; method: string; person: string | null }
let calls: Call[];
let handler: (url: string, init?: RequestInit) => Promise<Response> | Response;

beforeEach(() => {
  calls = [];
  handler = () => json(trustedResponse);
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const url = String(input);
    calls.push({ url, method: init?.method ?? "GET", person: new Headers(init?.headers as HeadersInit | undefined).get("x-orbyn-person") });
    if (url === "/api/crew/threads/w2/tool-groups") return handler(url, init);
    return json({ code: "not_found", message: "Not found" }, 404);
  }));
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const renderExplain = () => render(
  <ExplainPanel
    botName="U2 · Builder"
    items={items}
    evidenceEvents={[]}
    entries={[]}
    live={false}
    cancelled={false}
    trusted
    workerThreadId="w2"
    sessionContext={null}
    questions={null}
  />,
);

describe("trusted Code Mode tool groups", () => {
  it("renders trusted groups with nested children under the Code Mode parent and keeps other calls in operation-label groups", async () => {
    const user = userEvent.setup();
    const view = renderExplain();
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Tool calls" }));
    expect(await screen.findByText("Grouped by Code Mode run")).toBeInTheDocument();
    await waitFor(() => expect(calls).toHaveLength(1));
    expect(calls[0]).toEqual({ url: "/api/crew/threads/w2/tool-groups", method: "GET", person: null });

    const groups = view.container.querySelectorAll("details.crew-tool-group");
    const trusted = view.container.querySelector("details.crew-tool-group[data-trusted='true']") as HTMLElement;
    expect(trusted).not.toBeNull();
    expect(groups).toHaveLength(3);
    expect(within(trusted).getByText("Code Mode run")).toBeInTheDocument();
    expect(within(trusted).getByText("3 calls")).toBeInTheDocument();
    expect(within(trusted).getByText("1 failed · 1 denied")).toBeInTheDocument();
    expect(within(trusted).getByText("mcp__orbyn_engineering__orbyn_code_run")).toBeInTheDocument();
    expect(within(trusted).getByText("orbyn_thread_list")).toBeInTheDocument();
    expect(within(trusted).getByText("Succeeded")).toBeInTheDocument();
    expect(within(trusted).getByText("12 ms")).toBeInTheDocument();
    expect(within(trusted).getByText("orbyn_thread_read")).toBeInTheDocument();
    expect(within(trusted).getByText("Failed")).toBeInTheDocument();
    expect(within(trusted).getByText("orbyn_thread_update")).toBeInTheDocument();
    expect(within(trusted).getByText("Denied")).toBeInTheDocument();
    expect(within(trusted).getByText("4 ms")).toBeInTheDocument();

    // Other tool calls keep today's operation-label grouping; the trusted parent is not regrouped heuristically.
    expect(screen.getByText("Grouped by operation label")).toBeInTheDocument();
    expect(screen.getByText(/other tool calls; no trusted Code Mode parent is recorded for them/)).toBeInTheDocument();
    expect(screen.getByText("Searched the code 1 times")).toBeInTheDocument();
    expect(screen.queryByText("Grouped by operation label: no trusted Code Mode parent mapping")).toBeNull();
    const heuristic = view.container.querySelectorAll("details.crew-tool-group:not([data-trusted])");
    expect(heuristic).toHaveLength(2);
    for (const group of heuristic) expect(group.textContent).not.toContain("orbyn_code_run");
  });

  it("falls back to operation-label grouping with honest copy when no trusted map is recorded", async () => {
    handler = () => json({ thread_id: "w2", groups: [] });
    const user = userEvent.setup();
    const view = renderExplain();
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Tool calls" }));
    expect(await screen.findByText(/Grouped by operation label: no trusted Code Mode parent mapping is recorded for this worker/)).toBeInTheDocument();
    expect(screen.queryByText("Grouped by Code Mode run")).toBeNull();
    expect(view.container.querySelectorAll("details.crew-tool-group[data-trusted='true']")).toHaveLength(0);
    expect(screen.getByText("Searched the code 1 times")).toBeInTheDocument();
    expect(view.container.querySelectorAll("details.crew-tool-group")).toHaveLength(3);
  });

  it("keeps the fallback grouping and says the trusted read failed when the mapping read errors", async () => {
    handler = () => json({ code: "internal_error", message: "Mapping unavailable." }, 500);
    const user = userEvent.setup();
    renderExplain();
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Tool calls" }));
    expect(await screen.findByText(/Grouped by operation label: the trusted Code Mode grouping couldn't be read \(Mapping unavailable\.\)/)).toBeInTheDocument();
    expect(screen.getByText("Searched the code 1 times")).toBeInTheDocument();
    expect(screen.queryByText("Grouped by Code Mode run")).toBeNull();
  });

  it("adds one expandable Code Mode run row with nested children to the Timeline at the parent's recorded time", async () => {
    const user = userEvent.setup();
    const view = renderExplain();
    await user.click(screen.getByRole("button", { name: /Explain execution/ }));
    await user.click(screen.getByRole("tab", { name: "Timeline" }));
    expect(await screen.findByText("10:05 · Code Mode run")).toBeInTheDocument();
    const row = screen.getByText("10:05 · Code Mode run").closest("li") as HTMLElement;
    expect(within(row).getByText(/3 calls · mcp__orbyn_engineering__orbyn_code_run · 1 failed · 1 denied/)).toBeInTheDocument();
    // The first trusted run is expanded; its recorded child calls are nested under it.
    expect(within(row).getByText("orbyn_thread_list")).toBeInTheDocument();
    expect(within(row).getByText("12 ms")).toBeInTheDocument();
    expect(within(row).getByText("Succeeded")).toBeInTheDocument();
    expect(within(row).getByText("orbyn_thread_read")).toBeInTheDocument();
    expect(within(row).getByText("Failed")).toBeInTheDocument();
    expect(screen.getByText(/Code Mode runs are grouped by their recorded parent mapping; child calls are nested under the parent\./)).toBeInTheDocument();
    // Timeline does not add the Tools-tab heuristic groups.
    expect(screen.queryByText("Searched the code 1 times")).toBeNull();
    expect(view.container.querySelectorAll(".crew-timeline li[data-trusted='true']")).toHaveLength(1);
  });
});
