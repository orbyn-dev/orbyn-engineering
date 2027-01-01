import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { ApiFailure } from "../../../api/client";
import type { Approval, EngineStatus, Run, Thread } from "../../../api/types";
import { engines as mockEngines } from "../../../../mock/fixtures";
import type { CitationChip, ReviewChip, TerminalChip } from "../../../product/composer/composerContext";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { useSnapshot } from "../../snapshot/runtime";
import { sourceOf } from "../../snapshot/snapshotFixture.test-support";
import { Composer } from "./Composer";
import { composerHelpText, pendingDeclineNotice } from "./ComposerField";
import { installComposerTransport, jsonResponse, type ComposerTransport } from "./support/composerTransport";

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
  id, thread_id: baseThread.id, run_id: "r1", kind: "command", summary: "Run tests", detail: { command: "npm test" },
  state: "pending", decided_by: null, decided_at: null, created_at: "2026-01-01T00:00:00Z", via: null,
});

const citationChip: CitationChip = { id: "cite-1", kind: "citation", threadId: "worker-1", text: "U2 · history" };
const terminalChip: TerminalChip = { id: "term-1", kind: "terminal", title: "Terminal selection", output: "npm test failed", lineStart: 1, lineEnd: 2 };
const reviewChip: ReviewChip = { id: "rev-1", kind: "review", path: "src/app.ts", line: 10, comment: "Check guard", excerpt: null };

const engineWithFeedback = (declineFeedback: boolean): EngineStatus => ({
  ...mockEngines[0]!,
  capabilities: { ...mockEngines[0]!.capabilities, decline_feedback: declineFeedback },
});

let transport: ComposerTransport;

const confirmDecline = (ap: Approval) => {
  transport.handle("POST", `/api/approvals/${ap.id}/decide`, () =>
    jsonResponse({ ...ap, state: "denied", decided_by: "user", decided_at: "2026-01-01T00:01:00Z" }),
  );
};

