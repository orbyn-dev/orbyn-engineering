import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../../../api/client";
import { useVoiceStore } from "../../state/voiceStore";
import { installFakeSpeechRec } from "../test-support";
import { mockSmartCapability, profile } from "./smartFixture";
import { useUi } from "../../../../product/state/ui";
import { useDictationStore } from "../../state/dictationStore";
import { readSmartPrefs, saveSmartPrefs } from "../../state/smartDictationPrefs";
import { useSmartDictation } from "../../ui/composer/useSmartDictation";
import { SpeechReview, type ReviewPhase } from "../../ui/composer/SpeechReview";

const ok = { outcome: "refined" as const, text: "Check login.", elapsed_ms: 1 };
const raw = "um check login";
function Editor({ id = "chat", engine = "orbyn-harness", model = "local:editor" }: {
  id?: string; engine?: string; model?: string;
}) {
  const field = useRef<HTMLTextAreaElement>(null);
  const caret = useRef<number | null>(null);
  const value = useUi(state => state.drafts[id] ?? "");
  const { insertDictatedTranscript, speechReview } = useSmartDictation({
    id, field, caret, project: "p", engine, model,
  });
  return <>
    <textarea ref={field} value={value} onChange={e => useUi.getState().setDraft(id, e.target.value)} />
    <button onClick={() => insertDictatedTranscript(raw)}>Insert</button>
    <button onClick={() => useDictationStore.getState().stopDictation(insertDictatedTranscript)}>Finish</button>
    {speechReview}
  </>;
}

function moveCaretToEnd() {
  const field = screen.getByRole("textbox") as HTMLTextAreaElement;
  field.setSelectionRange(field.value.length, field.value.length);
}

async function renderRecordedEditor() {
  const view = render(<Editor />);
  moveCaretToEnd();
  await act(async () => useDictationStore.setState({ active: true, threadId: "chat" }));
  act(() => useDictationStore.setState({ active: false, threadId: null }));
  return view;
}

function activateReview(label: string) {
  const button = screen.getByRole("button", { name: label });
  button.focus();
  fireEvent.click(button);
  expect(screen.getByRole("textbox")).toHaveFocus();
}

beforeEach(() => {
  mockSmartCapability();
  useUi.setState({ drafts: { chat: "Keep old text" } });
  saveSmartPrefs("p", { enabled: true, level: "balanced", model: null, consent: null, glossary: [] });
  vi.spyOn(api, "listHarnessProfiles").mockResolvedValue({ profiles: [profile] });
  vi.spyOn(api, "getEffectiveHarnessModel").mockResolvedValue({ scope: { kind: "global" }, effective: null });
  vi.spyOn(api, "startRun");
});

afterEach(() => {
  expect(api.startRun).not.toHaveBeenCalled();
  cleanup();
  useVoiceStore.getState().reset();
  useDictationStore.getState().reset();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  localStorage.clear();
});

it.each([2999, 3000, 3013])("checks the whole deadline before applying a ready response at %i ms", async elapsed => {
  let now = 100;
  vi.spyOn(performance, "now").mockImplementation(() => now);
  vi.mocked(api.voiceStatus).mockImplementation(async () => {
    now += 800;
    return { ready: true, engine: "os_native", listening: false, model_installed: true, capabilities: ["smart_dictation"] };
  });
  vi.spyOn(api, "voiceRefine").mockImplementation(async () => {
    now += elapsed - 800;
    return ok;
  });
  await renderRecordedEditor();
  await act(async () => { fireEvent.click(screen.getByText("Insert")); });
  expect(screen.getByRole("textbox")).toHaveValue("Keep old text " + (elapsed < 3000 ? ok.text : raw));
  if (elapsed >= 3000) {
    const review = screen.getByRole("region", { name: "Smart Dictation" });
    expect(within(review).getByText(/Correction timed out/)).toBeVisible();
  }
});

it.each(["legacy", "disabled", "offline"])("keeps a plain draft when %s without probing with speech", async mode => {
  const refine = vi.spyOn(api, "voiceRefine");
  if (mode === "legacy") vi.mocked(api.voiceStatus).mockResolvedValue({
    ready: true, engine: "os_native", listening: false, model_installed: true,
  });
  if (mode === "offline") vi.mocked(api.voiceStatus).mockRejectedValue(new Error("offline"));
  if (mode === "disabled") useVoiceStore.setState({ voiceEnabled: false });
  await renderRecordedEditor();
  await act(async () => { fireEvent.click(screen.getByText("Insert")); });
  expect(screen.getByRole("textbox")).toHaveValue("Keep old text " + raw);
  expect(screen.queryByLabelText("Smart Dictation")).toBeNull();
  expect(api.listHarnessProfiles).toHaveBeenCalledTimes(mode === "disabled" ? 0 : 1);
  expect(refine).not.toHaveBeenCalled();
});

