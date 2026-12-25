import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { installMockFetch } from "../../../test-support";
import { SettingsScopeProvider } from "../../settings/rows/SettingsScopeContext";
import { ChatSection } from "../../settings/sections/ChatSection";
import { searchSettings } from "../../settings/settingsSearch";

beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
});

describe("Settings › Chat & Threads › Context controls", () => {
  it("keeps wired Recover context automatically under Advanced and omits unwired handoff token budget and auto-rotate controls", async () => {
    const user = userEvent.setup();
    render(
      <SettingsScopeProvider section="chat">
        <ChatSection />
      </SettingsScopeProvider>,
    );

    await user.click(screen.getByRole("button", { name: "Advanced" }));
    expect(await screen.findByRole("switch", { name: "Recover context automatically" })).toBeVisible();
    expect(screen.queryByRole("spinbutton", { name: "Handoff token budget" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Handoff token budget preset" })).toBeNull();
    expect(screen.queryByRole("switch", { name: "Auto-rotate session when context is full" })).toBeNull();

    expect(searchSettings("Handoff token budget", true)).toEqual([]);
    expect(searchSettings("Auto-rotate session when context is full", true)).toEqual([]);
    expect(searchSettings("Recover context", true).map((item) => item.id)).toContain("chat-recover-context");
  });
});
