import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { projects, threads } from "../../../../../mock/fixtures";
import * as assignments from "../../../../api/endpoints/threads";
import type { SessionPlanAssignment } from "../../../../generated/SessionPlanAssignment";
import type { SessionPlanState } from "../../../../generated/SessionPlanState";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { viewportBounds } from "../../../../ui/usePopover";
import { SessionPlanDialog } from "../SessionPlanDialog";
import { revealDialogTarget } from "../useDialogFocusReveal";

const path = "/api/threads/t-done/session-plan";
let api: ReturnType<typeof installMockFetch>;
let workspaceInitial: ReturnType<typeof useWorkspace.getState>;

function seedTwoRevisions() {
  const rev1 = api.handle("POST", path, {
    expected_revision: 0,
    plan: {
      id: "", title: "Invoice exports", markdown: "# Invoice exports\n\nVerify the CSV.",
      constraints: "Read only", steps: [{ id: "step-a", title: "Check CSV", completed: false }],
    },
  }).body as SessionPlanState;
  const rev2 = api.handle("POST", path, {
    expected_revision: 1,
    plan: { ...rev1.plan!, title: "Invoice exports v2" },
  }).body as SessionPlanState;
  return rev2.plan!;
}

function mockSummaryGeometry(buttonName: string, baseTop: number, shiftOnHandoffs = 0) {
  return vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const { scale } = viewportBounds();
    if (this.classList.contains("dialog-body")) return new DOMRect(0, 100 * scale, 500 * scale, 400 * scale);
    if (this.tagName === "BUTTON" && this.textContent?.trim() === buttonName && this.closest(".dialog-body")) {
      const body = this.closest<HTMLElement>(".dialog-body")!;
      const shifted = body.querySelector('[aria-label="Crew handoffs"], [data-plan-handoff]') ? shiftOnHandoffs : 0;
      return new DOMRect(16 * scale, (baseTop + shifted - body.scrollTop) * scale, 140 * scale, 32 * scale);
    }
    return new DOMRect(0, 0, 0, 0);
  });
}

async function returnWithPendingHandoffs(options: { empty?: boolean; viaEscape?: boolean; zoom?: string } = {}) {
  if (options.zoom) document.documentElement.style.setProperty("zoom", options.zoom);
  const user = userEvent.setup();
  useConnection.setState({ crewPreview: true });
  const thread = threads().find((t) => t.id === "t-done")!;
  useWorkspace.setState({ projects: { data: projects, loading: false, error: null }, threads: { [thread.id]: thread } });
  const plan = seedTwoRevisions();
  vi.spyOn(assignments, "readAssignments").mockResolvedValueOnce([]);
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  await user.click(await screen.findByRole("button", { name: "Compare revisions" }));

  let resolveAssignments!: (rows: SessionPlanAssignment[]) => void;
  vi.spyOn(assignments, "readAssignments").mockImplementationOnce(
    () => new Promise<SessionPlanAssignment[]>((resolve) => { resolveAssignments = resolve; }),
  );
  mockSummaryGeometry("Compare revisions", 452, 96);
  const dialog = screen.getByRole("dialog");
  const body = dialog.querySelector<HTMLElement>(".dialog-body")!;
  body.scrollTop = 0;
  if (options.viaEscape) fireEvent(dialog, new Event("cancel", { cancelable: true }));
  else await user.click(screen.getByRole("button", { name: "Back to plan" }));
  const compareBtn = await screen.findByRole("button", { name: "Compare revisions" });
  await waitFor(() => expect(compareBtn).toHaveFocus());

  const deliverHandoff = () => act(async () => {
    resolveAssignments(options.empty ? [] : [{
      task_id: "task-1", plan_id: plan.id, step_id: "step-a", revision: 2,
      active: true, stale: false, task_state: "running", claimed_at: null, started_at: null, accepted_at: null,
    }]);
  });
  return { user, body, compareBtn, deliverHandoff };
}

beforeEach(() => {
  api = installMockFetch();
  workspaceInitial = useWorkspace.getState();
});
afterEach(() => {
  vi.restoreAllMocks();
  document.documentElement.style.removeProperty("zoom");
  useConnection.setState({ crewPreview: false });
  useWorkspace.setState(workspaceInitial, true);
});

describe("UX-746: revealDialogTarget", () => {
  it("falls back to scrollIntoView when geometry has zero height", () => {
    const scroller = document.createElement("div");
    const target = document.createElement("button");
    scroller.appendChild(target);
    const scrollIntoView = vi.spyOn(target, "scrollIntoView");
    revealDialogTarget(scroller, target);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
  });

  it("clears sub-pixel bottom clipping, top clipping, and tall targets under zoom", () => {
    document.documentElement.style.setProperty("zoom", "1.25");
    const scroller = document.createElement("div");
    const target = document.createElement("button");
    scroller.appendChild(target);
    scroller.scrollTop = 50;
    vi.spyOn(scroller, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 125, 500, 500));

    vi.spyOn(target, "getBoundingClientRect").mockReturnValueOnce(new DOMRect(16, 570.15625, 120, 40));
    revealDialogTarget(scroller, target);
    expect(scroller.scrollTop).toBe(51);

    vi.spyOn(target, "getBoundingClientRect").mockReturnValueOnce(new DOMRect(16, 127.5, 120, 40));
    revealDialogTarget(scroller, target);
    expect(scroller.scrollTop).toBe(41);

    vi.spyOn(target, "getBoundingClientRect").mockReturnValueOnce(new DOMRect(16, 700, 120, 520));
    revealDialogTarget(scroller, target);
    expect(scroller.scrollTop).toBe(489);
  });

  it("reveals a target clipped below inside a tight scroller where padded height exceeds scroller height", () => {
    const scroller = document.createElement("div");
    const target = document.createElement("button");
    scroller.appendChild(target);
    scroller.scrollTop = 10;
    vi.spyOn(scroller, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 100, 300, 48));
    // Target height 40 <= 48, yet 40 + 24 > 48; clamped effPadPx = 4 -> 170 + 4 - 148 = 26.
    vi.spyOn(target, "getBoundingClientRect").mockReturnValue(new DOMRect(16, 130, 120, 40));

    revealDialogTarget(scroller, target);
    expect(scroller.scrollTop).toBe(36);
  });
});

