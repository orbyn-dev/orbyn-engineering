import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Project, Thread } from "../../../../api/types";
import type { CrewClassesView } from "../../../../generated/CrewClassesView";
import { useDraftStore } from "../../../../product/state/draftStore";
import { useConnection } from "../../../../product/state/connection";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { PathClasses } from "./PathClasses";

const read: CrewClassesView = {
  built_in: "Everything else", rules: [], problems: [], notes: [], working_copy_differs: false,
  worktree: "feat/crew-map", linked_worktree: true,
};

const thread = (over: Partial<Thread> = {}): Thread => ({
  id: "t-1", project_id: "p-app", title: "A thread", engine: "claude", model: null, cwd: "/work/orbyn-app", worktree: null,
  skill_profile: null, active_run: null, last_run_state: null, created_at: "", updated_at: "", ...over,
} as Thread);

function setup(view: CrewClassesView, threads: Thread[], open: string | null) {
  const mock = installMockFetch();
  mock.reset("crew-classes");
  const original = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation(async (input, init) =>
    String(input).includes("/api/crew/classes?") ? new Response(JSON.stringify(view), { status: 200 }) : original(input, init));
  useWorkspace.setState({
    projects: { data: [{ id: "p-app", name: "orbyn-app" } as Project], error: null, loading: false },
    threads: Object.fromEntries(threads.map((one) => [one.id, one])),
  });
  useUi.setState({ lastThreadId: open });
}

beforeEach(() => {
  window.location.hash = "";
  useConnection.setState({ remote: false, crewPreview: true });
  useDraftStore.getState().setReuseWorktree(null);
});

const worktree = (branch: string) => ({ path: `/wt/${branch.replace("/", "-")}`, branch, base: "main" });

describe("the read-only banner on Path classes", () => {
  it("says the file is in another worktree when the open thread works elsewhere", async () => {
    setup(read, [thread({ worktree: worktree("feat/other") })], "t-1");
    render(<PathClasses />);
    const banner = await screen.findByRole("note", { name: "Read-only" });
    expect(banner).toHaveTextContent("Read-only · not this thread’s worktree");
    expect(banner).toHaveTextContent(".orbyn/crew.json is in the worktree feat/crew-map. Classes here can be read, not changed.");
  });

  it("says checkout, not worktree, when the file is in a folder that is not a linked worktree, and starts a thread there", async () => {
    const user = userEvent.setup();
    setup({ ...read, worktree: "orbyn-app", linked_worktree: false }, [thread({ worktree: worktree("feat/other") })], "t-1");
    render(<PathClasses />);
    const banner = await screen.findByRole("note", { name: "Read-only" });
    expect(banner).toHaveTextContent(".orbyn/crew.json is in the checkout orbyn-app. Classes here can be read, not changed.");
    await user.click(screen.getByRole("button", { name: "Start a thread here" }));
    expect(window.location.hash).toContain("/new");
    expect(useDraftStore.getState().reuseWorktree).toBeNull();
  });

  it("draws no banner for a thread in the file's own worktree, with no open thread, or when the read names no checkout", async () => {
    setup(read, [thread({ worktree: worktree("feat/crew-map") })], "t-1");
    const first = render(<PathClasses />);
    await screen.findByRole("table", { name: "Path classes" });
    expect(screen.queryByRole("note", { name: "Read-only" })).toBeNull();
    first.unmount();

    setup(read, [thread({ worktree: worktree("feat/other") })], null);
    const second = render(<PathClasses />);
    await screen.findByRole("table", { name: "Path classes" });
    expect(screen.queryByRole("note", { name: "Read-only" })).toBeNull();
    second.unmount();

    setup({ ...read, worktree: null }, [thread({ worktree: worktree("feat/other") })], "t-1");
    render(<PathClasses />);
    await screen.findByRole("table", { name: "Path classes" });
    expect(screen.queryByRole("note", { name: "Read-only" })).toBeNull();
  });

  it("starts a thread in the file's worktree when a thread of ours already works there", async () => {
    const user = userEvent.setup();
    setup(read, [thread({ worktree: worktree("feat/other") }), thread({ id: "t-2", worktree: worktree("feat/crew-map") })], "t-1");
    render(<PathClasses />);
    await user.click(await screen.findByRole("button", { name: "Start a thread here" }));
    expect(window.location.hash).toContain("/new");
    expect(useDraftStore.getState().reuseWorktree).toBe("feat-crew-map");
  });

  it("offers no Start a thread here for a linked worktree no thread of ours works in", async () => {
    setup(read, [thread({ worktree: worktree("feat/other") })], "t-1");
    render(<PathClasses />);
    await screen.findByRole("note", { name: "Read-only" });
    expect(screen.queryByRole("button", { name: "Start a thread here" })).toBeNull();
  });
});
