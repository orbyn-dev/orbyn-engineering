import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { engineTools } from "../../../mock/fixtures";
import { api, ApiFailure } from "../../api/client";
import type { Thread } from "../../api/types";
import { useWorkspace } from "../../product/state/workspace";
import { ToolsRow } from "./ToolsRow";
import { ToolsTab } from "./ToolsTab";

const thread = (engine: string) => ({ id: `frame-tools-${engine}`, engine }) as Thread;

beforeEach(() => {
  useWorkspace.setState({
    engines: { data: [{ id: "claude", name: "Claude Code" }, { id: "codex", name: "Codex" }] as never, error: null, loading: false },
  });
});
afterEach(() => vi.restoreAllMocks());

const ready = (tools = engineTools("claude")) => ({
  ...tools,
  groups: tools.groups.map((group) => ({ ...group, items: group.items.map((item) => ({ ...item, state: "ready" as const, reason: undefined, sign_in_url: undefined })) })),
});

it("thread-tools: lists the groups with their counts, each entry with its line and a status word, no switches, and Skills with Open Skills", async () => {
  vi.spyOn(api, "threadTools").mockResolvedValue({ ...ready(), source: "run" });
  render(<ToolsTab threadId="frame-tools-a" engine="claude" />);
  const mcp = await screen.findByRole("region", { name: "Your MCP servers" });
  expect(screen.getByText(/Claude Code · reported when this run started/)).toBeVisible();
  for (const name of ["Built-in", "Orbyn", "Your MCP servers", "Connectors", "Plugins", "Skills"]) {
    expect(screen.getByRole("region", { name })).toBeVisible();
  }
  expect(within(mcp).getByText("github")).toBeVisible();
  expect(within(mcp).getByText("Repos, issues and pull requests")).toBeVisible();
  expect(within(mcp).getAllByText("Ready")).toHaveLength(2);
  expect(within(screen.getByRole("region", { name: "Connectors" })).getByText("Vercel")).toBeVisible();
  expect(within(screen.getByRole("region", { name: "Skills" })).getByText("39")).toBeVisible();
  expect(screen.getByRole("link", { name: "Open Skills" })).toBeVisible();
  expect(screen.queryByRole("switch")).toBeNull();
  expect(screen.queryByRole("checkbox")).toBeNull();
});

it("thread-tools-problem: a failed server says why with Details, a connector offers Sign in, and the card row names both on its second line", async () => {
  const user = userEvent.setup();
  vi.spyOn(api, "threadTools").mockResolvedValue({ ...engineTools("claude"), source: "run" });
  const tab = render(<ToolsTab threadId="frame-tools-b" engine="claude" />);
  const mcp = await screen.findByRole("region", { name: "Your MCP servers" });
  expect(within(mcp).getByText("Couldn’t start. Command not found.")).toBeVisible();
  expect(within(mcp).getByText("Failed")).toBeVisible();
  await user.click(within(mcp).getByRole("button", { name: "Details" }));
  expect(screen.getByText("Command not found: pg-mcp")).toBeVisible();
  const connectors = screen.getByRole("region", { name: "Connectors" });
  expect(within(connectors).getByText("Needs sign-in")).toBeVisible();
  expect(within(connectors).getByRole("link", { name: /Sign in/ })).toHaveAttribute("href", "https://claude.ai/settings/connectors");
  expect(screen.queryByRole("switch")).toBeNull();
  tab.unmount();
  render(<ToolsRow thread={thread("claude")} />);
  expect(await screen.findByText("1 needs sign-in · 1 failed")).toHaveClass("tg-card-bad");
});

it("thread-tools-codex: leaves out the built-in group with one quiet line, counts a starting entry beside the ready ones, and names Codex in the header", async () => {
  vi.spyOn(api, "threadTools").mockResolvedValue(engineTools("codex"));
  const tab = render(<ToolsTab threadId="frame-tools-c" engine="codex" />);
  await screen.findByRole("region", { name: "Connectors" });
  expect(screen.getByText(/Codex · checked/)).toBeVisible();
  expect(screen.queryByRole("region", { name: "Built-in" })).toBeNull();
  expect(screen.getByText("Codex doesn’t report its built-in tools.")).toBeVisible();
  const connectors = screen.getByRole("region", { name: "Connectors" });
  expect(within(connectors).getByText("Starting…")).toBeVisible();
  expect(within(connectors).getByText("Needs sign-in")).toBeVisible();
  expect(screen.getByRole("link", { name: "Open Skills" })).toBeVisible();
  tab.unmount();
  render(<ToolsRow thread={thread("codex")} />);
  expect(await screen.findByText("8 ready · 1 starting")).toBeVisible();
  expect(screen.getByText("1 needs sign-in")).toHaveClass("amb");
});

it("thread-tools-empty: before the first run it says nothing was reported and when it fills in, and still offers Skills", async () => {
  const tools = { ...engineTools("claude"), reported: false, groups: [{ id: "skills" as const, count: 39, items: [] }], not_reported: ["builtin", "orbyn", "mcp", "connectors", "plugins"] };
  vi.spyOn(api, "threadTools").mockResolvedValue(tools);
  const tab = render(<ToolsTab threadId="frame-tools-d" engine="claude" />);
  expect(await screen.findByText("No tools reported for this run")).toBeVisible();
  expect(screen.getByText("Claude Code reports its tools when a run starts. They appear here after the next message.")).toBeVisible();
  expect(within(screen.getByRole("region", { name: "Skills" })).getByText("39")).toBeVisible();
  expect(screen.getByRole("link", { name: "Open Skills" })).toBeVisible();
  tab.unmount();
  // The frame's card row says "Not reported"; the app says Shown once this engine has run.
  render(<ToolsRow thread={thread("claude")} />);
  expect(await screen.findByText("Shown once this engine has run")).toBeVisible();
});

it("thread-tools-loading: draws no skeleton for a quick answer, a skeleton after 400 ms, and the rows when it arrives", async () => {
  vi.useFakeTimers();
  try {
    let answer!: (value: never) => void;
    vi.spyOn(api, "threadTools").mockReturnValueOnce(new Promise((resolve) => (answer = resolve as never)));
    const { container } = render(<ToolsTab threadId="frame-tools-e" engine="claude" />);
    await act(() => vi.advanceTimersByTimeAsync(300));
    expect(container.querySelector(".tg-skel")).toBeNull();
    await act(() => vi.advanceTimersByTimeAsync(200));
    expect(container.querySelector(".tg-skel")).not.toBeNull();
    answer(engineTools("claude") as never);
    await act(() => vi.advanceTimersByTimeAsync(10));
    expect(container.querySelector(".tg-skel")).toBeNull();
    expect(screen.getByRole("region", { name: "Your MCP servers" })).toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it("thread-tools-loading: when the engine does not answer the tab says so with Try again, and the card row says it could not read", async () => {
  vi.spyOn(api, "threadTools").mockRejectedValue(new ApiFailure("engine_failed", "Claude did not answer.", 500));
  const tab = render(<ToolsTab threadId="frame-tools-f" engine="claude" />);
  const alert = await screen.findByRole("alert");
  expect(within(alert).getByText("Couldn’t read the tools.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Try again" })).toBeEnabled();
  tab.unmount();
  // The frame's card row reads "Not reported yet"; the app reads "Couldn’t read".
  render(<ToolsRow thread={thread("claude")} />);
  expect(await screen.findByText("Couldn’t read")).toBeVisible();
});
