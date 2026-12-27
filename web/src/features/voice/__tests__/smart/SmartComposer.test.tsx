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

function renderRecordedEditor() {
  const view = render(<Editor />);
  moveCaretToEnd();
  act(() => useDictationStore.setState({ active: true, threadId: "chat" }));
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
  renderRecordedEditor();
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
  renderRecordedEditor();
  await act(async () => { fireEvent.click(screen.getByText("Insert")); });
  expect(screen.getByRole("textbox")).toHaveValue("Keep old text " + raw);
  expect(screen.queryByLabelText("Smart Dictation")).toBeNull();
  expect(api.listHarnessProfiles).not.toHaveBeenCalled();
  expect(refine).not.toHaveBeenCalled();
});

it.each(["opt-in", "off-on", "model"])("keeps the recording raw after a mid-capture %s change", async change => {
  const refine = vi.spyOn(api, "voiceRefine").mockResolvedValue(ok);
  const prefs = readSmartPrefs("p");
  if (change === "opt-in") saveSmartPrefs("p", { ...prefs, enabled: false });
  render(<Editor />);
  act(() => useDictationStore.setState({ active: true, threadId: "chat" }));
  if (change === "off-on") saveSmartPrefs("p", { ...prefs, enabled: false });
  saveSmartPrefs("p", change === "model" ? { ...prefs, model: { profileId: "local", modelId: "editor" } } : prefs);
  act(() => useDictationStore.setState({ active: false, threadId: null }));
  await act(async () => { fireEvent.click(screen.getByText("Insert")); });
  expect(screen.getByRole("textbox")).toHaveValue("Keep old text " + raw);
  expect(api.listHarnessProfiles).not.toHaveBeenCalled();
  expect(refine).not.toHaveBeenCalled();
});

it.each(["engine", "model", "away and back", "final recognition", "remount"])(
  "keeps raw speech without consulting profiles after inherited route change or missing start: %s", async change => {
    const refine = vi.spyOn(api, "voiceRefine").mockResolvedValue(ok);
    const effective = vi.spyOn(api, "getEffectiveHarnessModel").mockRejectedValue(new Error("unexpected lookup"));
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
    expect(api.listHarnessProfiles).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox")).toHaveValue("Keep old text " + raw);
    expect(effective).not.toHaveBeenCalled();
    expect(refine).not.toHaveBeenCalled();
  },
);

it("keeps the explicitly selected correction model when the chat route changes", async () => {
  saveSmartPrefs("p", { ...readSmartPrefs("p"), model: { profileId: "local", modelId: "editor" } });
  const refine = vi.spyOn(api, "voiceRefine").mockResolvedValue(ok);
  const view = render(<Editor />);
  moveCaretToEnd();
  act(() => useDictationStore.setState({ active: true, threadId: "chat" }));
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
  act(() => useDictationStore.setState({ active: true, threadId: "chat" }));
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
  renderRecordedEditor();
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
  act(() => useDictationStore.setState({ active: true, threadId: "chat" }));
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
  const view = renderRecordedEditor();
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
  renderRecordedEditor();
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
    renderRecordedEditor();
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
  renderRecordedEditor();
  fireEvent.click(screen.getByText("Insert"));
  await waitFor(() => expect(request).toHaveBeenCalledOnce());
  saveSmartPrefs("other", { ...readSmartPrefs("p"), enabled: false });
  await act(async () => finish(ok));
  expect(screen.getByRole("textbox")).toHaveValue("Keep old text Check login.");
});