beforeEach(() => {
  useComposerChips.setState({ chips: {}, reviewDrafts: {} });
  useModelStore.setState(useModelStore.getInitialState(), true);
  useUi.setState({ drafts: {}, followUpBehavior: "queue" });
  useWorkspace.setState({ approvals: { data: [], error: null, loading: false }, receipts: {}, decisions: {} });
  transport = installComposerTransport({ threads: { [baseThread.id]: baseThread }, run: baseThread.active_run! });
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

  it("allows sending a citation-only draft normally when no approval is pending", async () => {
    const user = userEvent.setup();
    useComposerChips.setState({ chips: { [baseThread.id]: [citationChip] } });

    render(<Composer thread={{ ...baseThread, active_run: null }} engine={engineWithFeedback(true)} showContext />);

    expect(document.querySelector("[data-composer-pending-notice]")).toBeNull();
    const sendButton = screen.getByRole("button", { name: "Send" });
    expect(sendButton).toBeEnabled();
    await user.click(sendButton);

    await waitFor(() => expect(transport.requestsFor("POST", `/api/threads/${baseThread.id}/runs`)).toHaveLength(1));
    expect(transport.lastRequest("POST", `/api/threads/${baseThread.id}/runs`)?.body).toEqual({ prompt: "> U2 · history" });
    expect(useComposerChips.getState().chips[baseThread.id]).toEqual([]);
  });

  it.each([
    { label: "blank (busy)", text: "", activeRun: baseThread.active_run },
    { label: "whitespace-only (busy)", text: "   \n ", activeRun: baseThread.active_run },
    { label: "blank (idle)", text: "", activeRun: null },
    { label: "whitespace-only (idle)", text: "   \n ", activeRun: null },
  ])("blocks empty feedback on a feedback-capable engine for $label draft", async ({ text, activeRun }) => {
    const user = userEvent.setup();
    useWorkspace.setState({ approvals: { data: [approval("ap-1")], error: null, loading: false } });
    useUi.setState({ drafts: { [baseThread.id]: text } });

    render(<Composer thread={{ ...baseThread, active_run: activeRun }} engine={engineWithFeedback(true)} showContext />);

    expect(screen.queryByRole("button", { name: "Decline and reply" })).toBeNull();
    await user.type(screen.getByRole("textbox"), "{Enter}");
    expect(transport.requestsFor("POST", "/api/approvals/ap-1/decide")).toHaveLength(0);
    expect(transport.requestsFor("POST", `/api/threads/${baseThread.id}/queue`)).toHaveLength(0);
    expect(useUi.getState().drafts[baseThread.id]).toBe(text);
  });

  it.each([
    { label: "blank + citation", draft: "", activeRun: baseThread.active_run },
    { label: "whitespace + citation", draft: "   \t ", activeRun: baseThread.active_run },
    { label: "idle + citation", draft: "", activeRun: null },
  ])("disables Decline and reply and avoids promising feedback for $label on a feedback-capable engine", async ({ draft, activeRun }) => {
    const user = userEvent.setup();
    useWorkspace.setState({ approvals: { data: [approval("ap-1")], error: null, loading: false } });
    useComposerChips.setState({ chips: { [baseThread.id]: [citationChip] } });
    useUi.setState({ drafts: { [baseThread.id]: draft } });

    render(<Composer thread={{ ...baseThread, active_run: activeRun }} engine={engineWithFeedback(true)} showContext />);

    expect(screen.getByRole("button", { name: "Decline and reply" })).toBeDisabled();
    expect(screen.getByRole("status")).toHaveTextContent(
      "Type a reason to decline with feedback. Citations aren't sent as approval feedback and stay in your draft.",
    );
    expect(screen.getByRole("textbox")).toHaveAccessibleDescription(
      "Type a reason to decline and reply with feedback, Shift+Enter for a new line",
    );

    await user.type(screen.getByRole("textbox"), "{Enter}");
    expect(transport.requestsFor("POST", "/api/approvals/ap-1/decide")).toHaveLength(0);
    expect(useComposerChips.getState().chips[baseThread.id]).toEqual([citationChip]);
    expect(useUi.getState().drafts[baseThread.id]).toBe(draft);
  });

  it.each([
    { label: "terminal", chip: terminalChip },
    { label: "review", chip: reviewChip },
  ])("disables Decline and reply for $label chip without typed text and aligns help before and after typing", async ({ chip }) => {
    const user = userEvent.setup();
    useWorkspace.setState({ approvals: { data: [approval("ap-1")], error: null, loading: false } });
    useComposerChips.setState({ chips: { [baseThread.id]: [chip] } });

    render(<Composer thread={baseThread} engine={engineWithFeedback(true)} showContext />);

    const blockedHelp = "Remove attached terminal or review context before replying to an approval. Shift+Enter for a new line";
    expect(screen.getByRole("button", { name: "Decline and reply" })).toBeDisabled();
    expect(screen.getByRole("status")).toHaveTextContent("Type a reply and remove attached terminal or review context before replying to an approval.");
    expect(screen.getByRole("textbox")).toHaveAccessibleDescription(blockedHelp);
    await user.type(screen.getByRole("textbox"), "{Enter}");
    expect(transport.requestsFor("POST", "/api/approvals/ap-1/decide")).toHaveLength(0);
    await user.type(screen.getByRole("textbox"), "Check");
    expect(screen.getByRole("textbox")).toHaveAccessibleDescription(blockedHelp);
    expect(useComposerChips.getState().chips[baseThread.id]).toEqual([chip]);
  });

  it("enables Decline and reply when typing beside a citation, explains typed-only feedback, sends matching payload, and keeps citation", async () => {
    const user = userEvent.setup();
    const ap = approval("ap-1");
    confirmDecline(ap);
    useWorkspace.setState({ approvals: { data: [ap], error: null, loading: false } });
    useComposerChips.setState({ chips: { [baseThread.id]: [citationChip] } });

    render(<Composer thread={baseThread} engine={engineWithFeedback(true)} showContext />);

    const input = screen.getByRole("textbox");
    await user.type(input, "  Wait for Chief's answer first  ");

    expect(screen.getByRole("button", { name: "Decline and reply" })).toBeEnabled();
    expect(screen.getByRole("status")).toHaveTextContent(
      "Sending declines the pending request with only your typed reply as feedback. Citations aren't sent as feedback and stay in your draft.",
    );
    expect(input).toHaveAccessibleDescription("Enter to decline and reply with feedback, Shift+Enter for a new line");

    await user.click(screen.getByRole("button", { name: "Decline and reply" }));

    await waitFor(() => expect(transport.requestsFor("POST", "/api/approvals/ap-1/decide")).toHaveLength(1));
    expect(transport.lastRequest("POST", "/api/approvals/ap-1/decide")?.body).toEqual({ allow: false, remember: false, feedback: "Wait for Chief's answer first" });
    expect(transport.requestsFor("POST", `/api/threads/${baseThread.id}/runs`)).toHaveLength(0);
    expect(transport.requestsFor("POST", `/api/threads/${baseThread.id}/queue`)).toHaveLength(0);
    expect(useUi.getState().drafts[baseThread.id]).toBeUndefined();
    expect(useComposerChips.getState().chips[baseThread.id]).toEqual([citationChip]);
  });

  it("sends typed-only feedback when no citation is attached", async () => {
    const user = userEvent.setup();
    const ap = approval("ap-1");
    confirmDecline(ap);
    useWorkspace.setState({ approvals: { data: [ap], error: null, loading: false } });

    render(<Composer thread={baseThread} engine={engineWithFeedback(true)} showContext />);
    await user.type(screen.getByRole("textbox"), "Use unit tests instead{Enter}");

    await waitFor(() => expect(transport.requestsFor("POST", "/api/approvals/ap-1/decide")).toHaveLength(1));
    expect(transport.lastRequest("POST", "/api/approvals/ap-1/decide")?.body).toEqual({ allow: false, remember: false, feedback: "Use unit tests instead" });
    expect(useUi.getState().drafts[baseThread.id]).toBeUndefined();
  });

  it("requires a typed reply for citation-only drafts on non-feedback engines, then redirects with citation on typed+citation", async () => {
    const user = userEvent.setup();
    const ap = approval("ap-1");
    confirmDecline(ap);
    useWorkspace.setState({ approvals: { data: [ap], error: null, loading: false } });
    useComposerChips.setState({ chips: { [baseThread.id]: [citationChip] } });
    useUi.setState({ drafts: { [baseThread.id]: "   " } });

    render(<Composer thread={{ ...baseThread, active_run: null }} engine={engineWithFeedback(false)} showContext />);

    expect(screen.getByRole("button", { name: "Decline and reply" })).toBeDisabled();
    expect(screen.getByRole("status")).toHaveTextContent("Type a reply to decline the pending request and redirect the run. Citations stay in your draft until you send.");
    expect(screen.getByRole("textbox")).toHaveAccessibleDescription("Type a reply to decline and redirect, Shift+Enter for a new line");
    await user.type(screen.getByRole("textbox"), "{Enter}");
    expect(transport.requestsFor("POST", "/api/approvals/ap-1/decide")).toHaveLength(0);

    await user.type(screen.getByRole("textbox"), "Check this instead");
    expect(screen.getByRole("button", { name: "Decline and reply" })).toBeEnabled();
    expect(screen.getByRole("status")).toHaveTextContent("Sending declines the pending request and redirects the run with your reply and attached context.");
    expect(screen.getByRole("textbox")).toHaveAccessibleDescription("Enter to decline and redirect, Shift+Enter for a new line");

    await user.click(screen.getByRole("button", { name: "Decline and reply" }));

    await waitFor(() => expect(transport.requestsFor("POST", `/api/threads/${baseThread.id}/runs`)).toHaveLength(1));
    expect(transport.lastRequest("POST", "/api/approvals/ap-1/decide")?.body).toEqual({ allow: false, remember: false });
    expect(transport.lastRequest("POST", `/api/threads/${baseThread.id}/runs`)?.body).toEqual({ prompt: "> U2 · history\n\nCheck this instead" });
    expect(useUi.getState().drafts[baseThread.id]).toBeUndefined();
    expect(useComposerChips.getState().chips[baseThread.id]).toEqual([]);
  });

  it("preserves draft and citation chip on cancellation (beforeSend) and API failures", async () => {
    const user = userEvent.setup();
    const ap = approval("ap-1");
    useWorkspace.setState({ approvals: { data: [ap], error: null, loading: false } });
    useComposerChips.setState({ chips: { [baseThread.id]: [citationChip] } });
    useUi.setState({ drafts: { [baseThread.id]: "Keep on cancel" } });

    const cancelled = render(<Composer thread={baseThread} engine={engineWithFeedback(true)} beforeSend={() => Promise.reject(new ApiFailure("cancelled", "Cancelled by user", 0))} showContext />);
    await user.click(screen.getByRole("button", { name: "Decline and reply" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Cancelled by user");
    expect(transport.requestsFor("POST", "/api/approvals/ap-1/decide")).toHaveLength(0);
    expect(useUi.getState().drafts[baseThread.id]).toBe("Keep on cancel");
    expect(useComposerChips.getState().chips[baseThread.id]).toEqual([citationChip]);
    cancelled.unmount();

    transport.failOnce("POST", "/api/approvals/ap-1/decide", 422, "invalid", "Feedback rejected");
    const failed = render(<Composer thread={baseThread} engine={engineWithFeedback(true)} showContext />);
    await user.click(screen.getByRole("button", { name: "Decline and reply" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Feedback rejected");
    expect(useUi.getState().drafts[baseThread.id]).toBe("Keep on cancel");
    expect(useComposerChips.getState().chips[baseThread.id]).toEqual([citationChip]);
    failed.unmount();

    transport.failOnce("POST", "/api/approvals/ap-1/decide", 500, "internal", "Server error");
    render(<Composer thread={baseThread} engine={engineWithFeedback(true)} showContext />);
    await user.click(screen.getByRole("button", { name: "Decline and reply" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Check the decision status before sending. Your draft is kept.");
    expect(useUi.getState().drafts[baseThread.id]).toBe("Keep on cancel");
    expect(useComposerChips.getState().chips[baseThread.id]).toEqual([citationChip]);
  });

  it("preserves draft and citation chip when redirect run fails after non-feedback decline", async () => {
    const user = userEvent.setup();
    const ap = approval("ap-1");
    confirmDecline(ap);
    transport.failOnce("POST", `/api/threads/${baseThread.id}/runs`, 500, "down", "Run failed");
    useWorkspace.setState({ approvals: { data: [ap], error: null, loading: false } });
    useComposerChips.setState({ chips: { [baseThread.id]: [citationChip] } });
    useUi.setState({ drafts: { [baseThread.id]: "Redirect reason" } });

    render(<Composer thread={{ ...baseThread, active_run: null }} engine={engineWithFeedback(false)} showContext />);
    await user.click(screen.getByRole("button", { name: "Decline and reply" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("Run failed");
    expect(useUi.getState().drafts[baseThread.id]).toBe("Redirect reason");
    expect(useComposerChips.getState().chips[baseThread.id]).toEqual([citationChip]);
  });

  it.each([true, false])("keeps citation and draft without declining when multiple approvals are pending (decline_feedback=%s)", async (declineFeedback) => {
    const user = userEvent.setup();
    useWorkspace.setState({
      approvals: { data: [approval("ap-1"), approval("ap-2")], error: null, loading: false },
    });
    useComposerChips.setState({ chips: { [baseThread.id]: [citationChip] } });

    render(<Composer thread={baseThread} engine={engineWithFeedback(declineFeedback)} showContext />);

    expect(screen.getByRole("status")).toHaveTextContent("2 pending requests — review each request before sending.");
    expect(screen.queryByRole("button", { name: "Decline and reply" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Review pending requests" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Review the pending requests individually before sending. Your message is kept.",
    );
    expect(transport.requestsFor("POST", /\/api\/approvals\/.*\/decide/)).toHaveLength(0);
    expect(useComposerChips.getState().chips[baseThread.id]).toEqual([citationChip]);
  });

  it.each([true, false])("aligns notice, help, and payload for file attachments (decline_feedback=%s)", async (declineFeedback) => {
    const user = userEvent.setup();
    const ap = approval("ap-1");
    confirmDecline(ap);
    useWorkspace.setState({ approvals: { data: [ap], error: null, loading: false } });
    if (!declineFeedback) useUi.setState({ followUpBehavior: "steer" });

    render(<Composer thread={baseThread} engine={engineWithFeedback(declineFeedback)} showContext />);
    await user.upload(screen.getByLabelText("Attach files", { selector: "input" }), new File(["hi"], "notes.txt", { type: "text/plain" }));
    await screen.findByText("notes.txt");

    expect(screen.getByRole("button", { name: "Decline and reply" })).toBeDisabled();
    expect(screen.getByRole("status")).toHaveTextContent(declineFeedback
      ? "Type a reason to decline with feedback. Attached files aren't sent as approval feedback and stay in your draft."
      : "Type a reply to decline the pending request and redirect the run. Attached files stay in your draft until you send.");
    expect(screen.getByRole("textbox")).toHaveAccessibleDescription(declineFeedback
      ? "Type a reason to decline and reply with feedback, Shift+Enter for a new line"
      : "Type a reply to decline and redirect, Shift+Enter for a new line");

    await user.type(screen.getByRole("textbox"), "Check notes");
    expect(screen.getByRole("button", { name: "Decline and reply" })).toBeEnabled();
    expect(screen.getByRole("status")).toHaveTextContent(declineFeedback
      ? "Sending declines the pending request with only your typed reply as feedback. Attached files aren't sent as feedback and stay in your draft."
      : "Sending declines the pending request and steers the run with only your typed reply. Attached files stay in your draft when steering.");
    await user.click(screen.getByRole("button", { name: "Decline and reply" }));

    await waitFor(() => expect(transport.requestsFor("POST", "/api/approvals/ap-1/decide")).toHaveLength(1));
    expect(transport.lastRequest("POST", "/api/approvals/ap-1/decide")?.body).toEqual(
      declineFeedback ? { allow: false, remember: false, feedback: "Check notes" } : { allow: false, remember: false },
    );
    if (!declineFeedback) await waitFor(() => expect(transport.requestsFor("POST", `/api/threads/${baseThread.id}/steer`)).toHaveLength(1));
    expect(screen.getByText("notes.txt")).toBeInTheDocument();
  });

  it("refuses snapshots while an approval is pending and aligns notice and help", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({ approvals: { data: [approval("ap-1")], error: null, loading: false } });
    useSnapshot.setState({ status: "ready", state: { enabled: true, supported: true, platform: "macos", shortcut_registered: true, permissions: { screen_recording: true, accessibility: true }, needs_setup: null } as never });
    render(<Composer thread={baseThread} engine={engineWithFeedback(true)} showContext />);

    expect(useSnapshot.getState().target).not.toBeNull();
    await act(async () => useSnapshot.getState().target!.receiveBatch!([{
      captureId: "s1", file: new File(["png"], "s.png", { type: "image/png" }), name: "s.png", preview: "blob:s", source: sourceOf(),
    }], ""));
    expect(screen.getByRole("status")).toHaveTextContent("Review the pending request before sending your snapshot.");
    expect(screen.getByRole("textbox")).toHaveAccessibleDescription("Review the pending request or remove the snapshot before sending. Shift+Enter for a new line");

    await user.type(screen.getByRole("textbox"), "Check shot");
    await user.click(screen.getByRole("button", { name: "Decline and reply" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Review the pending request before sending your snapshot. Your draft is kept.");
    expect(transport.requestsFor("POST", "/api/approvals/ap-1/decide")).toHaveLength(0);
    useSnapshot.setState(useSnapshot.getInitialState(), true);
  });

  it("queues citation on busy non-feedback engine, ignores other-thread approvals, and names transcripts", async () => {
    const user = userEvent.setup();
    const ap = approval("ap-1");
    confirmDecline(ap);
    useWorkspace.setState({ approvals: { data: [ap], error: null, loading: false } });
    useComposerChips.setState({ chips: { [baseThread.id]: [citationChip] } });

    const busy = render(<Composer thread={baseThread} engine={engineWithFeedback(false)} showContext />);
    await user.type(screen.getByRole("textbox"), "Queue redirect");
    await user.click(screen.getByRole("button", { name: "Decline and reply" }));
    await waitFor(() => expect(transport.requestsFor("POST", `/api/threads/${baseThread.id}/queue`)).toHaveLength(1));
    expect(transport.lastRequest("POST", `/api/threads/${baseThread.id}/queue`)?.body).toEqual({
      prompt: "> U2 · history\n\nQueue redirect", attachment_ids: [],
    });
    busy.unmount();

    useWorkspace.setState({ approvals: { data: [{ ...ap, thread_id: "other-thread" }], error: null, loading: false } });
    render(<Composer thread={{ ...baseThread, active_run: null }} engine={engineWithFeedback(true)} showContext />);
    expect(document.querySelector("[data-composer-pending-notice]")).toBeNull();
    expect(screen.getByRole("textbox")).toHaveAccessibleDescription("Enter to send, Shift+Enter for a new line");
    expect(pendingDeclineNotice(1, true, { hasTypedDraft: true, chips: [citationChip], hasFiles: true, hasTranscripts: true }))
      .toContain("Citations, attached files and attached transcripts aren't sent as feedback");
    expect(composerHelpText(1, false, { hasTypedDraft: false, hasTranscripts: true }))
      .toBe("Type a reply to decline and redirect, Shift+Enter for a new line");
  });

  it.each([
    { label: "Enter + empty draft", key: "{Enter}", draft: "" },
    { label: "Enter + nonempty draft", key: "{Enter}", draft: "Keep this draft" },
    { label: "Space + empty draft", key: " ", draft: "" },
    { label: "Space + nonempty draft", key: " ", draft: "Keep this draft" },
  ])("focuses the composer field and preserves draft without deciding approval when removing the last citation via $label", async ({ key, draft }) => {
    const user = userEvent.setup();
    useWorkspace.setState({ approvals: { data: [approval("ap-1")], error: null, loading: false } });
    useComposerChips.setState({ chips: { [baseThread.id]: [citationChip] } });
    useUi.setState({ drafts: { [baseThread.id]: draft } });

    render(<Composer thread={baseThread} engine={engineWithFeedback(true)} showContext />);

    const removeBtn = screen.getByRole("button", { name: "Remove citation chip: U2 · history" });
    removeBtn.focus();
    await user.keyboard(key);

    const input = screen.getByRole("textbox");
    expect(useComposerChips.getState().chips[baseThread.id]).toEqual([]);
    expect(input).toHaveFocus();
    expect(input).toHaveValue(draft);
    await user.keyboard("!");
    expect(input).toHaveValue(`${draft}!`);
    expect(transport.requestsFor("POST", "/api/approvals/ap-1/decide")).toHaveLength(0);
    expect(transport.requestsFor("POST", `/api/threads/${baseThread.id}/runs`)).toHaveLength(0);
    expect(transport.requestsFor("POST", `/api/threads/${baseThread.id}/queue`)).toHaveLength(0);
  });

  it("keeps focus on the surviving chip or unrelated control during pointer and background citation removals", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({ approvals: { data: [approval("ap-1")], error: null, loading: false } });
    useComposerChips.setState({ chips: { [baseThread.id]: [citationChip, terminalChip] } });
    useUi.setState({ drafts: { [baseThread.id]: "Draft text" } });

    render(<Composer thread={baseThread} engine={engineWithFeedback(true)} showContext />);

    await user.click(screen.getByRole("button", { name: "Remove citation chip: U2 · history" }));
    const terminalRemove = screen.getByRole("button", { name: "Remove terminal chip: Terminal selection lines 1–2" });
    expect(terminalRemove).toHaveFocus();
    expect(document.activeElement).not.toBe(document.body);
    expect(useComposerChips.getState().chips[baseThread.id]).toEqual([terminalChip]);
    expect(transport.requestsFor("POST", "/api/approvals/ap-1/decide")).toHaveLength(0);

    const declineBtn = screen.getByRole("button", { name: "Decline and reply" });
    declineBtn.focus();
    act(() => useComposerChips.getState().remove(baseThread.id, terminalChip.id));
    expect(declineBtn).toHaveFocus();
  });

  it("focuses the composer field on pointer-click removal of the only citation chip without deciding approval", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({ approvals: { data: [approval("ap-1")], error: null, loading: false } });
    useComposerChips.setState({ chips: { [baseThread.id]: [citationChip] } });
    useUi.setState({ drafts: { [baseThread.id]: "Keep on click" } });

    render(<Composer thread={baseThread} engine={engineWithFeedback(true)} showContext />);

    await user.click(screen.getByRole("button", { name: "Remove citation chip: U2 · history" }));
    const input = screen.getByRole("textbox");
    expect(useComposerChips.getState().chips[baseThread.id]).toEqual([]);
    expect(input).toHaveFocus();
    expect(input).toHaveValue("Keep on click");
    expect(transport.requestsFor("POST", "/api/approvals/ap-1/decide")).toHaveLength(0);
  });
});
