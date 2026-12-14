import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { ScopedPreferencesChange } from "../../../generated/ScopedPreferencesChange";
import { installMockFetch } from "../../../test-support";
import { wire, wireWrites } from "../../../wire.test-support";
import { seedPreference } from "../rows/seedPreference.test-support";
import { SettingsScopeProvider } from "../rows/SettingsScopeContext";
import { daysWhenTurnedOn, WorktreeCleanup } from "./WorktreeCleanup";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  // One project's checkout is selected, as on a project's page in Settings.
  window.location.hash = "#/settings/worktrees?project=mock%3Ap-app&checkout=p-app";
});
const page = () => <SettingsScopeProvider section="worktrees"><WorktreeCleanup /></SettingsScopeProvider>;

const saves = () => wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/settings/preferences");
/** Whether a save of this edit reached the service. */
const sentEdit = (edit: unknown) => saves().some((call) => JSON.stringify((call.body as ScopedPreferencesChange).edits) === JSON.stringify({ worktree_cleanup: edit }));
/** Whether a save of this value reached the service. */
const sent = (value: unknown) => expect(sentEdit({ op: "set", value })).toBe(true);

/** The project's own policy, as saved on its page; seedPreference sets the environment's. */
const own = (value: unknown) => { mock.handle("PUT", "/api/projects/p-app/preferences", { values: { worktree_cleanup: value } }); };

const MODE = "Automatic worktree cleanup";
const mode = () => screen.findByRole("combobox", { name: MODE });
const ready = async (name: string) => {
  const select = await screen.findByRole("combobox", { name });
  await waitFor(() => expect(select).toBeEnabled());
  return select;
};
const RULES = ["Settled", "Merged", "Unchanged"];

it("is Inherit with Settled, Merged and Unchanged all Off for a project with no policy", async () => {
  render(page());
  expect(await mode()).toHaveValue("inherit");
  for (const rule of RULES) {
    const row = screen.getByText(rule).closest("[role=row]") as HTMLElement;
    expect(within(row).getByText("Off")).toBeVisible();
  }
  expect(screen.queryByRole("spinbutton")).toBeNull();
});

it("shows three rules under Custom, each with its own Off or On select", async () => {
  own({ mode: "custom", rules: { settled_after_days: 7, merged_after_days: 3, unchanged_after_days: null } });
  render(page());
  expect(await mode()).toHaveValue("custom");
  expect(await screen.findByRole("combobox", { name: "Settled" })).toHaveValue("on");
  expect(screen.getByRole("combobox", { name: "Merged" })).toHaveValue("on");
  expect(screen.getByRole("combobox", { name: "Unchanged" })).toHaveValue("off");
  expect(screen.getByRole("spinbutton", { name: "Settled: days" })).toHaveValue(7);
  expect(screen.getByRole("spinbutton", { name: "Merged: days" })).toHaveValue(3);
  expect(screen.queryByRole("spinbutton", { name: "Unchanged: days" })).toBeNull();
  expect(screen.getByText("Needs the work merged into the checked-out branch with Git. A squash merge does not count.")).toBeVisible();
  expect(screen.getByText("Nothing was done in the worktree since it was made.")).toBeVisible();
  expect(screen.getByText("Each rule counts its days from when the thread settled. 0 removes a worktree right after its thread settles.")).toBeVisible();
});

it("saves each rule's own value and leaves the other two rules out of the save", async () => {
  own({ mode: "custom", rules: { settled_after_days: 14, merged_after_days: null, unchanged_after_days: null } });
  const user = userEvent.setup();
  render(page());
  const days = async (name: string, value: string) => {
    const field = await screen.findByRole("spinbutton", { name });
    await waitFor(() => expect(field).toBeEnabled());
    field.focus();
    // One change event rather than keystrokes: typing into a field that is briefly disabled drops characters under load.
    fireEvent.change(field, { target: { value } });
    await user.tab();
  };
  await user.selectOptions(await ready("Merged"), "on");
  await waitFor(() => sent({ mode: "custom", rules: { merged_after_days: 7 } }));
  await days("Merged: days", "3");
  await waitFor(() => sent({ mode: "custom", rules: { merged_after_days: 3 } }));
  await user.selectOptions(await ready("Unchanged"), "on");
  await waitFor(() => sent({ mode: "custom", rules: { unchanged_after_days: 7 } }));
  await days("Settled: days", "0");
  await waitFor(() => sent({ mode: "custom", rules: { settled_after_days: 0 } }));
  await user.selectOptions(await ready("Merged"), "off");
  await waitFor(() => sent({ mode: "custom", rules: { merged_after_days: null } }));
  await waitFor(() => expect(screen.queryByRole("spinbutton", { name: "Merged: days" })).toBeNull());
  expect(screen.getByRole("spinbutton", { name: "Settled: days" })).toHaveValue(0);
  expect(screen.getByRole("spinbutton", { name: "Unchanged: days" })).toHaveValue(7);
});

