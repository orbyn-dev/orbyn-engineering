import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { VoiceModelDownloadResponse, VoiceModelPacksResponse } from "../../../api/types";
import { VoiceModelPacksSection } from "./VoiceModelPacksSection";

const twoPacks: VoiceModelPacksResponse = {
  active_turn_detector: "heuristic",
  packs: [
    {
      id: "smart-turn-v3-int8",
      name: "Smart Turn v3",
      description: "On-device turn detector.",
      approx_size_mb: 42,
      size_bytes: 42_000_000,
      required: false,
      installed: false,
    },
    {
      id: "whisper-tiny",
      name: "Whisper Tiny",
      description: "Fast offline transcription.",
      approx_size_mb: 75,
      size_bytes: 75_000_000,
      required: false,
      installed: false,
    },
  ],
};

describe("VoiceModelPacksSection", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("syncs busy aria-label and restores focus to the next pack button, then the page title", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "voiceModels").mockResolvedValue(twoPacks);
    let resolveFirst!: (res: VoiceModelDownloadResponse) => void;
    const downloadSpy = vi.spyOn(api, "downloadVoiceModel");
    downloadSpy.mockImplementationOnce(() => new Promise((resolve) => { resolveFirst = resolve; }));

    render(
      <>
        <h1 data-page-title tabIndex={-1}>Voice</h1>
        <VoiceModelPacksSection />
      </>,
    );

    const firstBtn = await screen.findByRole("button", { name: "Download Smart Turn v3 (~42 MB)" });
    firstBtn.focus();
    await user.click(firstBtn);

    const busyBtn = await screen.findByRole("button", { name: "Downloading… Smart Turn v3 (~42 MB)" });
    expect(busyBtn).toBeDisabled();

    resolveFirst({
      ok: true,
      pack_id: "smart-turn-v3-int8",
      installed: true,
      bytes_downloaded: 42_000_000,
      active_turn_detector: "smart_turn_v3_onnx",
      packs: twoPacks.packs.map((p) => (p.id === "smart-turn-v3-int8" ? { ...p, installed: true } : p)),
    });

    const secondBtn = await screen.findByRole("button", { name: "Download Whisper Tiny (~75 MB)" });
    await waitFor(() => expect(document.activeElement).toBe(secondBtn));

    // On error while disabled dropped focus to body, restore focus to the re-enabled button.
    let rejectSecond!: (err: Error) => void;
    downloadSpy.mockImplementationOnce(() => new Promise((_, reject) => { rejectSecond = reject; }));
    await user.click(secondBtn);
    secondBtn.blur();
    rejectSecond(new Error("Network error"));
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Network error"));
    await waitFor(() => expect(document.activeElement).toBe(secondBtn));

    downloadSpy.mockResolvedValueOnce({
      ok: true,
      pack_id: "whisper-tiny",
      installed: true,
      bytes_downloaded: 75_000_000,
      active_turn_detector: "smart_turn_v3_onnx",
      packs: twoPacks.packs.map((p) => ({ ...p, installed: true })),
    });
    await user.click(secondBtn);

    const pageTitle = screen.getByRole("heading", { name: "Voice" });
    await waitFor(() => expect(document.activeElement).toBe(pageTitle));
  });
});
