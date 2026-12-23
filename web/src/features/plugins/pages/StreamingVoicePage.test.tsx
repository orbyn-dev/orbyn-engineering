import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch } from "../../../test-support";
import { useLiveVoiceCallStore } from "../../voice";
import { PluginsPage } from "../PluginsPage";
import { resetPluginsStore, usePluginsStore } from "../state/pluginsStore";

describe("StreamingVoicePage full-duplex live voice settings", () => {
  beforeEach(() => {
    resetPluginsStore();
    useLiveVoiceCallStore.getState().reset();
    installMockFetch();
  });

  afterEach(() => {
    cleanup();
    resetPluginsStore();
    useLiveVoiceCallStore.getState().reset();
    vi.restoreAllMocks();
  });

  it("renders Live provider selector, Settings → Providers status link, and curated 2-column Voice Picker", async () => {
    const user = userEvent.setup();
    render(<PluginsPage plugin="streaming_voice" />);

    expect(await screen.findByRole("heading", { name: "Streaming Voice" })).toBeVisible();
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());

    expect(screen.getByRole("link", { name: "Settings → Providers" })).toHaveAttribute(
      "href",
      "#/settings/providers",
    );
    await user.click(screen.getByRole("button", { name: "Live provider" }));
    await user.click(screen.getByRole("option", { name: /OpenAI Realtime/ }));
    await waitFor(() =>
      expect(usePluginsStore.getState().overview?.voice.live_provider).toBe("openai_realtime"),
    );
    expect(await screen.findByText("API key needed")).toBeVisible();
    expect(screen.queryByText("Key configured")).toBeNull();

    expect(screen.getByRole("slider", { name: "Voice speed" })).toBeVisible();
    expect(screen.getByRole("combobox", { name: "Voice language" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Preview Sage" })).toBeVisible();
  });
});