it("turns Custom on from Off with every rule Off, so nothing starts removing worktrees", async () => {
  own({ mode: "off" });
  const user = userEvent.setup();
  render(page());
  expect(await mode()).toHaveValue("off");
  expect(screen.queryByRole("combobox", { name: "Settled" })).toBeNull();
  await user.selectOptions(await ready(MODE), "custom");
  await waitFor(() => sent({ mode: "custom", rules: { settled_after_days: null, merged_after_days: null, unchanged_after_days: null } }));
  expect(await screen.findByRole("combobox", { name: "Settled" })).toHaveValue("off");
});

it("turns Custom on from Inherit keeping the Settled age in force today, with Merged and Unchanged Off", async () => {
  seedPreference(mock, "storage_cleanup", { worktree_settled_after_days: 14 });
  const user = userEvent.setup();
  render(page());
  await user.selectOptions(await ready(MODE), "custom");
  await waitFor(() => sent({ mode: "custom", rules: { settled_after_days: 14, merged_after_days: null, unchanged_after_days: null } }));
  expect(await screen.findByRole("spinbutton", { name: "Settled: days" })).toHaveValue(14);
});

it("shows the environment's three values read-only under Inherit", async () => {
  seedPreference(mock, "worktree_cleanup", { mode: "custom", rules: { settled_after_days: 14, merged_after_days: 3, unchanged_after_days: null } });
  render(page());
  expect(await mode()).toHaveValue("inherit");
  const value = (rule: string) => within(screen.getByText(rule).closest("[role=row]") as HTMLElement).getByText(/days$|^Off$/).textContent;
  await waitFor(() => expect(value("Settled")).toBe("14 days"));
  expect(value("Merged")).toBe("3 days");
  expect(value("Unchanged")).toBe("Off");
  expect(screen.getByText("from Test computer")).toBeVisible();
  expect(screen.queryByRole("spinbutton")).toBeNull();
  expect(screen.queryByRole("combobox", { name: "Settled" })).toBeNull();
});

it("resolves Inherit's Settled from the older global age, and keeps Merged and Unchanged Off", async () => {
  seedPreference(mock, "storage_cleanup", { worktree_settled_after_days: 14 });
  render(page());
  expect(await mode()).toHaveValue("inherit");
  const value = (rule: string) => (screen.getByText(rule).closest("[role=row]") as HTMLElement).lastElementChild?.textContent;
  await waitFor(() => expect(value("Settled")).toBe("14 days"));
  expect(value("Merged")).toBe("Off");
  expect(value("Unchanged")).toBe("Off");
});

it("reads every rule as Off under Inherit when the environment's cleanup is Off", async () => {
  seedPreference(mock, "storage_cleanup", { worktree_settled_after_days: 14 });
  seedPreference(mock, "worktree_cleanup", { mode: "off" });
  render(page());
  expect(await mode()).toHaveValue("inherit");
  await waitFor(() => expect((screen.getByText("Settled").closest("[role=row]") as HTMLElement).lastElementChild?.textContent).toBe("Off"));
  expect((screen.getByText("Merged").closest("[role=row]") as HTMLElement).lastElementChild?.textContent).toBe("Off");
});

it("shows the error and saves nothing for a day count outside 0 to 3650 or not whole, then saves a good one", async () => {
  own({ mode: "custom", rules: { settled_after_days: 7, merged_after_days: 3, unchanged_after_days: null } });
  const user = userEvent.setup();
  render(page());
  const field = await screen.findByRole("spinbutton", { name: "Merged: days" });
  await waitFor(() => expect(field).toBeEnabled());
  const before = saves().length;
  for (const bad of ["4000", "-1", "2.5"]) {
    field.focus();
    fireEvent.change(field, { target: { value: bad } });
    await user.tab();
    expect(await screen.findByRole("alert")).toHaveTextContent("Enter a whole number from 0 to 3650.");
    expect(field).toHaveAttribute("aria-invalid", "true");
    expect(field).toHaveValue(Number(bad));
  }
  expect(saves().length).toBe(before);
  // The other rules keep their own values.
  expect(screen.getByRole("spinbutton", { name: "Settled: days" })).toHaveValue(7);
  field.focus();
  fireEvent.change(field, { target: { value: "3650" } });
  await user.tab();
  await waitFor(() => sent({ mode: "custom", rules: { merged_after_days: 3650 } }));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
});

