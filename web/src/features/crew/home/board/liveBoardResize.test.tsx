import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { setViewportWidth } from "../../../../test-support";
import { LiveCrewBoard } from "./LiveCrewBoard";
import type { BoardStage } from "./liveBoardModel";

function makeGoal(): CrewGoal {
  return {
    id: "goal-4435",
    baseline_head: "a41c9e2f1234",
    baseline_branch: "main",
    checks: ["npm test"],
    origin: "https://github.com/orbyn/app",
    state: "active",
    created_at: "2026-12-21T03:00:00Z",
    updated_at: "2026-12-21T03:05:00Z",
    summary: null,
    plan: {
      objective: "Preserve explicit notification settings",
      acceptance: "Settings persist explicit false and tests pass",
      delivery: "pr",
      steps: [
        { id: "u1", title: "Audit reset path", kind: "check", depends_on: [] },
        { id: "u2", title: "Preserve explicit false", kind: "work", depends_on: [] },
        { id: "u3", title: "Verify settings form", kind: "work", depends_on: [] },
        { id: "u4", title: "Patch writer without check", kind: "work", depends_on: [] },
        { id: "u5", title: "Review settings diff", kind: "review", depends_on: ["u2"] },
        { id: "u6", title: "Update migration docs", kind: "work", depends_on: ["u5"] },
        { id: "u7", title: "Fixture schema check", kind: "check", depends_on: [] },
        { id: "u8", title: "Perf baseline check", kind: "check", depends_on: [] },
      ],
    },
    attempts: [
      {
        task_id: "t-u1",
        step_id: "u1",
        attempt_number: 1,
        bot_id: "bot-research",
        bot_name: "Researcher",
        reason: "Audited reset path",
        state: "succeeded",
        queued_at: "2026-12-21T03:00:00Z",
        started_at: "2026-12-21T03:00:10Z",
        ended_at: "2026-12-21T03:01:15Z",
        evidence: "All 12 reset checks passed",
        writer_head: "a41c9e2f1234",
      },
      {
        task_id: "t-u2",
        step_id: "u2",
        attempt_number: 1,
        bot_id: "bot-builder",
        bot_name: "Builder",
        reason: "Editing src/settings.ts",
        state: "running",
        queued_at: "2026-12-21T03:01:00Z",
        started_at: "2026-12-21T03:02:00Z",
        ended_at: null,
        evidence: null,
        writer_head: "b90d11a",
      },
      {
        task_id: "t-u3",
        step_id: "u3",
        attempt_number: 1,
        bot_id: "bot-tester",
        bot_name: "Tester",
        reason: "Running isolated browser check",
        state: "running",
        queued_at: "2026-12-21T03:01:30Z",
        started_at: "2026-12-21T03:03:00Z",
        ended_at: null,
        evidence: null,
      },
      {
        task_id: "t-u4",
        step_id: "u4",
        attempt_number: 1,
        bot_id: "bot-builder",
        bot_name: "Builder",
        reason: "Patched file; awaiting review",
        state: "succeeded",
        queued_at: "2026-12-21T03:00:30Z",
        started_at: "2026-12-21T03:00:40Z",
        ended_at: "2026-12-21T03:01:00Z",
        evidence: "Modified src/settings.ts",
      },
      {
        task_id: "t-u7",
        step_id: "u7",
        attempt_number: 1,
        bot_id: "bot-qa",
        bot_name: "QA",
        reason: "Schema fixture failed",
        state: "failed",
        queued_at: "2026-12-21T03:02:00Z",
        started_at: "2026-12-21T03:02:10Z",
        ended_at: "2026-12-21T03:02:42Z",
        evidence: "Failed check",
      },
      {
        task_id: "t-u8",
        step_id: "u8",
        attempt_number: 1,
        bot_id: "bot-research",
        bot_name: "Researcher",
        reason: "Stream interrupted before receipt",
        state: "succeeded",
        queued_at: "2026-12-21T03:02:00Z",
        started_at: "2026-12-21T03:02:10Z",
        ended_at: "2026-12-21T03:02:30Z",
        evidence: "",
      },
    ],
  };
}

function makeBots(): DelegatedBotSummary[] {
  return [
    {
      thread_id: "t-1",
      bot_id: "bot-builder",
      bot_name: "Builder",
      role: "builder",
      face_shape: "circle",
      face_color: "#2563eb",
      state: "executing",
      status_label: "Editing",
      queue_depth: 0,
      owned_paths: ["src/settings.ts"],
      started_at: "2026-12-21T03:02:00Z",
    },
  ];
}

