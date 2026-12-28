import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import type { ThreadLifecycle } from "../../../generated/ThreadLifecycle";
import { useWorkspace } from "../../../product/state/workspace";
import * as crewShell from "../../crew/shell";
import { installCrewShell } from "../crewShell";
import type { DropVerb, SidebarSection } from "./groups";
import type { DelegatedBotSummary } from "./threadBots";
import { placeHoverCard, ThreadRow } from "./ThreadRow";
import { makeLifecycle as lifecycle, makeSidebarProject, makeSidebarThread as baseThread } from "./tests/test-support";

installCrewShell(crewShell);

const project = makeSidebarProject();

const makeActions = () => ({
  onClick: vi.fn(),
  onPressStart: vi.fn(),
  onActionPress: vi.fn(),
  onMenu: vi.fn(),
  onSettle: vi.fn(),
  onUnsettle: vi.fn(),
  onSnooze: vi.fn(),
  onWake: vi.fn(),
  onUnpin: vi.fn(),
  onRowFocus: vi.fn(),
  onFiles: vi.fn(),
  onDismissWoke: vi.fn(),
});

interface Options {
  section?: SidebarSection;
  verb?: DropVerb | null;
  nested?: boolean;
  showProject?: boolean;
  ledger?: boolean;
  dragging?: boolean;
  focusable?: boolean;
  selected?: boolean;
  jumpHint?: number | null;
  multiline?: boolean;
  multiSelected?: boolean;
  bots?: readonly DelegatedBotSummary[];
}

const row = (thread: Thread, options: Options = {}) => {
  const actions = makeActions();
  const view = render(
    <ul>
      <ThreadRow
        thread={thread}
        section={options.section ?? "active"}
        selected={options.selected ?? false}
        multiline={options.multiline ?? false}
        multiSelected={options.multiSelected ?? false}
        focusable={options.focusable ?? true}
        dragging={options.dragging ?? false}
        highlighted={false}
        verb={options.verb ?? null}
        nested={options.nested}
        showProject={options.showProject}
        ledger={options.ledger}
        jumpHint={options.jumpHint}
        bots={options.bots}
        actions={actions}
      />
    </ul>,
  );
  return { ...view, actions };
};

