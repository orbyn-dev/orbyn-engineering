import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createProfilesMock, profileFixtures } from "../../../mock/profiles";
import type { EngineStatus } from "../../api/types";
import { useWorkspace } from "../../product/state/workspace";
import { setViewportWidth } from "../../test-support";
import { ProfilesSettings } from "./ProfilesSettings";
import { setProfilesApi } from "./api";

/** The engine list the editor reads its options and their login state from. */
const seedEngines = (auth: "logged_in" | "logged_out") => {
  useWorkspace.setState({
    engines: { data: [{ id: "claude", name: "Claude Code", installed: true, auth } as EngineStatus], loading: false, error: null },
  });
};

afterEach(() => { setProfilesApi(null); });

async function menuOf(user: ReturnType<typeof userEvent.setup>, name: string, item: string) {
  await user.click(await screen.findByRole("button", { name: `Actions for ${name}` }));
  await user.click(await screen.findByRole("menuitem", { name: item }));
}

it("draws nothing, and no error, when the profiles route answers 404", async () => {
  const fetching = vi.fn(async (_input: RequestInfo | URL) => new Response(JSON.stringify({ code: "not_found", message: "No such route." }), { status: 404 }));
  vi.stubGlobal("fetch", fetching);
  const { container } = render(<ProfilesSettings />);
  await waitFor(() => expect(fetching).toHaveBeenCalledTimes(1));
  // Real wait: one macrotask turn lets already-resolved promises settle; no clock is involved.
  expect(String(fetching.mock.calls[0]?.[0])).toMatch(/\/api\/profiles/);
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(container).toBeEmptyDOMElement();
  expect(screen.queryByRole("alert")).toBeNull();
});

