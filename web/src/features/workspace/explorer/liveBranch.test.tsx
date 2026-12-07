import { act, configure, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import "../../../app/routeScreens.test-support";
import { App } from "../../../app/App";
import type { HubSink } from "../../../api/streamHub";
import type { VcsBranch } from "../../../generated/VcsBranch";
import { installMockFetch } from "../../../test-support";
import { useUi } from "../../../product/state/ui";
import { useExplorer } from "./store";

const vcs: { topic: string; sink: HubSink; stop: ReturnType<typeof vi.fn> }[] = [];
vi.mock("../../../api/streamHub", async (original) => {
  const real = await original<typeof import("../../../api/streamHub")>();
  return {
    ...real,
    followTopic: (topic: string, sink: HubSink, legacy: () => () => void) => {
      if (!topic.startsWith("vcs-branch:")) return real.followTopic(topic, sink, legacy);
      const stop = vi.fn();
      vcs.push({ topic, sink, stop });
      return stop;
    },
  };
});

vi.setConfig({ testTimeout: 20_000 });
beforeEach(() => {
  configure({ asyncUtilTimeout: 5000 });
  vcs.length = 0;
  useExplorer.getState().reset();
  installMockFetch();
  useUi.setState({ projectFolders: true, panelOpen: false, panelTab: null, panelTabOrder: ["diff", "browser", "activity", "side", "tools"], panelTabsClosed: ["diff", "browser", "activity", "side", "tools"], layouts: {}, leftBarView: "files", explorerOpen: {}, sidebarWidth: 224 });
  useUi.getState().setPrefs({ welcomeDone: true });
  window.location.hash = "#/threads/t-done";
});
afterEach(() => {
  configure({ asyncUtilTimeout: 1000 });
  vi.restoreAllMocks();
});

const treeOf = () => screen.getByRole("tree", { name: "Projects, worktrees and files" });
const topbar = () => document.querySelector<HTMLElement>(".topbar")!;
const frame = (extra: Partial<VcsBranch> = {}): VcsBranch => ({ project_id: "p-app", worktree_id: "p-app-main", branch: "main", detached: false, head: "abc1234", upstream: "origin/main", ahead: 0, behind: 0, ...extra });
/** The latest stream the window opened for the worktrees it holds. */
const stream = () => vcs.at(-1)!;
const push = (...events: VcsBranch[]) => act(() => stream().sink.frames(events));

async function drawn() {
  render(<App />);
  expect(await screen.findByRole("treeitem", { name: /^main/ })).toBeInTheDocument();
  await waitFor(() => expect(vcs.length).toBeGreaterThan(0));
  await waitFor(() => expect(within(topbar()).getByText("main")).toBeInTheDocument());
}

it("vcs-branch-live: follows the worktrees the explorer holds, leaving out a folder that is gone", async () => {
  await drawn();
  const pairs = JSON.parse(stream().topic.slice("vcs-branch:".length)) as [string, string][];
  expect(pairs).toContainEqual(["p-app", "p-app-main"]);
  expect(pairs).toContainEqual(["p-app", "p-app-locked"]);
  expect(pairs).not.toContainEqual(["p-app", "p-app-gone"]);
});

it("vcs-branch-live: a checkout made outside the app renames the worktree row in the explorer", async () => {
  await drawn();
  await push(frame({ branch: "feature/outside", head: "9f8e7d6" }));
  expect(await within(treeOf()).findByRole("treeitem", { name: /^feature\/outside/ })).toBeInTheDocument();
  expect(within(treeOf()).queryByRole("treeitem", { name: /^main/ })).toBeNull();
});

it("vcs-branch-live: a detached HEAD outside the app drops the branch name from the explorer row and shows the commit in the title bar", async () => {
  await drawn();
  await push(frame({ branch: null, detached: true, head: "9f8e7d6" }));
  expect(await within(topbar()).findByText("9f8e7d6")).toBeInTheDocument();
  expect(within(treeOf()).queryByRole("treeitem", { name: /^main/ })).toBeNull();
});

it("vcs-branch-live: a checkout made outside the app changes the branch in the thread's title bar", async () => {
  await drawn();
  await push(frame({ branch: "feature/outside" }));
  expect(await within(topbar()).findByText("feature/outside")).toBeInTheDocument();
  expect(within(topbar()).queryByText("main")).toBeNull();
});

it("vcs-branch-live: a frame for another worktree leaves this thread's branch alone", async () => {
  await drawn();
  await push(frame({ worktree_id: "p-app-approval", branch: "elsewhere" }));
  expect(within(topbar()).getByText("main")).toBeInTheDocument();
  expect(within(topbar()).queryByText("elsewhere")).toBeNull();
});

it("vcs-branch-live: a stream that fails or closes keeps the last branch in the title bar and the explorer", async () => {
  await drawn();
  await push(frame({ branch: "feature/outside" }));
  await within(topbar()).findByText("feature/outside");
  act(() => {
    stream().sink.status("down");
    stream().sink.closed("gone");
  });
  expect(within(topbar()).getByText("feature/outside")).toBeInTheDocument();
  expect(within(treeOf()).getByRole("treeitem", { name: /^feature\/outside/ })).toBeInTheDocument();
});

it("vcs-branch-live: leaving the screen closes the stream", async () => {
  const view = render(<App />);
  await waitFor(() => expect(vcs.length).toBeGreaterThan(0));
  view.unmount();
  expect(vcs.every((entry) => entry.stop.mock.calls.length > 0)).toBe(true);
});

it("vcs-branch-live: the branch switcher marks the branch an outside checkout moved to", async () => {
  const user = userEvent.setup();
  const base = fetch;
  let current = "main";
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) =>
    /^\/api\/threads\/[^/?]+\/branches$/.test(input) && (init?.method ?? "GET") === "GET"
      ? new Response(JSON.stringify([{ name: "main", current: current === "main", remote: false }, { name: "feature/outside", current: current === "feature/outside", remote: false }]), { status: 200, headers: { "Content-Type": "application/json" } })
      : base(input, init)));
  await drawn();
  await user.click(screen.getByRole("button", { name: "Thread menu" }));
  await user.click(await screen.findByRole("menuitem", { name: "Details" }));
  await user.click(await screen.findByRole("button", { name: /^Branch main/ }));
  const dialog = within(await screen.findByRole("dialog", { name: "Switch branch" }));
  await waitFor(() => expect(dialog.getByRole("button", { name: /^Current\s*main|main\s*Current/ })).toBeDisabled());
  current = "feature/outside";
  await push(frame({ branch: "feature/outside" }));
  await waitFor(() => expect(dialog.getByRole("button", { name: /feature\/outside/ })).toBeDisabled());
  expect(dialog.getByRole("button", { name: /^main/ })).toBeEnabled();
});
