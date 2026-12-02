import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { ApiFailure, api as client } from "../../../api/client";
import { installMockFetch } from "../../../test-support";
import { AddProjectPalette } from "./AddProjectPalette";

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  mock.folders.set("C:\\Users\\me", {});
});
afterEach(() => vi.restoreAllMocks());

it("under StrictMode (mount, cleanup, mount) a refused Clone shows its reason and the button is usable again", async () => {
  vi.spyOn(client, "startClone").mockRejectedValue(new ApiFailure("clone_refused", "That address cannot be cloned.", 400));
  const user = userEvent.setup();
  render(<StrictMode><AddProjectPalette onClose={() => {}} onSubdialog={() => {}} /></StrictMode>);
  await screen.findByRole("textbox", { name: "Folder path" });
  await user.click(await screen.findByRole("button", { name: /Clone a repository/ }));
  const dialog = await screen.findByRole("dialog", { name: "Clone a repository" });
  await user.type(within(dialog).getByLabelText("Git URL or owner/name"), "orbyn-dev/orbyn-engineering");
  await user.click(within(dialog).getByRole("button", { name: "Clone" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("That address cannot be cloned.");
  expect(within(dialog).getByRole("button", { name: "Clone" })).toBeEnabled();
});
