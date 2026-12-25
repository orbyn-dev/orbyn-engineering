import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as client from "../../api/client";
import type { Thread } from "../../api/types";
import type { ThreadFamily } from "../../generated/ThreadFamily";
import { useWorkspace } from "../../product/state/workspace";
import { botTabId, useUi } from "../../product/state/ui";
import { setViewportWidth } from "../../test-support";
import { useBotSessionFocus } from "../crew";
import { FamilyChip, FamilyLine, FamilyPanel } from "./index";

const make = (id: string, parent: string | null, relation: string | null, title = `Thread ${id}`): Thread =>
  ({
    id,
    project_id: "p1",
    title,
    engine: "claude",
    model: null,
    cwd: "/x",
    worktree: null,
    skill_profile: null,
    active_run: null,
    last_run_state: "completed",
    created_at: "2026-11-20T12:00:00Z",
    updated_at: new Date(Date.now() - 2 * 3_600_000).toISOString(),
    scratch: false,
    lifecycle: { parent_thread_id: parent, relation } as Thread["lifecycle"],
  }) as Thread;

const root = make("a", null, null, "Fix login redirect");
const fork = make("b", "a", "fork", "Try cookie-based redirect");
const side = make("c", "a", "side", "<img src=x onerror=alert(1)>");
const family = (threads: Thread[], thread_id: string): ThreadFamily => ({ thread_id, root_thread_id: "a", threads });

function serve(threads: Thread[], thread_id = "a") {
  return vi.spyOn(client, "request").mockResolvedValue(family(threads, thread_id) as never);
}

beforeEach(() => {
  window.location.hash = "";
  useWorkspace.setState({ threads: { a: root, b: fork, c: side } } as never);
});
afterEach(() => vi.restoreAllMocks());

