import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import type { EngineStatus, Thread } from "../../../api/types";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { clearDirectStoreForTest, getDirectQuote } from "../crew/direct/directStore";
import { directQuoteKey } from "../crew/direct/directQuote";
import { availableBotTargets, quoteToBotAction } from "../crew/direct/quoteContext";
import { directDraftKey } from "../crew/direct/directModel";
import { getDirectDraft, setDirectDraft } from "../crew/direct/directStore";
import { MessageActions, ThreadScope } from "./MessageActions";
const thread: Thread = { id: "t", project_id: "p", title: "Thread", engine: "codex", model: null,
  cwd: "/fixture", worktree: null, skill_profile: null, scratch: false, active_run: null,
  last_run_state: null, created_at: "", updated_at: "" };
beforeEach(() => useWorkspace.getState().putThread(thread));
afterEach(() => vi.restoreAllMocks());
it("edits a user message in the same thread without offering another fork action", async () => {
  const user = userEvent.setup();
  const rewind = vi.spyOn(api, "rewindThread").mockResolvedValue({ native: false, mode: "handoff" });
  vi.spyOn(api, "thread").mockResolvedValue(thread);
  const fork = vi.spyOn(api, "forkBefore");
  render(<ThreadScope value="t"><MessageActions text="Original prompt" runId="r" role="user" /></ThreadScope>);
  expect(screen.queryByRole("button", { name: "Edit in a new thread" })).toBeNull();
  expect(screen.getByRole("button", { name: "Copy message" })).toBeEnabled();
  await user.click(screen.getByRole("button", { name: "Edit from here" }));
  await user.click(screen.getByRole("button", { name: "Rewind" }));
  await waitFor(() => expect(rewind).toHaveBeenCalledExactlyOnceWith("t", "r", false));
  expect(useUi.getState().drafts.t).toBe("Original prompt");
  expect(fork).not.toHaveBeenCalled();
});
it("says what a rewind hides and who goes back", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({
    engines: { data: [{ id: "codex", name: "Codex" } as unknown as EngineStatus], error: null, loading: false },
  });
  render(<ThreadScope value="t"><MessageActions text="Original prompt" runId="r" role="user" /></ThreadScope>);
  await user.click(screen.getByRole("button", { name: "Edit from here" }));
  const dialog = screen.getByRole("dialog");
  expect(within(dialog).getByRole("heading", { name: "Edit from here?" })).toBeInTheDocument();
  expect(within(dialog).getByText("The conversation continues from before this message. Messages from here on are hidden; the log keeps them.")).toBeInTheDocument();
  expect(within(dialog).getByText("Codex goes back in its own session when it can. When it can't, it carries on in a new session and is given the earlier conversation as text.")).toBeInTheDocument();
  expect(within(dialog).getByRole("checkbox", { name: "Also restore files to this point" })).not.toBeChecked();
});
it("x-chat-message-menu: a user message offers Edit from here and Copy message, an assistant message Copy, Cite, Fork and Restore", () => {
  const names = () => screen.getAllByRole("button").map((button) => button.getAttribute("aria-label"));
  const user = render(<ThreadScope value="t"><MessageActions text="Original prompt" runId="r" role="user" /></ThreadScope>);
  expect(names()).toEqual(["Edit from here", "Copy message"]);
  user.unmount();
  render(<ThreadScope value="t"><MessageActions text="Answer" runId="r" role="assistant" /></ThreadScope>);
  expect(names()).toEqual(["Copy message", "Cite in your message", "Fork from this response", "Restore files to before this response"]);
});
it("x-chat-message-menu: keeps assistant forks and whole-checkpoint restore", async () => {
  const user = userEvent.setup();
  const fork = vi.spyOn(api, "forkThread").mockResolvedValue({ ...thread, id: "child" });
  const restore = vi.spyOn(api, "restoreWorkspace").mockResolvedValue(undefined);
  render(<ThreadScope value="t"><MessageActions text="Answer" runId="r" role="assistant" /></ThreadScope>);
  await user.click(screen.getByRole("button", { name: "Fork from this response" }));
  await waitFor(() => expect(useWorkspace.getState().threads.child).toBeDefined());
  expect(fork).toHaveBeenCalledExactlyOnceWith("t", "r");
  await user.click(screen.getByRole("button", { name: "Restore files to before this response" }));
  await user.click(screen.getByRole("button", { name: "Restore files" }));
  await waitFor(() => expect(restore).toHaveBeenCalledExactlyOnceWith("t", "r", "start"));
});
it("SA-THR-13: disables Fork from this response while in flight and ignores double clicks", async () => {
  let resolveFork!: (child: Thread) => void;
  const fork = vi.spyOn(api, "forkThread").mockReturnValue(new Promise<Thread>((resolve) => { resolveFork = resolve; }));
  render(<ThreadScope value="t"><MessageActions text="Answer" runId="r" role="assistant" /></ThreadScope>);
  const btn = screen.getByRole("button", { name: "Fork from this response" });
  fireEvent.click(btn);
  fireEvent.click(btn);
  expect(fork).toHaveBeenCalledTimes(1);
  expect(btn).toBeDisabled();
  expect(btn).toHaveAttribute("aria-busy", "true");
  await act(async () => { resolveFork({ ...thread, id: "child-2" }); });
  await waitFor(() => expect(btn).toBeEnabled());
});
it("holds the dialog while a rewind is in flight", async () => {
  useUi.setState({ drafts: {} });
  let finish!: (value: Awaited<ReturnType<typeof api.rewindThread>>) => void;
  const pending = new Promise<Awaited<ReturnType<typeof api.rewindThread>>>((resolve) => { finish = resolve; });
  const rewind = vi.spyOn(api, "rewindThread").mockReturnValue(pending);
  vi.spyOn(api, "thread").mockResolvedValue(thread);
  const refresh = vi.spyOn(useWorkspace.getState(), "refreshThread");
  const user = userEvent.setup();
  render(<ThreadScope value="t"><MessageActions text="Original prompt" runId="r" role="user" /></ThreadScope>);
  await user.click(screen.getByRole("button", { name: "Edit from here" }));
  const dialog = screen.getByRole("dialog");
  await user.click(within(dialog).getByRole("button", { name: "Rewind" }));
  expect(rewind).toHaveBeenCalledExactlyOnceWith("t", "r", false);
  const rewinding = within(dialog).getByRole("button", { name: "Rewind" });
  expect(rewinding).toBeDisabled();
  expect(rewinding).toHaveAttribute("aria-busy", "true");
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeDisabled();
  await user.keyboard("{Escape}");
  // jsdom does not turn the key press into the dialog's cancel event, so send it too.
  fireEvent(dialog, new Event("cancel", { cancelable: true }));
  expect(screen.getByRole("dialog")).toBe(dialog);
  expect(useUi.getState().drafts.t).toBeUndefined();
  expect(refresh).not.toHaveBeenCalled();
  await act(async () => { finish({ native: false, mode: "handoff" }); });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(useUi.getState().drafts.t).toBe("Original prompt");
  expect(refresh).toHaveBeenCalledExactlyOnceWith("t");
});
it("keeps the dialog open with the service's sentence when a rewind fails", async () => {
  useUi.setState({ drafts: {} });
  const sentence = "1 other thread(s) work in this folder, so restoring could lose their work.";
  const rewind = vi.spyOn(api, "rewindThread").mockRejectedValue(new ApiFailure("shared_directory", sentence, 409));
  const user = userEvent.setup();
  render(<ThreadScope value="t"><MessageActions text="Original prompt" runId="r" role="user" /></ThreadScope>);
  await user.click(screen.getByRole("button", { name: "Edit from here" }));
  await user.click(screen.getByRole("checkbox", { name: "Also restore files to this point" }));
  await user.click(screen.getByRole("button", { name: "Rewind" }));
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toBe(sentence);
  const dialog = screen.getByRole("dialog");
  expect(within(dialog).getByRole("button", { name: "Rewind" })).toBeEnabled();
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeEnabled();
  expect(useUi.getState().drafts.t).toBeUndefined();
  expect(rewind).toHaveBeenCalledExactlyOnceWith("t", "r", true);
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("dialog")).toBeNull();
});
it("shows the service's sentence when the thread already has an active run", async () => {
  useUi.setState({ drafts: {} });
  const sentence = "this thread already has an active run";
  const rewind = vi.spyOn(api, "rewindThread").mockRejectedValue(new ApiFailure("thread_busy", sentence, 409));
  const user = userEvent.setup();
  render(<ThreadScope value="t"><MessageActions text="Original prompt" runId="r" role="user" /></ThreadScope>);
  await user.click(screen.getByRole("button", { name: "Edit from here" }));
  await user.click(screen.getByRole("button", { name: "Rewind" }));
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toBe(sentence);
  const dialog = screen.getByRole("dialog");
  expect(within(dialog).getByRole("button", { name: "Rewind" })).toBeEnabled();
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeEnabled();
  expect(useUi.getState().drafts.t).toBeUndefined();
  expect(rewind).toHaveBeenCalledExactlyOnceWith("t", "r", false);
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("dialog")).toBeNull();
});
it("turns Edit from here off while a turn runs, and keeps Copy", async () => {
  useWorkspace.getState().putThread({
    ...thread,
    active_run: { id: "run-live", thread_id: "t", state: "running", error: null, started_at: "", ended_at: null },
  });
  const user = userEvent.setup();
  render(<ThreadScope value="t"><MessageActions text="Original prompt" runId="r" role="user" /></ThreadScope>);
  const edit = screen.getByRole("button", { name: "Edit from here" });
  expect(edit).toBeDisabled();
  expect(edit).toHaveAccessibleName("Edit from here");
  // The icon's title is only its label; a run reason would replace or join it.
  expect(edit).toHaveAttribute("title", "Edit from here");
  expect(edit).not.toHaveAttribute("aria-description");
  expect(edit).not.toHaveAttribute("aria-describedby");
  expect(screen.getByRole("button", { name: "Copy message" })).toBeEnabled();
  await user.click(edit);
  expect(screen.queryByRole("dialog")).toBeNull();
});

