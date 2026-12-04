import { render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it } from "vitest";
import { installMockFetch } from "../../../test-support";
import { useWorkspace } from "../../../product/state/workspace";
import { CommandPalette } from "./CommandPalette";

beforeEach(() => {
  installMockFetch();
  window.localStorage.clear();
  window.location.hash = "#/threads/frame-palette-thread";
});

it("palette: lists the actions, one row per settings section, then threads with their age, and names its keys in the footer", async () => {
  useWorkspace.setState({
    threads: {
      "frame-palette-thread": { id: "frame-palette-thread", project_id: "frame-palette-project", title: "Calendar feed token", cwd: "/repo", updated_at: new Date(Date.now() - 3 * 3_600_000).toISOString() },
    } as never,
  });
  render(<CommandPalette start="root" onClose={() => undefined} />);
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getByRole("combobox")).toBeVisible();
  const list = dialog.querySelector<HTMLElement>("#palette-list")!;
  const rows = () => [...list.children].map((child) => child.textContent);
  await waitFor(() => expect(within(list).getByRole("button", { name: /Calendar feed token/ })).toBeVisible());
  expect([...list.querySelectorAll(".palette-group")].map((group) => group.textContent)).toEqual(["Actions", "Settings", "Threads"]);
  for (const action of ["Toggle theme", "New thread", "New thread in...", "Add project", "Restart agent session"]) {
    expect(within(list).getByRole("button", { name: action })).toBeVisible();
  }
  for (const section of ["General", "Appearance", "Chat", "Threads"]) {
    expect(within(list).getAllByRole("button", { name: new RegExp(`^${section}$`) }).length).toBeGreaterThan(0);
  }
  expect(within(list).getByRole("button", { name: /Calendar feed token/ })).toHaveTextContent("3h");
  expect(rows().length).toBeGreaterThan(5);
  const footer = dialog.querySelector(".palette-foot")!;
  expect(footer).toHaveTextContent("↑↓ Navigate");
  expect(footer).toHaveTextContent("Enter Select");
  expect(footer).toHaveTextContent("Esc Close");
});
