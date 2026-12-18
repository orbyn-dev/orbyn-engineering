import { act, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import type { ThreadSetup } from "../../../generated/ThreadSetup";
import { installMockFetch } from "../../../test-support";
import { WorktreeSetupCard } from "./WorktreeSetupCard";

type Follow = { thread: string; onSetup: (setup: ThreadSetup | null) => void; onStatus: (live: boolean) => void; stopped: boolean };
const follows: Follow[] = [];
vi.mock("../../../api/setupTopic", () => ({
  followSetup: (thread: string, onSetup: Follow["onSetup"], onStatus: Follow["onStatus"]) => {
    const follow: Follow = { thread, onSetup, onStatus, stopped: false };
    follows.push(follow);
    return () => { follow.stopped = true; };
  },
}));

const thread: Thread = {
  id: "th", project_id: "p", title: "New worktree", engine: "claude", model: null, cwd: "/repo",
  worktree: { path: "/repo/wt/feature", branch: "feature", base: "main" },
  skill_profile: null, active_run: null, last_run_state: null, scratch: false, created_at: "", updated_at: "",
};
const setup = (over: Partial<ThreadSetup> = {}): ThreadSetup => ({
  name: "install dependencies", blocking: false, phase: "running", exit_code: null, terminal_id: null, cancellable: false, ...over,
});

afterEach(() => { follows.length = 0; vi.useRealTimers(); });

/** The service reads of the setup; the card's own poll is the only thing that makes more than the first. */
function countReads() {
  installMockFetch();
  const base = globalThis.fetch;
  let reads = 0;
  const fetch = vi.fn(async (input: string, init?: RequestInit) => {
    if (/^\/api\/threads\/[^/]+\/setup$/.test(input) && (init?.method ?? "GET") === "GET") {
      reads += 1;
      return new Response(JSON.stringify(setup()), { status: 200, headers: { "Content-Type": "application/json" } });
    }
    return base(input, init);
  });
  vi.stubGlobal("fetch", fetch);
  return () => reads;
}

it("follows the thread's setup topic and shows each frame it sends", async () => {
  countReads();
  render(<WorktreeSetupCard thread={thread} />);
  expect(await screen.findByText("Setting up worktree (install dependencies)…")).toBeVisible();
  expect(follows.map((f) => f.thread)).toEqual(["th"]);
  act(() => { follows[0]!.onStatus(true); follows[0]!.onSetup(setup({ phase: "finished", exit_code: 2 })); });
  expect(await screen.findByText("Worktree setup (install dependencies) exited with code 2")).toBeVisible();
  act(() => { follows[0]!.onSetup(null); });
  expect(screen.queryByRole("status", { name: "Worktree setup" })).toBeNull();
});

it("reads the setup again each second only while the topic is not live", async () => {
  const reads = countReads();
  render(<WorktreeSetupCard thread={thread} />);
  expect(await screen.findByText("Setting up worktree (install dependencies)…")).toBeVisible();
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  try {
    act(() => { follows[0]!.onStatus(true); });
    const live = reads();
    await act(async () => { await vi.advanceTimersByTimeAsync(2300); });
    expect(reads()).toBe(live);
    act(() => { follows[0]!.onStatus(false); });
    await act(async () => { await vi.advanceTimersByTimeAsync(1300); });
    expect(reads()).toBeGreaterThan(live);
  } finally {
    vi.useRealTimers();
  }
});

it("stops following when the card goes away", async () => {
  countReads();
  const { unmount } = render(<WorktreeSetupCard thread={thread} />);
  await screen.findByText("Setting up worktree (install dependencies)…");
  unmount();
  expect(follows[0]!.stopped).toBe(true);
});
