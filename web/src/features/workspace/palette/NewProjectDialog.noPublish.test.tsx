import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { pullsApi } from "../../../api/pulls";
import { installMockFetch } from "../../../test-support";
import { setReposApi } from "../../repos";
import { AddProjectPalette } from "./AddProjectPalette";

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  setReposApi(null);
});
afterEach(() => {
  setReposApi(null);
  vi.restoreAllMocks();
});

async function openNew(onClose: () => void = () => undefined) {
  const user = userEvent.setup();
  render(<AddProjectPalette onClose={onClose} onSubdialog={() => {}} />);
  await screen.findByRole("textbox", { name: "Folder path" });
  await user.click(await screen.findByRole("button", { name: /New project/ }));
  const dialog = await screen.findByRole("dialog", { name: "New project" });
  return { user, dialog };
}

it("draws the Icon row and Create project, withholds the publish row, and still creates the project", async () => {
  // The shared mock answers GitHub signed in, so the publish row would be drawn if publishing were offered.
  expect((mock.handle("GET", "/api/forges").body as { id: string; signed_in: boolean }[])
    .find((forge) => forge.id === "github")?.signed_in).toBe(true);
  const forges = vi.spyOn(pullsApi, "forges");
  const onClose = vi.fn();
  const { user, dialog } = await openNew(onClose);
  // Wait until the signed-in answer has been applied, then check what the dialog draws.
  await waitFor(() => expect(forges).toHaveBeenCalled());
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
  expect(within(dialog).getByText("Icon")).toBeVisible();
  expect(within(dialog).getByText("Automatic")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Create project" })).toBeVisible();
  expect(within(dialog).queryByRole("checkbox", { name: "Publish to GitHub as a private repository" })).toBeNull();
  expect(within(dialog).queryByText(/private repository/i)).toBeNull();
  await user.type(within(dialog).getByLabelText("Name"), "no-publish");
  await user.click(within(dialog).getByRole("button", { name: "Create project" }));
  await waitFor(() => expect(onClose).toHaveBeenCalled());
});
