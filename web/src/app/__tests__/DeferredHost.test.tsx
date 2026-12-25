import { render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { DeferredHost } from "../App";

describe("DeferredHost", () => {
  it("renders the lazily loaded component when the import succeeds", async () => {
    const load = vi.fn(async () => function Loaded() { return <div>ready-host</div>; });
    render(<DeferredHost label="TestHost" load={load} />);
    expect(await screen.findByText("ready-host")).toBeInTheDocument();
  });

  it("logs and forwards errors instead of silently swallowing load failures", async () => {
    const failure = new Error("chunk failed");
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const onError = vi.fn();
    const load = vi.fn(async () => { throw failure; });

    render(<DeferredHost label="CodeQuitGuard" load={load} onError={onError} />);

    await waitFor(() => expect(onError).toHaveBeenCalledWith(failure));
    expect(errorSpy).toHaveBeenCalledWith("[DeferredHost] Failed to load CodeQuitGuard:", failure);
    errorSpy.mockRestore();
  });

  it("ignores late rejections after unmount", async () => {
    let rejectLoad: ((reason: unknown) => void) | null = null;
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const onError = vi.fn();
    const load = vi.fn(() => new Promise<() => null>((_resolve, reject) => { rejectLoad = reject; }));

    const { unmount } = render(<DeferredHost label="SnapshotRuntime" load={load} onError={onError} />);
    unmount();
    rejectLoad!(new Error("late failure"));
    await Promise.resolve();
    await Promise.resolve();

    expect(onError).not.toHaveBeenCalled();
    expect(errorSpy).not.toHaveBeenCalled();
    errorSpy.mockRestore();
  });
});
