import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ComposerStartVoiceButton } from "../ui/composer/ComposerDictationControls";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { api } from "../../../api/client";
import type { Thread, VoiceConfig } from "../../../api/types";
import { beginModelWrite, requireChiefChat } from "../state/chiefChat";
import { useDictationStore } from "../state/dictationStore";
import { useLiveVoiceCallStore as live } from "../state/liveVoiceCallStore";
import { useVoiceStore } from "../state/voiceStore";
import { ChiefChatChooser } from "../ui/ChiefChatChooser";
import { ChiefHandoff } from "../ui/ChiefHandoff";
import { LiveVoiceCallOverlay } from "../ui/LiveVoiceCallOverlay";
import { VoiceRuntime } from "../ui/VoiceRuntime";

const callId = "voice-12345678123441238123123456789012";
const config: VoiceConfig = {
  enabled: true, engine: "os_native", hotkey: "Option+Shift+Space", floating_pill: false,
  tts_replies: true, include_active_window_default: false, mode: "dictation",
  live_provider: "local_hybrid", routing_mode: "chief_chat", fast_talker_model: "ignored",
};
const thread: Thread = {
  id: "t", project_id: "p", title: "Login", engine: "orbyn-harness", model: "atlas:mini", cwd: "/repo",
  worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: null,
  created_at: "2026-12-23T00:00:00Z", updated_at: "2026-12-23T00:00:00Z",
};

beforeEach(() => {
  vi.spyOn(crypto, "randomUUID").mockReturnValue("12345678-1234-4123-8123-123456789012");
  requireChiefChat(true);
  vi.spyOn(api, "voiceConfig").mockResolvedValue(config);
  vi.spyOn(api, "projectThreadModes").mockResolvedValue({ t: "team" });
  vi.spyOn(api, "thread").mockResolvedValue(thread);
  vi.spyOn(api, "voiceChiefModel").mockResolvedValue({
    thread_id: "t", profile_id: "atlas", model_id: "mini", tools_available: true,
  });
  vi.spyOn(api, "voiceLiveStart").mockResolvedValue({
    active: true, session_id: callId, provider: "local_hybrid", thread_id: "t", locale: "en",
    tools: [], screen_frames_enabled: false, key_configured: true, muted: false, last_announcement: null, error: null,
  });
  vi.spyOn(api, "subscribeVoiceLiveStream").mockImplementation(() => () => undefined);
  vi.spyOn(api, "voiceLiveStopSession").mockResolvedValue({ stopped: true, session_id: callId });
  vi.spyOn(api, "voiceLiveStop").mockResolvedValue({ stopped: true, session_id: callId });
});

afterEach(() => {
  cleanup();
  window.location.hash = "";
  requireChiefChat(false);
  useDictationStore.getState().reset();
  live.getState().reset();
  useVoiceStore.getState().reset();
  vi.restoreAllMocks();
});

it("rejects stale routing and pending or failed picker writes before capture", async () => {
  vi.mocked(api.voiceConfig).mockResolvedValueOnce({ ...config, routing_mode: "direct_thread" });
  const start = () => live.getState().startCall({ threadId: "t" });
  expect(await start()).toBe(false);
  const finish = beginModelWrite("t");
  expect(await start()).toBe(false);
  finish(false);
  expect(await start()).toBe(false);
  expect(api.voiceLiveStart).not.toHaveBeenCalled();
  beginModelWrite("t")(true);
  expect(await start()).toBe(true);
  expect(api.voiceLiveStart).toHaveBeenCalledWith(expect.objectContaining({
    provider: "local_hybrid", expected_routing_mode: "chief_chat", thread_id: "t",
  }));
});