it.each(["opt-in", "off-on", "model"])("keeps the recording raw after a mid-capture %s change", async change => {
  const refine = vi.spyOn(api, "voiceRefine").mockResolvedValue(ok);
  const prefs = readSmartPrefs("p");
  if (change === "opt-in") saveSmartPrefs("p", { ...prefs, enabled: false });
  render(<Editor />);
  await act(async () => useDictationStore.setState({ active: true, threadId: "chat" }));
  if (change === "off-on") saveSmartPrefs("p", { ...prefs, enabled: false });
  saveSmartPrefs("p", change === "model" ? { ...prefs, model: { profileId: "local", modelId: "editor" } } : prefs);
  act(() => useDictationStore.setState({ active: false, threadId: null }));
  await act(async () => { fireEvent.click(screen.getByText("Insert")); });
  expect(screen.getByRole("textbox")).toHaveValue("Keep old text " + raw);
  expect(api.listHarnessProfiles).toHaveBeenCalledTimes(change === "opt-in" ? 0 : 1);
  expect(refine).not.toHaveBeenCalled();
});

it.each(["engine", "model", "away and back", "final recognition", "remount"])(
  "keeps raw speech without consulting profiles after inherited route change or missing start: %s", async change => {
    const refine = vi.spyOn(api, "voiceRefine").mockResolvedValue(ok);
    const effective = vi.mocked(api.getEffectiveHarnessModel);
    const view = render(<Editor />);
    moveCaretToEnd();
    if (change === "remount") view.unmount();
    vi.stubGlobal("SpeechRecognition", undefined);
    const recs = installFakeSpeechRec({ delayed: true });
    useVoiceStore.setState({ modelReady: false });
    act(() => useDictationStore.getState().startDictation("chat"));
    if (change === "remount") render(<Editor />);
    const finish = () => fireEvent.click(screen.getByText("Finish"));
    if (change === "final recognition") finish();
    if (change === "engine") view.rerender(<Editor engine="other" />);
    else if (change !== "remount") view.rerender(<Editor model="local:other" />);
    if (change === "away and back") view.rerender(<Editor />);
    if (change !== "final recognition") finish();
    expect(recs[0]!.stop).toHaveBeenCalledOnce();
    await act(async () => {
      recs[0]!.onresult?.({ results: [{ 0: { transcript: raw } }] });
      recs[0]!.onend?.();
    });
    expect(api.listHarnessProfiles).toHaveBeenCalledTimes(change === "remount" ? 0 : 1);
    expect(screen.getByRole("textbox")).toHaveValue("Keep old text " + raw);
    expect(effective).toHaveBeenCalledTimes(change === "remount" ? 0 : 1);
    expect(refine).not.toHaveBeenCalled();
  },
);

it("keeps the explicitly selected correction model when the chat route changes", async () => {
  saveSmartPrefs("p", { ...readSmartPrefs("p"), model: { profileId: "local", modelId: "editor" } });
  const refine = vi.spyOn(api, "voiceRefine").mockResolvedValue(ok);
  const view = render(<Editor />);
  moveCaretToEnd();
  await act(async () => useDictationStore.setState({ active: true, threadId: "chat" }));
  view.rerender(<Editor model="local:other" />);
  act(() => useDictationStore.setState({ active: false, threadId: null }));
  await act(async () => { fireEvent.click(screen.getByText("Insert")); });
  expect(refine).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    profile_id: "local", model_id: "editor", text: raw,
  }), expect.any(AbortSignal));
});

it("corrects a selection, compares and restores without touching surrounding text", async () => {
  const request = vi.spyOn(api, "voiceRefine").mockResolvedValue(ok);
  render(<Editor />);
  const field = screen.getByRole("textbox") as HTMLTextAreaElement;
  field.setSelectionRange(5, 8);
  await act(async () => useDictationStore.setState({ active: true, threadId: "chat" }));
  act(() => useDictationStore.setState({ active: false, threadId: null }));
  fireEvent.click(screen.getByText("Insert"));
  expect(field).toHaveValue("Keep um check login text");
  fireEvent.click(await screen.findByText("Compare"));
  expect(screen.getByText(raw)).toBeVisible();
  expect(field).toHaveValue("Keep Check login. text");
  expect(request).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    profile_id: "local", model_id: "editor", allow_remote: false, text: raw,
  }), expect.any(AbortSignal));
  activateReview("Undo correction");
  expect(field).toHaveValue("Keep um check login text");
  activateReview("Discard");
  expect(field).toHaveValue("Keep old text");
});