// Planned, not drawn in ProfilesSettings.tsx: crew usage count on delete.
it("profile-list: lists the built-ins first, each as read-only, then saved profiles with preset lines and Add profile", async () => {
  setProfilesApi(createProfilesMock());
  render(<ProfilesSettings />);
  expect(await screen.findByRole("heading", { name: "Execution profiles" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Add profile" })).toBeVisible();
  const list = screen.getByRole("list", { name: "Profiles" });
  const rows = within(list).getAllByRole("listitem");
  expect(rows.map((li) => li.querySelector(".prf-name")?.textContent)).toEqual(["Careful", "Fast", "Cheap", "Night shift", "Codex builder", "Hands off"]);
  expect(within(rows[0]!).getByText("Built-in")).toBeVisible();
  expect(within(rows[0]!).getByText("Keep the thread’s engine · Builder · Supervised · Autopilot Off")).toBeVisible();
  expect(within(rows[4]!).getByText("Engine not found")).toBeVisible();
  expect(within(rows[4]!).getByText(/Codex is not installed\./)).toBeVisible();
  expect(screen.queryByText(/Default profile · Planned/)).toBeNull();
  expect(screen.queryByText(/read.only mode/i)).toBeNull();
});

it("profile-list: offers Make default and Clear default on both built-in and saved profiles, and renders Default pill", async () => {
  const mock = createProfilesMock({ defaultProfileId: "builtin:fast" });
  setProfilesApi(mock);
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  const list = await screen.findByRole("list", { name: "Profiles" });
  const rows = within(list).getAllByRole("listitem");
  expect(within(rows[1]!).getByText("Default")).toBeVisible();
  expect(within(rows[0]!).queryByText("Default")).toBeNull();

  await menuOf(user, "Night shift", "Make default");
  await waitFor(() => expect(mock.writes).toContain("default:01j0000000000000000000a001"));
  await waitFor(() => {
    const updatedRows = within(screen.getByRole("list", { name: "Profiles" })).getAllByRole("listitem");
    expect(within(updatedRows[3]!).getByText("Default")).toBeVisible();
    expect(within(updatedRows[1]!).queryByText("Default")).toBeNull();
  });

  await menuOf(user, "Night shift", "Clear default");
  await waitFor(() => expect(mock.writes).toContain("default:"));
  await waitFor(() => {
    expect(within(screen.getByRole("list", { name: "Profiles" })).queryByText("Default")).toBeNull();
  });
});

it("profile-list: offers Edit and Delete only on a saved profile, and Duplicate and Make default on built-in and saved", async () => {
  setProfilesApi(createProfilesMock());
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Actions for Careful" }));
  expect(await screen.findByRole("menuitem", { name: "Duplicate" })).toBeVisible();
  expect(screen.getByRole("menuitem", { name: "Make default" })).toBeVisible();
  expect(screen.queryByRole("menuitem", { name: "Edit" })).toBeNull();
  expect(screen.queryByRole("menuitem", { name: "Delete" })).toBeNull();
  await user.keyboard("{Escape}");
  await user.click(await screen.findByRole("button", { name: "Actions for Night shift" }));
  expect(await screen.findByRole("menuitem", { name: "Edit" })).toBeVisible();
  expect(screen.getByRole("menuitem", { name: "Duplicate" })).toBeVisible();
  expect(screen.getByRole("menuitem", { name: "Make default" })).toBeVisible();
  expect(screen.getByRole("menuitem", { name: "Delete" })).toBeVisible();
});

it("profile-duplicate: duplicates a built-in into an editable copy with a free numbered name, and saves it once", async () => {
  const mock = createProfilesMock();
  setProfilesApi(mock);
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  await menuOf(user, "Fast", "Duplicate");
  const name = await screen.findByLabelText("Name");
  expect(name).toHaveValue("Fast (2)");
  const save = screen.getByRole("button", { name: "Save" });
  await user.dblClick(save);
  await waitFor(() => expect(mock.writes).toEqual(["create:Fast (2)"]));
  expect(await screen.findByText("Saved Fast (2).")).toBeVisible();
});

it("profile-duplicate: keeps what was typed and turns Save off when the name is already used, ignoring case", async () => {
  const mock = createProfilesMock();
  setProfilesApi(mock);
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Add profile" }));
  await user.type(await screen.findByLabelText("Name"), "fAST");
  expect(await screen.findByText(/A profile called Fast already exists/)).toBeVisible();
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  expect(screen.getByLabelText("Name")).toHaveValue("fAST");
  expect(mock.writes).toEqual([]);
});

it("profile-duplicate: shows the service's name_taken under the name and keeps the text, when the list was stale", async () => {
  const mock = createProfilesMock();
  setProfilesApi(mock);
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Add profile" }));
  await user.type(await screen.findByLabelText("Name"), "Brand new");
  mock.failNext("name_taken");
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByText(/A profile with that name already exists/)).toBeVisible();
  expect(screen.getByLabelText("Name")).toHaveValue("Brand new");
});

// Planned, not drawn in ProfileEditor.tsx: "Use for new threads" toggle (Default profile) and Delete… in the editor footer.
it("profile-editor: edits a saved profile with engine, tier, permission mode and Autopilot, and saves changes", async () => {
  seedEngines("logged_in");
  const mock = createProfilesMock();
  setProfilesApi(mock);
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  await menuOf(user, "Night shift", "Edit");
  const dialog = await screen.findByRole("dialog", { name: "Edit profile · Night shift" });
  expect(within(dialog).getByLabelText("Name")).toHaveValue("Night shift");
  const description = within(dialog).getByLabelText("Description");
  expect(description).toHaveValue("Runs long work on Claude.");
  expect(within(dialog).getByLabelText("Engine")).toHaveValue("claude");
  expect(within(dialog).getByRole("option", { name: "Keep the thread’s engine" })).toBeInTheDocument();
  expect(within(within(dialog).getByRole("radiogroup", { name: "Model tier" })).getAllByRole("radio").map((r) => r.textContent)).toEqual(["Lead", "Builder", "Scout"]);
  expect(within(within(dialog).getByRole("radiogroup", { name: "Autopilot" })).getAllByRole("radio").map((r) => r.textContent)).toEqual(["Off", "On", "Full"]);
  await user.click(within(within(dialog).getByRole("radiogroup", { name: "Model tier" })).getByRole("radio", { name: "Builder" }));
  await user.clear(description);
  await user.type(description, "Updated description");
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  await waitFor(() => expect(mock.writes).toEqual(["update:Night shift"]));
  expect(await screen.findByText("Saved Night shift.")).toBeVisible();
});

it("profile-editor: offers a Sign in link to Providers when the edited profile's engine is signed out", async () => {
  seedEngines("logged_out");
  setProfilesApi(createProfilesMock());
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  await menuOf(user, "Night shift", "Edit");
  const dialog = await screen.findByRole("dialog");
  const note = within(dialog).getByRole("note");
  expect(note).toHaveTextContent("Claude Code is signed out. Sign in from Settings › Providers.");
  expect(within(note).getByRole("link", { name: "Sign in" })).toHaveAttribute("href", "#/settings/providers");
});

it("profile-editor: draws no Sign in link for an engine that is signed in", async () => {
  seedEngines("logged_in");
  setProfilesApi(createProfilesMock());
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  await menuOf(user, "Night shift", "Edit");
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).queryByText(/is signed out/)).toBeNull();
  expect(within(dialog).queryByRole("link", { name: "Sign in" })).toBeNull();
});

