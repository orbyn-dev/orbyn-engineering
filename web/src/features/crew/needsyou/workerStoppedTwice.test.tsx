import { render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { NeedsYouInbox } from "./NeedsYouInbox";
import { openInboxRow, posts, setupNeedsYouTest } from "./tests/test-support";

const ctx = setupNeedsYouTest();
const TITLE = "Stopped: its worker stopped twice";
const LINE = "The worker’s engine stopped with an error. It had already resumed once, so it did not resume again.";
const NOTE = "See Activity for task history.";
const HINT = "Dismiss hides this stop on this device.";
const KEY = "orbyn.needsyou.dismissedStops";
const open = (scenario: "crew" | `crew-${string}`) => openInboxRow(ctx.mock, scenario, "stopped");

describe("a task whose worker stopped twice after its one resume (kc8-resumed-inbox)", () => {
  it("is a Stops row with its task, the service's sentence, the hint and Dismiss alone", async () => {
    const { row } = await open("crew-worker-stopped-twice");
    expect(row).toHaveTextContent(TITLE);
    expect(row).toHaveTextContent("Migrate the session store");
    expect(row).toHaveTextContent(LINE);
    expect(row).toHaveTextContent(HINT);
    expect(within(row).getByRole("button", { name: `Dismiss: ${TITLE}` })).toBeEnabled();
    expect(within(row).queryByRole("button", { name: /Open/ })).toBeNull();
    expect(within(row).getAllByRole("button").map((one) => one.textContent)).toEqual(["Dismiss"]);
  });

  it("counts in the Stops chip and the inbox total", async () => {
    const { list } = await open("crew-worker-stopped-twice");
    const bar = screen.getByRole("group", { name: "Filter the inbox" });
    expect(within(bar).getByRole("button", { name: "Stops 1" })).toBeVisible();
    expect(within(bar).getByRole("button", { name: "Needs you 1" })).toBeVisible();
    expect(within(list).getAllByRole("listitem")).toHaveLength(1);
  });

  it("points to Activity without claiming the stopped worker is running", async () => {
    await open("crew-worker-stopped-twice");
    expect(screen.queryByText(/Resumed tasks are running again/)).toBeNull();
    const note = screen.getByText(NOTE);
    expect(note.tagName).toBe("P");
    expect(note).toHaveClass("ny-note");
    expect(note).toBeVisible();
  });

  it("Dismiss asks the service for that item, then a fresh shared read drops it here and on remount", async () => {
    const { user, row, view } = await open("crew-worker-stopped-twice");
    await user.click(within(row).getByRole("button", { name: `Dismiss: ${TITLE}` }));
    await waitFor(() => expect(screen.queryByText(TITLE)).toBeNull());
    expect(posts()).toHaveLength(1);
    expect(String(posts()[0]![0])).toBe("/api/crew/needs-you/dismiss");
    expect(JSON.parse(String(posts()[0]![1]!.body))).toEqual(
      expect.objectContaining({ kind: "worker_stopped_twice", id: "7a3e91c", expected_since: expect.any(String) }),
    );
    expect(window.localStorage.getItem(KEY)).toBeNull();
    view.unmount();
    render(<NeedsYouInbox />);
    // The only row stays hidden because the service's read no longer serves it, not because this browser hid it.
    expect(await screen.findByText("No pending requests")).toBeVisible();
    await waitFor(() => expect(vi.mocked(fetch).mock.calls.filter(([url]) => String(url) === "/api/crew/needs-you")).toHaveLength(3));
    expect(screen.queryByText(TITLE)).toBeNull();
    expect(screen.queryByText(NOTE)).toBeNull();
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it("says the design's sentence when the service's line is empty", async () => {
    const { row } = await open("crew-worker-stopped-twice-no-reason");
    expect(row).toHaveTextContent(LINE);
  });

  it("draws no row and no error when the shared Needs you read is not served", async () => {
    ctx.mock.reset("crew-worker-stopped-twice");
    ctx.mock.fail("/api/crew/needs-you", 1, 404, "not_found", "Not found.");
    render(<NeedsYouInbox />);
    expect(await screen.findByText("No pending requests")).toBeVisible();
    expect(screen.queryByRole("list", { name: "Needs you" })).toBeNull();
    expect(screen.queryByText(TITLE)).toBeNull();
    expect(screen.queryByText(NOTE)).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("draws no note in a scenario whose read carries no such item", async () => {
    ctx.mock.reset("crew");
    render(<NeedsYouInbox />);
    await screen.findByRole("list", { name: "Needs you" });
    expect(screen.queryByText(NOTE)).toBeNull();
  });
});
