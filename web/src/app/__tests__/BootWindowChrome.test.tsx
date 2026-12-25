import { render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../mock/api";
import { installMockFetch } from "../../test-support";
import "../routeScreens.test-support";
import { App } from "../App";

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
});

afterEach(() => {
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  vi.restoreAllMocks();
});

describe("BootWindowChrome", () => {
  it("preserves 44px desktop boot window controls wrapped in titlebar-end on Windows offline and sign-in boot screens", async () => {
    vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
    const invoke = vi.fn(async () => false);
    (window as unknown as { __TAURI_INTERNALS__?: { invoke: typeof invoke } }).__TAURI_INTERNALS__ = { invoke };

    mock.reset("offline");
    const offlineView = render(<App />);
    const offlineHeading = await screen.findByRole("heading", { level: 1, name: "Can't reach Orbyn" });
    expect(offlineHeading).toHaveAttribute("data-page-title");
    expect(screen.getByText("Orbyn Engineering")).toBeVisible();
    const offlineBar = offlineView.container.querySelector(".boot-titlebar");
    expect(offlineBar).toHaveAttribute("data-frame", "windows");
    expect(offlineBar?.querySelector(":scope > .titlebar-end > .window-controls")).not.toBeNull();
    expect(screen.getByRole("button", { name: "Minimize" })).toBeVisible();
    offlineView.unmount();

    mock.reset("remote");
    const signInView = render(<App />);
    expect(await screen.findByRole("heading", { level: 1, name: "Sign in to this service" })).toBeInTheDocument();
    const signInBar = signInView.container.querySelector(".boot-titlebar");
    expect(signInBar).toHaveAttribute("data-frame", "windows");
    expect(signInBar?.querySelector(":scope > .titlebar-end > .window-controls")).not.toBeNull();
    expect(screen.getByRole("button", { name: "Minimize" })).toBeVisible();
    signInView.unmount();
  });
});
