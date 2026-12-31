import { useRef } from "react";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../../api/client";
import type { VoiceConfig } from "../../../../api/types";
import { installMockFetch } from "../../../../test-support";
import { requireChiefChat, useLiveVoiceCallStore } from "../../../voice";
import { resetPluginsStore, usePluginsStore } from "../../state/pluginsStore";
import { useSaveControlFocus } from "../useSaveControlFocus";
import { useVoiceSaveFlow } from "../useVoiceSaveFlow";

const VOICE: VoiceConfig = {
  enabled: true, engine: "builtin_sherpa", hotkey: "Alt+Space", floating_pill: true,
  tts_replies: false, include_active_window_default: true, mode: "push_to_talk", live_provider: "local_hybrid",
};
function FocusHarness({ pending }: { pending: boolean }) {
  const { beginPending } = useSaveControlFocus(pending);
  const ref = useRef<HTMLButtonElement | null>(null);
  return <><button ref={ref} type="button" onClick={() => beginPending(ref.current)}>Save</button><button type="button">Other</button></>;
}
function FlowHarness() {
  const ref = useRef<HTMLButtonElement | null>(null);
  const flow = useVoiceSaveFlow({ voice: usePluginsStore((s) => s.voiceConfig) ?? VOICE, saving: false, controlRefFor: () => ref, refreshLiveStatus: vi.fn(), setLiveProvider: vi.fn() });
  return (
    <>
      <button ref={ref} type="button" onClick={() => void flow.executeVoiceSave({ control: "engine", controlLabel: "Engine", buildPayload: (v) => ({ ...v, engine: "os_native" }), targetEl: ref.current })}>Save</button>
      <button type="button" onClick={() => void flow.executeVoiceSave({ control: "hotkey", controlLabel: "Hotkey", buildPayload: (v) => ({ ...v, hotkey: "Ctrl+K" }), targetEl: ref.current })}>Hotkey</button>
      <button type="button" onClick={() => void flow.changeRouting("chief_chat")}>Chief</button><button type="button" onClick={() => void flow.changeRouting("fast_companion")}>Fast</button>
      <button type="button" onClick={flow.retrySaveFailure}>Retry</button><button type="button" onClick={flow.dismissSaveFailure}>Dismiss</button>
      <span data-testid="state">{`${flow.voiceSavePending}:${flow.pendingControl ?? ""}:${flow.saveFailure?.message ?? ""}:${flow.saveStatusNotice}`}</span>
    </>
  );
}

describe("voice save flow helpers", () => {
  const btn = (name: string) => screen.getByRole("button", { name });
  const state = () => screen.getByTestId("state");
  const chief = () => localStorage.getItem("orbyn.voice.requireChiefChat");
  const err = () => usePluginsStore.getState().error;
  const fail = (msg: string) => new ApiFailure("server_error", msg, 500);
  const defer = <T,>() => { let res!: (v: T) => void; let rej!: (e: unknown) => void; return { p: new Promise<T>((a, b) => { res = a; rej = b; }), res, rej }; };
  beforeEach(() => { requireChiefChat(false); resetPluginsStore(); useLiveVoiceCallStore.getState().reset(); installMockFetch(); });
  afterEach(() => { requireChiefChat(false); resetPluginsStore(); useLiveVoiceCallStore.getState().reset(); vi.restoreAllMocks(); });

  it("restores dropped focus after pending settles unless user moved away", async () => {
    const user = userEvent.setup();
    const { rerender } = render(<FocusHarness pending={false} />);
    const settle = (name: string) => { act(() => btn(name).blur()); rerender(<FocusHarness pending={false} />); };
    await user.click(btn("Save")); rerender(<FocusHarness pending />); settle("Save");
    expect(btn("Save")).toHaveFocus();
    await user.click(btn("Save")); rerender(<FocusHarness pending />); await user.click(btn("Other")); settle("Other");
    expect(btn("Save")).not.toHaveFocus();
  });
  it("handles changeRouting stopCall, requireChiefChat rollback, retry, and dismissed in-flight rollback", async () => {
    const user = userEvent.setup();
    useLiveVoiceCallStore.setState({ active: true });
    const stopHold: { current?: Promise<void> } = {};
    const stopSpy = vi.spyOn(useLiveVoiceCallStore.getState(), "stopCall").mockImplementation(() => stopHold.current ?? Promise.resolve());
    const [d1, dStop] = [defer<VoiceConfig>(), defer<void>()];
    const updateSpy = vi.spyOn(api, "updateVoiceConfig").mockRejectedValueOnce(fail("Net"))
      .mockResolvedValueOnce({ ...VOICE, routing_mode: "chief_chat", live_provider: "local_hybrid" })
      .mockResolvedValueOnce({ ...VOICE, routing_mode: "fast_companion" }).mockReturnValueOnce(d1.p);
    render(<FlowHarness />);
    await user.click(btn("Chief"));
    await waitFor(() => expect(state()).toHaveTextContent("false::Net:"));
    expect([stopSpy.mock.calls.length, chief()]).toEqual([1, "false"]);
    await user.click(btn("Retry"));
    await waitFor(() => expect(state()).toHaveTextContent("false:::Voice routing mode saved."));
    expect(chief()).toBe("true");
    await user.click(btn("Fast"));
    await waitFor(() => expect(chief()).toBe("false"));
    await user.click(btn("Chief"));
    await waitFor(() => expect(updateSpy).toHaveBeenCalledTimes(4));
    expect(chief()).toBe("true");
    await user.click(btn("Dismiss")); await user.click(btn("Dismiss"));
    await act(async () => d1.rej(fail("Discarded")));
    expect([chief(), err()]).toEqual(["false", null]);
    stopHold.current = dStop.p;
    await user.click(btn("Chief"));
    await waitFor(() => expect(stopSpy).toHaveBeenCalledTimes(5));
    await user.click(btn("Dismiss"));
    await act(async () => dStop.res());
    expect([updateSpy.mock.calls.length, chief()]).toEqual([4, "false"]);
  });
  it("keeps rapid consecutive saves isolated and clears leaked error on unmount", async () => {
    const user = userEvent.setup();
    const [d1, d2, d3] = [defer<VoiceConfig>(), defer<VoiceConfig>(), defer<VoiceConfig>()];
    vi.spyOn(api, "updateVoiceConfig").mockReturnValueOnce(d1.p).mockReturnValueOnce(d2.p).mockReturnValueOnce(d3.p);
    const { unmount } = render(<FlowHarness />);
    await user.click(btn("Save")); await user.click(btn("Hotkey"));
    expect(state()).toHaveTextContent("true:hotkey::");
    await act(async () => d1.rej(fail("Stale1")));
    expect(state()).toHaveTextContent("true:hotkey::");
    await act(async () => d2.res({ ...VOICE, hotkey: "Ctrl+K" }));
    await waitFor(() => expect(state()).toHaveTextContent("false:::"));
    await user.click(btn("Save")); unmount();
    await act(async () => d3.rej(fail("AfterUnmount")));
    expect(err()).toBeNull();
  });
});
