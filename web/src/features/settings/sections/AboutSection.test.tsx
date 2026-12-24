import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { LicenceLists } from "../maintenance/about/AboutParts";

const list = () => render(<LicenceLists onBack={() => undefined} />);

describe("Open-source licences", () => {
  it("s-about-notices: reads a font's whole notice from its row: the copyright statement and the OFL text", async () => {
    const user = userEvent.setup();
    list();
    const read = screen.getByRole("button", { name: "Read the OFL-1.1 notice for @fontsource-variable/geist" });
    expect(read).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByText(/SIL OPEN FONT LICENSE Version 1.1/)).toBeNull();

    await user.click(read);

    const notice = screen.getByText(/SIL OPEN FONT LICENSE Version 1.1/);
    expect(notice).toBeVisible();
    expect(notice).toHaveTextContent("Copyright 2024 The Geist Project Authors");
    // The file name is the provenance of the text beside the package name and version on the row.
    expect(screen.getByText("LICENSE")).toBeVisible();
    expect(screen.getByRole("button", { name: "Hide the OFL-1.1 notice for @fontsource-variable/geist" }))
      .toHaveAttribute("aria-expanded", "true");
  });

  it("closes the notice again without losing the row", async () => {
    const user = userEvent.setup();
    list();
    await user.click(screen.getByRole("button", { name: "Read the OFL-1.1 notice for @fontsource/jetbrains-mono" }));
    expect(screen.getByText(/SIL OPEN FONT LICENSE Version 1.1/)).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Hide the OFL-1.1 notice for @fontsource/jetbrains-mono" }));
    expect(screen.queryByText(/SIL OPEN FONT LICENSE Version 1.1/)).toBeNull();
    expect(screen.getByText("@fontsource/jetbrains-mono")).toBeVisible();
  });

  it("s-about-notices: offers no notice for a package that ships no licence file", async () => {
    const user = userEvent.setup();
    list();
    expect(screen.getAllByRole("button", { name: /notice for/ }).length).toBeGreaterThan(0);
    // The service's crates are listed by identifier alone: their sources do not ship with the app.
    await user.click(screen.getByRole("radio", { name: /Service/ }));
    expect(screen.queryAllByRole("button", { name: /notice for/ })).toHaveLength(0);
  });

  it("lets a keyboard reach and scroll a long notice (licence text is keyboard reachable)", async () => {
    const user = userEvent.setup();
    list();
    await user.click(screen.getByRole("button", { name: "Read the OFL-1.1 notice for @fontsource-variable/geist" }));
    // Safari does not make a plain overflow container a tab stop, so the scrollable notice needs its own
    // tabindex and an accessible name to be reachable and announced by keyboard, and the region role makes a
    // screen reader announce the notice by its file name when the keyboard lands on it.
    const pre = screen.getByRole("region", { name: "@fontsource-variable/geist LICENSE licence text" });
    expect(pre.tagName).toBe("PRE");
    expect(pre).toHaveAttribute("tabindex", "0");
    expect(pre).toHaveAccessibleName("@fontsource-variable/geist LICENSE licence text");
  });

  it("keeps filtering the list with a notice open", async () => {
    const user = userEvent.setup();
    list();
    await user.click(screen.getByRole("button", { name: "Read the OFL-1.1 notice for @fontsource-variable/geist" }));
    const find = screen.getByRole("textbox", { name: "Find a package" });
    await user.type(find, "jetbrains");
    expect(screen.getByText("@fontsource/jetbrains-mono")).toBeVisible();
    expect(screen.queryByText("@fontsource-variable/geist")).toBeNull();
  });

  it("labels the back button System & Shortcuts instead of stale System & About", () => {
    list();
    expect(screen.getByRole("button", { name: "System & Shortcuts" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "System & About" })).toBeNull();
  });
});
