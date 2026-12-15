import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import type { ThreadSetup } from "../../../generated/ThreadSetup";
import type { TerminalInfo } from "../../../generated/TerminalInfo";
import { useUi } from "../../../product/state/ui";
import { Toasts } from "../../../product/ui/Toasts";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import { WorktreeSetupCard } from "./WorktreeSetupCard";

const thread = (over: Partial<Thread> = {}): Thread => ({
  id: "th",
  project_id: "p",
  title: "New worktree",
  engine: "claude",
  model: null,
  cwd: "/repo",
  worktree: { path: "/repo/wt/feature", branch: "feature", base: "main" },
  skill_profile: null,
  active_run: null,
  last_run_state: null,
  scratch: false,
  created_at: "",
  updated_at: "",
  ...over,
});

const setup = (over: Partial<ThreadSetup> = {}): ThreadSetup => ({
  name: "install dependencies",
  blocking: false,
  phase: "preparing",
  exit_code: null,
  terminal_id: null,
  cancellable: false,
  ...over,
});

const terminal = (over: Partial<TerminalInfo> = {}): TerminalInfo => ({
  id: "term-1",
  thread_id: "th",
  title: "setup",
  group: "setup",
  direction: null,
  alive: true,
  exit_code: null,
  clients: 1,
  script: null,
  created_at: "2026-11-01T00:00:00Z",
  ...over,
});

const answer = (body: unknown, status = 200) =>
  new Response(body === undefined ? null : JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });

/** The mock service, with the setup and terminals each test needs. */
function serve() {
  const mock = installMockFetch();
  const base = globalThis.fetch;
  const state = {
    setup: null as ThreadSetup | null,
    cancelled: null as ThreadSetup | null,
    cancelMessage: null as string | null,
    terminals: [] as TerminalInfo[],
    terminalMessage: null as string | null,
  };
  const fetch = vi.fn(async (input: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    if (/^\/api\/threads\/[^/]+\/setup$/.test(input) && method === "GET") return answer(state.setup);
    if (/^\/api\/threads\/[^/]+\/setup\/cancel$/.test(input) && method === "POST") {
      if (state.cancelMessage) return answer({ code: "internal", message: state.cancelMessage }, 500);
      state.setup = state.cancelled;
      return answer(state.cancelled);
    }
    if (/^\/api\/threads\/[^/]+\/terminals$/.test(input) && method === "GET") {
      if (state.terminalMessage) return answer({ code: "unavailable", message: state.terminalMessage }, 503);
      return answer(state.terminals);
    }
    return base(input, init);
  });
  vi.stubGlobal("fetch", fetch);
  return { mock, state };
}

afterEach(() => {
  vi.useRealTimers();
});