describe("Linked chip", () => {
  it("counts the other threads and opens the tree, root first", async () => {
    serve([root, fork, side]);
    const user = userEvent.setup();
    render(<FamilyChip thread={root} />);
    await user.click(await screen.findByRole("button", { name: "Linked threads" }));
    expect(screen.getByRole("button", { name: "Linked threads" })).toHaveTextContent("Linked 2");
    const dialog = await screen.findByRole("dialog", { name: "Linked threads" });
    expect(within(dialog).getByText("Linked threads · 3 in this family")).toBeInTheDocument();
    const rows = within(dialog).getAllByRole("link");
    expect(rows).toHaveLength(3);
    expect(rows[0]).toHaveAttribute("aria-current", "true");
    expect(within(rows[0]!).getByText("Root")).toBeInTheDocument();
    expect(within(rows[1]!).getByText("Fork")).toBeInTheDocument();
  });

  it("draws a hostile title as text and opens the thread on a click", async () => {
    serve([root, fork, side]);
    const user = userEvent.setup();
    const { container } = render(<FamilyChip thread={root} />);
    await user.click(await screen.findByRole("button", { name: "Linked threads" }));
    const dialog = await screen.findByRole("dialog", { name: "Linked threads" });
    expect(within(dialog).getByText("<img src=x onerror=alert(1)>")).toBeInTheDocument();
    expect(document.querySelector("img")).toBeNull();
    expect(container.querySelector("img")).toBeNull();
    await user.click(within(dialog).getByRole("link", { name: /Try cookie-based redirect/ }));
    expect(window.location.hash).toBe("#/threads/b");
  });

  it("reads once and makes no write", async () => {
    const spy = serve([root, fork]);
    render(<FamilyChip thread={root} />);
    await screen.findByRole("button", { name: "Linked threads" });
    expect(spy).toHaveBeenCalledTimes(1);
    expect(spy).toHaveBeenCalledWith("GET", "/api/threads/a/family", undefined, expect.anything());
  });

  it("is not there for a thread with no relatives", async () => {
    useWorkspace.setState({ threads: { a: root } } as never);
    const spy = serve([root]);
    render(<FamilyChip thread={root} />);
    await waitFor(() => expect(spy).toHaveBeenCalled());
    await act(async () => undefined);
    expect(screen.queryByRole("button", { name: "Linked threads" })).toBeNull();
  });

  it("shows the chip without a count while the family loads, for a thread known to have a parent", async () => {
    vi.spyOn(client, "request").mockReturnValue(new Promise(() => undefined) as never);
    render(<FamilyChip thread={fork} />);
    const chip = await screen.findByRole("button", { name: "Linked threads" });
    expect(chip).toHaveTextContent(/^Linked$/);
    expect(chip).toBeDisabled();
    fireEvent.click(chip);
    expect(chip).toHaveAttribute("aria-expanded", "false");
    expect(chip).not.toHaveAttribute("data-pressed");
  });

  it("is not there when the family cannot be read", async () => {
    const spy = vi.spyOn(client, "request").mockRejectedValue(new client.ApiFailure("unexpected", "no", 500));
    render(<FamilyChip thread={fork} />);
    await waitFor(() => expect(spy).toHaveBeenCalled());
    await waitFor(() => expect(screen.queryByRole("button", { name: "Linked threads" })).toBeNull());
  });

  it("routes Crew subagent worker clicks to the parent thread's native bot:<botId> panel tab instead of navigating to a read-only subagent page", async () => {
    useBotSessionFocus.getState().clear();
    useUi.setState({ panelOpen: false, panelTab: "activity" });
    const crewWorker = make("w-rev", "a", "subagent", "Crew @review");
    const crewBuildWorker = make("w-build", "a", "subagent", "Worker custom title");
    useWorkspace.setState({
      threads: { a: root, b: fork, "w-rev": crewWorker, "w-build": crewBuildWorker },
    } as never);
    serve([root, fork, crewWorker, crewBuildWorker]);
    const user = userEvent.setup();

    render(
      <FamilyChip
        thread={fork}
        bots={[
          {
            thread_id: "a",
            bot_id: "build",
            bot_name: "Builder",
            role: "builder",
            face_shape: "squircle",
            face_color: "#4F8EF7",
            state: "dormant",
            status_label: "Done",
            active_task_id: null,
            queue_depth: 0,
            worker_thread_id: "w-build",
          },
        ]}
      />,
    );

    await user.click(await screen.findByRole("button", { name: "Linked threads" }));
    const dialog = await screen.findByRole("dialog", { name: "Linked threads" });

    // Clicking Crew @review focuses parent "a" + opens bot:review right-panel tab (NOT #/threads/w-rev).
    await user.click(within(dialog).getByRole("link", { name: /Crew @review/ }));
    expect(window.location.hash).toBe("#/threads/a");
    expect(useUi.getState().panelOpen).toBe(true);
    expect(useUi.getState().panelTab).toBe(botTabId("review"));
    expect(useBotSessionFocus.getState().focused).toMatchObject({
      id: "review",
      label: "Reviewer",
      threadId: "a",
      workerThreadId: "w-rev",
    });

    // Wait for popover close before reopening for the second click check.
    const chip = screen.getByRole("button", { name: "Linked threads" });
    await waitFor(() => expect(chip).toHaveAttribute("aria-expanded", "false"));
    await user.click(chip);
    const reopened = await screen.findByRole("dialog", { name: "Linked threads" });
    await user.click(within(reopened).getByRole("link", { name: /Worker custom title/ }));
    expect(window.location.hash).toBe("#/threads/a");
    expect(useUi.getState().panelTab).toBe(botTabId("build"));
    expect(useBotSessionFocus.getState().focused).toMatchObject({
      id: "build",
      label: "Builder",
      threadId: "a",
      workerThreadId: "w-build",
    });
    useBotSessionFocus.getState().clear();
  });
});

