import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ApiFailure, api } from "../../../api/client";
import type { Approval } from "../../../api/types";
import { clockTime } from "../../../lib/format";
import { useConnection } from "../../../product/state/connection";
import { makeThread } from "../crew/support/fakeCrewServer";
import { ApprovalQueue } from "./ApprovalQueue";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { ApprovalCard } from "./ApprovalCard";

const approval: Approval = {
  id: "a1",
  thread_id: "t",
  run_id: "r",
  kind: "command",
  summary: "Run tests",
  detail: { command: "cargo test" },
  state: "pending",
  decided_by: null,
  decided_at: null,
  via: null,
  created_at: "2026-10-31T10:00:00Z",
};

describe("ApprovalCard", () => {
  it("allows one decision at a time and moves between requests without deciding them", async () => {
    const requests: Approval[] = [approval, { ...approval, id: "a2", summary: "Review second command" }];
    const decide = vi.spyOn(api, "decideApproval");
    render(
      <ApprovalQueue threadId="t" items={requests.map((request, seq) => ({
        kind: "approval", approval: request, key: request.id, runId: request.run_id, ts: request.created_at, seq,
      }))}>
        {requests.map((request) => <ApprovalCard key={request.id} approval={request} />)}
      </ApprovalQueue>,
    );
    expect(screen.getAllByRole("button", { name: "Deny" })).toHaveLength(1);
    await userEvent.click(screen.getByRole("button", { name: "Next request · 2 pending" }));
    expect(screen.getByRole("article", { name: "Review second command" })).toBeVisible();
    expect(decide).not.toHaveBeenCalled();
    decide.mockRestore();
  });

  it("keeps scope visible and decisions unavailable while disconnected", () => {
    useConnection.setState({ offline: true });
    try {
      render(<ApprovalCard approval={approval} />);
      expect(screen.getByText("cargo test")).toBeVisible();
      expect(screen.getByRole("button", { name: "Deny" })).toBeDisabled();
      expect(screen.getByRole("button", { name: "Allow" })).toBeDisabled();
      expect(screen.getByRole("button", { name: "Always allow this command" })).toBeDisabled();
    } finally {
      useConnection.setState({ offline: false });
    }
  });

  it("shows what it would run", () => {
    render(<ApprovalCard approval={approval} />);
    expect(screen.getByText("cargo test")).toBeInTheDocument();
    expect(screen.getByText("Waiting for approval")).toBeInTheDocument();
  });

  it.each([
    ["Allow", true],
    ["Deny", false],
  ])("%s sends allow=%s", async (label, allow) => {
    const decide = vi
      .spyOn(api, "decideApproval")
      .mockResolvedValue({ ...approval, state: allow ? "allowed" : "denied" });
    render(<ApprovalCard approval={approval} />);
    await userEvent.click(screen.getByRole("button", { name: label }));
    expect(decide).toHaveBeenCalledExactlyOnceWith("a1", allow, false);
    expect(useWorkspace.getState().receipts.a1?.state).toBe(allow ? "allowed" : "denied");
    decide.mockRestore();
  });

  it("asks once before always allowing, and Cancel sends nothing", async () => {
    const decide = vi.spyOn(api, "decideApproval").mockResolvedValue({ ...approval, state: "allowed" });
    render(<ApprovalCard approval={approval} />);
    const always = screen.getByRole("button", { name: "Always allow this command" });
    expect(always).toHaveAccessibleDescription(/Allow cargo test for .* in every project from now on/);
    await userEvent.click(always);
    const dialog = await screen.findByRole("dialog", { name: "Always allow cargo test?" });
    expect(dialog).toHaveTextContent("Applies in every project.");
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(decide).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Always allow this command" }));
    await userEvent.click(await screen.findByRole("button", { name: "Always allow" }));
    await waitFor(() => expect(decide).toHaveBeenCalledExactlyOnceWith("a1", true, true));
    decide.mockRestore();
  });

  it.each([
    ["schedule", { command: "cargo test", schedule: "weekly" }],
    ["worktree", { command: "cargo test", cwd: "other" }],
    ["blocked account", { command: "cargo test", forge_identity: { status: "account_unavailable" } }],
  ] as const)("retires Always allow when the %s changes, even if the command stays the same", async (_, detail) => {
    const decide = vi.spyOn(api, "decideApproval").mockResolvedValue({ ...approval, state: "allowed" });
    try {
      const { rerender } = render(<ApprovalCard approval={approval} />);
      await userEvent.click(screen.getByRole("button", { name: "Always allow this command" }));
      rerender(<ApprovalCard approval={{ ...approval, detail: { command: "cargo test" } }} />);
      expect(screen.getByRole("dialog")).toBeVisible();
      rerender(<ApprovalCard approval={{ ...approval, detail }} />);
      expect(screen.queryByRole("dialog")).toBeNull();
      rerender(<ApprovalCard approval={approval} />);
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(decide).not.toHaveBeenCalled();
    } finally { decide.mockRestore(); }
  });

  it("retires the confirmation when the thread checkout changes without changing the request", async () => {
    const threads = useWorkspace.getState().threads;
    const thread = makeThread({ id: approval.thread_id, engine: "codex" });
    useWorkspace.setState({ threads: { t: thread } });
    try {
      render(<ApprovalCard approval={approval} />);
      await userEvent.click(screen.getByRole("button", { name: "Always allow this command" }));
      expect(screen.getByRole("dialog")).toBeVisible();
      act(() => useWorkspace.setState({ threads: { t: { ...thread, cwd: "/other" } } }));
      expect(screen.queryByRole("dialog")).toBeNull();
    } finally { act(() => useWorkspace.setState({ threads })); }
  });

  it("requires a fresh confirmation after reconnect", async () => {
    render(<ApprovalCard approval={approval} />);
    await userEvent.click(screen.getByRole("button", { name: "Always allow this command" }));
    expect(screen.getByRole("dialog")).toBeVisible();
    act(() => useConnection.getState().setOffline(true));
    expect(screen.queryByRole("dialog")).toBeNull();
    act(() => useConnection.getState().setOffline(false));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("button", { name: "Always allow this command" })).toBeEnabled();
  });

  it("freezes options while a decision is pending", async () => {
    let finish!: (value: Approval) => void;
    const decide = vi.spyOn(api, "decideApproval").mockReturnValue(new Promise((resolve) => (finish = resolve)));
    render(<ApprovalCard approval={approval} />);
    await userEvent.click(screen.getByRole("button", { name: "Allow" }));
    expect(screen.getByRole("button", { name: "Deny" })).toBeDisabled();
    finish({ ...approval, state: "allowed" });
    await waitFor(() => expect(screen.getByRole("button", { name: "Deny" })).toBeEnabled());
    decide.mockRestore();
  });

  it("says so when another decision already won", async () => {
    const decide = vi
      .spyOn(api, "decideApproval")
      .mockRejectedValue(
        new ApiFailure("already_decided", "Already allowed.", 409, { ...approval, state: "allowed" }),
      );
    const refresh = vi.spyOn(api, "pendingApprovals").mockResolvedValue([]);
    render(<ApprovalCard approval={approval} />);
    await userEvent.click(screen.getByRole("button", { name: "Deny" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Already decided");
    expect(useWorkspace.getState().receipts.a1?.state).toBe("allowed");
    decide.mockRestore();
    refresh.mockRestore();
  });

  it.each([
    ["denied", "Declined"],
    ["allowed", "Approved"],
  ] as const)("tc-denied-resolved: draws a %s approval as %s with the time it was decided", (state, word) => {
    const decidedAt = "2026-10-31T14:02:07Z";
    render(<ApprovalCard approval={{ ...approval, state, decided_by: "you", decided_at: decidedAt }} />);
    const line = screen.getByText(word).closest("p")!;
    expect(line).toHaveTextContent(`${word} · ${clockTime(decidedAt, useUi.getState().timestampFormat)}`);
    expect(screen.queryByRole("button", { name: "Allow" })).toBeNull();
  });

  it("tc-denied-resolved: draws a decided approval with no time when the service sent none", () => {
    render(<ApprovalCard approval={{ ...approval, state: "denied", decided_at: null }} />);
    const line = screen.getByText("Declined").closest("p")!;
    expect(line.textContent?.trim()).toBe("Declined");
  });

  it("offers no decisions on a closed approval", () => {
    render(<ApprovalCard approval={{ ...approval, state: "expired" }} />);
    expect(screen.getByText("Expired")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Allow" })).toBeNull();
  });

  it("renders security_warning from detail as escaped text and omits blank warnings", () => {
    const rawWarning = '<img src=x onerror=alert(1)> Command modifies system files outside workspace.';
    const { container, rerender } = render(
      <ApprovalCard approval={{ ...approval, detail: { command: "rm -rf /tmp/x", security_warning: rawWarning } }} />,
    );
    const note = screen.getByRole("note");
    expect(note).toHaveTextContent(rawWarning);
    expect(container.querySelector("img")).toBeNull();

    rerender(<ApprovalCard approval={{ ...approval, detail: { command: "cargo test", security_warning: "   " } }} />);
    expect(screen.queryByRole("note")).toBeNull();
  });
});