it("returns focus when correction removes Stop and announces only the result", async () => {
  let finish!: (value: typeof ok) => void;
  vi.spyOn(api, "voiceRefine").mockImplementation(() => new Promise(resolve => { finish = resolve; }));
  await renderRecordedEditor();
  fireEvent.click(screen.getByText("Insert"));
  const stop = await screen.findByText("Stop correction");
  stop.focus();
  const status = screen.getByRole("status");
  expect(status).toHaveTextContent("Correcting draft…");
  await act(async () => finish(ok));
  expect(screen.getByRole("textbox")).toHaveFocus();
  expect(screen.getByRole("status")).toBe(status);
  expect(status.textContent).toBe("Smart Dictation · Undo correction");
});

it("drops a stale selection when the user edits during capture", async () => {
  vi.spyOn(api, "voiceRefine").mockResolvedValue(ok);
  render(<Editor />);
  const field = screen.getByRole("textbox") as HTMLTextAreaElement;
  field.setSelectionRange(5, 8);
  await act(async () => useDictationStore.setState({ active: true, threadId: "chat" }));
  fireEvent.change(field, { target: { value: "Keep newer text" } });
  act(() => useDictationStore.setState({ active: false, threadId: null }));
  fireEvent.click(screen.getByText("Insert"));
  expect(await screen.findByText("Compare")).toBeVisible();
  expect(field).toHaveValue("Keep newer text Check login.");
  fireEvent.click(screen.getByText("Discard"));
  expect(field).toHaveValue("Keep newer text");
});

it.each(["edit", "stop", "switch", "clear"])("does not apply stale results after %s", async action => {
  let finish!: (value: typeof ok) => void;
  const request = vi.spyOn(api, "voiceRefine").mockImplementation(() => new Promise(resolve => { finish = resolve; }));
  const view = await renderRecordedEditor();
  fireEvent.click(screen.getByText("Insert"));
  await waitFor(() => expect(request).toHaveBeenCalledOnce());
  if (action === "edit") fireEvent.change(screen.getByRole("textbox"), { target: { value: "new" } });
  if (action === "stop") activateReview("Stop correction");
  if (action === "switch") view.rerender(<Editor id="elsewhere" />);
  if (action === "clear") act(() => useUi.getState().setDraft("chat", ""));
  await act(async () => finish(ok));
  if (action === "edit") {
    expect(screen.getByText("Copy suggestion")).toBeVisible();
    expect(screen.getByRole("textbox")).toHaveValue("new");
    expect(screen.getByRole("status").textContent).toBe("Draft changed · Suggestion");
    activateReview("Dismiss");
  } else {
    expect(request.mock.calls[0]![1].aborted).toBe(true);
    expect(screen.getByRole("textbox")).toHaveValue(action === "stop" ? "Keep old text " + raw : "");
  }
});

it("retries an unavailable correction without reinserting the transcript", async () => {
  vi.spyOn(api, "voiceRefine").mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce(ok);
  await renderRecordedEditor();
  fireEvent.click(screen.getByText("Insert"));
  await screen.findByText("Try again");
  activateReview("Try again");
  expect(await screen.findByText("Compare")).toBeVisible();
  expect(screen.getByRole("textbox")).toHaveValue("Keep old text Check login.");
});

