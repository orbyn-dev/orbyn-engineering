import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import { installMockFetch } from "../../../../test-support";
import { wireWrites } from "../../../../wire.test-support";
import { SettingsScopeProvider, useSettingsScope } from "../../rows/SettingsScopeContext";
import { CrewDiskGuard } from "./CrewDiskGuard";

const name = "Free disk space Crew needs";
const writes = () => wireWrites().filter(call => call.method === "PUT" && call.path === "/api/settings/preferences");

beforeEach(() => {
  window.location.hash = "#/settings/maintenance";
});

it("saves only a whole device floor from 1 through 500 GB with the current revision", async () => {
  installMockFetch();
  const user = userEvent.setup();
  render(<SettingsScopeProvider section="maintenance"><CrewDiskGuard /></SettingsScopeProvider>);
  const field = await screen.findByRole("spinbutton", { name });
  const save = screen.getByRole("button", { name: "Save" });
  expect(field).toHaveValue(5);
  expect(save).toBeDisabled();
  for (const value of ["", "0", "1.5", "501"]) {
    fireEvent.change(field, { target: { value } });
    expect(save).toBeDisabled();
    expect(field).toBeInvalid();
  }
  expect(writes()).toHaveLength(0);
  fireEvent.change(field, { target: { value: "1" } });
  expect(save).toBeEnabled();
  fireEvent.change(field, { target: { value: "500" } });
  await user.click(save);
  expect(await screen.findByText("Saved")).toBeVisible();
  expect(writes()).toHaveLength(1);
  expect(writes()[0]?.body).toEqual({
    scope: {}, membership_version: expect.any(String), if_match: { crew_min_free_gb: expect.any(String) },
    edits: { crew_min_free_gb: { op: "set", value: 500 } },
  });
});

it("keeps the draft and reports a conflict without overwriting the newer value", async () => {
  const mock = installMockFetch();
  const user = userEvent.setup();
  render(<SettingsScopeProvider section="maintenance"><CrewDiskGuard /></SettingsScopeProvider>);
  const field = await screen.findByRole("spinbutton", { name });
  fireEvent.change(field, { target: { value: "20" } });
  mock.fail("/api/settings/preferences", 1, 409, "settings_conflict", "Disk setting changed.");
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Disk setting changed.");
  expect(field).toHaveValue(20);
  expect(screen.queryByText("Saved")).toBeNull();
  expect(writes()).toHaveLength(1);
});

it("ignores a checkout selection in Maintenance and keeps CrewDiskGuard active in all_projects scope", async () => {
  installMockFetch();
  window.location.hash = "#/settings/maintenance?project=mock%3Ap-app&checkout=p-app";
  function Scope() {
    return <span>{useSettingsScope()?.catalog?.selection.kind}</span>;
  }
  render(<SettingsScopeProvider section="maintenance"><Scope /><CrewDiskGuard /></SettingsScopeProvider>);
  await screen.findByText("all_projects");
  expect(await screen.findByRole("spinbutton", { name })).toBeEnabled();
});

it("does not expose a device write inside a project-scoped checkout provider", async () => {
  installMockFetch();
  window.location.hash = "#/settings/source-control?project=mock%3Ap-app&checkout=p-app";
  function Scope() {
    return <span>{useSettingsScope()?.catalog?.selection.kind}</span>;
  }
  render(<SettingsScopeProvider section="source-control"><Scope /><CrewDiskGuard /></SettingsScopeProvider>);
  await screen.findByText("checkout");
  expect(screen.queryByRole("spinbutton", { name })).toBeNull();
  expect(writes()).toHaveLength(0);
});