function installContainerResizeHarness(initialWidth: number) {
  let width = initialWidth;
  const observers = new Set<{ cb: ResizeObserverCallback; targets: Set<Element> }>();

  class ControlledResizeObserver {
    private readonly record: { cb: ResizeObserverCallback; targets: Set<Element> };
    constructor(cb: ResizeObserverCallback) {
      this.record = { cb, targets: new Set() };
      observers.add(this.record);
    }
    observe(target: Element) {
      this.record.targets.add(target);
      this.record.cb(
        [
          {
            target,
            contentRect: { width } as DOMRectReadOnly,
            contentBoxSize: [{ inlineSize: width, blockSize: 600 }],
          } as unknown as ResizeObserverEntry,
        ],
        this as unknown as ResizeObserver,
      );
    }
    unobserve(target: Element) {
      this.record.targets.delete(target);
    }
    disconnect() {
      this.record.targets.clear();
      observers.delete(this.record);
    }
  }

  vi.stubGlobal("ResizeObserver", ControlledResizeObserver);

  return (nextWidth: number) => {
    width = nextWidth;
    act(() => {
      for (const record of observers) {
        const entries = Array.from(record.targets).map(
          (target) =>
            ({
              target,
              contentRect: { width: nextWidth } as DOMRectReadOnly,
              contentBoxSize: [{ inlineSize: nextWidth, blockSize: 600 }],
            }) as unknown as ResizeObserverEntry,
        );
        if (entries.length > 0) record.cb(entries, {} as ResizeObserver);
      }
    });
  };
}

function visibleColumnStages(): string[] {
  return Array.from(document.querySelectorAll<HTMLElement>(".lcb-board .lcb-col")).map(
    (col) => col.dataset.stage ?? "",
  );
}

const STAGE_CASES: readonly { stage: BoardStage; buttonPattern: RegExp; expectedTaskId: string }[] = [
  { stage: "ready", buttonPattern: /^Ready 1$/, expectedTaskId: "u6" },
  { stage: "working", buttonPattern: /^Working 2$/, expectedTaskId: "u2" },
  { stage: "checking", buttonPattern: /^Checking 3$/, expectedTaskId: "u4" },
  { stage: "needs_you", buttonPattern: /^Needs you 1$/, expectedTaskId: "u7" },
  { stage: "done", buttonPattern: /^Done 1$/, expectedTaskId: "u1" },
];

