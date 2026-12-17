import { render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SessionPlanState } from "../../../../../generated/SessionPlanState";
import { KernelView, viewRegistered } from "../../../../../product/kernel/contributions";
import * as threadApi from "../../../api";
import { CHIEF_PLAN_VIEW_ID, ChiefPlanDock } from "../ChiefPlanDock";

afterEach(() => {
  vi.restoreAllMocks();
});

const state: SessionPlanState = {
  revision: 2,
  plan: {
    id: "plan-1",
    title: "Exports",
    markdown: "",
    constraints: "",
    steps: [
      { id: "s1", title: "Check dates", completed: false },
      { id: "s2", title: "Send invoice", completed: true },
    ],
  },
};

describe("Chief plan dock Kernel view", () => {
  it("registers the existing plan dock under the stable view id", () => {
    expect(CHIEF_PLAN_VIEW_ID).toBe("thread.chief-plan.v1");
    expect(viewRegistered(CHIEF_PLAN_VIEW_ID)).toBe(true);
  });

  it("renders the same dock through the Kernel slot and keeps the existing subscriptions", async () => {
    const read = vi.spyOn(threadApi, "readSessionPlan").mockResolvedValue(state);
    const changed = vi.spyOn(threadApi, "onSessionPlanChanged").mockReturnValue(() => {});
    const view = render(<KernelView id={CHIEF_PLAN_VIEW_ID} fallback={ChiefPlanDock} threadId="lead" />);
    expect(await screen.findByRole("button", { name: /To-dos · 1 complete · 1 pending/ })).toBeInTheDocument();
    expect(read).toHaveBeenCalledWith("lead", expect.any(AbortSignal));
    expect(changed).toHaveBeenCalledTimes(1);
    view.unmount();
  });
});