it("clears the call on navigation and waits for explicit resume", async () => {
  vi.spyOn(useVoiceStore.getState(), "bootstrap").mockResolvedValue();
  vi.spyOn(useVoiceStore.getState(), "subscribeStream").mockReturnValue(() => undefined);
  vi.spyOn(api, "voiceLiveStatus").mockRejectedValue(new Error("offline"));
  const frame = (id: string) => <><VoiceRuntime threadId={id} /><LiveVoiceCallOverlay threadId={id} /></>;
  const view = render(frame("t"));
  await act(async () => { await live.getState().startCall({ threadId: "t" }); });
  expect(screen.getByText("Using atlas:mini from this chat")).toBeVisible();
  expect(screen.getByRole("button", { name: "Change model in chat" })).toBeVisible();
  view.rerender(frame("other"));
  expect(await screen.findByRole("button", { name: "Resume in this chat" })).toBeVisible();
  expect(api.voiceLiveStopSession).toHaveBeenCalledWith(callId);
  expect(api.voiceLiveStart).toHaveBeenCalledTimes(1);
  expect(live.getState()).toMatchObject({ active: false, chiefModel: null, sessionId: null, userCaption: "" });
});

it("keeps a Solo draft and requires explicit confirmation after choosing a Team chat", async () => {
  useUi.getState().setDraft("t", "Existing draft");
  vi.mocked(api.projectThreadModes).mockResolvedValue({ t: "solo", team: "team", unknown: null });
  vi.spyOn(api, "threads").mockResolvedValue([thread, { ...thread, id: "team", title: "Review" },
    { ...thread, id: "unknown", title: "Other" }]);
  vi.spyOn(api, "projects").mockResolvedValue([{ id: "p", name: "Atlas", path: "/atlas", trusted: true,
    is_git: true, managed: false, scratch: false, created_at: "2026-01-01" }]);
  const crew = await import("../../crew");
  vi.spyOn(crew, "getProjectCrewProfile").mockResolvedValue({ state: "ready" } as Awaited<ReturnType<typeof crew.getProjectCrewProfile>>);
  render(<LiveVoiceCallOverlay threadId="t" projectId="p" />);
  await act(async () => { await live.getState().startCall({ threadId: "t" }); });
  const user = userEvent.setup();
  screen.getByRole("button", { name: "Choose chat" }).focus();
  await user.keyboard("{Enter}");
  await screen.findByRole("button", { name: "Review (Team)" });
  expect(screen.getByRole("region", { name: "Choose a Chief of Staff chat" })).toHaveFocus();
  await user.tab();
  expect(screen.getByRole("button", { name: "Review (Team)" })).toHaveFocus();
  await user.tab();
  expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(screen.getByRole("button", { name: "Choose chat" })).toHaveFocus();
  await user.keyboard("{Enter}");
  const destination = await screen.findByRole("button", { name: "Review (Team)" });
  expect(screen.queryByText("Other (Team)")).toBeNull();
  expect(screen.queryByText("Login (Team)")).toBeNull();
  fireEvent.click(destination);
  expect(live.getState().resumeChief).toBe(true);
  expect(useUi.getState().drafts.t).toBe("Existing draft");
  expect(api.voiceLiveStart).not.toHaveBeenCalled();
});

it("stops an unverified session on reload instead of adopting its thread", async () => {
  vi.mocked(api.voiceLiveStopSession).mockResolvedValueOnce({ stopped: true, session_id: "old" });
  vi.spyOn(api, "voiceLiveStatus").mockResolvedValue({
    active: true, session_id: "old", provider: "local_hybrid", thread_id: "t", locale: "en",
    tools: [], screen_frames_enabled: false, key_configured: true, muted: false, last_announcement: null, error: null,
  });
  await live.getState().refreshLiveStatus();
  expect(api.voiceLiveStopSession).toHaveBeenCalledWith("old");
  expect(api.voiceLiveStop).not.toHaveBeenCalled();
  expect(live.getState()).toMatchObject({ active: false, threadId: null, sessionId: null });
});