it.each(["inside", "outside", "across"])("cites only a selection fully inside this reply (%s)", async (scope) => {
  useComposerChips.setState({ chips: {} });
  render(<ThreadScope value="t">
    <div className="msg-assistant">Other reply</div>
    <div className="msg-assistant">
      <p>Chosen reply</p>
      <MessageActions text="Chosen reply" runId="r" role="assistant" />
    </div>
  </ThreadScope>);
  const other = screen.getByText("Other reply").firstChild!;
  const chosen = screen.getByText("Chosen reply").firstChild!;
  const selection = window.getSelection()!;
  selection.setBaseAndExtent(scope === "inside" ? chosen : other, 0, scope === "outside" ? other : chosen, 6);
  await userEvent.click(screen.getByRole("button", { name: "Cite in your message" }));
  expect(useComposerChips.getState().chips.t).toMatchObject([
    { kind: "citation", text: scope === "inside" ? "Chosen" : "Chosen reply" },
  ]);
  expect(useUi.getState().toasts.at(-1)?.text).toBe("Cited in your message");
  selection.removeAllRanges();
});

it("announces a truncated citation when activated by keyboard", async () => {
  useComposerChips.setState({ chips: {} });
  const prefix = "a".repeat(4000);
  render(<ThreadScope value="t"><MessageActions text={prefix + "more"} runId="r" role="assistant" /></ThreadScope>);
  screen.getByRole("button", { name: "Cite in your message" }).focus();
  await userEvent.keyboard("{Enter}");
  expect(useComposerChips.getState().chips.t).toMatchObject([{ kind: "citation", text: prefix }]);
  expect(useUi.getState().toasts.at(-1)?.text).toBe("Cited the first 4,000 characters");
});
it("quotes a Chief reply into the chosen bot's direct draft and keeps Cite in your message for the Chief draft", async () => {
  clearDirectStoreForTest();
  useComposerChips.setState({ chips: { t: [{ id: "c1", kind: "citation", threadId: "t", text: "Chief citation stays" }] } });
  useUi.setState({ panelOpen: false, panelTab: null, drafts: { t: "Chief draft stays" } });
  const user = userEvent.setup();
  render(
    <ThreadScope value="t">
      <MessageActions text="The keyboard check now returns Escape to the trigger." runId="r" role="assistant" at="2026-12-16T10:41:00Z"
        quoteToBot={quoteToBotAction("p", "t", { botId: "U2", botName: "U2", available: true })} />
    </ThreadScope>,
  );
  expect(screen.getByRole("button", { name: "Cite in your message" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Quote to U2" }));
  const key = directQuoteKey({ projectId: "p", parentThreadId: "t", recipient: "direct", botId: "U2" });
  expect(getDirectQuote(key)).toEqual({
    authorId: "chief_of_staff", authorName: "Chief of Staff", authorRole: null,
    at: "2026-12-16T10:41:00Z", text: "The keyboard check now returns Escape to the trigger.",
  });
  expect(useUi.getState().panelTab).toBe("bot:U2");
  expect(useUi.getState().panelOpen).toBe(true);
  expect(useUi.getState().drafts.t).toBe("Chief draft stays");
  expect(useComposerChips.getState().chips.t).toEqual([
    { id: "c1", kind: "citation", threadId: "t", text: "Chief citation stays" },
  ]);
  clearDirectStoreForTest();
});

it("shows the honest refusal and changes no draft when the chosen bot is unavailable on a Chief reply", async () => {
  clearDirectStoreForTest();
  useUi.setState({ panelOpen: true, panelTab: "bot:U2", drafts: { t: "Chief draft stays" } });
  const user = userEvent.setup();
  render(
    <ThreadScope value="t">
      <MessageActions text="Chief reply text." runId="r" role="assistant" at="2026-12-16T10:41:00Z"
        quoteToBot={quoteToBotAction("p", "t", { botId: "U4", botName: "U4", available: false })} />
    </ThreadScope>,
  );
  await user.click(screen.getByRole("button", { name: "Quote to U4" }));
  expect(getDirectQuote(directQuoteKey({ projectId: "p", parentThreadId: "t", recipient: "direct", botId: "U4" }))).toBeNull();
  expect(useUi.getState().panelTab).toBe("bot:U2");
  expect(useUi.getState().drafts.t).toBe("Chief draft stays");
  expect(useUi.getState().toasts.at(-1)?.text).toBe(
    "Couldn’t quote to U4: this bot isn’t available in this conversation. Your draft was not changed.",
  );
  clearDirectStoreForTest();
});

it("UX-499: reaches Quote to U2 and multi-bot recipient picker when phone panel is closed, keeping drafts intact on cancel", async () => {
  clearDirectStoreForTest();
  const u2DraftKey = directDraftKey({ projectId: "p", parentThreadId: "t", recipient: "direct", botId: "U2" });
  setDirectDraft(u2DraftKey, "Keep my U2 draft");
  useUi.setState({ panelOpen: false, panelTab: null, drafts: { t: "Chief draft stays" } });
  const user = userEvent.setup();
  const targets = availableBotTargets([
    { bot_id: "U2", bot_name: "U2", role: "builder", state: "idle", thread_id: "t", worker_thread_id: "w2" } as never,
    { bot_id: "U3", bot_name: "U3", role: "reviewer", state: "idle", thread_id: "t", worker_thread_id: "w3" } as never,
    { bot_id: "U4", bot_name: "U4", role: "builder", state: "retired", thread_id: "t", worker_thread_id: "w4" } as never,
  ]);
  expect(targets.map((entry) => entry.botId)).toEqual(["U2", "U3"]);

  const { unmount } = render(
    <ThreadScope value="t">
      <MessageActions
        text="Chief phone reply."
        runId="r"
        role="assistant"
        at="2026-12-16T10:41:00Z"
        quoteToBot={quoteToBotAction("p", "t", null, targets)}
      />
    </ThreadScope>,
  );
  await user.click(screen.getByRole("button", { name: "Quote to bot" }));
  expect(await screen.findByRole("menuitem", { name: "Quote to U2" })).toBeVisible();
  expect(screen.getByRole("menuitem", { name: "Quote to U3" })).toBeVisible();
  expect(screen.queryByRole("menuitem", { name: "Quote to U4" })).toBeNull();

  await user.keyboard("{Escape}");
  expect(getDirectDraft(u2DraftKey)).toBe("Keep my U2 draft");
  expect(getDirectQuote(directQuoteKey({ projectId: "p", parentThreadId: "t", recipient: "direct", botId: "U2" }))).toBeNull();
  expect(useUi.getState().panelOpen).toBe(false);

  await user.click(screen.getByRole("button", { name: "Quote to bot" }));
  await user.click(await screen.findByRole("menuitem", { name: "Quote to U2" }));
  expect(getDirectDraft(u2DraftKey)).toBe("Keep my U2 draft");
  expect(getDirectQuote(directQuoteKey({ projectId: "p", parentThreadId: "t", recipient: "direct", botId: "U2" }))).toMatchObject({
    authorName: "Chief of Staff",
    text: "Chief phone reply.",
  });
  expect(useUi.getState().panelOpen).toBe(true);
  expect(useUi.getState().panelTab).toBe("bot:U2");
  expect(useUi.getState().drafts.t).toBe("Chief draft stays");
  unmount();

  clearDirectStoreForTest();
  useUi.setState({ panelOpen: false, panelTab: null });
  render(
    <ThreadScope value="t">
      <MessageActions
        text="Single bot phone reply."
        runId="r"
        role="assistant"
        at="2026-12-16T10:41:00Z"
        quoteToBot={quoteToBotAction("p", "t", null, [targets[0]!])}
      />
    </ThreadScope>,
  );
  await user.click(screen.getByRole("button", { name: "Quote to U2" }));
  expect(getDirectQuote(directQuoteKey({ projectId: "p", parentThreadId: "t", recipient: "direct", botId: "U2" }))?.text).toBe("Single bot phone reply.");
  clearDirectStoreForTest();
});