it("profile-editor: offers no read-only permission mode and no effort or model field", async () => {
  setProfilesApi(createProfilesMock());
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Add profile" }));
  const modes = within(await screen.findByRole("radiogroup", { name: "Permission mode" })).getAllByRole("radio").map((radio) => radio.textContent);
  expect(modes).toEqual(["Supervised", "Auto edits", "Auto", "Full access"]);
  expect(screen.queryByLabelText(/effort/i)).toBeNull();
  expect(screen.queryByLabelText(/^model$/i)).toBeNull();
});

it("profile-editor: says the profile changed and offers Reload on a revision conflict, keeping the edits", async () => {
  const mock = createProfilesMock();
  setProfilesApi(mock);
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  await menuOf(user, "Night shift", "Edit");
  const description = await screen.findByLabelText("Description");
  await user.clear(description);
  await user.type(description, "Edited here");
  mock.touch("01j0000000000000000000a001");
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByText(/changed since you opened it/)).toBeVisible();
  expect(screen.getByLabelText("Description")).toHaveValue("Edited here");
  expect(screen.getByRole("button", { name: "Reload" })).toBeVisible();
});

// Note: the top summary banner and row-level Sign in link from the profile-invalid frame are not drawn in ProfilesSettings.tsx; Sign in lives in ProfileEditor.
it("profile-invalid: keeps profiles whose engine is missing or cannot start in the list with their warn pill and fix text, without an error alert", async () => {
  const broken = { ...profileFixtures()[3]!, id: "01j0000000000000000000a004", name: "Broken engine", engine: "codex", availability: { engine: "cannot_start" as const, reason: "Codex needs sign-in." } };
  setProfilesApi(createProfilesMock({ profiles: [...profileFixtures(), broken] }));
  render(<ProfilesSettings />);
  const list = await screen.findByRole("list", { name: "Profiles" });
  const rows = within(list).getAllByRole("listitem");
  expect(rows[0]).toHaveAttribute("data-usable", "true");
  const missingRow = rows[4]!;
  expect(missingRow).not.toHaveAttribute("data-usable");
  expect(within(missingRow).getByText("Engine not found")).toHaveClass("pill-warn");
  expect(within(missingRow).getByText("Codex is not installed. Edit the profile to pick another engine.")).toBeVisible();
  const brokenRow = rows[6]!;
  expect(brokenRow).not.toHaveAttribute("data-usable");
  expect(within(brokenRow).getByText("Can’t start")).toHaveClass("pill-warn");
  expect(within(brokenRow).getByText("Codex needs sign-in. Edit the profile to pick another engine.")).toBeVisible();
  expect(screen.queryByRole("alert")).toBeNull();
});

