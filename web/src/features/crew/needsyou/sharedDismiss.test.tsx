import { screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { openInboxRow, setupNeedsYouTest } from "./tests/test-support";

const ctx = setupNeedsYouTest();
const DISMISS = "/api/crew/needs-you/dismiss";
const KEY = "orbyn.needsyou.dismissedStops";
const TITLE = "Stopped: its worker stopped twice";
const dismissPosts = () => vi.mocked(fetch).mock.calls.filter(([url, init]) => String(url) === DISMISS && init?.method === "POST");
const openTwice = () => openInboxRow(ctx.mock, "crew-worker-stopped-twice", "stopped");

describe("dismissing a shared needs-you row", () => {
  it("falls back to the browser-only hide when the service has no dismiss route", async () => {
    const { user, row } = await openTwice();
    ctx.mock.fail(DISMISS, 1, 404, "not_found", "Not found.", "POST");
    await user.click(within(row).getByRole("button", { name: `Dismiss: ${TITLE}` }));
    expect(await screen.findByText("No pending requests")).toBeVisible();
    expect(screen.queryByText(TITLE)).toBeNull();
    expect(dismissPosts()).toHaveLength(1);
    // The service did not take it, so this browser keeps hiding it, as before the route existed.
    expect(JSON.parse(window.localStorage.getItem(KEY) ?? "[]")).toHaveLength(1);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("keeps the row and shows the service's failure when the dismissal is refused", async () => {
    const { user, row } = await openTwice();
    ctx.mock.fail(DISMISS, 1, 500, "internal", "The dismissal could not be saved.", "POST");
    await user.click(within(row).getByRole("button", { name: `Dismiss: ${TITLE}` }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The dismissal could not be saved.");
    expect(screen.getByText(TITLE)).toBeVisible();
    expect(dismissPosts()).toHaveLength(1);
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });
});
