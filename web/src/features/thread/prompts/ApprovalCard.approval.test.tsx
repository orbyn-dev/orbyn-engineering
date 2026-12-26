import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { beginStopRun, resetStopRunRegistry } from "../../../product/runs/stopRunRegistry";
import { api } from "../api";
import type { Approval } from "../../../api/types";
import { ApprovalCard } from "./ApprovalCard";

const base: Approval = {
  id: "frame-a1",
  thread_id: "frame-approval-thread",
  run_id: "frame-run",
  kind: "command",
  summary: "Push the fix so CI runs on it",
  detail: { command: "git push origin fix/login", url: "github.com" },
  state: "pending",
  decided_by: null,
  decided_at: null,
  via: null,
  created_at: "2026-10-31T10:00:00Z",
};

function deferCancellation() {
  let rejectStop!: (error: ApiFailure) => void;
  const pending = new Promise<void>((_, reject) => { rejectStop = reject; });
  const cancel = vi.spyOn(api, "cancelRun").mockReturnValueOnce(pending).mockResolvedValue(undefined);
  return { cancel, rejectStop };
}

describe("approval frames", () => {
  afterEach(resetStopRunRegistry);

  it("shares Stop run with other controls and allows one explicit retry after a failure", async () => {
    const user = userEvent.setup();
    const { cancel, rejectStop } = deferCancellation();
    try {
      render(<ApprovalCard approval={base} />);
      const stop = screen.getByRole("button", { name: "Stop run" });
      await user.dblClick(stop);
      expect(cancel).toHaveBeenCalledTimes(1);
      expect(stop).toBeDisabled();
      expect(beginStopRun(base.run_id)).toBeNull();

      await act(async () => rejectStop(new ApiFailure("internal", "Engine busy", 500)));
      expect(screen.getByRole("alert")).toHaveTextContent("Engine busy");
      expect(stop).toBeEnabled();
      await user.click(stop);
      expect(cancel).toHaveBeenCalledTimes(2);
      expect(screen.queryByRole("alert")).toBeNull();
      expect(stop).toBeDisabled();
    } finally {
      cancel.mockRestore();
    }
  });

  it("keeps a late cancellation failure off a different run", async () => {
    const { cancel, rejectStop } = deferCancellation();
    try {
      const { rerender } = render(<ApprovalCard approval={base} />);
      await userEvent.click(screen.getByRole("button", { name: "Stop run" }));
      rerender(<ApprovalCard approval={{ ...base, id: "next", run_id: "next-run" }} />);
      expect(screen.getByRole("button", { name: "Stop run" })).toBeEnabled();
      await act(async () => rejectStop(new ApiFailure("internal", "Previous run failed", 500)));
      expect(screen.queryByRole("alert")).toBeNull();
    } finally {
      cancel.mockRestore();
    }
  });

  it("disables Stop run while another control owns cancellation of this run", () => {
    const ticket = beginStopRun(base.run_id)!;
    render(<ApprovalCard approval={base} />);
    const stop = screen.getByRole("button", { name: "Stop run" });
    expect(stop).toBeDisabled();
    act(() => { ticket.fail(); });
    expect(stop).toBeEnabled();
  });

  it("approval: draws the command, the Why and Reaches lines and the four actions in order", () => {
    render(<ApprovalCard approval={base} />);
    expect(screen.getByText("Needs you · command")).toBeInTheDocument();
    expect(screen.getByText("Waiting for approval")).toBeInTheDocument();
    expect(screen.getByText("git push origin fix/login").tagName).toBe("CODE");
    expect(screen.getByText("Why").nextElementSibling).toHaveTextContent("Push the fix so CI runs on it");
    expect(screen.getByText("Reaches").nextElementSibling).toHaveTextContent("github.com");
    const line = screen.getByRole("button", { name: "Allow" }).parentElement!;
    expect([...line.querySelectorAll("button")].map((button) => button.textContent)).toEqual([
      "Stop run",
      "Always allow this command",
      "Deny",
      "Allow",
    ]);
    expect(screen.queryByText("Allow applies only to this request.")).toBeNull();
  });

  it("approval: Stop run cancels the run directly without a More menu, and Always allow asks once more for every project", async () => {
    const user = userEvent.setup();
    const cancel = vi.spyOn(api, "cancelRun").mockResolvedValue({} as never);
    try {
      render(<ApprovalCard approval={{ ...base, id: "frame-a2" }} />);
      expect(screen.queryByRole("button", { name: "More" })).toBeNull();
      await user.click(screen.getByRole("button", { name: "Stop run" }));
      expect(cancel).toHaveBeenCalledExactlyOnceWith("frame-run");
      await user.click(screen.getByRole("button", { name: "Always allow this command" }));
      const dialog = await screen.findByRole("dialog", { name: "Always allow git push origin fix/login?" });
      expect(dialog).toHaveTextContent("Applies in every project.");
    } finally {
      cancel.mockRestore();
    }
  });

  it("approval: shows a folder as Runs in when the approval names one", () => {
    render(<ApprovalCard approval={{ ...base, id: "frame-a3", detail: { command: "npm test", cwd: "orbyn-engineering-wt/login" }, summary: "Run the tests" }} />);
    expect(screen.getByText("Runs in").nextElementSibling).toHaveTextContent("orbyn-engineering-wt/login");
    expect(screen.queryByText("Reaches")).toBeNull();
  });
});
