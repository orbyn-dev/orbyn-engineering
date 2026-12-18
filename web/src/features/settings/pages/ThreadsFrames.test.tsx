import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import { installMockFetch } from "../../../test-support";
import { SettingsScopeProvider } from "../rows/SettingsScopeContext";
import { ThreadsSection } from "./Threads";

/** Settings > Threads as the Engineer designs draw it (frames s-threads, s-x-threads-settle, s-x-threads-titles). */
beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
});

const page = () => <SettingsScopeProvider section="threads"><ThreadsSection /></SettingsScopeProvider>;

it("s-threads: groups threads by project, names new threads, settles idle ones and offers the history import", async () => {
  const user = userEvent.setup();
  render(page());
  expect(await screen.findByRole("switch", { name: "Group threads by project" })).toBeVisible();
  expect(screen.getByText("In the sidebar")).toBeVisible();
  expect(await screen.findByText("Name new threads automatically", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByText("From the first message")).toBeVisible();
  const settle = await screen.findByRole("button", { name: "Settle idle threads" });
  await user.click(settle);
  expect(screen.getByRole("option", { name: "After 30 days" })).toBeInTheDocument();
  await user.click(settle);
  expect(screen.getByText("Move a thread out of the way after it has been idle")).toBeVisible();
  expect(screen.getByText("Import history")).toBeVisible();
  expect(screen.getByText("Sessions your coding agents kept on this computer")).toBeVisible();
  expect(screen.getByRole("button", { name: "Import…" })).toBeVisible();
  // Sort the sidebar and Show thread costs in the sidebar are Planned in the design: the app has neither row.
  expect(screen.queryByText("Sort the sidebar")).toBeNull();
  expect(screen.queryByText("Show thread costs in the sidebar")).toBeNull();
});

it("s-x-threads-settle: the settling rows, the browser row and Continue threads after an update each carry the design's words", async () => {
  render(page());
  expect(await screen.findByText("Settle idle threads")).toBeVisible();
  expect(screen.getByText("Settle on merge", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByText("When its pull request merges")).toBeVisible();
  expect(screen.getByText("Keep threads with open pull requests", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByText("Never settle a thread whose pull request is still open")).toBeVisible();
  expect(screen.getByText("Let agents use the browser", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByText("Agents can open pages and click in the Browser panel")).toBeVisible();
  expect(screen.getByText("Continue threads after an update", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByText("Resume threads the update interrupted")).toBeVisible();
});

it("s-x-threads-titles: Title instructions, Text generators and the Snooze presets with their Name, Minutes and Add fields", async () => {
  const user = userEvent.setup();
  render(page());
  expect(await screen.findByText("Title instructions")).toBeVisible();
  expect(screen.getByText("How a thread’s name is written")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Title model" })).toBeNull();
  expect(await screen.findByRole("heading", { name: "Text generators" })).toBeVisible();
  expect(screen.getByText("Snooze presets")).toBeVisible();
  const name = screen.getByRole("textbox", { name: "Preset name" });
  expect(name).toHaveAttribute("placeholder", "Name");
  const minutes = screen.getByRole("spinbutton", { name: "Preset minutes" });
  expect(minutes).toHaveAttribute("placeholder", "Minutes");
  await user.type(name, "An hour");
  await user.type(minutes, "60");
  await user.click(screen.getByRole("button", { name: "Add" }));
  expect(await screen.findByText("An hour")).toBeVisible();
  expect(screen.getByText("1 hour")).toBeVisible();
  expect(screen.getByRole("button", { name: "Remove An hour" })).toBeVisible();
});