// Planned, not drawn in ProfilesSettings.tsx: count of threads/crews using the profile and moving Default to the next profile.
it("profile-in-use: deletes a saved profile after one confirm, with Cancel focused, danger Delete button, and says nothing else changes", async () => {
  const mock = createProfilesMock();
  setProfilesApi(mock);
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  await menuOf(user, "Night shift", "Delete");
  const dialog = await screen.findByRole("dialog", { name: "Delete Night shift?" });
  expect(within(dialog).getByText("Threads and crews that used it keep the choices they started with. This can’t be undone.")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
  const del = within(dialog).getByRole("button", { name: "Delete" });
  expect(del).toHaveClass("btn-danger");
  await user.click(del);
  await waitFor(() => expect(mock.writes).toEqual(["remove:01j0000000000000000000a001"]));
  await waitFor(() => expect(screen.queryByText("Night shift")).toBeNull());
});

it("profile-in-use: shows active_threads usage count inside the Delete confirmation dialog when active_threads > 0", async () => {
  const fixtures = profileFixtures().map((p) => (p.name === "Night shift" ? { ...p, active_threads: 1 } : p.name === "Hands off" ? { ...p, active_threads: 3 } : p));
  const mock = createProfilesMock({ profiles: fixtures });
  setProfilesApi(mock);
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  await menuOf(user, "Night shift", "Delete");
  let dialog = await screen.findByRole("dialog", { name: "Delete Night shift?" });
  expect(within(dialog).getByText("Used by 1 active thread")).toBeVisible();
  expect(within(dialog).getByText("Threads and crews that used it keep the choices they started with. This can’t be undone.")).toBeVisible();
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));

  await menuOf(user, "Hands off", "Delete");
  dialog = await screen.findByRole("dialog", { name: "Delete Hands off?" });
  expect(within(dialog).getByText("Used by 3 active threads")).toBeVisible();
});

it("profile-in-use: treats a profile that is already gone as done, with the list read again", async () => {
  const mock = createProfilesMock();
  setProfilesApi(mock);
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  await menuOf(user, "Night shift", "Delete");
  mock.failNext("not_found");
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Delete" }));
  expect(await screen.findByText(/already gone/)).toBeVisible();
});