it("holds input through a picker write without replacing the active session", async () => {
  const mute = vi.spyOn(api, "voiceLiveMute").mockImplementation(async ({ muted }) => ({ muted, ok: true }));
  await live.getState().startCall({ threadId: "t" });
  live.setState({ status: "speaking", assistantCaption: "Still speaking" });
  const release = await live.getState().holdChiefInput("t");
  expect(await live.getState().toggleMute()).toBe(false);
  expect(live.getState()).toMatchObject({ micMuted: true, chiefModel: "atlas:mini" });
  vi.mocked(api.thread).mockResolvedValue({ ...thread, model: null });
  vi.mocked(api.voiceChiefModel).mockImplementationOnce(async () => {
    expect(live.getState().micMuted).toBe(true);
    return { thread_id: "t", profile_id: "atlas", model_id: "pro", tools_available: false };
  });
  await release(true);
  expect(mute.mock.calls).toEqual([[{ muted: true }], [{ muted: false }]]);
  expect(live.getState()).toMatchObject({ status: "speaking", assistantCaption: "Still speaking",
    sessionId: callId, micMuted: false, chiefModel: "atlas:pro" });
  expect(api.voiceLiveStop).not.toHaveBeenCalled();
});

it("discovers Chief from the service before local bootstrap and pins the route", async () => {
  requireChiefChat(false);
  expect(await live.getState().startCall({ threadId: "t" })).toBe(true);
  expect(live.getState()).toMatchObject({ chiefChat: true, chiefModel: thread.model });
  expect(api.voiceLiveStart).toHaveBeenCalledWith(expect.objectContaining({ expected_routing_mode: "chief_chat" }));
});

it("follows only the latest validated Chief receipt through approval and completion", async () => {
  await live.getState().startCall({ threadId: "t" });
  const emit = vi.mocked(api.subscribeVoiceLiveStream).mock.calls[0]![0].onEvent!;
  const queued = { type: "chief_handoff", session_id: callId, thread_id: "t", request_id: "a",
    queued_message_id: "q", prompt: "Review authentication", run_id: null, state: "queued" } as const;
  emit({ ...queued, session_id: "elsewhere" });
  emit({ ...queued, thread_id: "other" });
  expect(live.getState().handoff).toBeNull();
  emit(queued);
  render(<LiveVoiceCallOverlay threadId="t" projectId="p" />);
  expect(await screen.findByText("Chief of Staff · Queued")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "View run" })).toBeNull();
  const running = { ...queued, run_id: "r", state: "running" } as const;
  act(() => { emit(running); emit(queued); });
  expect(screen.getByText("Chief of Staff · Running")).toBeTruthy();
  expect(screen.getByRole("button", { name: "View run" })).toBeTruthy();
  act(() => { emit({ ...running, state: "awaiting_approval" }); });
  expect(screen.getByText("Chief of Staff · Waiting for approval")).toBeTruthy();
  act(() => { emit({ ...running, state: "completed" }); emit(running); });
  expect(screen.getByText("Chief turn completed. Check chat for any delegated work.")).toBeTruthy();
  act(() => { emit({ ...queued, request_id: "b", queued_message_id: "q2", prompt: "Review tests" }); emit(running); });
  expect(screen.getByText("Review tests")).toBeTruthy();
  await act(async () => { await live.getState().stopCall(); emit(running); });
  expect(live.getState().handoff).toBeNull();
});