it.each(["disable", "off-on", "remote consent", "storage", "delayed event", "clear storage", "denied save", "level"])(
  "keeps the unsent draft and drops delayed Smart responses after %s", async mode => {
    let finish!: (value: typeof ok) => void;
    const request = vi.spyOn(api, "voiceRefine").mockImplementation(() => new Promise(resolve => { finish = resolve; }));
    const prefs = readSmartPrefs("p");
    if (mode === "remote consent") {
      const route = "https://editor.example/v1";
      vi.mocked(api.listHarnessProfiles).mockResolvedValue({ profiles: [{
        ...profile, normalized_route: route, auth_mode: "bearer_key", is_local_loopback: false, has_credential: true,
      }] });
      saveSmartPrefs("p", { ...prefs, consent: JSON.stringify(["local", 2, "editor", route]) });
    }
    await renderRecordedEditor();
    fireEvent.click(screen.getByText("Insert"));
    await waitFor(() => expect(request).toHaveBeenCalledOnce());
    const key = "orbyn.voice.smart.v1.p";
    const field = screen.getByRole("textbox");
    const expected = "Keep old text " + raw + (mode === "storage" ? " plus my edits" : "");
    if (mode === "storage") fireEvent.change(field, { target: { value: expected } });
    act(() => {
      if (mode === "storage" || mode === "clear storage") {
        localStorage.removeItem(key);
        window.dispatchEvent(new StorageEvent("storage", { key: mode === "storage" ? key : null }));
      } else if (mode === "delayed event") {
        // The other tab switched off and back on before the storage events arrived.
        localStorage.setItem(key, JSON.stringify({ ...prefs, revision: [1, 2, 3, 4] }));
      } else if (mode === "denied save") {
        vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("full"); });
        vi.spyOn(Storage.prototype, "removeItem").mockImplementation(() => { throw new Error("blocked"); });
        expect(saveSmartPrefs("p", { ...prefs, enabled: false })).toBe(false);
      } else if (mode === "level") {
        saveSmartPrefs("p", { ...prefs, level: "advanced" });
      } else if (mode === "remote consent") {
        expect(request.mock.calls[0]![0].allow_remote).toBe(true);
        saveSmartPrefs("p", { ...prefs, consent: null });
      } else {
        saveSmartPrefs("p", { ...prefs, enabled: false });
        if (mode === "off-on") saveSmartPrefs("p", prefs);
      }
    });
    if (mode !== "delayed event") expect(request.mock.calls[0]![1].aborted).toBe(true);
    await act(async () => finish(ok));
    expect(field).toHaveValue(expected);
    expect(screen.queryByLabelText("Smart Dictation")).toBeNull();
  },
);

it("keeps the current correction when another project's settings change", async () => {
  let finish!: (value: typeof ok) => void;
  const request = vi.spyOn(api, "voiceRefine").mockImplementation(() => new Promise(resolve => { finish = resolve; }));
  await renderRecordedEditor();
  fireEvent.click(screen.getByText("Insert"));
  await waitFor(() => expect(request).toHaveBeenCalledOnce());
  saveSmartPrefs("other", { ...readSmartPrefs("p"), enabled: false });
  await act(async () => finish(ok));
  expect(screen.getByRole("textbox")).toHaveValue("Keep old text Check login.");
});

it.each(["unchanged", "profile", "model", "revision", "missing", "offline", "late", "retry"])(
  "binds delayed recognition to the project default at capture: %s", async change => {
    const refine = vi.spyOn(api, "voiceRefine").mockResolvedValue(ok);
    const other = { ...profile, profile_id: "other" };
    const available = { ...profile, allowed_models: ["editor", "new"] };
    vi.mocked(api.listHarnessProfiles).mockResolvedValue({ profiles: [available, other] });
    const scope = { kind: "project" as const, project_id: "p" };
    const original = {
      ...profile, source_scope: scope, profile_name: profile.name,
    };
    let selected = original;
    const lookup = vi.mocked(api.getEffectiveHarnessModel).mockImplementation(async () => ({
      scope, effective: selected,
    }));
    let finishLookup: (() => void) | undefined;
    if (change === "offline") lookup.mockRejectedValueOnce(new Error("offline"));
    if (change === "missing") lookup.mockResolvedValueOnce({ scope, effective: null });
    if (change === "late") lookup.mockImplementationOnce(() => new Promise(resolve => {
      finishLookup = () => resolve({ scope, effective: selected });
    }));
    if (change === "retry") refine.mockRejectedValueOnce(new Error("busy"));
    const recs = installFakeSpeechRec({ delayed: true });
    useVoiceStore.setState({ modelReady: false });
    render(<Editor model="" />);
    moveCaretToEnd();
    await act(async () => useDictationStore.getState().startDictation("chat"));
    expect(lookup).toHaveBeenCalledExactlyOnceWith({ project_id: "p" }, expect.any(AbortSignal));
    fireEvent.click(screen.getByText("Finish"));
    if (change === "profile") selected = { ...original, profile_id: other.profile_id };
    if (change === "model") selected = { ...original, model_id: "new" };
    if (change === "revision") {
      selected = { ...original, revision: 3 };
      vi.mocked(api.listHarnessProfiles).mockResolvedValue({ profiles: [{ ...available, revision: 3 }] });
    }
    await act(async () => {
      recs[0]!.onresult?.({ results: [{ 0: { transcript: raw } }] });
      recs[0]!.onend?.();
      finishLookup?.();
    });
    if (change === "retry") {
      selected = { ...original, profile_id: other.profile_id };
      await act(async () => { fireEvent.click(screen.getByText("Try again")); });
    }
    expect(refine).toHaveBeenCalledTimes(change === "unchanged" || change === "retry" ? 1 : 0);
    expect(screen.getByRole("textbox")).toHaveValue("Keep old text " + (change === "unchanged" ? ok.text : raw));
  },
);