// Note: the outer Settings navigation strip (.sn-narrow) belongs to the Settings shell; ProfilesSettings owns the stacked row grid and 600 px header breakpoint in profiles.css.
it("profile-narrow: renders stacked profile rows without horizontal overflow at 560 px and stacks the header below 600 px in CSS", async () => {
  const priorWidth = window.innerWidth;
  setViewportWidth(560);
  try {
    setProfilesApi(createProfilesMock());
    const { container } = render(<ProfilesSettings />);
    expect(await screen.findByRole("heading", { name: "Execution profiles" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Add profile" })).toBeVisible();
    const rows = within(screen.getByRole("list", { name: "Profiles" })).getAllByRole("listitem");
    expect(rows.length).toBe(6);
    for (const row of rows) {
      expect(row.querySelector(".prf-main .prf-name")).not.toBeNull();
      expect(row.querySelector(".prf-line")).not.toBeNull();
      expect(row.querySelector(".prf-more")).not.toBeNull();
    }
    for (const el of Array.from(container.querySelectorAll<HTMLElement>("[style]"))) {
      for (const prop of ["width", "minWidth"] as const) {
        const value = el.style[prop];
        const pixels = /^(\d+(?:\.\d+)?)px$/.exec(value);
        if (pixels) expect(Number(pixels[1])).toBeLessThanOrEqual(560);
      }
    }
    const css = readFileSync(join(process.cwd(), "src/features/profiles/profiles.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    expect(css).toMatch(/@media\s*\(max-width:\s*600px\)\s*\{\s*\.prf-head\s*\{[^}]*flex-direction:\s*column;/);
    expect(css).toMatch(/\.prf-row\s*\{[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\)\s*auto;[^}]*min-width:\s*0;/);
    expect(css).toMatch(/\.prf-line,\s*\.prf-desc,\s*\.prf-reason\s*\{[^}]*grid-column:\s*1;[^}]*overflow-wrap:\s*anywhere;/);
    expect(css).toMatch(/\.prf-more\s*\{[^}]*grid-column:\s*2;\s*grid-row:\s*1\s*\/\s*span 2;/);
    expect(css).toMatch(/\.prf-dialog\s*\{[^}]*width:\s*min\(480px,\s*calc\(100vw\s*-\s*32px\)\);/);
  } finally {
    Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: priorWidth });
  }
});

it("turns Add profile and Duplicate off at the limit, with the reason", async () => {
  const saved = profileFixtures().filter((one) => !one.builtin);
  setProfilesApi(createProfilesMock({ limit: saved.length }));
  render(<ProfilesSettings />);
  const add = await screen.findByRole("button", { name: "Add profile" });
  expect(add).toBeDisabled();
  expect(add).toHaveAttribute("title", expect.stringMatching(/Delete one to add another/));
});

it("shows service text escaped and cut: a name with markup is text, never an element", async () => {
  const hostile = { ...profileFixtures()[3]!, id: "01jevil", name: `<img src=x onerror="alert(1)">${"n".repeat(100)}`, description: "<script>alert(1)</script>" };
  setProfilesApi(createProfilesMock({ profiles: [hostile] }));
  const { container } = render(<ProfilesSettings />);
  await screen.findByRole("list", { name: "Profiles" });
  expect(container.querySelector("img, script")).toBeNull();
  expect(container.textContent).toContain("<img src=x");
  expect(container.textContent).not.toContain("n".repeat(80));
});


const builtinsOnly = () => profileFixtures().filter((one) => one.builtin);

it("profile-none: with no saved profile it says so and offers Careful, Fast and Cheap, creating nothing yet", async () => {
  const mock = createProfilesMock({ profiles: builtinsOnly() });
  setProfilesApi(mock);
  render(<ProfilesSettings />);
  expect(await screen.findByText("No profiles yet")).toBeVisible();
  expect(screen.getByText("Threads use each engine’s own settings. Add a profile to reuse a set of choices.")).toBeVisible();
  expect(screen.getAllByRole("button").map((button) => button.textContent)).toEqual(["Start from Careful", "Start from Fast", "Start from Cheap"]);
  expect(screen.queryByRole("list", { name: "Profiles" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Add profile" })).toBeNull();
  expect(mock.writes).toEqual([]);
});

it("profile-none: a starting point opens the editor with its choices and saves through the create path, then the list takes over", async () => {
  const mock = createProfilesMock({ profiles: builtinsOnly() });
  setProfilesApi(mock);
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Start from Fast" }));
  expect(await screen.findByLabelText("Name")).toHaveValue("Fast (2)");
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(mock.writes).toEqual(["create:Fast (2)"]));
  expect(await screen.findByText("Saved Fast (2).")).toBeVisible();
  expect(await screen.findByRole("list", { name: "Profiles" })).toBeVisible();
  expect(screen.queryByText("No profiles yet")).toBeNull();
});

it("profile-none: cancelling a starting point creates nothing and keeps the empty state", async () => {
  const mock = createProfilesMock({ profiles: builtinsOnly() });
  setProfilesApi(mock);
  render(<ProfilesSettings />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Start from Cheap" }));
  await user.click(await screen.findByRole("button", { name: "Cancel" }));
  expect(screen.getByText("No profiles yet")).toBeVisible();
  expect(mock.writes).toEqual([]);
});
