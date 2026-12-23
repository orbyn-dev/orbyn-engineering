import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import { installMockFetch } from "../../../../test-support";
import { wire, wireWrites } from "../../../../wire.test-support";
import { SettingsScopeProvider } from "../../rows/SettingsScopeContext";
import { StorageHygieneCard } from "./StorageHygieneCard";

beforeEach(() => {
  window.location.hash = "#/settings/maintenance";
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
