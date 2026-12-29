import { waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockApi } from "../../../mock/api";
import { installMockFetch } from "../../test-support";
import { ApiFailure, api } from "../client";
import type {
  AppConsentGrant,
  Approval,
  ComputerHistoryEntry,
  PluginsOverview,
  VoiceStatus,
  VoiceTranscriptEvent,
} from "../types";

function sseResponse(chunks: string[]): Response {
  const encoder = new TextEncoder();
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) {
        controller.enqueue(encoder.encode(chunk));
      }
      controller.close();
    },
  });
  return new Response(body, {
    status: 200,
    headers: { "Content-Type": "text/event-stream" },
  });
}

describe("voice API endpoints", () => {
  afterEach(() => {
    sessionStorage.clear();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("calls voiceStart and voiceStop with the expected HTTP contract", async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            session_id: "vs-42",
            listening: true,
            engine: "builtin_sherpa",
            ready: true,
            error: null,
          }),
          { status: 200 },
        ),
      )
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            stopped: true,
            session_id: "vs-42",
            last_transcript: "open the pull requests page",
          }),
          { status: 200 },
        ),
      );
    vi.stubGlobal("fetch", fetchMock);

    const started = await api.voiceStart({
      locale: "en-US",
      thread_id: "t-done",
      active_app_id: "com.figma.Desktop",
      app_name: "Figma",
    });
    expect(started).toEqual({
      session_id: "vs-42",
      listening: true,
      engine: "builtin_sherpa",
      ready: true,
      error: null,
    });
    expect(fetchMock).toHaveBeenNthCalledWith(
      1,
      "/api/voice/start",
      expect.objectContaining({
        method: "POST",
        body: JSON.stringify({
          locale: "en-US",
          thread_id: "t-done",
          active_app_id: "com.figma.Desktop",
          app_name: "Figma",
        }),
      }),
    );

    const stopped = await api.voiceStop({ session_id: started.session_id, cancel: false });
    expect(stopped).toEqual({
      stopped: true,
      session_id: "vs-42",
      last_transcript: "open the pull requests page",
    });
    expect(fetchMock).toHaveBeenNthCalledWith(
      2,
      "/api/voice/stop",
      expect.objectContaining({
        method: "POST",
        body: JSON.stringify({ session_id: "vs-42", cancel: false }),
      }),
    );
  });

  it("parses status and transcript SSE frames across split chunks and forwards auth headers", async () => {
    sessionStorage.setItem("orbyn.token", "secret-token");
    const fetchMock = vi.fn().mockResolvedValueOnce(
      sseResponse([
        ': keep-alive\r\n\r\nevent: status\r\ndata: {"ready":true,"engine":"builtin_sherpa",',
        '"model_installed":true,"listening":true}\r\n\r\n',
        'event: transcript\ndata: {"session_id":"vs-1","text":"hello',
        ' world","is_final":false,"vad_active":true}\n\n',
        "event: transcript\ndata: {not-json}\n\n",
        'event: transcript\ndata: {"session_id":"vs-1","text":"hello world","is_final":true,"vad_active":false}\n\n',
      ]),
    );
    vi.stubGlobal("fetch", fetchMock);

    const statuses: VoiceStatus[] = [];
    const transcripts: VoiceTranscriptEvent[] = [];
    const errors: unknown[] = [];

    const stop = api.subscribeVoiceStream({
      onStatus: (status) => statuses.push(status),
      onTranscript: (event) => transcripts.push(event),
      onError: (err) => errors.push(err),
    });

    await waitFor(() => {
      expect(statuses).toHaveLength(1);
      expect(transcripts).toHaveLength(2);
    });

    expect(fetchMock).toHaveBeenCalledWith(
      "/api/voice/stream",
      expect.objectContaining({
        credentials: "same-origin",
        headers: {
          Authorization: "Bearer secret-token",
          Accept: "text/event-stream",
        },
      }),
    );
    expect(statuses[0]).toMatchObject({ ready: true, listening: true, engine: "builtin_sherpa" });
    expect(transcripts[0]).toMatchObject({ session_id: "vs-1", text: "hello world", is_final: false });
    expect(transcripts[1]).toMatchObject({ session_id: "vs-1", text: "hello world", is_final: true });
    expect(errors).toEqual([]);
    stop();
  });

  it("reports HTTP errors via onError without firing onClose and aborts cleanly via stop() or external signal", async () => {
    const errors: unknown[] = [];
    const closes: number[] = [];
    const failFetch = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ code: "forbidden", message: "Denied" }), { status: 403 }),
      );
    vi.stubGlobal("fetch", failFetch);

    const stopFailed = api.subscribeVoiceStream({
      onError: (err) => errors.push(err),
      onClose: () => closes.push(1),
    });
    await waitFor(() => expect(errors).toHaveLength(1));
    expect(errors[0]).toBeInstanceOf(ApiFailure);
    expect((errors[0] as ApiFailure).status).toBe(403);
    expect(closes).toEqual([]);
    stopFailed();

    // Teardown abort does not invoke onError.
    let capturedSignal: AbortSignal | undefined;
    const hangingFetch = vi.fn((_url: string, init?: RequestInit) => {
      capturedSignal = init?.signal ?? undefined;
      return new Promise<Response>((_resolve, reject) => {
        init?.signal?.addEventListener("abort", () =>
          reject(new DOMException("Aborted", "AbortError")),
        );
      });
    });
    vi.stubGlobal("fetch", hangingFetch);

    const abortErrors: unknown[] = [];
    const stop = api.subscribeVoiceStream({ onError: (err) => abortErrors.push(err) });
    expect(capturedSignal?.aborted).toBe(false);
    stop();
    expect(capturedSignal?.aborted).toBe(true);
    await Promise.resolve();
    expect(abortErrors).toEqual([]);

    // Pre-aborted external signal skips fetch completely.
    const preAborted = new AbortController();
    preAborted.abort();
    const callsBefore = hangingFetch.mock.calls.length;
    const stopPre = api.subscribeVoiceStream({}, preAborted.signal);
    expect(hangingFetch.mock.calls.length).toBe(callsBefore);
    stopPre();
  });

  it("reports unavailable voice status and rejects starts through installMockFetch", async () => {
    const mock = installMockFetch();
    const statuses: VoiceStatus[] = [];
    const transcripts: VoiceTranscriptEvent[] = [];

    const stop = api.subscribeVoiceStream({
      onStatus: (status) => statuses.push(status),
      onTranscript: (event) => transcripts.push(event),
    });

    await waitFor(() => expect(statuses).toHaveLength(1));
    expect(statuses[0]?.listening).toBe(false);
    expect(statuses[0]?.ready).toBe(false);
    expect(statuses[0]?.error).toContain("unavailable");

    await expect(api.voiceStart({ active_app_id: "figma" })).rejects.toThrow(
      "Streaming Voice is disabled in settings.",
    );
    mock.handle("PUT", "/api/voice/config", {
      enabled: true,
      engine: "builtin_sherpa",
      hotkey: "Option+Space",
      floating_pill: true,
      tts_replies: false,
      include_active_window_default: false,
    });
    await expect(api.voiceStart({ active_app_id: "figma" })).rejects.toThrow(/unavailable/);

    mock.plugins.emitVoiceTranscript({
      session_id: "vs-mock",
      text: "Click Export in Figma",
      is_final: true,
      vad_active: false,
      active_app_id: "figma",
    });
    await waitFor(() => expect(transcripts.some((t) => t.text === "Click Export in Figma")).toBe(true));

    const stopped = await api.voiceStop();
    expect(stopped).toEqual({
      stopped: false,
      session_id: null,
      last_transcript: "Click Export in Figma",
    });

    await waitFor(() => expect(statuses.at(-1)?.listening).toBe(false));
    stop();
  });
});