it("hides the rules under Off and saves Inherit as inherit", async () => {
  own({ mode: "custom", rules: { settled_after_days: 14 } });
  const user = userEvent.setup();
  render(page());
  await user.selectOptions(await ready(MODE), "off");
  await waitFor(() => sent({ mode: "off" }));
  await waitFor(() => expect(screen.queryByRole("combobox", { name: "Settled" })).toBeNull());
  await user.selectOptions(await ready(MODE), "inherit");
  await waitFor(() => expect(sentEdit({ op: "inherit" })).toBe(true));
  expect(await screen.findByText("from Test computer")).toBeVisible();
});

it("gives each project in All projects its own Off, Custom or Inherit and its own rules", async () => {
  window.location.hash = "#/settings/worktrees";
  seedPreference(mock, "worktree_cleanup", { mode: "custom", rules: { settled_after_days: 14 } });
  const user = userEvent.setup();
  render(page());
  const table = await screen.findByRole("table", { name: "Automatic worktree cleanup by project" });
  const selects = within(table).getAllByRole("combobox").filter((select) => select.getAttribute("aria-label")?.startsWith(`${MODE} for `));
  expect(selects.length).toBeGreaterThan(1);
  for (const select of selects) expect(select).toHaveValue("inherit");
  const first = selects[0]!;
  await waitFor(() => expect(first).toBeEnabled());
  await user.selectOptions(first, "custom");
  await waitFor(() => sent({ mode: "custom", rules: { settled_after_days: 14, merged_after_days: null, unchanged_after_days: null } }));
  const project = first.getAttribute("aria-label")!.slice(`${MODE} for `.length);
  expect(await screen.findByRole("combobox", { name: `Merged for ${project}` })).toHaveValue("off");
  expect(screen.getAllByRole("combobox", { name: /^Merged for / })).toHaveLength(1);
});

/** What each save sent: the checkout or group it was scoped to, and its edit. */
const savedScopes = () => saves().map((call) => {
  const body = call.body as ScopedPreferencesChange;
  return { selection: body.scope.selection, edit: body.edits.worktree_cleanup };
});
const OFF_RULES = { settled_after_days: null, merged_after_days: null, unchanged_after_days: null };
const ownOf = (id: string, value: unknown) => { mock.handle("PUT", `/api/projects/${id}/preferences`, { values: { worktree_cleanup: value } }); };
const GROUP = "mock:group:p-app+p-site";
const checkoutSelection = (id: string) => ({ kind: "checkout", group_key: GROUP, project_id: id });

it("writes each checkout's own rules when a Mixed group moves to Custom, never an empty rule set", async () => {
  mock.groupProjects(["p-app", "p-site"]);
  window.location.hash = `#/settings/worktrees?project=${encodeURIComponent(GROUP)}`;
  // A is Off but keeps a zero-day Merged rule; B is Custom with Settled 14.
  ownOf("p-app", { mode: "off", rules: { merged_after_days: 0 } });
  ownOf("p-site", { mode: "custom", rules: { settled_after_days: 14 } });
  const user = userEvent.setup();
  render(page());
  const select = await ready(MODE);
  expect(select).toHaveValue("mixed");
  await user.selectOptions(select, "custom");
  await waitFor(() => expect(saves()).toHaveLength(2));
  expect(savedScopes()).toEqual([
    { selection: checkoutSelection("p-app"), edit: { op: "set", value: { mode: "custom", rules: OFF_RULES } } },
    { selection: checkoutSelection("p-site"), edit: { op: "set", value: { mode: "custom", rules: { ...OFF_RULES, settled_after_days: 14 } } } },
  ]);
});