it("uses opt-in local alerts, interrupts without cancelling, and silences on disconnect", async () => {
  const speak = vi.fn();
  const cancel = vi.fn();
  const voice = { localService: true, lang: "en-US" };
  vi.stubGlobal("speechSynthesis", { speak, cancel, getVoices: () => [{ ...voice, localService: false }, voice] });
  vi.stubGlobal("SpeechSynthesisUtterance", class { constructor(public text: string) {} });
  try {
    await live.getState().startCall({ threadId: "t" });
    const stream = vi.mocked(api.subscribeVoiceLiveStream).mock.calls[0]![0];
    const receipt = { type: "chief_handoff", session_id: callId, thread_id: "t", request_id: "a",
      queued_message_id: "q", prompt: "Private request", run_id: "r", state: "awaiting_approval" } as const;
    render(<LiveVoiceCallOverlay threadId="t" projectId="p" />);
    act(() => stream.onEvent!(receipt));
    fireEvent.click(await screen.findByRole("button", { name: "Spoken updates off" }));
    expect(speak).not.toHaveBeenCalled();
    act(() => stream.onEvent!({ ...receipt, state: "running" }));
    act(() => stream.onEvent!(receipt));
    expect(speak).toHaveBeenCalledWith(expect.objectContaining({ voice, text: "Chief of Staff needs your approval." }));
    expect(live.getState().announcing).toBe(true);
    cancel.mockClear();
    act(() => stream.onEvent!({ ...receipt }));
    expect(cancel).not.toHaveBeenCalled();
    expect(speak).toHaveBeenCalledTimes(1);
    expect(live.getState().announcing).toBe(true);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(live.getState().announcing).toBe(false);
    expect(cancel).toHaveBeenCalled();
    expect(live.getState().active).toBe(true);
    act(() => stream.onEvent!({ type: "muted", muted: true }));
    act(() => stream.onEvent!({ ...receipt, state: "completed" }));
    act(() => stream.onEvent!({ type: "muted", muted: false }));
    act(() => stream.onEvent!({ type: "user_transcript", text: "Wait", is_final: false }));
    act(() => stream.onEvent!({ ...receipt, request_id: "partial" }));
    act(() => stream.onEvent!({ type: "user_transcript", text: "Wait", is_final: true }));
    act(() => stream.onEvent!({ type: "turn_notice", kind: "waiting_for_more", message: "Listening" }));
    act(() => stream.onEvent!({ ...receipt, request_id: "waiting" }));
    act(() => stream.onEvent!({ type: "listening" }));
    expect(speak).toHaveBeenCalledTimes(1);
    act(() => stream.onEvent!({ ...receipt, request_id: "b", queued_message_id: "q2", run_id: "r2" }));
    expect(speak).toHaveBeenCalledTimes(2);
    vi.spyOn(api, "voiceLiveStatus").mockRejectedValue(new Error("offline"));
    cancel.mockClear();
    await act(async () => { stream.onClose?.(); });
    expect(cancel).toHaveBeenCalled();
    expect(live.getState().handoff).toBeNull();
  } finally { vi.unstubAllGlobals(); }
});

it.each(["error", "eof"])("reconnects a verified Chief stream after %s, ignoring stale frames", async cause => {
  vi.useFakeTimers();
  try {
    await live.getState().startCall({ threadId: "t" });
    const status = await vi.mocked(api.voiceLiveStart).mock.results[0]!.value;
    vi.spyOn(api, "voiceLiveStatus").mockResolvedValue(status);
    const streams = vi.mocked(api.subscribeVoiceLiveStream).mock.calls;
    const first = streams[0]![0];
    const receipt = { type: "chief_handoff", session_id: callId, thread_id: "t", request_id: "a",
      queued_message_id: "q", prompt: "Check tests", run_id: "run", state: "running" } as const;
    first.onEvent!(receipt);
    if (cause === "eof") first.onClose!();
    else first.onError!(new Error("lost connection"));
    first.onEvent!(receipt);
    expect(live.getState().handoff).toBeNull();
    await vi.advanceTimersByTimeAsync(350);
    expect(streams).toHaveLength(2);
    streams[1]![0].onEvent!({ ...receipt, state: "completed" });
    first.onClose!();
    first.onEvent!({ ...receipt, request_id: "stale" });
    expect(live.getState().handoff?.state).toBe("completed");
    streams[1]![0].onClose!();
    vi.mocked(api.voiceLiveStatus).mockResolvedValue({ ...status, session_id: "replacement" });
    await vi.advanceTimersByTimeAsync(700);
    expect(streams).toHaveLength(2);
    expect(live.getState()).toMatchObject({ active: false, resumeChief: true, handoff: null });
    await live.getState().refreshLiveStatus();
    expect(api.voiceLiveStop).not.toHaveBeenCalled();
  } finally { vi.useRealTimers(); }
});

