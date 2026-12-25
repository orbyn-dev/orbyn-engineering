import { createElement } from "react";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { AddProjectPalette } from "../AddProjectPalette";
import { CommandPalette } from "../CommandPalette";

export async function openNewProjectDialog(onClose: () => void = () => undefined) {
  const user = userEvent.setup();
  render(createElement(AddProjectPalette, { onClose, onSubdialog: () => {} }));
  await screen.findByRole("textbox", { name: "Folder path" });
  await user.click(await screen.findByRole("button", { name: /New project/ }));
  const dialog = await screen.findByRole("dialog", { name: "New project" });
  return { user, dialog };
}

export async function searchCommandPalette(text: string) {
  const user = userEvent.setup();
  render(createElement(CommandPalette, { start: "root", onClose: () => undefined }));
  await user.type(await screen.findByRole("combobox"), text);
  return user;
}
