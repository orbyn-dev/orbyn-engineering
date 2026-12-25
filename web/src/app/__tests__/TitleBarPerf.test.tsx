import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { Profiler } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../api/types";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch } from "../../test-support";
import { TitleBar } from "../TitleBar";

const shell = vi.hoisted(() => ({ attached: true }));

vi.mock("../../api/shell", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../api/shell")>();
  return { ...actual, inDesktopApp: () => shell.attached, readShellStatus: async () => ({ attached: shell.attached }), onShellChange: () => () => undefined };
});

const makeThread = (id: string, patch: Partial<Thread> = {}): Thread => ({
  id, project_id: "p1", title: `Thread ${id}`, engine: "claude", model: null, cwd: "/repo",
  worktree: null, skill_profile: null, active_run: null, last_run_state: null, scratch: false,
  created_at: "2026-12-08T08:00:00Z", updated_at: "2026-12-08T08:00:00Z",
  lifecycle: {
    pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null,
    unread: false, auto_settle: null, position: 0, parent_thread_id: null, relation: null, permission_mode: "supervised",
  },
  ...patch,
});

beforeEach(() => {
  installMockFetch().patchInfo({ platform: "macos" });
  shell.attached = true;
  useUi.setState({ workspaceLayout: "ledger" });
  useWorkspace.setState({ threads: { t1: makeThread("t1") } });
});

afterEach(() => vi.restoreAllMocks());

describe("TitleBar selector narrowing and drag-strip bounds gating", () => {
  it("does not re-render TitleBar on unrelated thread updates", async () => {
    const onRender = vi.fn();
    render(<Profiler id="titlebar" onRender={onRender}><TitleBar layout="wide" navShown /></Profiler>);
    await act(async () => { await Promise.resolve(); await Promise.resolve(); });
    const settled = onRender.mock.calls.length;

    act(() => {
      useWorkspace.setState((s) => ({
        threads: { ...s.threads, t1: makeThread("t1", { title: "Updated", updated_at: "2026-12-08T09:00:00Z" }), t2: makeThread("t2") },
      }));
    });
    expect(onRender.mock.calls.length).toBe(settled);

    act(() => {
      useWorkspace.setState((s) => ({
        threads: { ...s.threads, t2: makeThread("t2", { active_run: { id: "r2", state: "awaiting_approval" } as Thread["active_run"] }) },
      }));
    });
    expect(onRender.mock.calls.length).toBe(settled + 1);
    expect(screen.getByText("1 waiting on you")).toBeInTheDocument();

    act(() => { useUi.setState({ workspaceLayout: "by_project" as never }); });
    const afterLayout = onRender.mock.calls.length;
    act(() => {
      useWorkspace.setState((s) => ({
        threads: { ...s.threads, t3: makeThread("t3", { active_run: { id: "r3", state: "awaiting_approval" } as Thread["active_run"] }) },
      }));
    });
    expect(onRender.mock.calls.length).toBe(afterLayout);
  });

  it("gates document.elementsFromPoint strictly to the titlebar drag-strip bounds", async () => {
    const elementsSpy = vi.fn(() => []);
    Object.defineProperty(document, "elementsFromPoint", { configurable: true, value: elementsSpy });

    const { container } = render(<TitleBar layout="wide" navShown />);
    await screen.findByRole("banner", { name: "Window bar" });
    await waitFor(() => expect(container.querySelector(".titlebar")).toHaveAttribute("data-lights", "true"));

    const dragLayer = container.querySelector<HTMLDivElement>(".titlebar-drag")!;
    vi.spyOn(dragLayer, "getBoundingClientRect").mockReturnValue({
      top: 0, bottom: 44, left: 0, right: 1000, width: 1000, height: 44, x: 0, y: 0, toJSON: () => ({}),
    });

    fireEvent(document, new MouseEvent("pointermove", { clientX: 250, clientY: 320, bubbles: true }));
    fireEvent(document, new MouseEvent("pointermove", { clientX: 1100, clientY: 20, bubbles: true }));
    fireEvent(document, new MouseEvent("pointermove", { clientX: 250, clientY: 20, buttons: 1, bubbles: true }));
    expect(elementsSpy).not.toHaveBeenCalled();

    fireEvent(document, new MouseEvent("pointermove", { clientX: 250, clientY: 20, bubbles: true }));
    expect(elementsSpy).toHaveBeenCalledTimes(1);
    expect(elementsSpy).toHaveBeenCalledWith(250, 20);
    expect(dragLayer).toHaveAttribute("data-hot", "");

    fireEvent(document, new MouseEvent("pointermove", { clientX: 250, clientY: 200, bubbles: true }));
    expect(elementsSpy).toHaveBeenCalledTimes(1);
    expect(dragLayer).not.toHaveAttribute("data-hot");
  });
});
