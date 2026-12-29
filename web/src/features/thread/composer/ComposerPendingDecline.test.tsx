import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { Approval, EngineStatus, Run, Thread } from "../../../api/types";
import { engines as mockEngines } from "../../../../mock/fixtures";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Composer } from "./Composer";
import { installComposerTransport } from "./support/composerTransport";

const baseThread: Thread = {
  id: "t-pending",
  project_id: "p",
  title: "Approval thread",
  engine: "claude",
  model: "sonnet",
  cwd: "/r",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: { id: "r1" } as Run,
  last_run_state: null,
  created_at: "",
  updated_at: "",
};

const approval = (id: string): Approval => ({
  id,
  thread_id: baseThread.id,
  run_id: "r1",
  kind: "command",
  title: "Run tests",
  command: "npm test",
  created_at: "2026-01-01T00:00:00Z",
} as unknown as Approval);

const engineWithFeedback = (declineFeedback: boolean): EngineStatus => ({
  ...mockEngines[0]!,
  capabilities: { ...mockEngines[0]!.capabilities, decline_feedback: declineFeedback },
});

beforeEach(() => {
  useComposerChips.setState({ chips: {}, reviewDrafts: {} });
  useModelStore.setState(useModelStore.getInitialState(), true);
  useUi.setState({ drafts: {} });
  useWorkspace.setState({ approvals: { data: [], error: null, loading: false } });
  installComposerTransport({ threads: { [baseThread.id]: baseThread }, run: baseThread.active_run! });
});

describe("Composer pending approval decline notice", () => {
  it("keeps the decline-with-feedback consequence visible while typing and aligns Enter help", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({ approvals: { data: [approval("ap-1")], error: null, loading: false } });

    render(<Composer thread={baseThread} engine={engineWithFeedback(true)} showContext />);

    const notice = screen.getByRole("status");
    expect(notice).toHaveTextContent("Sending declines the pending request with your reply as feedback.");

    const input = screen.getByRole("textbox");
    expect(input).toHaveAccessibleDescription("Enter to decline and reply with feedback, Shift+Enter for a new line");

    await user.type(input, "Can we check why this command is needed?");
    expect(screen.getByRole("status")).toHaveTextContent(
      "Sending declines the pending request with your reply as feedback.",
    );
    expect(screen.getByRole("button", { name: "Decline and reply" })).toBeEnabled();
  });

  it("keeps the decline-and-redirect consequence visible even when the thread is not marked busy", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({ approvals: { data: [approval("ap-1")], error: null, loading: false } });

    render(<Composer thread={{ ...baseThread, active_run: null }} engine={engineWithFeedback(false)} showContext />);

    const input = screen.getByRole("textbox");
    expect(input).toHaveAccessibleDescription("Enter to decline and redirect, Shift+Enter for a new line");
    await user.type(input, "Try a safer check instead");

    expect(screen.getByRole("status")).toHaveTextContent(
      "Sending declines the pending request and redirects the run.",
    );
    expect(screen.getByRole("button", { name: "Decline and reply" })).toBeEnabled();
  });

  it("warns to review each pending request individually when more than one approval is waiting", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({
      approvals: { data: [approval("ap-1"), approval("ap-2")], error: null, loading: false },
    });

    render(<Composer thread={baseThread} engine={engineWithFeedback(true)} showContext />);

    const input = screen.getByRole("textbox");
    expect(input).toHaveAttribute("placeholder", "Review the pending requests before sending");
    expect(input).toHaveAccessibleDescription("Review the pending requests before sending. Shift+Enter for a new line");
    expect(screen.getByRole("status")).toHaveTextContent(
      "2 pending requests — review each request before sending.",
    );
    await user.type(input, "Check both requests");
    expect(screen.queryByRole("button", { name: "Decline and reply" })).toBeNull();
    expect(screen.getByRole("button", { name: "Review pending requests" })).toBeInTheDocument();
  });

  it("omits the decline notice and restores default Enter help when no approval is pending", () => {
    render(<Composer thread={{ ...baseThread, active_run: null }} engine={engineWithFeedback(true)} showContext />);

    expect(document.querySelector("[data-composer-pending-notice]")).toBeNull();
    expect(screen.getByRole("textbox")).toHaveAccessibleDescription("Enter to send, Shift+Enter for a new line");
  });
});