it.each(["tag", "added prefix", "ambiguous", "chat revision", "saved revision", "unverified", "late", "disabled"])(
  "pins the verified recording profile for %s", async change => {
    const refine = vi.spyOn(api, "voiceRefine").mockResolvedValue(ok);
    const tag = "qwen2.5-coder:7b";
    const local = { ...profile, allowed_models: ["editor", tag] };
    const prefix = { ...profile, profile_id: "qwen2.5-coder", allowed_models: ["7b"] };
    const scope = { kind: "project" as const, project_id: "p" };
    const lookup = vi.mocked(api.getEffectiveHarnessModel).mockResolvedValue({
      scope, effective: { ...local, source_scope: scope, profile_name: local.name },
    });
    if (change === "saved revision") saveSmartPrefs("p", {
      ...readSmartPrefs("p"), model: { profileId: "local", modelId: "editor" },
    });
    if (change === "disabled") saveSmartPrefs("p", { ...readSmartPrefs("p"), enabled: false });
    const profiles = vi.mocked(api.listHarnessProfiles).mockResolvedValue({ profiles: [local] });
    if (change === "unverified") profiles.mockResolvedValueOnce({ profiles: [{ ...local, verification: "configured" }] });
    if (change === "ambiguous") profiles.mockResolvedValue({ profiles: [local, prefix, { ...prefix }] });
    let complete: (() => void) | undefined;
    if (change === "late") profiles.mockImplementationOnce(() => new Promise(resolve => {
      complete = () => resolve({ profiles: [local] });
    }));
    render(<Editor model={change.endsWith("revision") || change === "unverified" ? "local:editor" : tag} />);
    moveCaretToEnd();
    await act(async () => useDictationStore.setState({ active: true, threadId: "chat" }));
    if (change === "added prefix") profiles.mockResolvedValue({ profiles: [local, prefix] });
    if (change.endsWith("revision")) profiles.mockResolvedValue({ profiles: [{ ...local, revision: 3 }] });
    act(() => useDictationStore.setState({ active: false, threadId: null }));
    await act(async () => { fireEvent.click(screen.getByText("Insert")); complete?.(); });
    if (change === "disabled") {
      expect(profiles).not.toHaveBeenCalled();
      expect(lookup).not.toHaveBeenCalled();
    }
    if (change === "saved revision") expect(lookup).not.toHaveBeenCalled();
    if (change === "tag") {
      expect(refine).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
        profile_id: "local", model_id: tag, text: raw,
      }), expect.any(AbortSignal));
    } else {
      expect(refine).not.toHaveBeenCalled();
      expect(screen.getByRole("textbox")).toHaveValue("Keep old text " + raw);
    }
  },
);

function MountedSpeechReview({ phase, suggestion = ok.text }: { phase: ReviewPhase; suggestion?: string }) {
  const field = useRef<HTMLTextAreaElement>(null);
  return <>
    <textarea ref={field} aria-label="Draft" />
    <button type="button">Outside control</button>
    <SpeechReview field={field} phase={phase} original={raw} suggestion={suggestion} act={vi.fn()} />
  </>;
}

it("moves focus to the new phase primary action when phase transitions while mounted", () => {
  const view = render(<MountedSpeechReview phase="pending" />);
  const stop = screen.getByRole("button", { name: "Stop correction" });
  stop.focus();
  expect(stop).toHaveFocus();

  view.rerender(<MountedSpeechReview phase="review" />);
  expect(screen.getByRole("button", { name: "Compare" })).toHaveFocus();
  expect(document.activeElement).not.toBe(document.body);

  view.rerender(<MountedSpeechReview phase="timeout" />);
  expect(screen.getByRole("button", { name: "Try again" })).toHaveFocus();

  view.rerender(<MountedSpeechReview phase="conflict" />);
  expect(screen.getByRole("button", { name: "Copy suggestion" })).toHaveFocus();

  view.rerender(<MountedSpeechReview phase="original" />);
  expect(screen.getByRole("button", { name: "Discard" })).toHaveFocus();
});

