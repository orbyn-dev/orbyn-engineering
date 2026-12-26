import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { api } from "../../../api/client";
import type { Thread, VoiceConfig } from "../../../api/types";
import { beginModelWrite, requireChiefChat } from "../state/chiefChat";
import { useLiveVoiceCallStore as live } from "../state/liveVoiceCallStore";
import { useVoiceStore } from "../state/voiceStore";
import { LiveVoiceCallOverlay } from "../ui/LiveVoiceCallOverlay";
import { VoiceRuntime } from "../ui/VoiceRuntime";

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
  requireChiefChat(true);
  vi.spyOn(api, "voiceConfig").mockResolvedValue(config);
  vi.spyOn(api, "projectThreadModes").mockResolvedValue({ t: "team" });
  vi.spyOn(api, "thread").mockResolvedValue(thread);
  vi.spyOn(api, "voiceLiveStart").mockResolvedValue({
    active: true, session_id: "call", provider: "local_hybrid", thread_id: "t", locale: "en",
    tools: [], screen_frames_enabled: false, key_configured: true, muted: false, last_announcement: null, error: null,
  });
  vi.spyOn(api, "subscribeVoiceLiveStream").mockImplementation(() => () => undefined);
  vi.spyOn(api, "voiceLiveStop").mockResolvedValue({ stopped: true, session_id: "call" });
});

afterEach(() => {
  cleanup();
  requireChiefChat(false);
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
  expect(api.voiceLiveStop).toHaveBeenCalled();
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
  fireEvent.click(screen.getByRole("button", { name: "Choose chat" }));
  const destination = await screen.findByRole("button", { name: "Review (Team)" });
  expect(screen.queryByText("Other (Team)")).toBeNull();
  expect(screen.queryByText("Login (Team)")).toBeNull();
  fireEvent.click(destination);
  expect(live.getState().resumeChief).toBe(true);
  expect(useUi.getState().drafts.t).toBe("Existing draft");
  expect(api.voiceLiveStart).not.toHaveBeenCalled();
});

it("stops an unverified session on reload instead of adopting its thread", async () => {
  vi.spyOn(api, "voiceLiveStatus").mockResolvedValue({
    active: true, session_id: "old", provider: "local_hybrid", thread_id: "t", locale: "en",
    tools: [], screen_frames_enabled: false, key_configured: true, muted: false, last_announcement: null, error: null,
  });
  await live.getState().refreshLiveStatus();
  expect(api.voiceLiveStop).toHaveBeenCalledOnce();
  expect(live.getState()).toMatchObject({ active: false, threadId: null, sessionId: null });
});

it("holds input through a picker write without replacing the active session", async () => {
  const mute = vi.spyOn(api, "voiceLiveMute").mockImplementation(async ({ muted }) => ({ muted, ok: true }));
  await live.getState().startCall({ threadId: "t" });
  live.setState({ status: "speaking", assistantCaption: "Still speaking" });
  const release = await live.getState().holdChiefInput("t");
  expect(await live.getState().toggleMute()).toBe(false);
  expect(live.getState()).toMatchObject({ micMuted: true, chiefModel: "atlas:mini" });
  await release("atlas:pro");
  expect(mute.mock.calls).toEqual([[{ muted: true }], [{ muted: false }]]);
  expect(live.getState()).toMatchObject({ status: "speaking", assistantCaption: "Still speaking",
    sessionId: "call", micMuted: false, chiefModel: "atlas:pro" });
  expect(api.voiceLiveStop).not.toHaveBeenCalled();
});

it("discovers Chief from the service before local bootstrap and pins the route", async () => {
  requireChiefChat(false);
  expect(await live.getState().startCall({ threadId: "t" })).toBe(true);
  expect(live.getState()).toMatchObject({ chiefChat: true, chiefModel: thread.model });
  expect(api.voiceLiveStart).toHaveBeenCalledWith(expect.objectContaining({ expected_routing_mode: "chief_chat" }));
});
