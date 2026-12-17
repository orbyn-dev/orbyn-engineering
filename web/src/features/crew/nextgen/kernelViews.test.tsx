import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../api/client";
import type { CrewReturnBriefing } from "../../../generated/CrewReturnBriefing";
import { KernelView, viewRegistered } from "../../../product/kernel/contributions";
import { ProjectReturnBriefing, RETURN_BRIEFING_VIEW_ID } from "./index";

afterEach(() => {
  vi.restoreAllMocks();
});

const briefing: CrewReturnBriefing = {
  projectId: "p1",
  verifiedOutcomes: [],
  unresolvedBlockers: [],
  decisionsNeedingAttention: [],
  discoveredRegressions: [],
  pausedCheckpoints: [],
  recommendedNextActions: ["Review checkpoint ckpt-1."],
  routines: [],
  generatedAt: "2026-12-14T06:00:00Z",
};

describe("Return Briefing Kernel view", () => {
  it("registers the existing card under the stable view id", () => {
    expect(RETURN_BRIEFING_VIEW_ID).toBe("crew.return-briefing.v1");
    expect(viewRegistered(RETURN_BRIEFING_VIEW_ID)).toBe(true);
  });

  it("renders the same lazy card through the Kernel slot and keeps the legacy fallback import", async () => {
    const user = userEvent.setup();
    const read = vi.spyOn(client, "request").mockResolvedValue(briefing);
    render(<KernelView id={RETURN_BRIEFING_VIEW_ID} fallback={ProjectReturnBriefing} projectId="p1" />);
    expect(read).not.toHaveBeenCalled();
    await user.click(screen.getByText("While you were away"));
    expect(await screen.findByRole("region", { name: "Return Briefing" })).toBeVisible();
    expect(read).toHaveBeenCalledExactlyOnceWith("GET", "/api/crew/projects/p1/briefing", undefined, expect.any(AbortSignal));
  });
});