it("reads every checkout of a group in All projects: Mixed when they differ, then writes each one's own rules", async () => {
  window.location.hash = "#/settings/worktrees";
  mock.groupProjects(["p-app", "p-site"]);
  ownOf("p-app", { mode: "off" });
  ownOf("p-site", { mode: "custom", rules: { settled_after_days: 14 } });
  const user = userEvent.setup();
  render(page());
  const table = await screen.findByRole("table", { name: "Automatic worktree cleanup by project" });
  const mixedSelect = within(table).getAllByRole("combobox").find((entry) => (entry as HTMLSelectElement).value === "mixed") as HTMLSelectElement;
  await waitFor(() => expect(mixedSelect).toBeEnabled());
  await user.selectOptions(mixedSelect, "custom");
  await waitFor(() => expect(saves()).toHaveLength(2));
  expect(savedScopes()).toEqual([
    { selection: checkoutSelection("p-app"), edit: { op: "set", value: { mode: "custom", rules: OFF_RULES } } },
    { selection: checkoutSelection("p-site"), edit: { op: "set", value: { mode: "custom", rules: { ...OFF_RULES, settled_after_days: 14 } } } },
  ]);
});

/** The revision of a setting as the service holds it now, read with the scope of the page's first read. */
const revisionNow = async (): Promise<string> => {
  const read = wire().find((call) => call.method === "POST" && call.path.endsWith("/preferences/query"))!;
  const response = await fetch(read.path, { method: "POST", body: JSON.stringify(read.body) });
  const result = await response.json() as { rows: { key: string; revision: string }[] };
  return result.rows.find((entry) => entry.key === "worktree_cleanup")!.revision;
};
const CONFLICT = "Settings changed. Reload before saving.";

it("saves against the revision the page rendered, so a change made elsewhere meanwhile is a conflict, not an overwrite", async () => {
  own({ mode: "custom", rules: { settled_after_days: 14, merged_after_days: null, unchanged_after_days: null } });
  const user = userEvent.setup();
  render(page());
  const select = await ready("Merged");
  const rendered = await revisionNow();
  // Another client changes the project's rules after the page rendered.
  own({ mode: "custom", rules: { settled_after_days: 3, merged_after_days: null, unchanged_after_days: null } });
  expect(await revisionNow()).not.toBe(rendered);
  await user.selectOptions(select, "on");
  expect(await screen.findByText(CONFLICT)).toBeVisible();
  expect(saves()).toHaveLength(1);
  expect((saves()[0]!.body as ScopedPreferencesChange).if_match).toEqual({ worktree_cleanup: rendered });
  // The page read again: it now shows the other client's value.
  await waitFor(() => expect(screen.getByRole("spinbutton", { name: "Settled: days" })).toHaveValue(3));
});

it("sends no later checkout once one changed elsewhere, and keeps the steps already written", async () => {
  mock.groupProjects(["p-app", "p-site"]);
  window.location.hash = `#/settings/worktrees?project=${encodeURIComponent(GROUP)}`;
  ownOf("p-app", { mode: "off" });
  ownOf("p-site", { mode: "custom", rules: { settled_after_days: 14 } });
  const user = userEvent.setup();
  render(page());
  const select = await ready(MODE);
  expect(select).toHaveValue("mixed");
  // The second checkout changes after the page rendered.
  ownOf("p-site", { mode: "custom", rules: { settled_after_days: 30 } });
  await user.selectOptions(select, "custom");
  expect(await screen.findByText(CONFLICT)).toBeVisible();
  expect(savedScopes()).toEqual([
    { selection: checkoutSelection("p-app"), edit: { op: "set", value: { mode: "custom", rules: OFF_RULES } } },
  ]);
});

it("sends nothing when the older global age an Inherit checkout shows changed elsewhere before Mixed moves to Custom", async () => {
  seedPreference(mock, "storage_cleanup", { worktree_settled_after_days: 14 });
  mock.groupProjects(["p-app", "p-site"]);
  window.location.hash = `#/settings/worktrees?project=${encodeURIComponent(GROUP)}`;
  ownOf("p-site", { mode: "custom", rules: { settled_after_days: 5 } });
  const user = userEvent.setup();
  render(page());
  const select = await ready(MODE);
  expect(select).toHaveValue("mixed");
  seedPreference(mock, "storage_cleanup", { worktree_settled_after_days: 30 });
  await user.selectOptions(select, "custom");
  expect(await screen.findByText(CONFLICT)).toBeVisible();
  expect(saves()).toHaveLength(0);
});