it("does not steal focus on phase transitions when focus moved outside SpeechReview", () => {
  const view = render(<MountedSpeechReview phase="pending" />);
  const outside = screen.getByRole("button", { name: "Outside control" });
  outside.focus();
  expect(outside).toHaveFocus();

  view.rerender(<MountedSpeechReview phase="review" />);
  expect(outside).toHaveFocus();

  view.rerender(<MountedSpeechReview phase="unavailable" />);
  expect(outside).toHaveFocus();

  view.rerender(<MountedSpeechReview phase="conflict" />);
  expect(outside).toHaveFocus();
});

it("resets compare and copyStatus across phase transitions while mounted", async () => {
  const originalClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText },
  });
  try {
    const view = render(<MountedSpeechReview phase="review" />);
    fireEvent.click(screen.getByRole("button", { name: "Compare" }));
    expect(screen.getByText(raw)).toBeVisible();
    expect(screen.getByRole("button", { name: "Hide original" })).toHaveAttribute("aria-expanded", "true");

    view.rerender(<MountedSpeechReview phase="original" />);
    expect(screen.queryByText(raw)).toBeNull();

    view.rerender(<MountedSpeechReview phase="review" />);
    expect(screen.queryByText(raw)).toBeNull();
    expect(screen.getByRole("button", { name: "Compare" })).toHaveAttribute("aria-expanded", "false");

    view.rerender(<MountedSpeechReview phase="conflict" />);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Copy suggestion" }));
    });
    expect(writeText).toHaveBeenCalledExactlyOnceWith(ok.text);
    expect(screen.getByText("Copied")).toBeVisible();

    view.rerender(<MountedSpeechReview phase="review" />);
    expect(screen.queryByText("Copied")).toBeNull();

    view.rerender(<MountedSpeechReview phase="conflict" />);
    expect(screen.queryByText("Copied")).toBeNull();
  } finally {
    if (originalClipboard) Object.defineProperty(navigator, "clipboard", originalClipboard);
    else delete (navigator as { clipboard?: unknown }).clipboard;
  }
});

it("ignores deferred copy results after a conflict -> review -> conflict ABA transition", async () => {
  const originalClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  let resolveCopy!: () => void;
  let rejectCopy!: (error: Error) => void;
  const writeText = vi.fn()
    .mockImplementationOnce(() => new Promise<void>(resolve => { resolveCopy = resolve; }))
    .mockImplementationOnce(() => new Promise<void>((_, reject) => { rejectCopy = reject; }));
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText },
  });
  try {
    const view = render(<MountedSpeechReview phase="conflict" />);
    fireEvent.click(screen.getByRole("button", { name: "Copy suggestion" }));

    view.rerender(<MountedSpeechReview phase="review" />);
    view.rerender(<MountedSpeechReview phase="conflict" />);
    await act(async () => { resolveCopy(); });
    expect(screen.queryByText("Copied")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Copy suggestion" }));
    view.rerender(<MountedSpeechReview phase="review" />);
    view.rerender(<MountedSpeechReview phase="conflict" />);
    await act(async () => { rejectCopy(new Error("denied")); });
    expect(screen.queryByText("Select the suggestion to copy it.")).toBeNull();
  } finally {
    if (originalClipboard) Object.defineProperty(navigator, "clipboard", originalClipboard);
    else delete (navigator as { clipboard?: unknown }).clipboard;
  }
});

it.each(["Settings", "Discard"])("preserves focus on still-mounted %s button across phase transitions", label => {
  const view = render(<MountedSpeechReview phase="pending" />);
  const button = screen.getByRole("button", { name: label });
  button.focus();
  expect(button).toHaveFocus();

  view.rerender(<MountedSpeechReview phase="review" />);
  expect(button).toHaveFocus();

  view.rerender(<MountedSpeechReview phase="timeout" />);
  expect(button).toHaveFocus();
});

it("does not hijack focus from document.body when SpeechReview was never focused", () => {
  const view = render(<MountedSpeechReview phase="pending" />);
  expect(document.activeElement).toBe(document.body);

  view.rerender(<MountedSpeechReview phase="review" />);
  expect(document.activeElement).toBe(document.body);

  view.rerender(<MountedSpeechReview phase="timeout" />);
  expect(document.activeElement).toBe(document.body);
});
