import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../../api/client";
import { installMockFetch } from "../../../../test-support";
import { wire, wireWrites } from "../../../../wire.test-support";
import { SettingsScopeProvider } from "../../rows/SettingsScopeContext";
import * as storageHygieneApi from "./storageHygieneApi";
import { StorageHygieneCard } from "./StorageHygieneCard";

beforeEach(() => {
  window.location.hash = "#/settings/maintenance";
});

afterEach(() => {
  vi.restoreAllMocks();
});

const renderCard = () =>
  render(
    <SettingsScopeProvider section="maintenance">
      <StorageHygieneCard />
    </SettingsScopeProvider>,
  );

const pruneWrites = () =>
  wireWrites().filter(
    (call) => call.method === "POST" && call.path === "/api/diagnostics/storage-hygiene/prune",
  );

it("loads the 30-day dry-run preview, updates on window change, and requires inline confirmation before pruning", async () => {
  installMockFetch();
  const user = userEvent.setup();
  renderCard();

  expect(
    await screen.findByText(/110 candidate rows \(80 events, 30 items\) · 4\.6 MB reclaimable/),
  ).toBeVisible();
  expect(screen.getByText(/2 active threads protected/)).toBeVisible();
  expect(pruneWrites()).toHaveLength(0);

  // Switching retention window to 7 days triggers a fresh read-only preview.
  await user.click(screen.getByRole("button", { name: "Tool-call retention window" }));
  await user.click(screen.getByRole("option", { name: "Older than 7 days" }));
  expect(
    await screen.findByText(/165 candidate rows \(120 events, 45 items\) · 6\.9 MB reclaimable/),
  ).toBeVisible();
  expect(
    wire().some(
      (call) =>
        call.method === "GET" && call.path === "/api/diagnostics/storage-hygiene?retention_days=7",
    ),
  ).toBe(true);
  expect(pruneWrites()).toHaveLength(0);

  // Clicking "Prune old tool calls" opens inline confirmation without sending a write yet.
  await user.click(screen.getByRole("button", { name: "Prune old tool calls" }));
  expect(screen.getByRole("button", { name: "Confirm prune" })).toBeVisible();
  expect(pruneWrites()).toHaveLength(0);

  // Cancel closes confirmation without writing.
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("button", { name: "Confirm prune" })).toBeNull();
  expect(pruneWrites()).toHaveLength(0);

  // Confirming sends POST /api/diagnostics/storage-hygiene/prune and shows result summary.
  await user.click(screen.getByRole("button", { name: "Prune old tool calls" }));
  await user.click(screen.getByRole("button", { name: "Confirm prune" }));

  expect(
    await screen.findByText(
      /Pruned 165 tool-call rows \(120 events, 45 items\), freeing 6\.9 MB for SQLite reuse\./,
    ),
  ).toBeVisible();
  expect(pruneWrites()).toEqual([
    {
      method: "POST",
      path: "/api/diagnostics/storage-hygiene/prune",
      body: { retention_days: 7, dry_run: false },
    },
  ]);
});

it("surfaces prune failures without losing the current preview", async () => {
  const mock = installMockFetch();
  const user = userEvent.setup();
  renderCard();

  await screen.findByText(/110 candidate rows/);
  mock.fail(
    "/api/diagnostics/storage-hygiene/prune",
    1,
    403,
    "local_only",
    "Do this from the computer the app runs on.",
    "POST",
  );

  await user.click(screen.getByRole("button", { name: "Prune old tool calls" }));
  await user.click(screen.getByRole("button", { name: "Confirm prune" }));

  await waitFor(() =>
    expect(screen.getByText("Do this from the computer the app runs on.")).toBeVisible(),
  );
  expect(screen.getByText(/110 candidate rows/)).toBeVisible();
});

it("moves focus to Cancel when confirming opens and restores focus to Prune old tool calls on Cancel, Escape, and prune completion", async () => {
  installMockFetch();
  const user = userEvent.setup();
  renderCard();

  await screen.findByText(/110 candidate rows/);

  // Opening inline confirm focuses Cancel.
  await user.click(screen.getByRole("button", { name: "Prune old tool calls" }));
  const cancelBtn = screen.getByRole("button", { name: "Cancel" });
  expect(cancelBtn).toHaveFocus();

  // Clicking Cancel returns focus to Prune old tool calls.
  await user.click(cancelBtn);
  expect(screen.getByRole("button", { name: "Prune old tool calls" })).toHaveFocus();

  // Pressing Escape inside the confirm group cancels and returns focus to Prune old tool calls.
  await user.click(screen.getByRole("button", { name: "Prune old tool calls" }));
  expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(screen.getByRole("button", { name: "Prune old tool calls" })).toHaveFocus();

  // Confirming prune returns focus to Prune old tool calls once the refreshed preview finishes.
  await user.click(screen.getByRole("button", { name: "Prune old tool calls" }));
  await user.click(screen.getByRole("button", { name: "Confirm prune" }));
  await screen.findByText(/Pruned 110 tool-call rows/);
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Prune old tool calls" })).toHaveFocus(),
  );
});

