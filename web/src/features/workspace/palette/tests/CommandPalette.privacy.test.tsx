import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getScreenSharePrivacy, setScreenSharePrivacy } from "../../../../lib/privacy/screenSharePrivacy";
import { useUi } from "../../../../product/state/ui";
import { installMockFetch } from "../../../../test-support";
import { CommandPalette } from "../CommandPalette";

beforeEach(() => {
  installMockFetch();
  window.location.hash = "#/";
  window.localStorage.clear();
  setScreenSharePrivacy(false);
  useUi.setState({ toasts: [] });
});

afterEach(() => {
  cleanup();
  window.localStorage.clear();
  setScreenSharePrivacy(false);
  vi.restoreAllMocks();
});

describe("CommandPalette screen-sharing privacy mode", () => {
  it("exposes aria-pressed on the privacy toggle command and updates state on selection", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    const { unmount } = render(<CommandPalette start="root" onClose={onClose} />);

    const offBtn = await screen.findByRole("button", { name: /Turn on screen-sharing privacy mode/i });
    expect(offBtn).toHaveAttribute("aria-pressed", "false");

    await user.click(offBtn);
    expect(getScreenSharePrivacy()).toBe(true);
    expect(onClose).toHaveBeenCalledTimes(1);
    unmount();

    render(<CommandPalette start="root" onClose={onClose} />);
    const onBtn = await screen.findByRole("button", { name: /Turn off screen-sharing privacy mode/i });
    expect(onBtn).toHaveAttribute("aria-pressed", "true");
  });
});
