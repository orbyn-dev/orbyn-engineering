import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { isMacClient } from "../../../lib/platform";
import { setActiveKeybindingRules } from "../../../product/shell/shortcuts";
import { useDictationStore } from "../state/dictationStore";
import { ComposerDictateButton } from "../ui/composer/ComposerDictationControls";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  setActiveKeybindingRules(null);
});

it("leaves typing, paste, Escape and IME processing to the draft until an explicit dictation shortcut", async () => {
  const user = userEvent.setup();
  const invoke = vi.fn();
  vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
  const start = vi.spyOn(useDictationStore.getState(), "startDictation").mockImplementation(() => {});
  setActiveKeybindingRules(null);
  render(<div className="composer">
    <textarea aria-label="Draft" />
    <ComposerDictateButton threadId="draft" onInsertTranscript={vi.fn()} />
  </div>);
  const draft = screen.getByRole("textbox");
  await user.type(draft, "Synthetic ");
  await user.paste("draft");
  await user.keyboard("{Escape}");
  const shortcut = { key: "d", code: "KeyD", metaKey: isMacClient(), ctrlKey: !isMacClient() };
  for (const event of [{ isComposing: true }, { isComposing: false, keyCode: 229 }]) {
    expect(fireEvent.keyDown(draft, { ...shortcut, ...event })).toBe(true);
    fireEvent.keyUp(draft, shortcut);
  }
  expect(draft).toHaveValue("Synthetic draft");
  expect(start).not.toHaveBeenCalled();
  expect(invoke).not.toHaveBeenCalled();
  fireEvent.keyDown(draft, shortcut);
  fireEvent.keyUp(draft, shortcut);
  expect(start).toHaveBeenCalledExactlyOnceWith("draft", "toggle");
});