describe("LiveCrewBoard narrow-to-wide resize reset (UX-679)", () => {
  afterEach(() => {
    Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: 1024 });
  });
  it.each(STAGE_CASES)(
    "restores all 5 stages and rescues focus for $stage when container grows 767px -> 768px -> 767px",
    async ({ stage, buttonPattern, expectedTaskId }) => {
      const user = userEvent.setup();
      setViewportWidth(1280);
      const setContainerWidth = installContainerResizeHarness(767);

      render(<LiveCrewBoard goal={makeGoal()} threadId="t-1" bots={makeBots()} />);

      expect(visibleColumnStages()).toEqual(["ready", "working", "checking", "needs_you", "done"]);
      const allBtn = screen.getByRole("button", { name: /^All 8$/ });
      const stageBtn = screen.getByRole("button", { name: buttonPattern });
      const leadToggle = document.querySelector<HTMLButtonElement>('[data-lead-chat-toggle="true"]')!;

      // Select stage at 767px
      await user.click(stageBtn);
      expect(visibleColumnStages()).toEqual([stage]);
      expect(document.querySelector(`[data-task-id="${expectedTaskId}"]`)).not.toBeNull();
      expect(stageBtn).toHaveAttribute("aria-pressed", "true");
      expect(allBtn).toHaveAttribute("aria-pressed", "false");
      expect(stageBtn).toHaveFocus();

      // Grow container independently to 768px: all 5 stages restore and focus leaves hidden bar
      setContainerWidth(768);
      expect(visibleColumnStages()).toEqual(["ready", "working", "checking", "needs_you", "done"]);
      expect(allBtn).toHaveAttribute("aria-pressed", "true");
      expect(stageBtn).toHaveAttribute("aria-pressed", "false");
      expect(document.activeElement).not.toBe(document.body);
      expect(leadToggle).toHaveFocus();

      // Shrink container back to 767px: reset persists and focus stays stable
      setContainerWidth(767);
      expect(visibleColumnStages()).toEqual(["ready", "working", "checking", "needs_you", "done"]);
      expect(allBtn).toHaveAttribute("aria-pressed", "true");
      expect(leadToggle).toHaveFocus();
    },
  );

  it.each(STAGE_CASES)(
    "restores all 5 stages and rescues focus for $stage when viewport grows 767px -> 768px -> 767px",
    async ({ stage, buttonPattern, expectedTaskId }) => {
      const user = userEvent.setup();
      setViewportWidth(767);

      render(<LiveCrewBoard goal={makeGoal()} threadId="t-1" bots={makeBots()} />);

      expect(visibleColumnStages()).toEqual(["ready", "working", "checking", "needs_you", "done"]);
      const allBtn = screen.getByRole("button", { name: /^All 8$/ });
      const stageBtn = screen.getByRole("button", { name: buttonPattern });
      const leadToggle = document.querySelector<HTMLButtonElement>('[data-lead-chat-toggle="true"]')!;

      // Select stage at 767px
      await user.click(stageBtn);
      expect(visibleColumnStages()).toEqual([stage]);
      expect(document.querySelector(`[data-task-id="${expectedTaskId}"]`)).not.toBeNull();
      expect(stageBtn).toHaveAttribute("aria-pressed", "true");
      expect(allBtn).toHaveAttribute("aria-pressed", "false");
      expect(stageBtn).toHaveFocus();

      // Grow viewport independently to 768px
      act(() => {
        setViewportWidth(768);
        window.dispatchEvent(new Event("resize"));
      });
      expect(visibleColumnStages()).toEqual(["ready", "working", "checking", "needs_you", "done"]);
      expect(allBtn).toHaveAttribute("aria-pressed", "true");
      expect(stageBtn).toHaveAttribute("aria-pressed", "false");
      expect(document.activeElement).not.toBe(document.body);
      expect(leadToggle).toHaveFocus();

      // Shrink viewport back to 767px
      act(() => {
        setViewportWidth(767);
        window.dispatchEvent(new Event("resize"));
      });
      expect(visibleColumnStages()).toEqual(["ready", "working", "checking", "needs_you", "done"]);
      expect(allBtn).toHaveAttribute("aria-pressed", "true");
      expect(leadToggle).toHaveFocus();
    },
  );

  it("rescues focus when browser drops activeElement to body before ResizeObserver runs, and never steals focus from cards", async () => {
    const user = userEvent.setup();
    setViewportWidth(1280);
    const setContainerWidth = installContainerResizeHarness(767);

    render(<LiveCrewBoard goal={makeGoal()} threadId="t-1" bots={makeBots()} />);

    const workingBtn = screen.getByRole("button", { name: /^Working 2$/ });
    const leadToggle = document.querySelector<HTMLButtonElement>('[data-lead-chat-toggle="true"]')!;

    // Simulate browser dropping focus from hidden narrow stage tab to document.body prior to ResizeObserver callback
    await user.click(workingBtn);
    expect(workingBtn).toHaveFocus();
    workingBtn.blur();
    expect(document.activeElement).toBe(document.body);

    setContainerWidth(768);
    expect(visibleColumnStages()).toEqual(["ready", "working", "checking", "needs_you", "done"]);
    expect(leadToggle).toHaveFocus();

    // Shrink back to 767px, select Working, then move focus onto a task card before widening
    setContainerWidth(767);
    await user.click(workingBtn);
    const taskCard = document.querySelector<HTMLElement>('[data-task-id="u2"]')!;
    taskCard.focus();
    expect(taskCard).toHaveFocus();

    setContainerWidth(768);
    expect(visibleColumnStages()).toEqual(["ready", "working", "checking", "needs_you", "done"]);
    expect(taskCard).toHaveFocus();
  });

  it("keeps narrow stage filter while container stays <= 767px even after viewport widens >= 768px", async () => {
    const user = userEvent.setup();
    setViewportWidth(767);
    const setContainerWidth = installContainerResizeHarness(600);

    render(<LiveCrewBoard goal={makeGoal()} threadId="t-1" bots={makeBots()} />);

    const workingBtn = screen.getByRole("button", { name: /^Working 2$/ });
    await user.click(workingBtn);
    expect(visibleColumnStages()).toEqual(["working"]);

    // Viewport widens to 1024px, but constrained container is still 600px (@container (max-width: 767px) still active)
    act(() => {
      setViewportWidth(1024);
      window.dispatchEvent(new Event("resize"));
    });
    expect(visibleColumnStages()).toEqual(["working"]);

    // Once container also widens to 768px, all 5 stages restore
    setContainerWidth(768);
    expect(visibleColumnStages()).toEqual(["ready", "working", "checking", "needs_you", "done"]);
  });
});
