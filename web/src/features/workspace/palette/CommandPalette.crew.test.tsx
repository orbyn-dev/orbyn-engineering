import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { CommandPalette } from "./CommandPalette";

const CREW_TARGETS = [
  { label: "Crew · Team", meta: "Your project bot team", hash: "#/crew/team" },
  { label: "Crew · Activity", meta: "Active runs and delegations", hash: "#/crew/activity" },
  { label: "Crew · Reviewer ledger", meta: "Review gate passes and blockers", hash: "#/crew/activity?filter=reviewer" },
  { label: "Crew · Inbox", meta: "Questions and held commands", hash: "#/crew/inbox" },
  { label: "Crew · Project setup", meta: "Configure roles with Chief of Staff", hash: "#/crew/setup" },
  { label: "Settings · Crew & Bots", meta: "Team defaults and per-project overrides", hash: "#/settings/crew" },
] as const;

beforeEach(() => {
  installMockFetch();
  window.localStorage.clear();
  window.location.hash = "#/new";
  useConnection.setState({ crewPreview: false });
  useWorkspace.setState({ projects: { data: [], error: null, loading: false }, threads: {} });
});

afterEach(() => {
  useConnection.setState({ crewPreview: false });
  vi.restoreAllMocks();
});

it("hides Crew Quick Jump entries while keeping Settings · Crew & Bots in the 7-tab Settings list", async () => {
  render(<CommandPalette start="root" onClose={() => undefined} />);
  const dialog = await screen.findByRole("dialog");
  const list = dialog.querySelector<HTMLElement>("#palette-list")!;
  expect([...list.querySelectorAll(".palette-group")].map((group) => group.textContent)).toEqual(["Commands", "Navigate", "More commands", "Settings"]);
  for (const target of CREW_TARGETS.filter((entry) => entry.label.startsWith("Crew ·"))) {
    expect(within(list).queryByRole("option", { name: new RegExp(target.label) })).toBeNull();
  }
  expect(within(list).queryByRole("option", { name: /^Crew$/ })).toBeNull();
  expect(within(list).getByRole("option", { name: /Settings · Crew & Bots/ })).toBeVisible();
});

it("lists all Crew Quick Jump entries and Settings · Crew when Crew Preview is on and filters by query", async () => {
  useConnection.setState({ crewPreview: true });
  const user = userEvent.setup();
  render(<CommandPalette start="root" onClose={() => undefined} />);
  const dialog = await screen.findByRole("dialog");
  const list = dialog.querySelector<HTMLElement>("#palette-list")!;
  expect([...list.querySelectorAll(".palette-group")].map((group) => group.textContent)).toEqual(["Commands", "Navigate", "More commands", "Crew", "Settings"]);
  for (const target of CREW_TARGETS) {
    const button = within(list).getByRole("option", { name: new RegExp(target.label) });
    expect(button).toBeVisible();
    expect(button).toHaveTextContent(target.meta);
  }

  const input = within(dialog).getByRole("combobox");
  await user.type(input, "reviewer ledger");
  expect([...list.querySelectorAll(".palette-group")].map((group) => group.textContent)).toEqual(["Crew"]);
  expect(within(list).getByRole("option", { name: /Crew · Reviewer ledger/ })).toBeVisible();
  expect(within(list).queryByRole("option", { name: /Crew · Team/ })).toBeNull();
});

it.each(CREW_TARGETS)("navigates to $hash when selecting $label", async ({ label, hash }) => {
  useConnection.setState({ crewPreview: true });
  const onClose = vi.fn();
  const user = userEvent.setup();
  render(<CommandPalette start="root" onClose={onClose} />);
  const dialog = await screen.findByRole("dialog");
  const list = dialog.querySelector<HTMLElement>("#palette-list")!;
  await user.click(within(list).getByRole("option", { name: new RegExp(label) }));
  expect(onClose).toHaveBeenCalledTimes(1);
  expect(window.location.hash).toBe(hash);
});