it("blocks Escape bubbling and keeps confirmation open while a prune is in flight", async () => {
  installMockFetch();
  let finishPrune!: (report: storageHygieneApi.ToolCallHygieneReport) => void;
  const pendingPrune = new Promise<storageHygieneApi.ToolCallHygieneReport>((resolve) => {
    finishPrune = resolve;
  });
  vi.spyOn(storageHygieneApi, "pruneStorageHygiene").mockReturnValue(pendingPrune);

  const user = userEvent.setup();
  const outerKeyDown = vi.fn();
  render(
    <div onKeyDown={outerKeyDown}>
      <SettingsScopeProvider section="maintenance">
        <StorageHygieneCard />
      </SettingsScopeProvider>
    </div>,
  );

  await screen.findByText(/110 candidate rows/);
  await user.click(screen.getByRole("button", { name: "Prune old tool calls" }));
  await user.click(screen.getByRole("button", { name: "Confirm prune" }));

  const confirmGroup = screen.getByRole("group", { name: "Confirm tool-call prune" });
  expect(screen.getByRole("button", { name: "Pruning…" })).toBeDisabled();

  const escapeEvent = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
  fireEvent(confirmGroup, escapeEvent);

  expect(escapeEvent.defaultPrevented).toBe(true);
  expect(outerKeyDown).not.toHaveBeenCalled();
  expect(screen.getByRole("group", { name: "Confirm tool-call prune" })).toBeVisible();

  await act(async () => {
    finishPrune({
      retention_days: 30,
      dry_run: false,
      candidate_events: 80,
      candidate_items: 30,
      deleted_events: 80,
      deleted_items: 30,
      reclaimable_bytes: 4_800_000,
      total_tool_payload_bytes: 9_600_000,
      protected_active_threads: 2,
    });
    await pendingPrune;
  });

  await screen.findByText(/Pruned 110 tool-call rows/);
});

const makeReport = (
  retention_days: number,
  candidate_events: number,
  candidate_items: number,
  reclaimable_bytes: number,
): storageHygieneApi.ToolCallHygieneReport => ({
  retention_days,
  candidate_events,
  candidate_items,
  reclaimable_bytes,
  total_tool_payload_bytes: 9_600_000,
  protected_active_threads: 2,
  deleted_events: 0,
  deleted_items: 0,
  dry_run: true,
});

it("clears stale 30-day counts, disables pruning, and offers retry when 7-day preview fails", async () => {
  const mock = installMockFetch();
  const user = userEvent.setup();
  renderCard();

  await screen.findByText(/110 candidate rows/);
  mock.fail("/api/diagnostics/storage-hygiene", 1, 503, "unavailable", "Seven-day preview failed.", "GET");

  await user.click(screen.getByRole("button", { name: "Tool-call retention window" }));
  await user.click(screen.getByRole("option", { name: "Older than 7 days" }));

  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Seven-day preview failed.");
  expect(screen.queryByText(/110 candidate rows/)).toBeNull();
  expect(screen.getByText("Preview unavailable.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Prune old tool calls" })).toBeDisabled();
  expect(screen.queryByRole("button", { name: "Confirm prune" })).toBeNull();
  expect(pruneWrites()).toHaveLength(0);

  await user.click(within(alert).getByRole("button", { name: "Retry" }));
  await screen.findByText(/165 candidate rows \(120 events, 45 items\)/);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByRole("button", { name: "Prune old tool calls" })).toBeEnabled();
  expect(pruneWrites()).toHaveLength(0);
});