describe("relation line", () => {
  it.each([
    [fork, /Fork of/],
    [make("live-side", "a", "side_chat"), /Side chat of/],
  ] as const)("names the relation and links the parent for %s", (thread, label) => {
    render(<FamilyLine thread={thread} />);
    expect(screen.getByText(label)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Fix login redirect" })).toHaveAttribute("href", "#/threads/a");
  });
  it("is absent for the root", () => {
    const { container } = render(<FamilyLine thread={root} />);
    expect(container).toBeEmptyDOMElement();
  });
});

describe("panel tab", () => {
  it("lists the family", async () => {
    serve([root, fork]);
    render(<FamilyPanel thread={root} />);
    expect(await screen.findByRole("link", { name: /Try cookie-based redirect/ })).toBeInTheDocument();
  });

  it("shows an empty history without offering a side fork", async () => {
    serve([root]);
    render(<FamilyPanel thread={root} />);
    await screen.findByText("No linked threads");
    expect(screen.queryByRole("button", { name: "Start a linked thread" })).toBeNull();
  });

  it("shows quiet bars while loading", () => {
    vi.spyOn(client, "request").mockReturnValue(new Promise(() => undefined) as never);
    render(<FamilyPanel thread={root} />);
    const loading = screen.getByLabelText("Loading linked threads");
    expect(loading).toHaveAttribute("aria-busy", "true");
    expect(loading.querySelectorAll(".fam-skel-row")).toHaveLength(3);
  });

  it("shows a concise load error on a failed read and Retry reads again", async () => {
    const spy = vi.spyOn(client, "request").mockRejectedValueOnce(new client.ApiFailure("unexpected", "no", 500)).mockResolvedValue(family([root, fork], "a") as never);
    const user = userEvent.setup();
    render(<FamilyPanel thread={root} />);
    expect(await screen.findByText("Couldn’t load linked threads.")).toBeInTheDocument();
    expect(screen.queryByText(/The thread is fine/)).toBeNull();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("link", { name: /Try cookie-based redirect/ })).toBeInTheDocument();
    expect(spy).toHaveBeenCalledTimes(2);
  });

  it("exposes a Linked threads region landmark and supports Arrow/Home/End keyboard navigation", async () => {
    serve([root, fork, side]);
    const user = userEvent.setup();
    render(<FamilyPanel thread={root} />);
    const region = await screen.findByRole("region", { name: "Linked threads" });
    const rows = within(region).getAllByRole("link");
    expect(rows).toHaveLength(3);

    rows[0]!.focus();
    await user.keyboard("{ArrowDown}");
    expect(rows[1]).toHaveFocus();
    await user.keyboard("{End}");
    expect(rows[2]).toHaveFocus();
    await user.keyboard("{Home}");
    expect(rows[0]).toHaveFocus();
    await user.keyboard("{ArrowUp}");
    expect(rows[2]).toHaveFocus();
    await user.keyboard("{ArrowUp}{Enter}");
    expect(window.location.hash).toBe("#/threads/b");
  });
});