it("does not hang up a replacement when a Chief start resolves after local hangup", async () => {
  const start = vi.mocked(api.voiceLiveStart);
  type Status = Awaited<ReturnType<typeof api.voiceLiveStart>>;
  const old = await start({});
  start.mockClear();
  let resolve!: (value: Status) => void;
  start.mockImplementationOnce(() => new Promise(done => { resolve = done; }));
  const pending = live.getState().startCall({ threadId: "t" });
  await vi.waitFor(() => expect(start).toHaveBeenCalled());
  vi.spyOn(api, "voiceLiveStatus").mockResolvedValue({ ...old, session_id: "replacement" });
  await live.getState().stopCall();
  resolve(old);
  expect(await pending).toBe(false);
  expect(api.voiceLiveStop).not.toHaveBeenCalled();
  expect(live.getState().active).toBe(false);
});

it("rechecks ownership on repeated EOF and stops only the still-matching session", async () => {
  vi.useFakeTimers();
  try {
    await live.getState().startCall({ threadId: "t" });
    const status = await vi.mocked(api.voiceLiveStart).mock.results[0]!.value;
    vi.spyOn(api, "voiceLiveStatus").mockResolvedValue(status);
    const streams = vi.mocked(api.subscribeVoiceLiveStream).mock.calls;
    for (let i = 0; i < 3; i++) {
      streams[i]![0].onClose!();
      await vi.advanceTimersByTimeAsync(350 * 2 ** i);
    }
    expect(api.voiceLiveStatus).toHaveBeenCalledTimes(3);
    expect(api.voiceLiveStopSession).toHaveBeenCalledWith(callId);
    expect(api.voiceLiveStop).not.toHaveBeenCalled();
    expect(live.getState()).toMatchObject({ active: false, resumeChief: true });
  } finally { vi.useRealTimers(); }
});

it("keeps a visible retry when the service cannot confirm a safe stop", async () => {
  await live.getState().startCall({ threadId: "t" });
  vi.mocked(api.voiceLiveStopSession).mockRejectedValueOnce(new Error("404"));
  await live.getState().pauseChief();
  render(<LiveVoiceCallOverlay threadId="another" />);
  expect(screen.getByRole("alert")).toHaveTextContent("microphone may still be live");
  expect(await live.getState().startCall({ threadId: "another" })).toBe(false);
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "End call" })));
  expect(live.getState().active).toBe(false);
  expect(api.voiceLiveStop).not.toHaveBeenCalled();
});

it("keeps the microphone warning after both status and scoped stop fail", async () => {
  vi.useFakeTimers();
  try {
    await live.getState().startCall({ threadId: "t" });
    vi.spyOn(api, "voiceLiveStatus").mockRejectedValue(new Error("offline"));
    vi.mocked(api.voiceLiveStopSession).mockRejectedValue(new Error("offline"));
    vi.mocked(api.subscribeVoiceLiveStream).mock.calls[0]![0].onError!(new Error("offline"));
    await vi.advanceTimersByTimeAsync(350);
    expect(live.getState()).toMatchObject({ active: true, resumeChief: false, sessionId: callId, status: "error" });
    expect(api.voiceLiveStop).not.toHaveBeenCalled();
  } finally { vi.useRealTimers(); }
});

it("shows the inherited session model and whether the call can delegate", async () => {
  vi.mocked(api.thread).mockResolvedValue({ ...thread, model: null });
  vi.mocked(api.voiceChiefModel).mockResolvedValue({
    thread_id: "t", profile_id: "saved", model_id: "pro", tools_available: false,
  });
  expect(await live.getState().startCall({ threadId: "t" })).toBe(true);
  render(<LiveVoiceCallOverlay threadId="t" projectId="p" />);
  expect(screen.getByText("Using saved:pro from this chat · Conversation only")).toBeTruthy();
});

it("never captures when the service lacks a valid model binding for this chat", async () => {
  const start = () => live.getState().startCall({ threadId: "t" });
  vi.mocked(api.voiceChiefModel).mockRejectedValueOnce(new Error("404"));
  expect(await start()).toBe(false);
  for (const invalid of [{ thread_id: "other" }, { profile_id: "" }, { model_id: " " }, { tools_available: "yes" }]) {
    await live.getState().stopCall();
    vi.mocked(api.voiceChiefModel).mockResolvedValueOnce({
      thread_id: "t", profile_id: "atlas", model_id: "mini", tools_available: true, ...invalid,
    });
    expect(await start()).toBe(false);
  }
  expect(api.voiceLiveStart).not.toHaveBeenCalled();
});

