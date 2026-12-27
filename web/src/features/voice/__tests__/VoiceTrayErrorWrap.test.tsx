import { readFileSync } from "node:fs";
import { join } from "node:path";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { useVoiceStore } from "../state/voiceStore";
import { ComposerVoiceTray } from "../ui/composer/ComposerVoiceControls";

describe("UX-444 voice tray error wrapping", () => {
  beforeEach(() => {
    useVoiceStore.getState().reset();
  });

  afterEach(() => {
    cleanup();
    useVoiceStore.getState().reset();
  });

  it("allows .voice-tray-error to wrap cleanly without truncating the unavailability reason", () => {
    const reason = "Speech recognition needs setup. Open Settings → Plugins → Streaming Voice to enable Apple Speech Recognition or install a local model.";
    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: false,
      activeThreadId: "t-err",
      error: reason,
    });

    render(<ComposerVoiceTray threadId="t-err" />);
    const alert = screen.getByRole("alert");
    expect(alert).toHaveClass("voice-tray-caption", "voice-tray-error");
    expect(alert).toHaveTextContent(reason);
    expect(screen.getByRole("button", { name: "Dismiss" })).toBeVisible();

    const css = readFileSync(join(import.meta.dirname, "../ui/voice.css"), "utf8");
    expect(css).toMatch(/\.voice-tray-error\s*\{[^}]*white-space:\s*normal;/);
    expect(css).toMatch(/\.voice-tray-error\s*\{[^}]*overflow-wrap:\s*anywhere;/);
  });
});