describe("mock plugins voice & computer-consent scenario", () => {
  it("handles /api/voice/start, /api/voice/stop, and disabled voice state", () => {
    const mock = createMockApi({ stepMs: 0 });
    const frames: Array<{ event: string; data: unknown }> = [];
    const unsub = mock.plugins.subscribeVoice((frame) => frames.push(frame));

    expect(mock.handle("GET", "/api/voice/status").body).toMatchObject({
      ready: false,
      model_installed: false,
      listening: false,
      error: "The built-in speech recognizer is unavailable in this build.",
    });

    const disabledStart = mock.handle("POST", "/api/voice/start", {});
    expect(disabledStart.status).toBe(400);
    expect(disabledStart.body).toMatchObject({
      code: "invalid_input",
      message: "Streaming Voice is disabled in settings.",
    });

    const invalidHotkey = mock.handle("PUT", "/api/voice/config", {
      enabled: true,
      engine: "builtin_sherpa",
      hotkey: "Space",
      floating_pill: true,
      tts_replies: false,
      include_active_window_default: false,
    });
    expect(invalidHotkey.status).toBe(400);

    const enableRes = mock.handle("PUT", "/api/voice/config", {
      enabled: true,
      engine: "builtin_sherpa",
      hotkey: "Option+Space",
      floating_pill: true,
      tts_replies: false,
      include_active_window_default: false,
    });
    expect(enableRes.status).toBe(200);

    const unavailableStart = mock.handle("POST", "/api/voice/start", {
      active_app_id: "com.apple.Safari",
    });
    expect(unavailableStart.status).toBe(400);
    expect(unavailableStart.body).toMatchObject({
      code: "invalid_input",
      message: expect.stringContaining("unavailable"),
    });

    mock.plugins.emitVoiceTranscript({
      session_id: "vs-mock",
      text: "Summarize open PRs",
      is_final: true,
      vad_active: false,
    });
    expect(frames.some((f) => f.event === "transcript")).toBe(true);

    const stale = mock.handle("POST", "/api/voice/stop", { session_id: "earlier" });
    expect(stale.body).toEqual({ stopped: false });

    const stopRes = mock.handle("POST", "/api/voice/stop");
    expect(stopRes.status).toBe(200);
    expect(stopRes.body).toEqual({
      stopped: false,
      session_id: null,
      last_transcript: "Summarize open PRs",
    });
    expect(frames.some((f) => f.event === "status")).toBe(true);
    expect(mock.handle("GET", "/api/voice/status").body).toMatchObject({ listening: false });
    unsub();
  });

  it("seeds computer-consent scenario without altering default scenario", () => {
    const mock = createMockApi({ stepMs: 0 });

    const defaultOverview = mock.handle("GET", "/api/plugins").body as PluginsOverview;
    expect(defaultOverview.computer_use).toMatchObject({ enabled: false, mode: "off" });
    expect(mock.handle("GET", "/api/computer/grants").body).toEqual([]);

    mock.reset("computer-consent");

    const overview = mock.handle("GET", "/api/plugins").body as PluginsOverview;
    expect(overview.computer_use).toMatchObject({ enabled: true, mode: "controlled" });

    const grants = mock.handle("GET", "/api/computer/grants").body as AppConsentGrant[];
    expect(grants.map((g) => g.display_name)).toEqual(["Figma", "Safari", "TextEdit"]);
    for (const grant of grants) {
      expect(grant.icon_data_url).toMatch(/^data:image\/svg\+xml/);
    }

    const history = mock.handle("GET", "/api/computer/history").body as ComputerHistoryEntry[];
    expect(history.map((h) => h.target)).toEqual([
      "Figma · Export button",
      "Safari · Submit button",
      "TextEdit · Notes draft",
    ]);

    const approvals = mock.handle("GET", "/api/approvals").body as Approval[];
    const computerApproval = approvals.find((a) => a.id === "ap-computer-1");
    expect(computerApproval).toMatchObject({
      id: "ap-computer-1",
      thread_id: "t-approval",
      run_id: "r-approval",
      kind: "computer",
      summary: "Click Export in Figma",
      detail: {
        action: "desktop.click",
        app_id: "figma",
        bundle_or_aumid: "com.figma.Desktop",
        display_name: "Figma",
        target: "Export button",
        args: { app_id: "figma" },
      },
    });
    expect((computerApproval?.detail as Record<string, unknown>)?.icon_data_url).toMatch(
      /^data:image\/svg\+xml/,
    );
    expect(mock.threads.some((t) => t.id === "t-done")).toBe(true);
    expect(mock.threads.some((t) => t.id === "t-approval" && t.active_run?.id === "r-approval")).toBe(
      true,
    );
  });

  it("sends optional { muted } payload on POST /api/voice/tts/stop while keeping barge-in body empty", async () => {
    const fetchMock = vi.fn(async (_url: RequestInfo | URL, init?: RequestInit) => {
      const body = typeof init?.body === "string" ? JSON.parse(init.body) : {};
      return new Response(
        JSON.stringify({ stopped: body.muted !== false, muted: Boolean(body.muted) }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    });
    vi.stubGlobal("fetch", fetchMock);

    await api.voiceStopTts();
    await api.voiceStopTts({ muted: true });
    await api.voiceStopTts({ muted: false });

    expect(fetchMock.mock.calls.map(([url, init]) => [String(url), init?.method, init?.body])).toEqual([
      ["/api/voice/tts/stop", "POST", "{}"],
      ["/api/voice/tts/stop", "POST", JSON.stringify({ muted: true })],
      ["/api/voice/tts/stop", "POST", JSON.stringify({ muted: false })],
    ]);
  });

  it("calls voiceLiveStatus, voiceLiveStart, voiceLiveStop, voiceCatalog, and voicePreview endpoints", async () => {
    const mock = installMockFetch();
    mock.handle("PUT", "/api/voice/config", {
      enabled: true,
      engine: "builtin_sherpa",
      hotkey: "Option+Space",
      floating_pill: true,
      tts_replies: false,
      include_active_window_default: false,
      live_provider: "local_hybrid",
    });

    const catalog = await api.voiceCatalog();
    expect(catalog.voices.map((v) => v.id)).toContain("sage");

    const preview = await api.voicePreview({ voice_id: "sage", speed: 1.1, language: "auto" });
    expect(preview).toMatchObject({ ok: true, voice_id: "sage" });

    const beforeStatus = await api.voiceLiveStatus();
    expect(beforeStatus.active).toBe(false);

    const started = await api.voiceLiveStart({ thread_id: "t-done", voice_name: "sage", tts_rate: 1.1, external_audio: true });
    expect(started.active).toBe(true);
    expect(started.thread_id).toBe("t-done");
    expect(started.muted).toBe(false);

    const muted = await api.voiceLiveMute({ muted: true });
    expect(muted).toEqual({ ok: true, muted: true });
    expect((await api.voiceLiveStatus()).muted).toBe(true);

    const mutedTranscript = await api.voiceLiveTranscript({ text: "ignored", is_final: true });
    expect(mutedTranscript).toEqual({ ok: true, accepted: false, muted: true });

    const unmuted = await api.voiceLiveMute({ muted: false });
    expect(unmuted).toEqual({ ok: true, muted: false });

    const acceptedTranscript = await api.voiceLiveTranscript({ text: "hello chief", is_final: true });
    expect(acceptedTranscript).toEqual({ ok: true, accepted: true, muted: false });

    const acceptedAudio = await api.voiceLiveAudio({ pcm16_base64: "AAAA", sample_rate_hz: 16000 });
    expect(acceptedAudio).toEqual({ ok: true, accepted: true, muted: false });

    const interrupted = await api.voiceLiveInterrupt();
    expect(interrupted).toEqual({ ok: true });

    expect(await api.voiceLiveStopSession("wrong")).toEqual({ stopped: false, session_id: null });
    expect((await api.voiceLiveStatus()).active).toBe(true);
    expect((await api.voiceLiveStopSession(started.session_id!)).stopped).toBe(true);
    await api.voiceLiveStart();
    const stopped = await api.voiceLiveStop();
    expect(stopped.stopped).toBe(true);

    await api.updateVoiceConfig({ ...await api.voiceConfig(), routing_mode: "chief_chat" });
    const first = "voice-0123456789abcdef0123456789abcdef";
    const next = "voice-0123456789abcdef0123456789abcde1";
    await expect(api.voiceLiveStart({ thread_id: "t-done" })).rejects.toThrow();
    await expect(api.voiceLiveStart({ call_id: first })).rejects.toThrow();
    await api.voiceLiveStopSession(first);
    await expect(api.voiceLiveStart({ expected_routing_mode: "chief_chat", call_id: first })).rejects.toThrow();
    expect((await api.voiceLiveStart({ expected_routing_mode: "chief_chat", call_id: next })).session_id).toBe(next);
    await expect(api.voiceLiveStart({ expected_routing_mode: "chief_chat", call_id: next })).rejects.toThrow();
    await api.voiceLiveStopSession(first);
    expect((await api.voiceLiveStatus()).session_id).toBe(next);
  });

  it("parses structured Live Talker SSE events across split chunks and aborts cleanly", async () => {
    sessionStorage.setItem("orbyn.token", "live-secret");
    const fetchMock = vi.fn().mockResolvedValueOnce(
      sseResponse([
        'event: status\ndata: {"active":true,"provider":"openai_realtime","locale":"en-US","tools":[],"screen_frames_enabled":false,"key_configured":true,"muted":false}\n\n',
        'event: speaking\ndata: {"type":"speaking"}\n\n',
        'event: listening\ndata: {"type":"listening"}\n\n',
        'event: user_transcript\ndata: {"type":"user_transcript","text":"Check ',
        'CI","is_final":true}\n\n',
        'event: assistant_text\ndata: {"type":"assistant_text","text":"All green.","is_final":true}\n\n',
        'event: muted\ndata: {"type":"muted","muted":true}\n\n',
        'event: barged_in\ndata: {"type":"barged_in"}\n\n',
        'event: stopped_by_voice\ndata: {"type":"stopped_by_voice"}\n\n',
        'event: error\ndata: {"type":"error","message":"Upstream reset"}\n\n',
        'event: closed\ndata: {"type":"closed"}\n\n',
      ]),
    );
    vi.stubGlobal("fetch", fetchMock);

    const events: string[] = [];
    const controller = new AbortController();
    const stop = api.subscribeVoiceLiveStream(
      {
        onEvent: (ev) => events.push(ev.type),
      },
      controller.signal,
    );

    await waitFor(() => expect(events).toHaveLength(10));
    expect(events).toEqual([
      "status",
      "speaking",
      "listening",
      "user_transcript",
      "assistant_text",
      "muted",
      "barged_in",
      "stopped_by_voice",
      "error",
      "closed",
    ]);
    expect(fetchMock).toHaveBeenCalledWith(
      "/api/voice/live/stream",
      expect.objectContaining({
        credentials: "same-origin",
        headers: {
          Authorization: "Bearer live-secret",
          Accept: "text/event-stream",
        },
      }),
    );
    stop();
  });

  it("drops malformed Live Talker status frames missing required fields", async () => {
    const fetchMock = vi.fn().mockResolvedValueOnce(
      sseResponse([
        'event: status\ndata: {"active":true,"provider":"unknown_provider"}\n\n',
        'event: status\ndata: {"active":true,"provider":"openai_realtime","locale":"en-US","tools":["x"],"screen_frames_enabled":false,"key_configured":true}\n\n',
      ]),
    );
    vi.stubGlobal("fetch", fetchMock);

    const statuses: unknown[] = [];
    const stop = api.subscribeVoiceLiveStream({ onStatus: (status) => statuses.push(status) });

    await waitFor(() => expect(statuses).toHaveLength(1));
    expect(statuses[0]).toMatchObject({ active: true, provider: "openai_realtime", tools: ["x"] });
    stop();
  });

  it("accepts split Chief receipts only with consistent run identity and state", async () => {
    const queued = { type: "chief_handoff", session_id: "a", thread_id: "t", request_id: "request",
      queued_message_id: "q", prompt: "Review login", run_id: null, state: "queued" };
    const running = { ...queued, run_id: "run", state: "running" };
    const frames = [queued, { ...queued, state: "running" }, { ...running, state: "queued" },
      { ...queued, thread_id: "" }, { ...running, state: "unknown" }, running]
      .map(r => `event: chief_handoff\ndata: ${JSON.stringify(r)}\n\n`).join("");
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(sseResponse([frames.slice(0, 58), frames.slice(58)])));
    const onEvent = vi.fn();
    const onClose = vi.fn();
    const stop = api.subscribeVoiceLiveStream({ onEvent, onClose });
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(onEvent.mock.calls).toEqual([[queued], [running]]);
    stop();
  });

  it("parses all 6 turn_notice SSE kinds across split chunks, ignores invalid kinds, and exposes steer_task in mock tools", async () => {
    const fetchMock = vi.fn().mockResolvedValueOnce(
      sseResponse([
        'event: turn_notice\ndata: {"type":"turn_notice","kind":"merged","message":"Merged ',
        'into previous turn."}\n\n',
        'event: turn_notice\ndata: {"type":"turn_notice","kind":"steered","message":"Added to the active turn."}\n\n',
        'event: turn_notice\ndata: {"type":"turn_notice","kind":"queued","message":"Queued for Chief of Staff."}\n\n',
        'event: turn_notice\ndata: {"type":"turn_notice","kind":"thinking","message":"Thinking…"}\n\n',
        'event: turn_notice\ndata: {"type":"turn_notice","kind":"working_in_background","message":"Running in background."}\n\n',
        'event: turn_notice\ndata: {"type":"turn_notice","kind":"waiting_for_more","message":"Listening…"}\n\n',
        'event: turn_notice\ndata: {"type":"turn_notice","kind":"bogus_kind","message":"ignored"}\n\n',
        'event: turn_notice\ndata: {"type":"turn_notice","kind":"queued"}\n\n',
      ]),
    );
    vi.stubGlobal("fetch", fetchMock);

    const notices: Array<{ kind: string; message: string }> = [];
    const stop = api.subscribeVoiceLiveStream({
      onEvent: (ev) => {
        if (ev.type === "turn_notice") notices.push({ kind: ev.kind, message: ev.message });
      },
    });

    await waitFor(() => expect(notices).toHaveLength(6));
    expect(notices).toEqual([
      { kind: "merged", message: "Merged into previous turn." },
      { kind: "steered", message: "Added to the active turn." },
      { kind: "queued", message: "Queued for Chief of Staff." },
      { kind: "thinking", message: "Thinking…" },
      { kind: "working_in_background", message: "Running in background." },
      { kind: "waiting_for_more", message: "Listening…" },
    ]);
    stop();

    const mock = createMockApi({ stepMs: 0 });
    expect(mock.plugins.liveSnapshot().tools).toContain("steer_task");
    mock.reset("computer-consent");
    expect(mock.plugins.liveSnapshot().tools).toContain("steer_task");
  });

  it("lists voice model packs, downloads smart-turn-v3-int8, and rejects unknown pack IDs", async () => {
    installMockFetch();
    const before = await api.voiceModels();
    expect(before.active_turn_detector).toBe("heuristic");
    expect(before.packs.find((p) => p.id === "smart-turn-v3-int8")).toMatchObject({ approx_size_mb: 9, required: false, installed: false });
    expect(await api.downloadVoiceModel("smart-turn-v3-int8")).toMatchObject({ ok: true, pack_id: "smart-turn-v3-int8", installed: true, active_turn_detector: "smart_turn_v3_onnx" });
    const after = await api.voiceModels();
    expect(after.active_turn_detector).toBe("smart_turn_v3_onnx");
    expect(after.packs.find((p) => p.id === "smart-turn-v3-int8")?.installed).toBe(true);
    await expect(api.downloadVoiceModel("unknown-pack")).rejects.toThrow(/Unknown voice model pack/);
  });
});