it("keeps input closed when the new selection cannot be verified", async () => {
  const mute = vi.spyOn(api, "voiceLiveMute").mockImplementation(async ({ muted }) => ({ muted, ok: true }));
  await live.getState().startCall({ threadId: "t" });
  const release = await live.getState().holdChiefInput("t");
  vi.mocked(api.voiceChiefModel).mockRejectedValueOnce(new Error("offline"));
  await release(true);
  expect(mute.mock.calls).toEqual([[{ muted: true }]]);
  expect(live.getState()).toMatchObject({ active: false, resumeChief: true, chiefModel: null });
});

it.each([true, false])("cancels a lost start reply by preallocated ID (hangup=%s)", async hangup => {
  let reject!: (error: Error) => void;
  vi.mocked(api.voiceLiveStart).mockImplementationOnce(() => new Promise((_, fail) => { reject = fail; }));
  const pending = live.getState().startCall({ threadId: "t" });
  await vi.waitFor(() => expect(api.voiceLiveStart).toHaveBeenCalledWith(expect.objectContaining({ call_id: callId })));
  if (hangup) {
    await live.getState().stopCall();
    expect(api.voiceLiveStopSession).toHaveBeenCalledWith(callId);
  }
  reject(new Error("Lost reply"));
  expect(await pending).toBe(false);
  expect(api.voiceLiveStopSession).toHaveBeenCalledTimes(1);
  expect(api.voiceLiveStopSession).toHaveBeenCalledWith(callId);
  expect(api.voiceLiveStop).not.toHaveBeenCalled();
  if (hangup) expect(live.getState().active).toBe(false);
});

it("retains the owner and microphone warning if admission and cleanup replies are both lost", async () => {
  vi.mocked(api.voiceLiveStart).mockRejectedValueOnce(new Error("Lost reply"));
  vi.mocked(api.voiceLiveStopSession).mockRejectedValueOnce(new Error("Offline"));
  expect(await live.getState().startCall({ threadId: "t" })).toBe(false);
  expect(live.getState()).toMatchObject({ active: true, sessionId: callId, threadId: null, status: "error" });
  await live.getState().stopCall();
  expect(api.voiceLiveStopSession).toHaveBeenLastCalledWith(callId);
  expect(api.voiceLiveStop).not.toHaveBeenCalled();
});

it("rejects overlapping dials without orphaning a pending or active Chief call", async () => {
  const start = vi.mocked(api.voiceLiveStart);
  const result = await start({});
  start.mockClear();
  let admit!: (status: typeof result) => void;
  start.mockImplementationOnce(() => new Promise(resolve => { admit = resolve; }));
  const first = live.getState().startCall({ threadId: "t" });
  await vi.waitFor(() => expect(start).toHaveBeenCalledOnce());
  vi.mocked(api.voiceConfig).mockRejectedValueOnce(new Error("offline"));
  expect(await live.getState().startCall({ threadId: "another" })).toBe(false);
  expect(api.voiceConfig).toHaveBeenCalledOnce();
  admit(result);
  expect(await first).toBe(true);
  expect(await live.getState().startCall({ threadId: "another" })).toBe(false);
  expect(live.getState()).toMatchObject({ active: true, threadId: "t", sessionId: callId });
  expect(start).toHaveBeenCalledOnce();
  await live.getState().stopCall();
  expect(api.voiceLiveStopSession).toHaveBeenCalledWith(callId);
});

it("preserves an unresolved stop across repeated hangups and a concurrent dial", async () => {
  await live.getState().startCall({ threadId: "t" });
  let reject!: (error: Error) => void;
  vi.mocked(api.voiceLiveStopSession).mockImplementationOnce(() => new Promise((_, fail) => { reject = fail; }));
  const stopping = live.getState().stopCall();
  await live.getState().stopCall();
  expect(await live.getState().startCall({ threadId: "other" })).toBe(false);
  reject(new Error("No confirmation"));
  await stopping;
  expect(live.getState()).toMatchObject({ active: true, sessionId: callId, threadId: null, status: "error" });
  expect(api.voiceLiveStop).not.toHaveBeenCalled();
});