beforeEach(() => {
  useWorkspace.setState({
    projects: { data: [project], error: null, loading: false },
    approvals: { data: [], error: null, loading: false },
  });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("the thread row status", () => {
  it("shows an ink dot with Working for a running thread and Queued for an admitted one", () => {
    const run = { id: "r1", thread_id: "t1", state: "running" as const, error: null, started_at: new Date().toISOString(), ended_at: null };
    const view = row(baseThread({ active_run: run }));
    expect(screen.getByText("Working")).toBeInTheDocument();
    expect(view.container.querySelector(".status-dot.tone-ink")).not.toBeNull();
    expect(view.container.querySelector(".row-glyph")).toBeNull();
    view.unmount();
    const admitted = row(baseThread({ active_run: { ...run, state: "admitted" } }));
    expect(screen.getByText("Queued")).toBeInTheDocument();
    expect(admitted.container.querySelector(".status-dot.tone-ink")).not.toBeNull();
  });

  it("shows an ink dot with Goal for a running thread with a goal", () => {
    const run = { id: "r1", thread_id: "t1", state: "running" as const, error: null, started_at: new Date().toISOString(), ended_at: null };
    row(baseThread({ active_run: run, goal: { objective: "ship", status: "active" } } as unknown as Partial<Thread>));
    expect(screen.getByText("Goal")).toBeInTheDocument();
  });

  it("says Approval when the run waits and an approval of the thread is pending", () => {
    useWorkspace.setState({
      approvals: { data: [{ id: "a1", thread_id: "t1" } as never], error: null, loading: false },
    });
    const run = { id: "r1", thread_id: "t1", state: "awaiting_approval" as const, error: null, started_at: "2026-01-01T00:00:00Z", ended_at: null };
    const { container } = row(baseThread({ active_run: run }));
    expect(screen.getByText("Approval")).toBeInTheDocument();
    expect(container.querySelector(".status-dot.tone-warn")).not.toBeNull();
  });

  it("says Question when the run waits and no approval names the thread", () => {
    const run = { id: "r1", thread_id: "t1", state: "awaiting_approval" as const, error: null, started_at: "2026-01-01T00:00:00Z", ended_at: null };
    const { container } = row(baseThread({ active_run: run }));
    expect(screen.getByText("Question")).toBeInTheDocument();
    expect(container.querySelector(".status-dot.tone-warn")).not.toBeNull();
  });

  it("says Limited for a thread that hit a limit", () => {
    const { container } = row(baseThread({ lifecycle: lifecycle({ limit: { kind: "usage" } } as unknown as Partial<ThreadLifecycle>) }));
    expect(screen.getByText("Limited")).toBeInTheDocument();
    expect(container.querySelector(".status-dot.tone-warn")).toBeNull();
  });

  it("shows a danger dot with Failed for a failed last run", () => {
    const { container } = row(baseThread({ last_run_state: "failed" }));
    expect(screen.getByText("Failed")).toBeInTheDocument();
    expect(container.querySelector(".status-dot.tone-danger")).not.toBeNull();
    expect(container.querySelector(".row-glyph")).toBeNull();
  });

  it("shows the relative age with no glyph or status dot for interrupted and completed threads", () => {
    const interrupted = row(baseThread({ last_run_state: "interrupted" }));
    expect(interrupted.container.querySelector("time.row-age")).not.toBeNull();
    expect(interrupted.container.querySelector(".status-dot")).toBeNull();
    expect(interrupted.container.querySelector(".row-glyph")).toBeNull();
    interrupted.unmount();

    const unread = row(baseThread({ last_run_state: "completed", lifecycle: lifecycle({ unread: true }) }));
    expect(unread.container.querySelector("a")).toHaveAttribute("data-unread", "true");
    expect(unread.container.querySelector("time.row-age")).not.toBeNull();
    expect(unread.container.querySelector(".status-dot")).toBeNull();
    unread.unmount();

    const read = row(baseThread({ last_run_state: "completed", lifecycle: lifecycle({ unread: false }) }));
    expect(read.container.querySelector("time.row-age")).not.toBeNull();
    expect(read.container.querySelector(".status-dot")).toBeNull();
  });
});

describe("the thread row marks and sections", () => {
  it("shows the snooze wake time and a Wake button in the snoozed section", () => {
    const until = new Date(Date.now() + 3 * 3_600_000).toISOString();
    const { container, actions } = row(baseThread({ lifecycle: lifecycle({ snoozed_until: until }) }), { section: "snoozed" });
    expect(container.querySelector(`time[datetime="${until}"]`)).not.toBeNull();
    const wake = screen.getByRole("button", { name: "Wake chat now: Fix login" });
    fireEvent.pointerDown(wake);
    expect(actions.onActionPress).toHaveBeenCalledOnce();
    fireEvent.click(wake);
    expect(actions.onWake).toHaveBeenCalledOnce();
  });

  it("offers Un-settle in the settled section", () => {
    const { actions } = row(baseThread(), { section: "settled" });
    fireEvent.click(screen.getByRole("button", { name: "Un-settle chat: Fix login" }));
    expect(actions.onUnsettle).toHaveBeenCalledOnce();
    expect(screen.queryByRole("button", { name: /^Settle chat:/ })).toBeNull();
  });

  it("offers Snooze and Settle on an active row", () => {
    const { actions } = row(baseThread());
    fireEvent.click(screen.getByRole("button", { name: "Snooze chat: Fix login" }));
    expect(actions.onSnooze).toHaveBeenCalledOnce();
    const settle = screen.getByRole("button", { name: "Settle chat: Fix login" });
    fireEvent.pointerDown(settle);
    expect(actions.onActionPress).toHaveBeenCalledOnce();
    fireEvent.click(settle);
    expect(actions.onSettle).toHaveBeenCalledOnce();
  });

  it("dismisses Woke and unpins from their own marks", () => {
    const { actions } = row(
      baseThread({ lifecycle: lifecycle({ woke_at: "2026-01-01T00:00:00Z", pinned_at: "2026-01-01T00:00:00Z" } as unknown as Partial<ThreadLifecycle>) }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Woke, dismiss for Fix login" }));
    expect(actions.onDismissWoke).toHaveBeenCalledOnce();
    fireEvent.click(screen.getByRole("button", { name: "Unpin chat: Fix login" }));
    expect(actions.onUnpin).toHaveBeenCalledOnce();
    expect(actions.onClick).not.toHaveBeenCalled();
  });

  it("never triggers the parent row link onClick when clicking any row action button", () => {
    const active = row(
      baseThread({ lifecycle: lifecycle({ woke_at: "2026-01-01T00:00:00Z", pinned_at: "2026-01-01T00:00:00Z" } as unknown as Partial<ThreadLifecycle>) }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Snooze chat: Fix login" }));
    fireEvent.click(screen.getByRole("button", { name: "Settle chat: Fix login" }));
    fireEvent.click(screen.getByRole("button", { name: "Woke, dismiss for Fix login" }));
    fireEvent.click(screen.getByRole("button", { name: "Unpin chat: Fix login" }));
    expect(active.actions.onClick).not.toHaveBeenCalled();
    active.unmount();

    const snoozed = row(baseThread({ lifecycle: lifecycle({ snoozed_until: new Date(Date.now() + 3_600_000).toISOString() }) }), { section: "snoozed" });
    fireEvent.click(screen.getByRole("button", { name: "Wake chat now: Fix login" }));
    expect(snoozed.actions.onWake).toHaveBeenCalledOnce();
    expect(snoozed.actions.onClick).not.toHaveBeenCalled();
    snoozed.unmount();

    const settled = row(baseThread(), { section: "settled" });
    fireEvent.click(screen.getByRole("button", { name: "Un-settle chat: Fix login" }));
    expect(settled.actions.onUnsettle).toHaveBeenCalledOnce();
    expect(settled.actions.onClick).not.toHaveBeenCalled();
  });

  it.each<[DropVerb, string]>([
    ["pin", "Pin"],
    ["unpin", "Unpin"],
    ["settle", "Settle"],
    ["unsettle", "Un-settle"],
    ["wake", "Wake"],
  ])("replaces the strip with a %s badge while dragging", (verb, label) => {
    row(baseThread(), { verb });
    expect(screen.getByRole("status")).toHaveTextContent(label);
    expect(screen.queryByRole("button", { name: /^Settle chat:/ })).toBeNull();
  });

  it("marks the current thread, the jump hint, multiline and multi-selection", () => {
    const { container } = row(baseThread(), { selected: true, jumpHint: 3, multiline: true, multiSelected: true, nested: true, focusable: false });
    const link = screen.getByRole("link");
    expect(link).toHaveAttribute("aria-current", "page");
    expect(link).toHaveAttribute("tabindex", "-1");
    expect(link).toHaveAttribute("data-multiline", "true");
    expect(link).toHaveAttribute("data-nested", "true");
    const li = container.querySelector("li");
    expect(li).toHaveAttribute("data-jump-hint", "3");
    expect(li).toHaveAttribute("data-selected", "true");
  });

  it("names the project for scratch threads and when showProject is set", () => {
    const scratch = row(baseThread({ scratch: true }));
    expect(screen.getByText("No project")).toBeVisible();
    scratch.unmount();
    row(baseThread(), { showProject: true });
    expect(screen.getByText("Alpha")).toBeVisible();
  });

  it("names an unknown project", () => {
    useWorkspace.setState({ projects: { data: [], error: null, loading: false } });
    row(baseThread(), { showProject: true });
    expect(screen.getByText("Unknown project")).toBeVisible();
  });

  it("describes project, branch and engine for assistive technology", () => {
    row(baseThread({ model: "opus", worktree: { branch: "feat/x" } as never }));
    expect(document.getElementById("thread-row-details-t1")).toHaveTextContent("Alpha · feat/x · claude, opus");
  });

  it("uses the managed target's branch when the thread has no worktree", () => {
    useWorkspace.setState({
      managed: { data: { targets: [{ project_id: "p1", branch: "main" }] } as never, error: null, loading: false },
    });
    row(baseThread());
    expect(document.getElementById("thread-row-details-t1")).toHaveTextContent("Alpha · main · claude");
  });
});

describe("the thread row in Ledger", () => {
  it("shows the reason in lower case for a thread that needs the person", () => {
    const run = { id: "r1", thread_id: "t1", state: "awaiting_approval" as const, error: null, started_at: "2026-01-01T00:00:00Z", ended_at: null };
    row(baseThread({ active_run: run }), { ledger: true });
    expect(screen.getByText("question")).toBeVisible();
    expect(screen.queryByText("Alpha")).toBeNull();
  });

  it("shows the project for a quiet thread and nothing for a running one", () => {
    const quiet = row(baseThread(), { ledger: true });
    expect(screen.getByText("Alpha")).toBeVisible();
    quiet.unmount();
    const run = { id: "r1", thread_id: "t1", state: "running" as const, error: null, started_at: new Date().toISOString(), ended_at: null };
    row(baseThread({ active_run: run }), { ledger: true });
    expect(screen.queryByText("Alpha")).toBeNull();
    expect(screen.queryByText(/^Working/)).toBeNull();
  });
});

describe("the thread row pointer and keyboard", () => {
  it("opens the hover card after a delay for a mouse and hides it on leave", () => {
    vi.useFakeTimers();
    row(baseThread({ last_run_state: "completed", model: "opus", worktree: { branch: "feat/x" } as never, active_run: null }));
    const link = screen.getByRole("link");
    fireEvent.pointerEnter(link, { pointerType: "mouse" });
    expect(screen.queryByRole("tooltip")).toBeNull();
    act(() => { vi.advanceTimersByTime(200); });
    const card = screen.getByRole("tooltip");
    expect(card).toHaveTextContent("Fix login");
    expect(card).toHaveTextContent("feat/x");
    expect(card).toHaveTextContent("claude, opus");
    fireEvent.pointerLeave(link);
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  it("shows no hover card for touch, and none while dragging", () => {
    vi.useFakeTimers();
    row(baseThread(), { dragging: true });
    const link = screen.getByRole("link");
    fireEvent.pointerEnter(link, { pointerType: "touch" });
    act(() => { vi.advanceTimersByTime(300); });
    expect(screen.queryByRole("tooltip")).toBeNull();
    fireEvent.pointerEnter(link, { pointerType: "mouse" });
    act(() => { vi.advanceTimersByTime(300); });
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  it("does not start the hover card again after a context menu until the pointer returns", () => {
    vi.useFakeTimers();
    const { actions } = row(baseThread());
    const link = screen.getByRole("link");
    const origMatches = link.matches.bind(link);
    vi.spyOn(link, "matches").mockImplementation((sel) => (sel === ":focus-visible" ? true : origMatches(sel)));

    fireEvent.contextMenu(link, { clientX: 5, clientY: 6 });
    expect(actions.onMenu).toHaveBeenCalledOnce();
    fireEvent.focus(link);
    act(() => { vi.advanceTimersByTime(300); });
    expect(screen.queryByRole("tooltip")).toBeNull();

    fireEvent.pointerEnter(link, { pointerType: "mouse" });
    act(() => { vi.advanceTimersByTime(300); });
    expect(screen.getByRole("tooltip")).toBeVisible();

    fireEvent.pointerLeave(link);
    expect(screen.queryByRole("tooltip")).toBeNull();

    fireEvent.contextMenu(link);
    fireEvent.focus(link);
    act(() => { vi.advanceTimersByTime(300); });
    expect(screen.queryByRole("tooltip")).toBeNull();

    fireEvent.keyDown(link, { key: "a" });
    fireEvent.focus(link);
    act(() => { vi.advanceTimersByTime(300); });
    expect(screen.getByRole("tooltip")).toBeVisible();

    fireEvent.pointerDown(link);
    expect(screen.queryByRole("tooltip")).toBeNull();
    expect(actions.onPressStart).toHaveBeenCalled();
  });

  it("reports focus to the list and passes clicks on", () => {
    const { actions } = row(baseThread());
    const link = screen.getByRole("link");
    fireEvent.focus(link);
    expect(actions.onRowFocus).toHaveBeenCalledWith("t1");
    fireEvent.click(link);
    expect(actions.onClick).toHaveBeenCalledOnce();
    fireEvent.blur(link);
  });

  it("opens the menu from a long press and swallows the click that ends it", () => {
    vi.useFakeTimers();
    const { actions } = row(baseThread());
    const link = screen.getByRole("link");
    fireEvent.pointerDown(link, { pointerType: "touch", pointerId: 1, clientX: 10, clientY: 10, button: 0 });
    act(() => { vi.advanceTimersByTime(1000); });
    expect(actions.onMenu).toHaveBeenCalledOnce();
    fireEvent.pointerUp(link, { pointerType: "touch", pointerId: 1 });
    fireEvent.click(link);
    expect(actions.onClick).not.toHaveBeenCalled();
    fireEvent.pointerMove(link, { pointerType: "touch", pointerId: 1 });
    fireEvent.pointerCancel(link);
  });
});

describe("dropping files on a thread row", () => {
  it("highlights the row for files and hands them to the thread", () => {
    const { container, actions } = row(baseThread());
    const li = container.querySelector("li") as HTMLElement;
    const file = new File(["x"], "notes.txt", { type: "text/plain" });
    fireEvent.dragOver(li, { dataTransfer: { types: ["Files"], files: [file] } });
    expect(li).toHaveAttribute("data-file-over", "true");
    fireEvent.dragLeave(li);
    expect(li).not.toHaveAttribute("data-file-over");
    fireEvent.drop(li, { dataTransfer: { types: ["Files"], files: [file] } });
    expect(actions.onFiles).toHaveBeenCalledWith(expect.objectContaining({ id: "t1" }), [file]);
  });

  it("ignores a drag that carries no files and a drop with none", () => {
    const { container, actions } = row(baseThread());
    const li = container.querySelector("li") as HTMLElement;
    fireEvent.dragOver(li, { dataTransfer: { types: ["text/plain"], files: [] } });
    expect(li).not.toHaveAttribute("data-file-over");
    fireEvent.drop(li, { dataTransfer: { types: ["text/plain"], files: [] } });
    expect(actions.onFiles).not.toHaveBeenCalled();
  });
});

describe("parent thread Chief of Staff identity with delegated bots", () => {
  it.each<{
    label: string;
    bot: DelegatedBotSummary;
    expectedState: "failed" | "working" | "idle";
    expectedSubtitle: string | null;
    expectedDetail?: string;
  }>([
    {
      label: "failed Reviewer",
      bot: {
        id: "rev-1",
        parentThreadId: "t1",
        role: "reviewer",
        faceStyle: "pixel",
        name: "Reviewer",
        state: "failed",
        statusLabel: "Failed",
        color: "#c04b3c",
      },
      expectedState: "failed",
      expectedSubtitle: "Reviewer · Failed",
      expectedDetail: "Delegated bot failed",
    },
    {
      label: "working Builder",
      bot: {
        id: "bld-1",
        parentThreadId: "t1",
        role: "builder",
        faceStyle: "peek_a_boo",
        name: "Builder",
        state: "working",
        statusLabel: "Building",
      },
      expectedState: "working",
      expectedSubtitle: "Builder · Building",
    },
    {
      label: "idle Builder",
      bot: {
        id: "bld-2",
        parentThreadId: "t1",
        role: "builder",
        faceStyle: "peek_a_boo",
        name: "Builder",
        state: "idle",
        statusLabel: "Done",
      },
      expectedState: "idle",
      expectedSubtitle: null,
    },
  ])("keeps Chief of Staff face state and single-line row while surfacing active delegation in accessible details and hover card for a $label", ({ bot, expectedState, expectedSubtitle, expectedDetail }) => {
    vi.useFakeTimers();
    const { container } = row(baseThread(), { bots: [bot] });
    const link = screen.getByRole("link");
    expect(link.querySelector(".thread-row-name")).toBeNull();
    expect(link).not.toHaveAttribute("data-has-subtitle");
    const detailsEl = document.getElementById("thread-row-details-t1");
    if (expectedSubtitle) {
      expect(detailsEl).toHaveTextContent(expectedSubtitle);
      expect(link).toHaveAttribute("title", expect.stringContaining(expectedSubtitle));
      fireEvent.pointerEnter(link, { pointerType: "mouse" });
      act(() => { vi.advanceTimersByTime(200); });
      expect(screen.getByRole("tooltip")).toHaveTextContent(expectedSubtitle);
      fireEvent.pointerLeave(link);
    } else {
      expect(detailsEl).not.toHaveTextContent("Builder · Done");
    }
    const face = container.querySelector(".sb-bot-face .bf-root");
    expect(face).toHaveAttribute("data-role", "chief_of_staff");
    expect(face).toHaveAttribute("data-state", expectedState);
    if (expectedDetail) {
      expect(detailsEl).toHaveTextContent(expectedDetail);
    }
  });

  it("wires live verified reaction onto sidebar Chief of Staff rows when a run completes and staggers phase per thread", () => {
    const run = { id: "r-live", thread_id: "t-chief-a", state: "running" as const, error: null, started_at: "2026-01-01T00:00:00Z", ended_at: null };
    const { container, rerender, actions } = row(baseThread({ id: "t-chief-a", active_run: run }));
    const face = container.querySelector(".sb-bot-face .bf-root")!;
    expect(face).toHaveAttribute("data-state", "working");
    expect(face).not.toHaveAttribute("data-reaction");
    const phaseA = face.getAttribute("style");

    rerender(
      <ul>
        <ThreadRow
          thread={baseThread({ id: "t-chief-a", active_run: null, last_run_state: "completed" })}
          section="active"
          selected={false}
          multiline={false}
          multiSelected={false}
          focusable={true}
          dragging={false}
          highlighted={false}
          verb={null}
          actions={actions}
        />
      </ul>,
    );
    expect(face).toHaveAttribute("data-state", "idle");
    expect(face).toHaveAttribute("data-reaction", "verified");
    expect(container.querySelector('.bb-eyes-happy[data-eye-mark="happy"]')).not.toBeNull();

    const other = row(baseThread({ id: "t-chief-b" }));
    const phaseB = other.container.querySelector(".sb-bot-face .bf-root")?.getAttribute("style");
    expect(phaseB).not.toBe(phaseA);
  });

  it("suppresses redundant Chief of Staff subtitle on ordinary threads and moves specialist profile to details without stacking a second row", () => {
    const plain = row(baseThread({ id: "t-plain", title: "Fix login redirect", skill_profile: null }));
    expect(plain.container.querySelector(".thread-row-title")).toHaveTextContent("Fix login redirect");
    expect(plain.container.querySelector(".thread-row-name")).toBeNull();
    expect(plain.container.textContent).not.toContain("Chief of Staff");
    plain.unmount();

    const specialist = row(baseThread({ id: "t-spec", title: "Audit auth headers", skill_profile: "Security Reviewer" }));
    expect(specialist.container.querySelector(".thread-row-title")).toHaveTextContent("Audit auth headers");
    expect(specialist.container.querySelector(".thread-row-name")).toBeNull();
    expect(document.getElementById("thread-row-details-t-spec")).toHaveTextContent("Security Reviewer");
  });

  it("keeps the thread hover card inside phone and desktop viewports on both axes", () => {
    const anchor = { left: 8, right: 253, top: 120, bottom: 156 };
    // Desktop: fits beside the sidebar row.
    expect(placeHoverCard(anchor, { width: 1280, height: 800 })).toEqual({ left: 257, top: 120 });

    // 390 px phone drawer: falls back below the row and clamps horizontally instead of overflowing x257-577.
    const phone = placeHoverCard(anchor, { width: 390, height: 844 });
    expect(phone.left).toBe(8);
    expect(phone.left + 320).toBeLessThanOrEqual(382);
    expect(phone.top).toBe(160);

    // Near bottom edge on phone: flips above the row so vertical bounds stay inside the viewport.
    const bottomAnchor = { left: 8, right: 253, top: 720, bottom: 756 };
    const flipped = placeHoverCard(bottomAnchor, { width: 390, height: 844 });
    expect(flipped.left).toBe(8);
    expect(flipped.top).toBe(556);

    // Off-screen-left anchor: besideLeft < edge is rejected and left clamps to 8.
    const offLeft = placeHoverCard({ left: -260, right: -20, top: 120, bottom: 156 }, { width: 1280, height: 800 });
    expect(offLeft.left).toBe(8);
    expect(offLeft.top).toBe(160);

    // CSS contract: hover card caps width and height to the viewport and allows text rows to wrap cleanly.
    const css = readFileSync(join(__dirname, "../../../product/ui/styles/popovers-toasts.css"), "utf8");
    const block = css.match(/\.hover-card\s*\{[^}]*\}/)?.[0] ?? "";
    expect(block).toMatch(/width:\s*min\(320px,\s*calc\(100vw - 16px\)\);/);
    expect(block).toMatch(/max-height:\s*calc\(100dvh - 16px\);/);
    expect(css).toMatch(/\.hover-card-rows span:last-child\s*\{[^}]*white-space:\s*normal;[^}]*overflow-wrap:\s*anywhere;/s);
  });

  it("UX-426: clamps hover card placement and size to the magnified visual viewport at 200% zoom so branch, engine and status stay visible", () => {
    vi.useFakeTimers();
    const vvListeners = new Map<string, Set<EventListener>>();
    const vv = {
      offsetLeft: 134, offsetTop: 0, width: 195, height: 422, scale: 2,
      addEventListener: vi.fn((t: string, fn: EventListener) => { vvListeners.set(t, (vvListeners.get(t) ?? new Set()).add(fn)); }),
      removeEventListener: vi.fn((t: string, fn: EventListener) => { vvListeners.get(t)?.delete(fn); }),
    };
    const origVV = Object.getOwnPropertyDescriptor(window, "visualViewport");
    const origW = Object.getOwnPropertyDescriptor(window, "innerWidth");
    const origH = Object.getOwnPropertyDescriptor(window, "innerHeight");
    Object.defineProperty(window, "innerWidth", { configurable: true, value: 390 });
    Object.defineProperty(window, "innerHeight", { configurable: true, value: 844 });
    Object.defineProperty(window, "visualViewport", { configurable: true, value: vv });
    try {
      const placed = placeHoverCard({ left: 10, right: 260, top: 336, bottom: 372 }, { left: 134, top: 0, width: 195, height: 422 }, { width: 179, height: 133 });
      expect(placed).toEqual({ left: 142, top: 199 });
      row(baseThread({ title: "Keep the checks running", last_run_state: "completed", model: "opus", worktree: { branch: "main" } as never, active_run: null }));
      const link = screen.getByRole("link");
      vi.spyOn(link, "getBoundingClientRect").mockReturnValue({ left: 10, right: 260, top: 336, bottom: 372, width: 250, height: 36, x: 10, y: 336, toJSON: () => ({}) });
      const origMatches = link.matches.bind(link);
      vi.spyOn(link, "matches").mockImplementation((sel) => (sel === ":focus-visible" ? true : origMatches(sel)));
      fireEvent.focus(link);
      act(() => { vi.advanceTimersByTime(200); });
      const card = screen.getByRole("tooltip");
      expect(card).toHaveTextContent("main");
      expect(card).toHaveTextContent("claude, opus");
      expect(card).toHaveTextContent(/Completed/);
      expect([card.style.maxWidth, card.style.maxHeight]).toEqual(["179px", "406px"]);
      expect(Number.parseFloat(card.style.left)).toBeGreaterThanOrEqual(142);
      expect(Number.parseFloat(card.style.top)).toBeLessThanOrEqual(414);
      vv.offsetLeft = 20;
      act(() => { for (const fn of vvListeners.get("scroll") ?? []) fn(new Event("scroll")); });
      expect(Number.parseFloat(card.style.left)).toBe(28);
      Object.defineProperty(card, "offsetWidth", { configurable: true, get: () => Number.parseFloat(card.style.maxWidth) || 320 });
      Object.defineProperty(card, "offsetHeight", { configurable: true, get: () => (Number.parseFloat(card.style.maxWidth) <= 150 ? 220 : 120) });
      vv.offsetLeft = 0; vv.width = 160; vv.height = 422;
      act(() => { for (const fn of vvListeners.get("resize") ?? []) fn(new Event("resize")); });
      expect([card.style.maxWidth, Number.parseFloat(card.style.top)]).toEqual(["144px", 112]);
    } finally {
      if (origVV) Object.defineProperty(window, "visualViewport", origVV); else delete (window as { visualViewport?: unknown }).visualViewport;
      if (origW) Object.defineProperty(window, "innerWidth", origW);
      if (origH) Object.defineProperty(window, "innerHeight", origH);
    }
  });
});
