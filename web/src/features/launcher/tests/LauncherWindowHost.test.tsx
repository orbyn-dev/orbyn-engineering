import { fireEvent, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { dataChanged } from "../../../api/shell";
import { useWorkspace } from "../../../product/state/workspace";
import { LauncherWindowHost } from "../LauncherWindowHost";
import { resetQuickLauncherRuntimeForTests, useQuickLauncher } from "../runtime";
import { clientOf } from "../shell";

vi.mock("../MenubarPopover", () => ({ MenubarPopover: () => null }));
vi.mock("../QuickLauncher", () => ({ QuickLauncher: () => null }));

afterEach(() => {
  resetQuickLauncherRuntimeForTests();
  vi.restoreAllMocks();
});

for (const surface of ["menubar", "quick-launcher"] as const) {
  it(`${surface} waits for focus when mounted hidden without a shell client`, () => {
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    const refresh = vi.spyOn(useWorkspace.getState(), "refreshAll").mockResolvedValue();
    useQuickLauncher.setState({ start: vi.fn().mockResolvedValue(undefined) });
    render(<LauncherWindowHost surface={surface} />);
    dataChanged("threads");
    expect(refresh).not.toHaveBeenCalled();
    fireEvent.focus(window);
    expect(refresh).toHaveBeenCalledExactlyOnceWith({ quick: true });
    dataChanged("threads");
    expect(refresh).toHaveBeenCalledTimes(2);
  });

  it(`${surface} skips hidden workspace changes and catches up once on reveal`, async () => {
    const clock = vi.spyOn(performance, "now").mockReturnValue(0);
    const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
    const refresh = vi.spyOn(useWorkspace.getState(), "refreshAll").mockResolvedValue();
    const refreshState = vi.fn().mockResolvedValue(undefined);
    let opened: ((payload: unknown) => void) | undefined;
    const stop = vi.fn();
    const client = clientOf({
      invoke: vi.fn(),
      listen: async (event, handler) => {
        expect(event).toBe(surface === "menubar" ? "menubar://opened" : "quick_launcher://opened");
        opened = handler;
        return stop;
      },
    });
    useQuickLauncher.setState({ client, refreshState, start: vi.fn().mockResolvedValue(undefined) });
    const view = render(<LauncherWindowHost surface={surface} />);
    await Promise.resolve();
    expect(refresh).toHaveBeenCalledExactlyOnceWith({ quick: true });
    fireEvent.focus(window);
    opened!(null);
    expect(refresh).toHaveBeenCalledTimes(1);
    refresh.mockClear();

    visibility.mockReturnValue("hidden");
    fireEvent(document, new Event("visibilitychange"));
    dataChanged("threads");
    dataChanged("approvals");
    expect(refresh).not.toHaveBeenCalled();

    visibility.mockReturnValue("visible");
    fireEvent(document, new Event("visibilitychange"));
    fireEvent.focus(window);
    opened!(null);
    expect(refresh).toHaveBeenCalledExactlyOnceWith({ quick: true });
    expect(refreshState).toHaveBeenCalledTimes(1);
    dataChanged("threads");
    expect(refresh).toHaveBeenCalledTimes(2);

    // Native blur hides these overlays even when a WebView reports no visibility change.
    fireEvent.blur(window);
    dataChanged("threads");
    expect(refresh).toHaveBeenCalledTimes(2);
    opened!(null);
    fireEvent.focus(window);
    expect(refresh).toHaveBeenCalledTimes(3);
    expect(refreshState).toHaveBeenCalledTimes(2);

    // A later native open still refreshes even if the WebView missed both hide signals.
    clock.mockReturnValue(60_000);
    opened!(null);
    expect(refresh).toHaveBeenCalledTimes(4);

    view.unmount();
    expect(stop).toHaveBeenCalledOnce();
    fireEvent.blur(window);
    fireEvent.focus(window);
    dataChanged("threads");
    expect(refresh).toHaveBeenCalledTimes(4);
  });
}