it("keeps the keyboard on call actions through failure, retry and hangup", async () => {
  const user = userEvent.setup();
  vi.mocked(api.voiceChiefModel).mockRejectedValueOnce(new Error("Unavailable"));
  render(<form>
    <LiveVoiceCallOverlay threadId="t" projectId="p" />
    <ComposerStartVoiceButton threadId="t" />
  </form>);
  const trigger = screen.getByRole("button", { name: "Start voice chat" });
  trigger.focus();
  await user.keyboard("{Enter}");
  expect(await screen.findByRole("button", { name: "Retry live voice call" })).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(screen.getByRole("button", { name: "Mute microphone" })).toHaveFocus();
  screen.getByRole("button", { name: "End call" }).focus();
  await user.keyboard("{Enter}");
  expect(trigger).toHaveFocus();
});

it("does not move focus back into the call after the user starts editing", async () => {
  const user = userEvent.setup();
  let reject!: (error: Error) => void;
  vi.mocked(api.voiceChiefModel).mockReturnValueOnce(new Promise((_, fail) => { reject = fail; }));
  render(<form>
    <LiveVoiceCallOverlay threadId="t" projectId="p" />
    <ComposerStartVoiceButton threadId="t" />
    <textarea aria-label="Draft" />
  </form>);
  screen.getByRole("button", { name: "Start voice chat" }).focus();
  await user.keyboard("{Enter}");
  const editor = screen.getByRole("textbox", { name: "Draft" });
  editor.focus();
  await act(async () => reject(new Error("Unavailable")));
  expect(await screen.findByRole("button", { name: "Retry live voice call" })).toBeVisible();
  expect(editor).toHaveFocus();
});

