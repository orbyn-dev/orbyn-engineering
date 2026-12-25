import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { ScopedPreferencesResult } from "../../../generated/ScopedPreferencesResult";
import { installMockFetch } from "../../../test-support";
import { sentEdits } from "../rows/preferenceWrites.test-support";
import { ACTIVITY_PROFILE_DESCRIPTION } from "./BackgroundPauseBlock";
import { GeneralSection } from "./GeneralSection";

let mock: MockApi;

const stored = (key: string) =>
  (mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: [key] }).body as ScopedPreferencesResult).rows[0]?.value;

beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
});

it("shows Activity profile at top level under App & power and saves Saver without exposing raw interval knobs", async () => {
  const user = userEvent.setup();
  render(<GeneralSection />);
  expect(await screen.findByText(ACTIVITY_PROFILE_DESCRIPTION)).toBeVisible();
  expect(screen.queryByRole("spinbutton", { name: "Git fetch interval" })).toBeNull();
  expect(screen.queryByRole("spinbutton", { name: "Provider health interval" })).toBeNull();

  await user.click(screen.getByRole("radio", { name: "Saver" }));
  await waitFor(() => expect(stored("background_activity_profile")).toBe("saver"));
  expect(screen.getByRole("radio", { name: "Saver" })).toBeChecked();
  expect(sentEdits()).toEqual([{ background_activity_profile: { op: "set", value: "saver" } }]);
});

it("saves Performance when selected", async () => {
  const user = userEvent.setup();
  render(<GeneralSection />);
  await user.click(await screen.findByRole("radio", { name: "Performance" }));
  await waitFor(() => expect(stored("background_activity_profile")).toBe("performance"));
  expect(screen.getByRole("radio", { name: "Performance" })).toBeChecked();
  expect(sentEdits()).toEqual([{ background_activity_profile: { op: "set", value: "performance" } }]);
});
