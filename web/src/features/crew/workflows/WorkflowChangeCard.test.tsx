import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import * as api from "../../../api/client";
import { WorkflowChangeCard } from "./WorkflowChangeCard";
import {
  previewWorkflowChange,
  readWorkflowChangeSnapshot,
  workflowChangeErrorCopy,
  type WorkflowChangeProposal,
} from "./workflowChangesApi";

const NOW_MS = Date.UTC(2026, 11, 23, 12, 0, 0);
const EXPIRES_MS = NOW_MS + 3_600_000;

function sampleProposal(over: Partial<WorkflowChangeProposal> = {}): WorkflowChangeProposal {
  return {
    proposal_id: "wcp-p1-1",
    project_id: "p1",
    source_origin: "human_chat",
    base_revision: 1,
    timezone: "UTC",
    expires_at_utc_ms: EXPIRES_MS,
    reason: "Use 4 builders and $20 cap",
    patch: {
      max_concurrent_workers: 4,
      max_cost_micros: 20_000_000,
    },
    diff: [
      { field: "max_concurrent_workers", current_value: "2", proposed_value: "4" },
      { field: "max_cost_micros", current_value: "none", proposed_value: "20000000" },
    ],
    affected_runs: ["run-1"],
    state: { status: "pending" },
    ...over,
  };
}

