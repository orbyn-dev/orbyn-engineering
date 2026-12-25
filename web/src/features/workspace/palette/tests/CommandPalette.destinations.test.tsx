import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { CommandPalette } from "../CommandPalette";

const DESTINATIONS = [
  { label: "Usage", query: "usage", hash: "#/usage" },
  { label: "Scheduled tasks", query: "scheduled tasks", hash: "#/tasks" },
  { label: "Skills", query: "skills", hash: "#/skills" },
  { label: "Memory", query: "memory", hash: "#/memory" },
  { label: "Reviews", query: "reviews", hash: "#/pulls" },
  { label: "Issues", query: "issues", hash: "#/issues" },
  { label: "Review gate", query: "review gate", hash: "#/pulls?tab=gate" },
  { label: "Inspect", query: "inspect artifact", hash: "#/inspect" },
  { label: "Security review", query: "security review", hash: "#/security-review" },
] as const;

beforeEach(() => {
  installMockFetch();
  window.localStorage.clear();
  window.location.hash = "#/new";
  useConnection.setState({ crewPreview: false });
  useWorkspace.setState({ projects: { data: [], error: null, loading: false }, threads: {} });
});

afterEach(() => {
  vi.restoreAllMocks();
});

it("lists all top-level destinations in root palette", async () => {
  render(<CommandPalette start="root" onClose={() => undefined} />);
  const dialog = await screen.findByRole("dialog");
  const list = dialog.querySelector<HTMLElement>("#palette-list")!;
  for (const dest of DESTINATIONS) {
    expect(within(list).getByRole("option", { name: new RegExp(`^${dest.label}`) })).toBeVisible();
  }
});

it.each(DESTINATIONS)("filters by '$query' and navigates to $hash when selecting $label", async ({ label, query, hash }) => {
  const onClose = vi.fn();
  const user = userEvent.setup();
  render(<CommandPalette start="root" onClose={onClose} />);
  const dialog = await screen.findByRole("dialog");
  const input = within(dialog).getByRole("combobox");
  await user.type(input, query);
  const list = dialog.querySelector<HTMLElement>("#palette-list")!;
  const button = within(list).getByRole("option", { name: new RegExp(`^${label}`) });
  expect(button).toBeVisible();
  await user.click(button);
  expect(onClose).toHaveBeenCalledTimes(1);
  expect(window.location.hash).toBe(hash);
});
