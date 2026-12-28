import { act, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { installMockFetch } from "../../../test-support";
import { SourceControlSection } from "./SourceControlSection";
import { useHostSwitch } from "./useHostSwitch";

// Frames host-picker-off, host-picker-menu and host-picker-narrow: no confirm, no toast; the row is the feedback.
it("turns a host off from its More menu and back on with Turn on, with no confirm", async () => {
  const user = userEvent.setup();
  installMockFetch();
  render(<SourceControlSection initialTab="forges" />);
  const row = async () => within(await screen.findByRole("row", { name: /GitHub/ }));
  await user.click(await screen.findByRole("button", { name: "More for GitHub" }));
  expect(screen.getByRole("menuitem", { name: "Rescan" })).toBeVisible();
  await user.click(screen.getByRole("menuitem", { name: "Turn off" }));
  const off = await row();
  await waitFor(() => expect(off.getByText("Off")).toBeVisible());
  expect(off.queryByRole("button", { name: /More for/ })).toBeNull();
  expect(off.queryByText("Signed in")).toBeNull();
  await user.click(off.getByRole("button", { name: "Turn on GitHub" }));
  await waitFor(() => expect(screen.getByText("Signed in")).toBeVisible());
  expect(screen.getByRole("button", { name: "More for GitHub" })).toBeVisible();
});

it("shows the failure of the first read, then reads again when a host is turned off", async () => {
  const mock = installMockFetch();
  mock.fail("/api/settings/preferences/query", 1, 500, "internal", "The settings could not be read.", "POST");
  const { result } = renderHook(() => useHostSwitch(() => undefined));
  await waitFor(() => expect(result.current.failed).toMatch(/The settings could not be read\./));
  expect(result.current.ready).toBe(false);
  await act(async () => {
    await result.current.turn("github", false);
  });
  expect(result.current.failed).toBeNull();
  expect(result.current.off).toEqual(["github"]);
  expect(result.current.ready).toBe(true);
});

it("reads the list again after a settings conflict and writes once more", async () => {
  const user = userEvent.setup();
  const mock = installMockFetch();
  render(<SourceControlSection initialTab="forges" />);
  const button = await screen.findByRole("button", { name: "More for GitHub" });
  mock.fail("/api/settings/preferences", 1, 409, "settings_conflict", "Settings changed. Reload before saving.", "PUT");
  await user.click(button);
  await user.click(screen.getByRole("menuitem", { name: "Turn off" }));
  const off = within(await screen.findByRole("row", { name: /GitHub/ }));
  await waitFor(() => expect(off.getByText("Off")).toBeVisible());
  expect(screen.queryByText(/Couldn’t change that host/)).toBeNull();
});
