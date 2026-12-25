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
  it("reflects toggle state in the option label/meta and updates state on selection", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    const { unmount } = render(<CommandPalette start="root" onClose={onClose} />);

    const offOpt = await screen.findByRole("option", { name: /Turn on screen-sharing privacy mode/i });
    expect(offOpt).not.toHaveAttribute("aria-pressed");
    expect(offOpt).toHaveTextContent("Off");

    await user.click(offOpt);
    expect(getScreenSharePrivacy()).toBe(true);
    expect(onClose).toHaveBeenCalledTimes(1);
    unmount();

    render(<CommandPalette start="root" onClose={onClose} />);
    const onOpt = await screen.findByRole("option", { name: /Turn off screen-sharing privacy mode/i });
    expect(onOpt).not.toHaveAttribute("aria-pressed");
    expect(onOpt).toHaveTextContent("On");
  });
});