describe("thread family frames", () => {
  const familyThread = (id: string, parent: string | null, relation: string | null, title: string, over: Partial<Thread> = {}): Thread =>
    ({
      ...make(id, parent, relation, title),
      ...over,
      lifecycle: {
        ...make(id, parent, relation, title).lifecycle,
        ...(over.lifecycle ?? {}),
      } as Thread["lifecycle"],
    }) as Thread;

  const five = () => {
    const rRoot = familyThread("a", null, null, "Fix login redirect", {
      active_run: { state: "running" } as Thread["active_run"],
    });
    const rFork = familyThread("b", "a", "fork", "Try cookie-based redirect", {
      updated_at: new Date(Date.now() - 86_460_000).toISOString(),
    });
    const rSub1 = familyThread("d", "b", "subagent", "Run the e2e shard", {
      updated_at: new Date(Date.now() - 86_460_000).toISOString(),
      lifecycle: { parent_thread_id: "b", relation: "subagent", archived_at: "2026-11-21T12:00:00Z" } as Thread["lifecycle"],
    });
    const rSide = familyThread("c", "a", "side", "Where is inside() used?", {
      updated_at: new Date(Date.now() - 3 * 3_600_000 - 60_000).toISOString(),
    });
    const rSub2 = familyThread("e", "a", "subagent", "Check callers of after()", {
      engine: "codex",
      updated_at: new Date(Date.now() - 3 * 3_600_000 - 60_000).toISOString(),
    });
    return { rRoot, rFork, rSub1, rSide, rSub2, list: [rRoot, rFork, rSub1, rSide, rSub2] };
  };

  beforeEach(() => {
    useWorkspace.setState({
      engines: {
        status: "ready",
        data: [
          { id: "claude", name: "Claude Code" },
          { id: "codex", name: "Codex" },
        ],
        error: null,
      },
    } as never);
  });

  it("t3gap-family-header: renders the relation line and Linked 4 chip for fork, side, subagent and root headers", async () => {
    const { rRoot, rFork, rSide, rSub2, list } = five();
    useWorkspace.setState({ threads: Object.fromEntries(list.map((entry) => [entry.id, entry])) } as never);
    serve(list);

    const forkView = render(<><FamilyLine thread={rFork} /><FamilyChip thread={rFork} /></>);
    expect(screen.getByText(/Fork of/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Fix login redirect" })).toHaveAttribute("href", "#/threads/a");
    const forkChip = await screen.findByRole("button", { name: "Linked threads" });
    expect(forkChip).toHaveTextContent("Linked 4");
    expect(forkChip).toHaveAttribute("aria-haspopup", "dialog");
    expect(forkChip).toHaveAttribute("aria-expanded", "false");
    forkView.unmount();

    const sideView = render(<><FamilyLine thread={rSide} /><FamilyChip thread={rSide} /></>);
    // The stage draws "Linked to"; the app's model labels the side relation "Side chat" and formats "<relation> of".
    expect(screen.getByText(/Side chat of/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Fix login redirect" })).toHaveAttribute("href", "#/threads/a");
    expect(await screen.findByRole("button", { name: "Linked threads" })).toHaveTextContent("Linked 4");
    sideView.unmount();

    const subView = render(<><FamilyLine thread={rSub2} /><FamilyChip thread={rSub2} /></>);
    expect(screen.getByText(/Subagent of/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Fix login redirect" })).toHaveAttribute("href", "#/threads/a");
    expect(await screen.findByRole("button", { name: "Linked threads" })).toHaveTextContent("Linked 4");
    subView.unmount();

    render(<><FamilyLine thread={rRoot} /><FamilyChip thread={rRoot} /></>);
    expect(screen.queryByText(/ of /)).toBeNull();
    expect(await screen.findByRole("button", { name: "Linked threads" })).toHaveTextContent("Linked 4");
  });

  it("t3gap-family-tree: opens the 5-member tree root-first with depths, archived members, engines and status, and a row opens that thread", async () => {
    const { rRoot, list } = five();
    useWorkspace.setState({ threads: Object.fromEntries(list.map((entry) => [entry.id, entry])) } as never);
    serve(list);
    const user = userEvent.setup();
    const view = render(<FamilyChip thread={rRoot} />);
    const chip = await screen.findByRole("button", { name: "Linked threads" });
    expect(chip).toHaveTextContent("Linked 4");
    await user.click(chip);
    expect(chip).toHaveAttribute("aria-expanded", "true");

    const dialog = await screen.findByRole("dialog", { name: "Linked threads" });
    expect(within(dialog).getByText("Linked threads · 5 in this family")).toBeInTheDocument();
    const rows = within(dialog).getAllByRole("link");
    expect(rows).toHaveLength(5);

    expect(rows[0]).toHaveAttribute("aria-current", "true");
    expect(within(rows[0]!).getByText("Root")).toBeInTheDocument();
    expect(within(rows[0]!).getByText("Fix login redirect")).toBeInTheDocument();
    expect(within(rows[0]!).getByText("This thread")).toBeInTheDocument();
    expect(within(rows[0]!).getByText("Running")).toBeInTheDocument();
    expect(within(rows[0]!).getByText("Claude Code")).toBeInTheDocument();

    expect(rows[1]).not.toHaveAttribute("aria-current");
    expect(within(rows[1]!).getByText("Fork")).toBeInTheDocument();
    expect(within(rows[1]!).getByText("Try cookie-based redirect")).toBeInTheDocument();
    expect(within(rows[1]!).getByText("1d")).toBeInTheDocument();
    expect(within(rows[1]!).getByText("Claude Code")).toBeInTheDocument();

    expect(within(rows[2]!).getByText("Subagent")).toBeInTheDocument();
    expect(within(rows[2]!).getByText("Run the e2e shard")).toBeInTheDocument();
    expect(within(rows[2]!).getByText("1d")).toBeInTheDocument();
    expect(within(rows[2]!).getByText("Claude Code")).toBeInTheDocument();

    // The stage labels the side pill "Linked"; the app labels it "Side chat".
    expect(within(rows[3]!).getByText("Side chat")).toBeInTheDocument();
    expect(within(rows[3]!).getByText("Where is inside() used?")).toBeInTheDocument();
    expect(within(rows[3]!).getByText("3h")).toBeInTheDocument();
    expect(within(rows[3]!).getByText("Claude Code")).toBeInTheDocument();

    expect(within(rows[4]!).getByText("Subagent")).toBeInTheDocument();
    expect(within(rows[4]!).getByText("Check callers of after()")).toBeInTheDocument();
    expect(within(rows[4]!).getByText("3h")).toBeInTheDocument();
    expect(within(rows[4]!).getByText("Codex")).toBeInTheDocument();

    await user.click(rows[1]!);
    expect(window.location.hash).toBe("#/threads/b");
    view.unmount();

    render(<FamilyPanel thread={rRoot} />);
    expect(await screen.findAllByRole("link")).toHaveLength(5);
    expect(screen.getByRole("link", { name: /Run the e2e shard/ })).toBeInTheDocument();
  });

  it("t3gap-family-phone: on a phone renders the relation line and opens the family as a bottom sheet with Close and current-thread mark", async () => {
    setViewportWidth(500);
    try {
      const { rSide, list } = five();
      useWorkspace.setState({ threads: Object.fromEntries(list.map((entry) => [entry.id, entry])) } as never);
      serve(list, "c");
      const user = userEvent.setup();
      render(<><FamilyLine thread={rSide} /><FamilyChip thread={rSide} /></>);

      expect(screen.getByText(/Side chat of/)).toBeInTheDocument();
      expect(screen.getByRole("link", { name: "Fix login redirect" })).toHaveAttribute("href", "#/threads/a");
      const chip = await screen.findByRole("button", { name: "Linked threads" });
      expect(chip).toHaveTextContent("Linked 4");
      expect(chip).toHaveAttribute("aria-expanded", "false");

      await user.click(chip);
      expect(chip).toHaveAttribute("aria-expanded", "true");
      const sheet = await screen.findByRole("dialog", { name: "Linked threads" });
      expect(sheet).toHaveAttribute("aria-modal", "true");
      expect(sheet).toHaveClass("pulls-sheet");
      // The stage sheet heading reads "Linked threads · 5"; the app uses "Linked threads · 5 in this family".
      expect(within(sheet).getByText("Linked threads · 5 in this family")).toBeInTheDocument();
      expect(within(sheet).getByRole("button", { name: "Close" })).toBeInTheDocument();

      const rows = within(sheet).getAllByRole("link");
      expect(rows).toHaveLength(5);
      expect(rows[3]).toHaveAttribute("aria-current", "true");
      expect(within(rows[3]!).getByText("Where is inside() used?")).toBeInTheDocument();
      expect(within(rows[3]!).getByText("This thread")).toBeInTheDocument();
      expect(within(rows[0]!).getByText("Root")).toBeInTheDocument();
      expect(within(rows[0]!).getByText("Running")).toBeInTheDocument();
      expect(within(rows[4]!).getByText("Codex")).toBeInTheDocument();

      await user.click(within(sheet).getByRole("button", { name: "Close" }));
      await waitFor(() => expect(chip).toHaveAttribute("aria-expanded", "false"));

      await user.click(chip);
      const reopened = await screen.findByRole("dialog", { name: "Linked threads" });
      await user.click(within(reopened).getByRole("link", { name: /Check callers of after\(\)/ }));
      expect(window.location.hash).toBe("#/threads/e");
    } finally {
      setViewportWidth(1400);
    }
  });
});
