import { screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { installMockFetch } from "../../../test-support";
import { searchCommandPalette as search } from "./tests/test-support";

beforeEach(() => {
  installMockFetch();
  window.localStorage.clear();
});

describe("Settings in the command palette", () => {
  it("lists the consolidated 8 Settings pages for the word settings", async () => {
    await search("sett");
    expect(await screen.findByText("Settings")).toBeVisible();
    expect(screen.getByRole("option", { name: "General" })).toBeVisible();
    expect(screen.getByRole("option", { name: "Settings · System" })).toBeVisible();
    expect(screen.getByRole("option", { name: "Settings · Keybindings" })).toBeVisible();
    expect(screen.getByRole("option", { name: "Settings · Vault" })).toBeVisible();
  });

  it("finds Keybindings by the keybindings alias", async () => {
    await search("keybindings");
    expect(await screen.findByRole("option", { name: "Settings · Keybindings" })).toBeVisible();
    expect(screen.getByText("Settings")).toBeVisible();
  });

  it("opens the consolidated page when the row is picked", async () => {
    const user = await search("sett");
    await user.click(await screen.findByRole("option", { name: "Settings · System" }));
    expect(window.location.hash).toBe("#/settings/maintenance");
  });
});