it("says a setup is starting and offers its output and a way to stop it", async () => {
  const { state } = serve();
  state.setup = setup({ terminal_id: "term-1", cancellable: true });
  state.terminals = [terminal()];
  render(<WorktreeSetupCard thread={thread()} />);
  const card = await screen.findByRole("status", { name: "Worktree setup" });
  expect(card).toHaveTextContent("Working in a new worktree");
  expect(card).toHaveTextContent("/repo/wt/feature");
  expect(card).toHaveTextContent("feature");
  expect(card).toHaveTextContent("Starting setup: install dependencies");
  expect(screen.getByRole("button", { name: "Output" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Cancel setup" })).toBeEnabled();
});

it("says a blocking setup holds the first turn and a plain one does not", async () => {
  const { state } = serve();
  state.setup = setup({ phase: "running", blocking: true });
  const { unmount } = render(<WorktreeSetupCard thread={thread()} />);
  expect(await screen.findByText("Running setup: install dependencies. The first turn waits for it.")).toBeVisible();
  unmount();

  state.setup = setup({ phase: "running", blocking: false });
  render(<WorktreeSetupCard thread={thread()} />);
  expect(await screen.findByText("Running setup: install dependencies")).toBeVisible();
});

it("shows how a finished setup went, keeping a failure on screen", async () => {
  const { state } = serve();
  state.setup = setup({ phase: "finished", exit_code: 0 });
  const { unmount } = render(<WorktreeSetupCard thread={thread()} />);
  expect(await screen.findByText("Setup install dependencies finished")).toBeVisible();
  unmount();

  state.setup = setup({ phase: "finished", exit_code: 2 });
  render(<WorktreeSetupCard thread={thread()} />);
  expect(await screen.findByText("Setup install dependencies exited with code 2")).toBeVisible();
});

it("shows a setup that was stopped, including an exit code the shell never reported", async () => {
  const { state } = serve();
  state.setup = setup({ phase: "stopped" });
  const { unmount } = render(<WorktreeSetupCard thread={thread()} />);
  expect(await screen.findByText("Setup install dependencies stopped before it finished")).toBeVisible();
  unmount();

  state.setup = setup({ phase: "finished", exit_code: null });
  render(<WorktreeSetupCard thread={thread()} />);
  expect(await screen.findByText("Setup install dependencies exited with code ?")).toBeVisible();
});

it("renders nothing without a setup or a worktree", async () => {
  const { state } = serve();
  const { container, unmount } = render(<WorktreeSetupCard thread={thread()} />);
  await waitFor(() => expect(vi.mocked(fetch)).toHaveBeenCalled());
  expect(container).toBeEmptyDOMElement();
  unmount();

  state.setup = setup();
  render(<WorktreeSetupCard thread={thread({ worktree: null })} />);
  await waitFor(() => expect(vi.mocked(fetch)).toHaveBeenCalledTimes(2));
  expect(screen.queryByRole("status", { name: "Worktree setup" })).toBeNull();
});

it("cancels the setup and shows the state the service answers with", async () => {
  const { state } = serve();
  state.setup = setup({ phase: "running", cancellable: true });
  state.cancelled = setup({ phase: "stopped" });
  const user = userEvent.setup();
  render(<WorktreeSetupCard thread={thread()} />);
  await user.click(await screen.findByRole("button", { name: "Cancel setup" }));
  expect(await screen.findByText("Setup install dependencies stopped before it finished")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Cancel setup" })).toBeNull();
  expect(wireWrites()).toEqual([{ method: "POST", path: "/api/threads/th/setup/cancel", body: {} }]);
});

it("says a cancel failed and lets the person try again", async () => {
  const { state } = serve();
  state.setup = setup({ phase: "running", cancellable: true });
  state.cancelMessage = "The setup would not stop.";
  const user = userEvent.setup();
  render(
    <>
      <WorktreeSetupCard thread={thread()} />
      <Toasts />
    </>,
  );
  await user.click(await screen.findByRole("button", { name: "Cancel setup" }));
  expect(await screen.findByText("Couldn't cancel setup. The setup would not stop.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Cancel setup" })).toBeEnabled();
});

it("opens the setup's terminal when it is still open", async () => {
  const { state } = serve();
  state.setup = setup({ terminal_id: "term-1" });
  state.terminals = [terminal()];
  const user = userEvent.setup();
  render(<WorktreeSetupCard thread={thread()} />);
  await user.click(await screen.findByRole("button", { name: "Output" }));
  expect(useUi.getState().panelOpen).toBe(true);
  expect(useUi.getState().panelTab).toBe("terminal");
  expect(useUi.getState().terminalReveal).toMatchObject({ threadId: "th", group: "setup" });
});

it("says the setup terminal is closed when the service no longer lists it", async () => {
  const { state } = serve();
  state.setup = setup({ terminal_id: "term-1" });
  const user = userEvent.setup();
  render(
    <>
      <WorktreeSetupCard thread={thread()} />
      <Toasts />
    </>,
  );
  await user.click(await screen.findByRole("button", { name: "Output" }));
  expect(await screen.findByText("The setup terminal is closed.")).toBeVisible();
});

it("says output could not be opened when reading the terminals fails", async () => {
  const { state } = serve();
  state.setup = setup({ terminal_id: "term-1" });
  state.terminalMessage = "The terminals could not be read.";
  const user = userEvent.setup();
  render(
    <>
      <WorktreeSetupCard thread={thread()} />
      <Toasts />
    </>,
  );
  await user.click(await screen.findByRole("button", { name: "Output" }));
  expect(await screen.findByText("Couldn't open setup output. The terminals could not be read.")).toBeVisible();
});

it("reads a live setup again while it runs and stops once it is finished", async () => {
  const { state } = serve();
  state.setup = setup({ phase: "running" });
  render(<WorktreeSetupCard thread={thread()} />);
  expect(await screen.findByText("Running setup: install dependencies")).toBeVisible();
  state.setup = setup({ phase: "finished", exit_code: 0 });
  expect(await screen.findByText("Setup install dependencies finished", undefined, { timeout: 2500 })).toBeVisible();
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 1200));
  });
  expect(screen.getByText("Setup install dependencies finished")).toBeVisible();
});
