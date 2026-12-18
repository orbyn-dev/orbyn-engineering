import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { ScopedPreferencesResult } from "../../../generated/ScopedPreferencesResult";
import { installMockFetch } from "../../../test-support";
import { sentEdits } from "../rows/preferenceWrites.test-support";
import { ACTIVITY_PROFILE_DESCRIPTION } from "./BackgroundPauseBlock";
import { GeneralSection } from "./GeneralSection";

/**
 * Settings › General, the two background interval rows (row K26). The design in
 * docs/architecture.md ("Background refresh") keeps the stored minutes as the value the
 * person edits: the profile scales it in the service ("at least a minute on the stored
 * interval"), and the page says so in one sentence under the profile instead of drawing a
 * second, computed number. These tests pin that.
 */
const GIT = "Git fetch interval";
const HEALTH = "Provider health interval";
const CADENCE = ACTIVITY_PROFILE_DESCRIPTION;
let mock: MockApi;

const stored = (key: string) =>
  (mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: [key] }).body as ScopedPreferencesResult).rows[0]?.value;

async function openAdvanced(user = userEvent.setup()) {
  await user.click(screen.getByRole("button", { name: /^Advanced/ }));
}

async function typeInto(name: string, text: string) {
  const user = userEvent.setup();
  const field = await screen.findByRole("spinbutton", { name });
  await user.clear(field);
  if (text !== "") await user.type(field, text);
  await user.tab();
  return field;
}

beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
});

it("under Saver the interval rows keep the stored 5 and the hint says Saver waits 3 times longer", async () => {
  const user = userEvent.setup();
  render(<GeneralSection />);
  await openAdvanced(user);
  const git = await screen.findByRole("spinbutton", { name: GIT });
  const health = screen.getByRole("spinbutton", { name: HEALTH });
  expect(git).toHaveValue(5);
  expect(health).toHaveValue(5);

  await user.click(screen.getByRole("radio", { name: "Saver" }));
  await waitFor(() => expect(stored("background_activity_profile")).toBe("saver"));
  expect(screen.getByRole("radio", { name: "Saver" })).toBeChecked();

  // Not 15: the row is the stored value, and the profile only scales it in the service.
  expect(screen.getByRole("spinbutton", { name: GIT })).toHaveValue(5);
  expect(screen.getByRole("spinbutton", { name: HEALTH })).toHaveValue(5);
  expect(stored("automatic_git_fetch_minutes")).toBe(5);
  expect(stored("provider_health_refresh_minutes")).toBe(5);
  expect(screen.getByText(CADENCE)).toBeVisible();
  expect(sentEdits()).toEqual([{ background_activity_profile: { op: "set", value: "saver" } }]);
});

it("a typed interval is saved exactly as typed, in one write, for each row", async () => {
  render(<GeneralSection />);
  await openAdvanced();
  await typeInto(GIT, "12");
  await waitFor(() => expect(stored("automatic_git_fetch_minutes")).toBe(12));
  await typeInto(HEALTH, "30");
  await waitFor(() => expect(stored("provider_health_refresh_minutes")).toBe(30));
  expect(sentEdits()).toEqual([
    { automatic_git_fetch_minutes: { op: "set", value: 12 } },
    { provider_health_refresh_minutes: { op: "set", value: 30 } },
  ]);
});

it("a value below the minimum, and 0, are raised to 1 before the one write, never sent as typed", async () => {
  render(<GeneralSection />);
  await openAdvanced();
  const git = await typeInto(GIT, "-5");
  expect(git).toHaveValue(1);
  await waitFor(() => expect(stored("automatic_git_fetch_minutes")).toBe(1));
  // The service refuses a 0 (preferences.rs: "The shortest background interval is 1 minute."),
  // so the field never sends one: 0 here means 1 minute, not off.
  const health = await typeInto(HEALTH, "0");
  expect(health).toHaveValue(1);
  await waitFor(() => expect(stored("provider_health_refresh_minutes")).toBe(1));
  expect(sentEdits()).toEqual([
    { automatic_git_fetch_minutes: { op: "set", value: 1 } },
    { provider_health_refresh_minutes: { op: "set", value: 1 } },
  ]);
});

it("a non-number or an emptied field sends nothing and shows the stored value again", async () => {
  render(<GeneralSection />);
  await openAdvanced();
  const git = await typeInto(GIT, "abc");
  expect(git).toHaveValue(5);
  const health = await typeInto(HEALTH, "");
  expect(health).toHaveValue(5);
  expect(sentEdits()).toEqual([]);
  expect(stored("automatic_git_fetch_minutes")).toBe(5);
  expect(stored("provider_health_refresh_minutes")).toBe(5);
});

it("a typed value the service refuses is not kept: the row says why and the stored value stays", async () => {
  render(<GeneralSection />);
  const user = userEvent.setup();
  await openAdvanced(user);
  const git = await screen.findByRole("spinbutton", { name: GIT });
  await user.clear(git);
  await user.type(git, "9");
  mock.fail("/api/settings/preferences", 1, 400, "invalid_input", "The shortest background interval is 1 minute.", "PUT");
  await user.tab();
  expect(await screen.findByRole("alert")).toHaveTextContent("The shortest background interval is 1 minute.");
  expect(sentEdits()).toEqual([{ automatic_git_fetch_minutes: { op: "set", value: 9 } }]);
  expect(stored("automatic_git_fetch_minutes")).toBe(5);
});