describe("WorkflowChangeCard", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("renders before/after diff rows, revision badge, expiry, and confirms then undoes with undo_token", async () => {
    const user = userEvent.setup();
    const requestSpy = vi
      .spyOn(api, "request")
      .mockResolvedValueOnce({
        proposal_id: "wcp-p1-1",
        applied_revision: 2,
        undo_token: "undo-wcp-p1-1-r2",
      })
      .mockResolvedValueOnce({
        proposal_id: "wcp-p1-1",
        undo_revision: 3,
      });

    const onApplied = vi.fn();
    const onUndone = vi.fn();
    render(
      <WorkflowChangeCard
        proposal={sampleProposal()}
        nowMs={NOW_MS}
        onApplied={onApplied}
        onUndone={onUndone}
      />,
    );

    expect(screen.getByTestId("workflow-change-revision")).toHaveTextContent("Rev r1");
    expect(screen.getByTestId("workflow-change-status")).toHaveTextContent("Pending");
    expect(screen.getByText("Max concurrent workers")).toBeInTheDocument();
    expect(screen.getByText("Max cost cap")).toBeInTheDocument();
    expect(screen.getByText("$20")).toBeInTheDocument();
    expect(screen.getByText(/1 affected run/)).toBeInTheDocument();
    expect(screen.queryByText(/UTC \(UTC\)/)).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Confirm change" }));

    await waitFor(() => {
      expect(screen.getByTestId("workflow-change-status")).toHaveTextContent("Applied");
    });
    expect(screen.getByTestId("workflow-change-revision")).toHaveTextContent("Rev r2");
    expect(requestSpy).toHaveBeenNthCalledWith(
      1,
      "POST",
      "/api/crew/projects/p1/workflow-changes/wcp-p1-1/apply",
      { expected_base_revision: 1 },
    );
    expect(onApplied).toHaveBeenCalledWith({
      proposal_id: "wcp-p1-1",
      applied_revision: 2,
      undo_token: "undo-wcp-p1-1-r2",
    });

    await user.click(screen.getByRole("button", { name: "Undo" }));

    await waitFor(() => {
      expect(screen.getByTestId("workflow-change-status")).toHaveTextContent("Undone");
    });
    expect(screen.getByTestId("workflow-change-revision")).toHaveTextContent("Rev r3");
    expect(requestSpy).toHaveBeenNthCalledWith(
      2,
      "POST",
      "/api/crew/projects/p1/workflow-changes/wcp-p1-1/undo",
      { expected_revision: 2, undo_token: "undo-wcp-p1-1-r2" },
    );
    expect(onUndone).toHaveBeenCalledWith({
      proposal_id: "wcp-p1-1",
      undo_revision: 3,
    });
  });

  it("rejects a pending proposal without mutating live settings", async () => {
    const user = userEvent.setup();
    const rejected = sampleProposal({ state: { status: "rejected" } });
    const requestSpy = vi.spyOn(api, "request").mockResolvedValueOnce(rejected);
    const onRejected = vi.fn();

    render(
      <WorkflowChangeCard
        proposal={sampleProposal()}
        nowMs={NOW_MS}
        onRejected={onRejected}
      />,
    );

    await user.click(screen.getByRole("button", { name: "Reject" }));

    await waitFor(() => {
      expect(screen.getByTestId("workflow-change-status")).toHaveTextContent("Rejected");
    });
    expect(requestSpy).toHaveBeenCalledWith(
      "POST",
      "/api/crew/projects/p1/workflow-changes/wcp-p1-1/reject",
      {},
    );
    expect(screen.queryByRole("button", { name: "Confirm change" })).not.toBeInTheDocument();
    expect(onRejected).toHaveBeenCalledWith(rejected);
  });

  it("surfaces stale-revision 409 and policy-cap 403 errors cleanly", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "request")
      .mockRejectedValueOnce(
        new ApiFailure("stale_proposal_revision", "StaleProposalRevision: expected 1, current 2", 409),
      )
      .mockRejectedValueOnce(
        new ApiFailure(
          "unauthorized_expansion_forbidden",
          "max_concurrent_workers (99) exceeds policy hard cap (8)",
          403,
        ),
      );

    render(<WorkflowChangeCard proposal={sampleProposal()} nowMs={NOW_MS} />);

    await user.click(screen.getByRole("button", { name: "Confirm change" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/stale revision/i);

    await user.click(screen.getByRole("button", { name: "Confirm change" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/exceeds policy hard cap/i);
  });

  it("disables actions when the proposal is already expired", () => {
    render(<WorkflowChangeCard proposal={sampleProposal()} nowMs={EXPIRES_MS + 1} />);

    expect(screen.getByTestId("workflow-change-status")).toHaveTextContent("Expired");
    expect(screen.queryByRole("button", { name: "Confirm change" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Reject" })).not.toBeInTheDocument();
  });

  it("calls snapshot and preview endpoints with encoded project IDs", async () => {
    const requestSpy = vi
      .spyOn(api, "request")
      .mockResolvedValueOnce({
        revision: 1,
        permitted_models: [],
        scope_summary: "default operating window",
        effective_budget: {
          window_id: "default",
          window_start_utc_ms: 0,
          window_end_utc_ms: EXPIRES_MS,
          timezone: "UTC",
          max_concurrent_workers: 2,
          max_active_computers: 1,
          max_input_tokens: 2_000_000,
          max_output_tokens: 500_000,
          max_cost_micros: null,
        },
        active_override: null,
      })
      .mockResolvedValueOnce(sampleProposal());

    await readWorkflowChangeSnapshot("proj/1");
    await previewWorkflowChange("proj/1", { raw_request_text: "Use 4 builders", timezone: "UTC" });

    expect(requestSpy).toHaveBeenNthCalledWith(
      1,
      "GET",
      "/api/crew/projects/proj%2F1/workflow-changes/snapshot",
      undefined,
      undefined,
    );
    expect(requestSpy).toHaveBeenNthCalledWith(
      2,
      "POST",
      "/api/crew/projects/proj%2F1/workflow-changes/preview",
      { raw_request_text: "Use 4 builders", timezone: "UTC" },
    );
    expect(
      workflowChangeErrorCopy(new ApiFailure("untrusted_source_forbidden", "nope", 403)),
    ).toMatch(/human chat/i);
    expect(
      workflowChangeErrorCopy(new ApiFailure("person_actor_required", "", 403)),
    ).toMatch(/person at the desktop app/i);
  });
});
