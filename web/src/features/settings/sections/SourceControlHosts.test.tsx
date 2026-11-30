import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { installMockFetch } from "../../../test-support";
import { SourceControlSection } from "./SourceControlSection";

// Frames host-picker-off, host-picker-menu and host-picker-narrow: no confirm, no toast; the row is the feedback.
it("turns a host off from its More menu and back on with Turn on, with no confirm", async () => {
  const user = userEvent.setup();
  installMockFetch();
  render(<SourceControlSection />);
  const row = async () => within(await screen.findByRole("row", { name: /GitHub/ }));
  await user.click(await screen.findByRole("button", { name: "More for GitHub" }));
  expect(screen.getByRole("menuitem", { name: "Rescan this host" })).toBeVisible();
  await user.click(screen.getByRole("menuitem", { name: "Turn off" }));
  const off = await row();
  await waitFor(() => expect(off.getByText("Off")).toBeVisible());
  expect(off.queryByRole("button", { name: /More for/ })).toBeNull();
  expect(off.queryByText("Signed in")).toBeNull();
  await user.click(off.getByRole("button", { name: "Turn on" }));
  await waitFor(() => expect(screen.getByText("Signed in")).toBeVisible());
  expect(screen.getByRole("button", { name: "More for GitHub" })).toBeVisible();
});