it("closes pending confirmation when switching retention period", async () => {
  const mock = installMockFetch();
  const user = userEvent.setup();
  renderCard();

  await screen.findByText(/110 candidate rows/);
  await user.click(screen.getByRole("button", { name: "Prune old tool calls" }));
  expect(screen.getByRole("button", { name: "Confirm prune" })).toBeVisible();

  mock.fail("/api/diagnostics/storage-hygiene", 1, 503, "unavailable", "Seven-day preview failed.", "GET");
  await user.click(screen.getByRole("button", { name: "Tool-call retention window" }));
  await user.click(screen.getByRole("option", { name: "Older than 7 days" }));

  await screen.findByRole("alert");
  expect(screen.queryByRole("button", { name: "Confirm prune" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Cancel" })).toBeNull();
  expect(screen.queryByText(/110 candidate rows/)).toBeNull();
  expect(screen.getByRole("button", { name: "Prune old tool calls" })).toBeDisabled();
  expect(pruneWrites()).toHaveLength(0);
});

it("ignores slow out-of-order 30-day preview after 7-day failure and rejects mismatched retention_days", async () => {
  installMockFetch();
  let resolveSlow30!: (report: storageHygieneApi.ToolCallHygieneReport) => void;
  const slow30 = new Promise<storageHygieneApi.ToolCallHygieneReport>((resolve) => {
    resolveSlow30 = resolve;
  });

  const previewSpy = vi
    .spyOn(storageHygieneApi, "previewStorageHygiene")
    .mockImplementation((days) => {
      if (days === 30) return slow30;
      if (days === 7 && previewSpy.mock.calls.filter(([d]) => d === 7).length === 1) {
        return Promise.reject(new ApiFailure("unavailable", "Seven-day preview failed.", 503));
      }
      return Promise.resolve(makeReport(30, 80, 30, 4_800_000));
    });

  const user = userEvent.setup();
  renderCard();
  expect(screen.getByText("Scanning settled threads…")).toBeVisible();
  expect(screen.getByRole("button", { name: "Prune old tool calls" })).toBeDisabled();

  await user.click(screen.getByRole("button", { name: "Tool-call retention window" }));
  await user.click(screen.getByRole("option", { name: "Older than 7 days" }));

  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Seven-day preview failed.");
  expect(screen.getByText("Preview unavailable.")).toBeVisible();

  await act(async () => {
    resolveSlow30(makeReport(30, 80, 30, 4_800_000));
    await slow30;
  });

  expect(screen.queryByText(/110 candidate rows/)).toBeNull();
  expect(screen.getByText("Preview unavailable.")).toBeVisible();
  expect(screen.getByRole("alert")).toHaveTextContent("Seven-day preview failed.");
  expect(screen.getByRole("button", { name: "Prune old tool calls" })).toBeDisabled();
  expect(pruneWrites()).toHaveLength(0);

  // Retry returns a payload whose retention_days does not match the selected 7-day window.
  await user.click(within(screen.getByRole("alert")).getByRole("button", { name: "Retry" }));
  await waitFor(() =>
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Preview returned 30-day counts instead of 7-day counts. Try again.",
    ),
  );
  expect(screen.queryByText(/110 candidate rows/)).toBeNull();
  expect(screen.getByText("Preview unavailable.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Prune old tool calls" })).toBeDisabled();
  expect(pruneWrites()).toHaveLength(0);
});

it("clears pre-prune counts and offers retry when post-prune refresh fails", async () => {
  const mock = installMockFetch();
  const user = userEvent.setup();
  renderCard();

  await screen.findByText(/110 candidate rows/);
  await user.click(screen.getByRole("button", { name: "Prune old tool calls" }));

  mock.fail("/api/diagnostics/storage-hygiene", 1, 503, "unavailable", "Post-prune refresh failed.", "GET");
  await user.click(screen.getByRole("button", { name: "Confirm prune" }));

  await screen.findByText(/Pruned 110 tool-call rows/);
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Post-prune refresh failed.");
  expect(screen.queryByText(/110 candidate rows/)).toBeNull();
  expect(screen.getByText("Preview unavailable.")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Confirm prune" })).toBeNull();
  expect(screen.getByRole("button", { name: "Prune old tool calls" })).toBeDisabled();
  expect(pruneWrites()).toHaveLength(1);

  await user.click(within(alert).getByRole("button", { name: "Retry" }));
  await screen.findByText(/110 candidate rows/);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByText(/Pruned 110 tool-call rows/)).toBeVisible();
  expect(pruneWrites()).toHaveLength(1);
});

it("shows zero candidates and disables prune when post-prune refresh succeeds with empty counts", async () => {
  installMockFetch();
  let previewCount = 0;
  vi.spyOn(storageHygieneApi, "previewStorageHygiene").mockImplementation((days) => {
    previewCount += 1;
    if (previewCount === 1) {
      return Promise.resolve(makeReport(days, 80, 30, 4_800_000));
    }
    return Promise.resolve(makeReport(days, 0, 0, 0));
  });

  const user = userEvent.setup();
  renderCard();

  await screen.findByText(/110 candidate rows/);
  await user.click(screen.getByRole("button", { name: "Prune old tool calls" }));
  await user.click(screen.getByRole("button", { name: "Confirm prune" }));

  await screen.findByText(/Pruned 110 tool-call rows/);
  await screen.findByText(/0 candidate rows \(0 events, 0 items\) · 0\.0 MB reclaimable/);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByRole("button", { name: "Prune old tool calls" })).toBeDisabled();
  expect(pruneWrites()).toHaveLength(1);
});
