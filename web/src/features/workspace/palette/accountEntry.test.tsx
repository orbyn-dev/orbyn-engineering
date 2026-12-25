import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { installMockFetch } from "../../../test-support";
import { CommandPalette } from "./CommandPalette";

beforeEach(() => {
  installMockFetch();
});

async function open() {
  const user = userEvent.setup();
  render(<CommandPalette start="root" onClose={() => undefined} />);
  await user.keyboard("{Escape}").catch(() => undefined);
  await user.type(await screen.findByRole("combobox"), "Account");
  return user;
}

describe("the Account entry in the command palette", () => {
  it("routes Account searches to the consolidated System & Shortcuts Settings tab", async () => {
    await open();
    expect(await screen.findByRole("option", { name: /System & Shortcuts/ })).toBeVisible();
  });
});