it("still writes Mixed to Custom when the older global age is unchanged", async () => {
  seedPreference(mock, "storage_cleanup", { worktree_settled_after_days: 14 });
  mock.groupProjects(["p-app", "p-site"]);
  window.location.hash = `#/settings/worktrees?project=${encodeURIComponent(GROUP)}`;
  ownOf("p-site", { mode: "custom", rules: { settled_after_days: 5 } });
  const user = userEvent.setup();
  render(page());
  const select = await ready(MODE);
  await user.selectOptions(select, "custom");
  await waitFor(() => expect(saves()).toHaveLength(2));
  expect(savedScopes()[0]).toEqual({ selection: checkoutSelection("p-app"),
    edit: { op: "set", value: { mode: "custom", rules: { ...OFF_RULES, settled_after_days: 14 } } } });
});

it("sends nothing when the older global age changed elsewhere before an Inherit checkout turns Custom", async () => {
  seedPreference(mock, "storage_cleanup", { worktree_settled_after_days: 14 });
  const user = userEvent.setup();
  render(page());
  const select = await ready(MODE);
  seedPreference(mock, "storage_cleanup", { worktree_settled_after_days: 30 });
  await user.selectOptions(select, "custom");
  expect(await screen.findByText(CONFLICT)).toBeVisible();
  expect(saves()).toHaveLength(0);
});

it("sends nothing when the first checkout changed elsewhere", async () => {
  mock.groupProjects(["p-app", "p-site"]);
  window.location.hash = `#/settings/worktrees?project=${encodeURIComponent(GROUP)}`;
  ownOf("p-app", { mode: "off" });
  ownOf("p-site", { mode: "custom", rules: { settled_after_days: 14 } });
  const user = userEvent.setup();
  render(page());
  const select = await ready(MODE);
  ownOf("p-app", { mode: "custom", rules: { merged_after_days: 0 } });
  await user.selectOptions(select, "custom");
  expect(await screen.findByText(CONFLICT)).toBeVisible();
  expect(saves()).toHaveLength(0);
});

it("in All projects, writes a group only while it still reads as rendered", async () => {
  window.location.hash = "#/settings/worktrees";
  mock.groupProjects(["p-app", "p-site"]);
  ownOf("p-app", { mode: "off" });
  ownOf("p-site", { mode: "custom", rules: { settled_after_days: 14 } });
  const user = userEvent.setup();
  render(page());
  const table = await screen.findByRole("table", { name: "Automatic worktree cleanup by project" });
  const mixedSelect = within(table).getAllByRole("combobox").find((entry) => (entry as HTMLSelectElement).value === "mixed") as HTMLSelectElement;
  await waitFor(() => expect(mixedSelect).toBeEnabled());
  ownOf("p-app", { mode: "custom", rules: { merged_after_days: 0 } });
  await user.selectOptions(mixedSelect, "custom");
  expect(await screen.findByText(CONFLICT)).toBeVisible();
  expect(saves()).toHaveLength(0);
});

it("lets each rule row wrap its controls under its name in a narrow window without a container query", () => {
  const css = [
    "src/features/settings/styles/design-layout.css",
    "src/features/settings/styles/design-controls.css",
    "src/features/settings/styles/design-sections.css",
    "src/features/settings/styles/design-pages.css",
  ].map((file) => readFileSync(join(process.cwd(), file), "utf8").replace(/\/\*[\s\S]*?\*\//g, "")).join("\n");
  expect(css).toMatch(/\.set-tbl\.cleanup \.set-tr\.cleanup-rule\s*\{[^}]*display: flex;[^}]*flex-wrap: wrap;/s);
  expect(css).toMatch(/\.cleanup-rule-name\s*\{[^}]*flex: 1 1 260px;[^}]*min-width: 0;/s);
  expect(css).toMatch(/\.cleanup-rule > \[role="cell"\]:last-child\s*\{[^}]*flex: 0 1 270px;/s);
  expect(css).not.toMatch(/\.set-tbl\.cleanup[^{]*\{[^}]*container-type/s);
});

it("turns on from Off at seven days whatever the field still says, and keeps a set number otherwise", () => {
  expect(daysWhenTurnedOn(null, "12")).toBe(7);
  expect(daysWhenTurnedOn(null, "")).toBe(7);
  expect(daysWhenTurnedOn(14, "30")).toBe(30);
  expect(daysWhenTurnedOn(14, "")).toBe(7);
});