describe("UX-746: SessionPlanDialog summary return focus reveal", () => {
  it.each([
    { view: "history", trigger: "Compare revisions", back: "Back to plan", zoom: "" },
    { view: "fork", trigger: "Fork plan…", back: "Back to plan", zoom: "" },
    { view: "detach", trigger: "Detach plan", back: "Cancel", zoom: "" },
    { view: "edit", trigger: "Revise plan", back: "Cancel", zoom: "" },
    { view: "history", trigger: "Compare revisions", back: "Back to plan", zoom: "1.25" },
  ] as const)("focuses $trigger and scrolls .dialog-body on return from $view (zoom=$zoom)", async ({ trigger, back, zoom }) => {
    if (zoom) document.documentElement.style.setProperty("zoom", zoom);
    const user = userEvent.setup();
    seedTwoRevisions();
    render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);

    await user.click(await screen.findByRole("button", { name: trigger }));
    const backBtn = await screen.findByRole("button", { name: back });
    mockSummaryGeometry(trigger, 580);
    const body = screen.getByRole("dialog").querySelector<HTMLElement>(".dialog-body")!;
    body.scrollTop = 0;

    await user.click(backBtn);
    const restored = await screen.findByRole("button", { name: trigger });
    await waitFor(() => expect(restored).toHaveFocus());
    expect(body.scrollTop).toBe(124);
  });

  it("scrolls .dialog-body when async PlanAssignments shifts the focused button down by ~96 px", async () => {
    const { body, compareBtn, deliverHandoff } = await returnWithPendingHandoffs();
    expect(body.scrollTop).toBe(0);
    await deliverHandoff();
    await screen.findByRole("region", { name: "Crew handoffs" });
    await waitFor(() => expect(body.scrollTop).toBe(92));
    expect(compareBtn).toHaveFocus();
  });

  it("keeps the restored button in view on Escape return under zoom when empty assignments mount PlanHandoff", async () => {
    const { body, compareBtn, deliverHandoff } = await returnWithPendingHandoffs({ empty: true, viaEscape: true, zoom: "1.25" });
    expect(body.scrollTop).toBe(0);
    await deliverHandoff();
    await screen.findByRole("button", { name: "Hand off to Crew" });
    await waitFor(() => expect(body.scrollTop).toBe(92));
    expect(compareBtn).toHaveFocus();
  });

  it("cancels tracking on deliberate wheel scroll so async handoffs do not snap scroll back", async () => {
    const { body, deliverHandoff } = await returnWithPendingHandoffs();
    body.scrollTop = 24;
    fireEvent.wheel(body);
    await deliverHandoff();
    await screen.findByRole("region", { name: "Crew handoffs" });
    expect(body.scrollTop).toBe(24);
  });

  it("cancels tracking on direct scroll event (scrollbar drag) so async handoffs do not snap scroll back", async () => {
    const { body, deliverHandoff } = await returnWithPendingHandoffs();
    body.scrollTop = 24;
    fireEvent.scroll(body);
    await deliverHandoff();
    await screen.findByRole("region", { name: "Crew handoffs" });
    expect(body.scrollTop).toBe(24);
  });

  it("cancels tracking on deliberate Tab / focusin move so async handoffs do not snap scroll back", async () => {
    const { user, body, compareBtn, deliverHandoff } = await returnWithPendingHandoffs();
    await user.tab();
    expect(compareBtn).not.toHaveFocus();
    body.scrollTop = 10;
    await deliverHandoff();
    await screen.findByRole("region", { name: "Crew handoffs" });
    expect(body.scrollTop).toBe(10);
  });

  it("leaves scrollTop unchanged when the restored button is already inside bounds", async () => {
    const user = userEvent.setup();
    seedTwoRevisions();
    render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
    await user.click(await screen.findByRole("button", { name: "Compare revisions" }));
    mockSummaryGeometry("Compare revisions", 260);
    const body = screen.getByRole("dialog").querySelector<HTMLElement>(".dialog-body")!;
    body.scrollTop = 40;
    await user.click(screen.getByRole("button", { name: "Back to plan" }));
    const compareBtn = await screen.findByRole("button", { name: "Compare revisions" });
    await waitFor(() => expect(compareBtn).toHaveFocus());
    expect(body.scrollTop).toBe(40);
  });
});
