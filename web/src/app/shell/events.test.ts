import { renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { onShellChange } from "../../api/shell";
import { parseRoute } from "../../product/state/route";
import { useCommand } from "../../product/shell/shortcuts";
import { useUi } from "../../product/state/ui";
import { onShellEvent } from "./events";

beforeEach(() => {
  window.location.hash = "";
  useUi.setState({ toasts: [] });
});
afterEach(() => {
  window.location.hash = "";
  useUi.getState().showInBrowser(null);
});

describe("onShellEvent", () => {
  it("follows a link from the shell by moving to its hash", () => {
    onShellEvent({ type: "navigate", href: "#/usage" });
    expect(window.location.hash).toBe("#/usage");
    expect(parseRoute(window.location.hash).name).toBe("usage");
  });

  it("hands a menu command to the screen that registered for it, and does no more", () => {
    const handler = vi.fn<(argument?: string) => boolean>(() => true);
    const { unmount } = renderHook(() => useCommand("usage.open", handler));
    onShellEvent({ type: "command", command: "usage.open" });
    expect(handler).toHaveBeenCalledTimes(1);
    expect(window.location.hash).toBe("");
    unmount();
  });

  it("runs the shell's own command when no screen takes it", () => {
    onShellEvent({ type: "command", command: "usage.open" });
    expect(parseRoute(window.location.hash).name).toBe("usage");
  });

  it("runs the shell's own command when the registered handler declines it", () => {
    const handler = vi.fn<(argument?: string) => boolean>(() => false);
    const { unmount } = renderHook(() => useCommand("usage.open", handler));
    onShellEvent({ type: "command", command: "usage.open" });
    expect(handler).toHaveBeenCalledTimes(1);
    expect(parseRoute(window.location.hash).name).toBe("usage");
    unmount();
  });

  it("tells listeners the shell's facts changed", () => {
    const heard = vi.fn<() => void>();
    const stop = onShellChange(heard);
    onShellEvent({ type: "changed" });
    stop();
    onShellEvent({ type: "changed" });
    expect(heard).toHaveBeenCalledTimes(1);
  });

  it("shows the shell's failure as a toast", () => {
    onShellEvent({ type: "failed", message: "Could not open the link." });
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Could not open the link."]);
  });
});
