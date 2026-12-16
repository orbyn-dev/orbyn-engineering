import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { Approval } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { ApprovalCard } from "../../thread/prompts/ApprovalCard";

const computerApproval: Approval = {
  id: "ap-computer-route-1",
  thread_id: "t-approval",
  run_id: "r-approval",
  kind: "computer",
  summary: "Click Export in Figma",
  detail: {
    app_id: "figma",
    bundle_or_aumid: "com.figma.Desktop",
    display_name: "Figma",
    action: "desktop.click",
    target: "Export button",
  },
  state: "pending",
  decided_by: null,
  decided_at: null,
  via: null,
  created_at: "2026-12-16T10:20:00Z",
};

describe("ApprovalCard computer routing", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    useWorkspace.setState(useWorkspace.getInitialState(), true);
  });

  it("routes kind='computer' approvals to ComputerConsentCard with Allow once, Always allow, and Reject", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "listComputerGrants").mockResolvedValue([]);
    const upsert = vi.spyOn(api, "upsertComputerGrant").mockResolvedValue({
      app_id: "figma",
      bundle_or_aumid: "com.figma.Desktop",
      display_name: "Figma",
      decision: "allow_once",
      updated_at: "2026-12-16T10:21:00Z",
    });
    const decide = vi.spyOn(api, "decideApproval").mockResolvedValue({
      ...computerApproval,
      state: "allowed",
      decided_by: "you",
      decided_at: "2026-12-16T10:21:00Z",
    });

    render(<ApprovalCard approval={computerApproval} />);

    expect(screen.getByText("Needs you · Computer Use")).toBeVisible();
    expect(screen.getByText("Figma")).toBeVisible();
    expect(screen.getByRole("button", { name: "Reject" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Allow once" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Always allow for Figma" })).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Allow once" }));

    expect(upsert).toHaveBeenCalledWith({
      app_id: "figma",
      bundle_or_aumid: "com.figma.Desktop",
      display_name: "Figma",
      decision: "allow_once",
    });
    expect(decide).toHaveBeenCalledExactlyOnceWith("ap-computer-route-1", true, false);
  });
});
