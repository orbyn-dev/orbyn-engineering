import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../../api/client";
import type { ManagedProviderProfile } from "../../../../api/endpoints/harness";
import { insertSpeech, refineSpeech, replaceSpeech } from "../../state/smartDictation";
import { readSmartPrefs, resolveSmartChat, resolveSmartModel, saveSmartPrefs } from "../../state/smartDictationPrefs";

const chat = { profileId: "editor", modelId: "mini", revision: 2 };
const remote: ManagedProviderProfile = {
  profile_id: chat.profileId, name: "Editor", protocol: "open_ai_chat_completions",
  endpoint_url: "https://editor.example", normalized_route: "https://editor.example/v1/chat/completions",
  url_mode: "base_url", auth_mode: "bearer_key", is_local_loopback: false, explicit_local_trust: false,
  credential_ref: null, credential_revoked: false, has_credential: true,
  model_id: "mini", allowed_models: ["mini", "pro"], extra_headers: {}, verification: "text_verified",
  capabilities: {
    declared_tools: false, observed_tools: null, declared_streaming: true,
    observed_streaming: true, max_context_tokens: null, version: 1,
  },
  endpoint_capabilities: { streaming: "verified", tools: "unsupported", model_listing: "unsupported" },
  tools_permitted: false, revision: chat.revision,
};
const enabled = { ...readSmartPrefs("p"), enabled: true, glossary: ["Orbyn"] };
const model = resolveSmartModel([remote], enabled, chat)!;
const allowed = { ...enabled, consent: model.consentKey };
const raw = "um check Orbyn";
const refined = { outcome: "refined" as const, text: "Check Orbyn.", elapsed_ms: 10 };

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
  localStorage.clear();
});