it("awaits async stopCall teardown and still starts dictation after ChiefChatChooser self-unmounts", async () => {
  let resolveClose!: () => void;
  vi.spyOn(useVoiceStore.getState(), "closePill").mockImplementationOnce(
    () => new Promise<void>(resolve => { resolveClose = resolve; }),
  );
  const startDictation = vi.spyOn(useDictationStore.getState(), "startDictation").mockImplementation(() => undefined);
  live.setState({ active: true, chiefChat: true, missingChief: true, status: "error", threadId: "t" });
  render(<LiveVoiceCallOverlay threadId="t" projectId="p" />);
  expect(screen.getByRole("region", { name: "Choose a Chief of Staff chat" })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Use dictation" }));
  expect(screen.queryByRole("region", { name: "Choose a Chief of Staff chat" })).toBeNull();
  expect(startDictation).not.toHaveBeenCalled();
  await act(async () => {
    resolveClose();
    await Promise.resolve();
  });
  expect(startDictation).toHaveBeenCalledTimes(1);
  expect(startDictation).toHaveBeenCalledWith("t");
});

it("suppresses dictation if the user navigates away while stopCall is pending", async () => {
  let resolveClose!: () => void;
  vi.spyOn(useVoiceStore.getState(), "closePill").mockImplementationOnce(
    () => new Promise<void>(resolve => { resolveClose = resolve; }),
  );
  const startDictation = vi.spyOn(useDictationStore.getState(), "startDictation").mockImplementation(() => undefined);
  window.location.hash = "#/threads/t";
  live.setState({ active: true, chiefChat: true, missingChief: true, status: "error", threadId: "t" });
  render(<LiveVoiceCallOverlay threadId="t" projectId="p" />);
  fireEvent.click(screen.getByRole("button", { name: "Use dictation" }));
  expect(startDictation).not.toHaveBeenCalled();
  window.location.hash = "#/threads/other";
  await act(async () => {
    resolveClose();
    await Promise.resolve();
  });
  expect(startDictation).not.toHaveBeenCalled();
});

it("ignores duplicate Use dictation clicks while stopCall is pending", async () => {
  const originalStopCall = live.getState().stopCall;
  let resolveStop!: () => void;
  const stopCall = vi.fn(() => new Promise<void>(resolve => { resolveStop = resolve; }));
  const startDictation = vi.spyOn(useDictationStore.getState(), "startDictation").mockImplementation(() => undefined);
  live.setState({ stopCall });
  try {
    render(<ChiefChatChooser projectId="p" threadId="t" />);
    const button = screen.getByRole("button", { name: "Use dictation" });
    fireEvent.click(button);
    fireEvent.click(button);
    expect(stopCall).toHaveBeenCalledTimes(1);
    expect(startDictation).not.toHaveBeenCalled();
    await act(async () => {
      resolveStop();
      await Promise.resolve();
    });
    expect(startDictation).toHaveBeenCalledTimes(1);
    expect(startDictation).toHaveBeenCalledWith("t");
  } finally {
    act(() => { live.setState({ stopCall: originalStopCall }); });
  }
});

it("recovers safely if call stop rejects when switching to dictation from ChiefChatChooser", async () => {
  const originalStopCall = live.getState().stopCall;
  const stopCall = vi.fn<() => Promise<void>>()
    .mockRejectedValueOnce(new Error("stop failed"))
    .mockResolvedValueOnce(undefined);
  const startDictation = vi.spyOn(useDictationStore.getState(), "startDictation").mockImplementation(() => undefined);
  live.setState({ stopCall });
  try {
    render(<ChiefChatChooser projectId="p" threadId="t" />);
    const button = screen.getByRole("button", { name: "Use dictation" });
    await act(async () => {
      fireEvent.click(button);
      await Promise.resolve();
    });
    expect(stopCall).toHaveBeenCalledTimes(1);
    expect(startDictation).not.toHaveBeenCalled();
    await act(async () => {
      fireEvent.click(button);
      await Promise.resolve();
    });
    expect(stopCall).toHaveBeenCalledTimes(2);
    expect(startDictation).toHaveBeenCalledTimes(1);
    expect(startDictation).toHaveBeenCalledWith("t");
  } finally {
    act(() => { live.setState({ stopCall: originalStopCall }); });
  }
});

it("offers Retry when Chief chat list fails and keeps focus inside the chooser", async () => {
  const user = userEvent.setup();
  const projectsSpy = vi.spyOn(api, "projects")
    .mockRejectedValueOnce(new Error("down"))
    .mockResolvedValueOnce([{
      id: "p", name: "Proj", path: "/repo", trusted: true, is_git: true,
      managed: false, scratch: false, created_at: "2026-01-01",
    }]);
  vi.spyOn(api, "threads").mockResolvedValue([]);
  render(<ChiefChatChooser projectId="p" threadId="t" />);
  await user.click(screen.getByRole("button", { name: "Choose chat" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t load Chief chats.");
  const retry = screen.getByRole("button", { name: "Retry" });
  retry.focus();
  await user.click(retry);
  expect(projectsSpy).toHaveBeenCalledTimes(2);
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Cancel" }));
});

it("hides View run when handoff receipt no longer matches active call context", () => {
  live.setState({
    chiefChat: true,
    sessionId: callId,
    threadId: "t",
    handoff: {
      type: "chief_handoff",
      request_id: "a",
      session_id: callId,
      thread_id: "t",
      queued_message_id: "q",
      prompt: "Run checks",
      run_id: "r-1",
      state: "running",
    },
  });
  const { rerender } = render(<ChiefHandoff />);
  expect(screen.getByRole("button", { name: "View run" })).toBeVisible();

  act(() => { live.setState({ threadId: "other" }); });
  rerender(<ChiefHandoff />);
  expect(screen.queryByRole("button", { name: "View run" })).toBeNull();

  act(() => { live.setState({ threadId: "t", chiefChat: false }); });
  rerender(<ChiefHandoff />);
  expect(screen.queryByRole("button", { name: "View run" })).toBeNull();
});
