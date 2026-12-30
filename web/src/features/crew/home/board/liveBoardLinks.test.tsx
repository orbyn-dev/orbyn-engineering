import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { LiveCrewBoard } from "./LiveCrewBoard";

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
        { id: "u6", title: "Update migration docs", kind: "work", depends_on: ["u2"] },
        { id: "u7", title: "Fixture schema check", kind: "check", depends_on: [] },
      ],
    },
    attempts: [
      {
        task_id: "t-u1",
        step_id: "u1",
        attempt_number: 1,
        bot_id: "bot-research",
        bot_name: "Researcher",
        reason: "Audited reset path for https://github.com/orbyn/app/issues/4435",
        state: "succeeded",
        queued_at: "2026-12-21T03:00:00Z",
        started_at: "2026-12-21T03:00:10Z",
        ended_at: "2026-12-21T03:01:15Z",
        evidence: "All 12 reset checks passed in https://github.com/orbyn/app/pull/4490",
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
        evidence: "Failed check https://github.com/orbyn/app/actions/runs/998877",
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
      workspace: {
        workspace_id: "ws-code-1",
        mode: "code",
        generation: 1,
        checkout: "wt/builder-1",
      },
    },
  ];
}

describe("LiveCrewBoard nested link keyboard activation", () => {
  it.each([
    { label: "Issue #4435", href: "https://github.com/orbyn/app/issues/4435", mode: "keyboard" as const },
    { label: "Issue #4435", href: "https://github.com/orbyn/app/issues/4435", mode: "pointer" as const },
    { label: "PR #4490", href: "https://github.com/orbyn/app/pull/4490", mode: "keyboard" as const },
    { label: "PR #4490", href: "https://github.com/orbyn/app/pull/4490", mode: "pointer" as const },
    { label: "Failed check", href: "https://github.com/orbyn/app/actions/runs/998877", mode: "keyboard" as const },
    { label: "Failed check", href: "https://github.com/orbyn/app/actions/runs/998877", mode: "pointer" as const },
  ])(
    "activates $label via $mode without selecting the task or focusing Task evidence",
    async ({ label, href, mode }) => {
      const user = userEvent.setup();
      const onSelectStep = vi.fn();
      render(
        <LiveCrewBoard
          goal={makeGoal()}
          threadId="t-1"
          bots={makeBots()}
          selectedStepId="u6"
          onSelectStep={onSelectStep}
          inspectorContent={<p>Inspector evidence details</p>}
        />,
      );

      const link = screen.getByRole("link", { name: label });
      expect(link.closest("[data-task-id]")).not.toBeNull();
      const clicks: Array<string | null> = [];
      const onClick = (event: MouseEvent) => {
        event.preventDefault();
        clicks.push(link.getAttribute("href"));
      };
      link.addEventListener("click", onClick);

      try {
        link.focus();
        expect(link).toHaveFocus();
        if (mode === "keyboard") {
          await user.keyboard("{Enter}");
        } else {
          await user.click(link);
        }

        expect(clicks).toEqual([href]);
        expect(onSelectStep).not.toHaveBeenCalled();
        const inspector = screen.getByRole("region", { name: "Task evidence" });
        expect(inspector).not.toHaveFocus();
        expect(inspector).not.toHaveClass("open");
        expect(document.querySelector('[data-task-id="u6"]')).toHaveAttribute("aria-current", "true");
        expect(link).toHaveFocus();
      } finally {
        link.removeEventListener("click", onClick);
      }
    },
  );

  it("keeps Space and card shortcuts scoped off nested links while Enter and Space on a task card still open Task evidence", async () => {
    const user = userEvent.setup();
    const onSelectStep = vi.fn();
    render(
      <LiveCrewBoard
        goal={makeGoal()}
        threadId="t-1"
        bots={makeBots()}
        selectedStepId="u6"
        onSelectStep={onSelectStep}
        inspectorContent={<p>Inspector evidence details</p>}
      />,
    );

    const link = screen.getByRole("link", { name: "Issue #4435" });
    link.focus();
    expect(link).toHaveFocus();
    await user.keyboard(" ");
    expect(onSelectStep).not.toHaveBeenCalled();
    const inspector = screen.getByRole("region", { name: "Task evidence" });
    expect(inspector).not.toHaveFocus();
    expect(inspector).not.toHaveClass("open");
    expect(link).toHaveFocus();

    const linkedCard = document.querySelector<HTMLElement>('[data-task-id="u1"]');
    if (!linkedCard) throw new Error("Expected u1 task card");
    linkedCard.focus();
    expect(linkedCard).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(onSelectStep).toHaveBeenCalledWith("u1");
    expect(inspector).toHaveFocus();
    expect(inspector).toHaveClass("open");

    await user.keyboard("{Escape}");
    expect(linkedCard).toHaveFocus();

    const readyCard = document.querySelector<HTMLElement>('[data-task-id="u6"]');
    if (!readyCard) throw new Error("Expected u6 task card");
    readyCard.focus();
    expect(readyCard).toHaveFocus();
    await user.keyboard(" ");
    expect(onSelectStep).toHaveBeenCalledWith("u6");
    expect(inspector).toHaveFocus();
  });
});
