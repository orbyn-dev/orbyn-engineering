import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { MaintenanceSection } from "../maintenance/Maintenance";

const app = (patch: Record<string, unknown> = {}) => ({
  current: "0.42.1", latest: "0.43.0", notes: null, mode: "desktop", can_apply: true, blocked_reason: null, unconfigured: false,
  phase: "ready", release_id: "release-1", operation: 1, downloaded: 10n, total: 10n, ...patch,
});
const setApp = (patch?: Record<string, unknown>) =>
  useWorkspace.setState({ updates: { data: { app: app(patch) } as never, error: null, loading: false } });

beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
});
afterEach(() => {
  vi.restoreAllMocks();
  useWorkspace.setState({ updates: { data: null, error: null, loading: false } as never });
});

it("shows the failure on the About card and re-enables Restart to update and Later when the restart fails", async () => {
  const apply = vi.spyOn(api, "applyAppUpdate").mockRejectedValue(new ApiFailure("apply_failed", "The update could not be installed.", 500));
  setApp();
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await user.click(await screen.findByRole("button", { name: "Restart to update" }));
  expect(apply).toHaveBeenCalledWith({ release_id: "release-1", operation: 1 });
  expect(await screen.findByRole("alert")).toHaveTextContent("The update could not be installed.");
  expect(screen.getByText("Update 0.43.0 downloaded")).toBeVisible();
  expect(screen.getByRole("button", { name: "Restart to update" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Later" })).toBeEnabled();
});

it("clears an earlier failure when Restart to update is tried again", async () => {
  const apply = vi.spyOn(api, "applyAppUpdate")
    .mockRejectedValueOnce(new ApiFailure("apply_failed", "The update could not be installed.", 500))
    .mockReturnValueOnce(new Promise<never>(() => undefined));
  setApp();
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await user.click(await screen.findByRole("button", { name: "Restart to update" }));
  expect(await screen.findByRole("alert")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Restart to update" }));
  expect(apply).toHaveBeenCalledTimes(2);
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
});

it("disables Restart to update while the restart is in flight and leaves Later enabled", async () => {
  let finish: () => void = () => undefined;
  const apply = vi.spyOn(api, "applyAppUpdate").mockReturnValue(new Promise<void>((resolve) => { finish = resolve; }));
  setApp();
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await user.click(await screen.findByRole("button", { name: "Restart to update" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Restart to update" })).toBeDisabled());
  expect(screen.getByRole("button", { name: "Later" })).toBeEnabled();
  await user.click(screen.getByRole("button", { name: "Restart to update" }));
  expect(apply).toHaveBeenCalledTimes(1);
  finish();
  await waitFor(() => expect(screen.getByRole("button", { name: "Restart to update" })).toBeEnabled());
});

it("keeps one restart pending through Later and lets the person retry a failed install", async () => {
  let reject!: (error: Error) => void;
  const apply = vi.spyOn(api, "applyAppUpdate")
    .mockReturnValueOnce(new Promise<void>((_, fail) => { reject = fail; }))
    .mockResolvedValueOnce(undefined);
  setApp();
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await user.click(await screen.findByRole("button", { name: "Restart to update" }));
  await user.click(screen.getByRole("button", { name: "Later" }));
  const fallback = screen.getByRole("button", { name: "Restart to update" });
  expect(fallback).toBeDisabled();
  await user.click(fallback);
  expect(apply).toHaveBeenCalledTimes(1);

  reject(new ApiFailure("apply_failed", "The update could not be installed.", 500));
  expect(await screen.findByRole("alert")).toHaveTextContent("The update could not be installed.");
  await user.click(fallback);
  expect(apply).toHaveBeenCalledTimes(2);
  expect(apply).toHaveBeenLastCalledWith({ release_id: "release-1", operation: 1 });
  expect(screen.queryByRole("alert")).toBeNull();
});

it("disables Restart to update while the update is installing", async () => {
  const apply = vi.spyOn(api, "applyAppUpdate").mockResolvedValue(undefined as never);
  setApp({ phase: "installing" });
  render(<MaintenanceSection />);
  expect(await screen.findByText("Update 0.43.0 downloaded")).toBeVisible();
  expect(screen.getByRole("button", { name: "Restart to update" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Later" })).toBeEnabled();
  expect(apply).not.toHaveBeenCalled();
});

it("disables Restart to update when the app cannot apply the update here", async () => {
  setApp({ can_apply: false, blocked_reason: "Managed install" });
  render(<MaintenanceSection />);
  expect(await screen.findByText("Update 0.43.0 downloaded")).toBeVisible();
  expect(screen.getByRole("button", { name: "Restart to update" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Later" })).toBeEnabled();
});

it("draws no downloaded-update notice while the update is still downloading", async () => {
  setApp({ phase: "downloading", downloaded: 4n });
  render(<MaintenanceSection />);
  expect(await screen.findByText(/^Orbyn Engineering/)).toBeVisible();
  expect(screen.queryByText("Update 0.43.0 downloaded")).toBeNull();
  expect(screen.queryByRole("button", { name: "Restart to update" })).toBeNull();
});

it("hides the notice on Later and brings it back when About is opened again", async () => {
  setApp();
  const user = userEvent.setup();
  const first = render(<MaintenanceSection />);
  const card = first.container.querySelector(".set-card")!;
  await user.click(await screen.findByRole("button", { name: "Later" }));
  expect(screen.queryByText("Update 0.43.0 downloaded")).toBeNull();
  expect(card.textContent).not.toContain("Restart to update");
  expect(screen.queryByRole("button", { name: "Later" })).toBeNull();
  first.unmount();
  render(<MaintenanceSection />);
  expect(await screen.findByText("Update 0.43.0 downloaded")).toBeVisible();
  expect(screen.getByRole("button", { name: "Restart to update" })).toBeVisible();
});

it("keeps the notice hidden after Later while the person moves into the licence lists and back", async () => {
  setApp();
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await user.click(await screen.findByRole("button", { name: "Later" }));
  await user.click(screen.getByRole("button", { name: "View" }));
  await user.click(screen.getByRole("button", { name: "System" }));
  expect(screen.getByRole("button", { name: "View" })).toBeVisible();
  expect(screen.queryByText("Update 0.43.0 downloaded")).toBeNull();
});
