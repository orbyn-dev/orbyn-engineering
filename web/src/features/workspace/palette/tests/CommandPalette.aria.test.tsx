import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { CommandPalette } from "../CommandPalette";

beforeEach(() => {
  installMockFetch();
  window.localStorage.clear();
  window.location.hash = "#/new";
  useConnection.setState({ crewPreview: false });
  useWorkspace.setState({ projects: { data: [], error: null, loading: false }, threads: {} });
});

describe("CommandPalette combobox and listbox ARIA", () => {
  it("links combobox -> aria-controls -> listbox and moves aria-selected on ArrowDown/ArrowUp while keeping combobox focus", async () => {
    const user = userEvent.setup();
    render(<CommandPalette start="root" onClose={() => undefined} />);

    const combobox = await screen.findByRole("combobox", { name: "Search" });
    expect(combobox).toHaveFocus();
    expect(combobox).toHaveAttribute("aria-expanded", "true");

    const controlsId = combobox.getAttribute("aria-controls");
    expect(controlsId).toBe("palette-list");
    const listbox = document.getElementById(controlsId!)!;
    expect(listbox).toHaveAttribute("role", "listbox");
    expect(listbox).toHaveAttribute("aria-label", "Search results");

    const headings = [...listbox.querySelectorAll(".palette-group")];
    expect(headings.length).toBeGreaterThan(0);
    for (const heading of headings) expect(heading).toHaveAttribute("role", "presentation");
    for (const child of Array.from(listbox.children)) {
      expect(["option", "presentation"]).toContain(child.getAttribute("role"));
    }

    const options = within(listbox).getAllByRole("option");
    expect(options.length).toBeGreaterThan(2);
    for (const option of options) expect(option).toHaveAttribute("tabindex", "-1");

    expect(options[0]).toHaveAttribute("aria-selected", "true");
    expect(options[1]).toHaveAttribute("aria-selected", "false");
    expect(combobox).toHaveAttribute("aria-activedescendant", options[0]!.id);

    await user.keyboard("{ArrowDown}");
    expect(combobox).toHaveFocus();
    expect(options[0]).toHaveAttribute("aria-selected", "false");
    expect(options[1]).toHaveAttribute("aria-selected", "true");
    expect(combobox).toHaveAttribute("aria-activedescendant", options[1]!.id);

    await user.keyboard("{ArrowUp}");
    expect(combobox).toHaveFocus();
    expect(options[0]).toHaveAttribute("aria-selected", "true");
    expect(options[1]).toHaveAttribute("aria-selected", "false");
    expect(combobox).toHaveAttribute("aria-activedescendant", options[0]!.id);
  });
});
