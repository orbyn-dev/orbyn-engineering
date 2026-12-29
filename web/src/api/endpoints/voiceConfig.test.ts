import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "../client";

describe("Voice Agent configuration", () => {
  afterEach(() => {
    sessionStorage.clear();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("does not retry a Chief configuration write on the legacy route", async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response("Not Found", { status: 404 }));
    vi.stubGlobal("fetch", fetchMock);
    await expect(api.updateVoiceConfig({
      enabled: true, engine: "os_native", hotkey: "Option+Space", floating_pill: true, tts_replies: false,
      include_active_window_default: false, mode: "dictation", live_provider: "local_hybrid", routing_mode: "chief_chat",
    })).rejects.toThrow();
    expect(fetchMock).toHaveBeenCalledOnce();
    expect(String(fetchMock.mock.calls[0]![0])).toContain("/api/voice/config/chief");
  });
});
