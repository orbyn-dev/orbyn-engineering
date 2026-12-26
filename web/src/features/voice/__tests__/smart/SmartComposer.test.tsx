import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../../../api/client";
import { useVoiceStore } from "../../state/voiceStore";
import { mockSmartCapability, profile } from "./smartFixture";
import { useUi } from "../../../../product/state/ui";
import { useDictationStore } from "../../state/dictationStore";
import { saveSmartPrefs } from "../../state/smartDictationPrefs";
import { useSmartDictation } from "../../ui/composer/useSmartDictation";

const ok = { outcome: "refined" as const, text: "Check login.", elapsed_ms: 1 };
const raw = "um check login";
function Editor({ id = "chat" }: { id?: string }) {
  const field = useRef<HTMLTextAreaElement>(null);
  const caret = useRef<number | null>(null);
  const value = useUi(state => state.drafts[id] ?? "");
  const { insertDictatedTranscript, speechReview } = useSmartDictation({
    id, field, caret, project: "p", engine: "orbyn-harness", model: "local:editor",
  });
  return <>
    <textarea ref={field} value={value} onChange={e => useUi.getState().setDraft(id, e.target.value)} />
    <button onClick={() => insertDictatedTranscript(raw)}>Insert</button>
    {speechReview}
  </>;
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
  vi.restoreAllMocks();
  localStorage.clear();
});

it.each(["legacy", "disabled", "offline"])("keeps a plain draft when %s without probing with speech", async mode => {
  const refine = vi.spyOn(api, "voiceRefine");
  if (mode === "legacy") vi.mocked(api.voiceStatus).mockResolvedValue({
    ready: true, engine: "os_native", listening: false, model_installed: true,
  });
  if (mode === "offline") vi.mocked(api.voiceStatus).mockRejectedValue(new Error("offline"));
  if (mode === "disabled") useVoiceStore.setState({ voiceEnabled: false });
  render(<Editor />);
  await act(async () => { fireEvent.click(screen.getByText("Insert")); });
  expect(screen.getByRole("textbox")).toHaveValue("Keep old text " + raw);
  expect(screen.queryByLabelText("Smart Dictation")).toBeNull();
  expect(api.listHarnessProfiles).not.toHaveBeenCalled();
  expect(refine).not.toHaveBeenCalled();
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
  fireEvent.click(screen.getByText("Undo correction"));
  expect(field).toHaveValue("Keep um check login text");
  fireEvent.click(screen.getByText("Discard"));
  expect(field).toHaveValue("Keep old text");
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
  const view = render(<Editor />);
  fireEvent.click(screen.getByText("Insert"));
  await waitFor(() => expect(request).toHaveBeenCalledOnce());
  if (action === "edit") fireEvent.change(screen.getByRole("textbox"), { target: { value: "new" } });
  if (action === "stop") fireEvent.click(screen.getByText("Stop correction"));
  if (action === "switch") view.rerender(<Editor id="elsewhere" />);
  if (action === "clear") act(() => useUi.getState().setDraft("chat", ""));
  await act(async () => finish(ok));
  if (action === "edit") {
    expect(screen.getByText("Copy suggestion")).toBeVisible();
    expect(screen.getByRole("textbox")).toHaveValue("new");
  } else {
    expect(request.mock.calls[0]![1].aborted).toBe(true);
    expect(screen.getByRole("textbox")).toHaveValue(action === "stop" ? "Keep old text " + raw : "");
  }
});

it("retries an unavailable correction without reinserting the transcript", async () => {
  vi.spyOn(api, "voiceRefine").mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce(ok);
  render(<Editor />);
  fireEvent.click(screen.getByText("Insert"));
  fireEvent.click(await screen.findByText("Try again"));
  expect(await screen.findByText("Compare")).toBeVisible();
  expect(screen.getByRole("textbox")).toHaveValue("Keep old text Check login.");
});