describe("Smart Dictation", () => {
  it("defaults to plain dictation and isolates settings by project", () => {
    saveSmartPrefs("p", allowed);
    expect(readSmartPrefs("p")).toEqual(allowed);
    expect(readSmartPrefs("other")).toMatchObject({ enabled: false, level: "balanced", consent: null });
    saveSmartPrefs("p", { ...allowed, enabled: false });
    expect(readSmartPrefs("p").consent).toBeNull();
    localStorage.setItem("orbyn.voice.smart.v1.p", '{"enabled":true,"model":"unknown"}');
    expect(readSmartPrefs("p").enabled).toBe(false);
  });

  it("fails closed after a denied revoke, even if storage still returns the old consent", () => {
    expect(saveSmartPrefs("blocked", allowed)).toBe(true);
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("full"); });
    vi.spyOn(Storage.prototype, "removeItem").mockImplementation(() => { throw new Error("blocked"); });
    expect(saveSmartPrefs("blocked", { ...allowed, consent: null })).toBe(false);
    expect(readSmartPrefs("blocked")).toMatchObject({ enabled: false, consent: null });
  });

  it("rejects unverified writes and removes stale consent when storage permits", () => {
    expect(saveSmartPrefs("no-op", allowed)).toBe(true);
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {});
    expect(saveSmartPrefs("no-op", { ...allowed, enabled: false })).toBe(false);
    expect(localStorage.getItem("orbyn.voice.smart.v1.no-op")).toBeNull();
  });

  it("resolves explicit chat picks before inherited managed models", () => {
    const effective = { profile_id: "editor", model_id: "mini", revision: 2 };
    expect(resolveSmartChat([remote], "editor:pro", effective)).toEqual({ ...chat, modelId: "pro" });
    expect(resolveSmartChat([remote], null, effective)).toEqual(chat);
    expect(resolveSmartChat([remote], "pro", effective)).toEqual({ ...chat, modelId: "pro" });
    expect(resolveSmartChat([remote], null)).toBeNull();
  });

  it("requires a compatible binding and honors an independent refinement model", () => {
    expect(resolveSmartModel([remote], enabled, null)).toBeNull();
    expect(resolveSmartModel([remote], enabled, { ...chat, revision: 1 })).toBeNull();
    expect(resolveSmartModel([{ ...remote, credential_revoked: true }], enabled, chat)).toBeNull();
    expect(resolveSmartModel([remote], enabled, { ...chat, modelId: "other" })).toBeNull();
    expect(resolveSmartModel([remote], {
      ...enabled, model: { profileId: "editor", modelId: "pro" },
    }, null)?.modelId).toBe("pro");
  });

  it("never sends before opt-in or after connection, model, or connectivity changes", async () => {
    const call = vi.spyOn(api, "voiceRefine").mockResolvedValue(refined);
    const signal = new AbortController().signal;
    await refineSpeech(raw, enabled, model, signal);
    await refineSpeech(raw, { ...allowed, enabled: false }, model, signal);
    const revised = resolveSmartModel([{ ...remote, revision: 3 }], allowed, { ...chat, revision: 3 });
    await refineSpeech(raw, allowed, revised, signal);
    const redirected = resolveSmartModel([{ ...remote, normalized_route: "https://new.example/v1" }], allowed, chat);
    await refineSpeech(raw, allowed, redirected, signal);
    const different = resolveSmartModel([remote], allowed, { ...chat, modelId: "pro" });
    await refineSpeech(raw, allowed, different, signal);
    vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
    await refineSpeech(raw, allowed, model, signal);
    expect(call).not.toHaveBeenCalled();
    const local = resolveSmartModel([{ ...remote, is_local_loopback: true }], enabled, chat);
    await refineSpeech(raw, enabled, local, signal);
    expect(call).toHaveBeenCalledExactlyOnceWith({
      text: raw, level: "balanced", profile_id: "editor", profile_revision: 2,
      model_id: "mini", allow_remote: false, glossary: ["Orbyn"],
    }, expect.any(AbortSignal));
  });

  it("sends only the approved text and glossary, preserving the raw draft on failure", async () => {
    const call = vi.spyOn(api, "voiceRefine").mockResolvedValueOnce(refined)
      .mockRejectedValueOnce(new Error("unsupported service"))
      .mockResolvedValueOnce({ ...refined, outcome: "unsafe" });
    const signal = new AbortController().signal;
    expect(await refineSpeech(raw, allowed, model, signal)).toEqual({ outcome: "refined", text: refined.text });
    expect(call).toHaveBeenCalledExactlyOnceWith({
      text: raw, level: "balanced", profile_id: "editor", profile_revision: 2,
      model_id: "mini", allow_remote: true, glossary: ["Orbyn"],
    }, expect.any(AbortSignal));
    expect((await refineSpeech(raw, allowed, model, signal)).text).toBe(raw);
    expect((await refineSpeech(raw, allowed, model, signal)).text).toBe(raw);
  });

  it.each([
    [2999, false, "refined"],
    [3000, false, "timeout"],
    [3013, false, "timeout"],
    [3013, true, "unavailable"],
  ] as const)("checks ready responses before the timer fires at %i ms (cancelled: %s)", async (elapsed, cancelled, outcome) => {
    let now = 100;
    vi.spyOn(performance, "now").mockImplementation(() => now);
    const owner = new AbortController();
    vi.spyOn(api, "voiceRefine").mockImplementation(async () => {
      now += elapsed;
      if (cancelled) owner.abort();
      return refined;
    });
    expect(await refineSpeech(raw, allowed, model, owner.signal)).toEqual({
      outcome, text: outcome === "refined" ? refined.text : raw,
    });
  });

  it.each(["timeout", "cancel"])("aborts on %s even if the transport ignores cancellation", async reason => {
    vi.useFakeTimers();
    const call = vi.spyOn(api, "voiceRefine").mockImplementation(() => new Promise(() => {}));
    const owner = new AbortController();
    const result = refineSpeech(raw, allowed, model, owner.signal);
    if (reason === "cancel") owner.abort();
    else await vi.advanceTimersByTimeAsync(3000);
    expect(await result).toEqual({ outcome: reason === "cancel" ? "unavailable" : "timeout", text: raw });
    expect(call.mock.calls[0]![1].aborted).toBe(true);
  });

  it("corrects, undoes and discards only the selected range without clobbering edits", () => {
    const before = "Keep old text";
    const span = insertSpeech(before, raw, 5, 8);
    expect(span.value).toBe("Keep um check Orbyn text");
    const edited = replaceSpeech(span, span.value, { suggestion: refined.text })!;
    expect(edited.value).toBe("Keep Check Orbyn. text");
    expect(replaceSpeech(edited, edited.value, "undo")).toEqual(span);
    expect(replaceSpeech(edited, edited.value, "discard")?.value).toBe(before);
    expect(replaceSpeech(span, span.value + "!", { suggestion: refined.text })).toBeNull();
    const appended = insertSpeech(before, raw);
    expect(replaceSpeech(appended, appended.value, "discard")?.value).toBe(before);
  });
});
