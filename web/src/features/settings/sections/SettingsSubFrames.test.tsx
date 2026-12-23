import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { MaintenanceSection } from "../maintenance/Maintenance";
import { AppearanceSection } from "../pages/Appearance";
import { ACTIVITY_PROFILE_DESCRIPTION } from "./BackgroundPauseBlock";
import { ChatSection } from "./ChatSection";
import { GeneralSection } from "./GeneralSection";
import { GitPrsTab } from "./source-control/GitPrsTab";

/** The sub-frames of the Settings sections (frames s-diffs, s-x-diffs-more, s-x-chat-*, s-x-appearance-*, s-x-general-*). */
beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
});
afterEach(() => vi.restoreAllMocks());

it("s-diffs: Git & PRs renders Merge method, background PR polling, and omits removed diff panel duplicates and planned rows", async () => {
  useUi.getState().setPrefs({ diffLayout: "stacked", diffIgnoreWhitespace: false });
  render(<GitPrsTab />);
  const merge = await screen.findByRole("button", { name: "Merge method" });
  await waitFor(() => expect(merge).toHaveTextContent("Squash"));
  expect(screen.getByRole("switch", { name: "Poll pull requests in the background" })).toBeVisible();
  expect(screen.queryByRole("radiogroup", { name: "Diff view" })).toBeNull();
  expect(screen.queryByRole("switch", { name: "Ignore whitespace changes" })).toBeNull();
  // Word-level highlights, Pull request title and body, and Delete the branch after merge are Planned in the design: the app has none of them.
  expect(screen.queryByText("Word-level highlights")).toBeNull();
  expect(screen.queryByText("Pull request title and body")).toBeNull();
  expect(screen.queryByText("Delete the branch after merge")).toBeNull();
});

it("s-x-diffs-more: pull request links show This device, Agent attribution is unified, and Review guides gates its details", async () => {
  const user = userEvent.setup();
  render(<GitPrsTab />);
  const links = screen.getByRole("radiogroup", { name: "Open pull request links here" });
  expect(within(links).getByRole("radio", { name: "In the app" })).toBeVisible();
  expect(within(links).getByRole("radio", { name: "On the host" })).toBeVisible();
  expect(screen.getByText("In the Pull requests page, or on the host")).toBeVisible();
  expect(screen.getByText("This device")).toBeVisible();
  expect(await screen.findByRole("button", { name: "Agent attribution" })).toBeVisible();
  expect(screen.queryByText("Remove agent credits on merge")).toBeNull();
  expect(screen.getByRole("heading", { name: "Review guides" })).toBeVisible();
  expect(screen.getByText("An agent writes a walkthrough for each pull request")).toBeVisible();
  expect(screen.queryByText("Guide instructions")).toBeNull();
  expect(screen.queryByText("Guide model")).toBeNull();
  await user.click(screen.getByRole("switch", { name: "Review guides" }));
  expect(await screen.findByText("Guide instructions")).toBeVisible();
  expect(screen.getByText("What the guide should cover")).toBeVisible();
  expect(screen.getByText("Guide model")).toBeVisible();
});

it("s-x-chat-steer: Enter while running offers Queues the message and Steers the running turn", async () => {
  const user = userEvent.setup();
  render(<ChatSection />);
  const select = screen.getByRole("button", { name: "Enter while running" });
  expect(screen.getByText("Steer sends it into the turn that is running.")).toBeVisible();
  await user.click(select);
  expect(screen.getByRole("option", { name: "Queues the message" })).toBeInTheDocument();
  expect(screen.getByRole("option", { name: "Steers the running turn" })).toBeInTheDocument();
  await user.click(screen.getByRole("option", { name: "Steers the running turn" }));
  expect(useUi.getState().followUpBehavior).toBe("steer");
});

it("s-x-chat-shortcut: Send shortcut offers Enter, Enter with several lines, and the modifier Enter", async () => {
  const user = userEvent.setup();
  render(<ChatSection />);
  const select = screen.getByRole("button", { name: "Send shortcut" });
  await user.click(select);
  expect(screen.getByRole("option", { name: "Enter" })).toBeInTheDocument();
  expect(screen.getByRole("option", { name: /Enter when the message has several lines$/ })).toBeInTheDocument();
  const options = within(screen.getByRole("listbox")).getAllByRole("option");
  expect(options).toHaveLength(3);
  await user.click(options[2]!);
  expect(useUi.getState().sendShortcut).toBe("mod-enter");
});

it("s-x-chat-display: reading and composer rows sit top-level and Open Changes sits under Advanced without retired micro-toggles", async () => {
  const user = userEvent.setup();
  render(<ChatSection />);
  for (const [name, note] of [
    ["Word wrap", "Wrap long lines in code"],
    ["Context window indicator", "Shows how full the context is, as a circle in the composer."],
  ] as const) {
    expect(screen.getByRole("switch", { name })).toBeVisible();
    expect(screen.getByText(note)).toBeVisible();
  }
  await user.click(screen.getByRole("button", { name: "Advanced" }));
  expect(screen.getByRole("switch", { name: "Open Changes after large turns" })).toBeVisible();
  expect(screen.getByText("Opens the Changes panel by itself")).toBeVisible();
  expect(screen.queryByRole("radiogroup", { name: "Timestamp format" })).toBeNull();
  expect(screen.queryByRole("switch", { name: "Render maths" })).toBeNull();
  expect(screen.queryByRole("switch", { name: "Keep checkout and branch visible" })).toBeNull();
  expect(screen.queryByRole("switch", { name: "Show skills in the slash menu" })).toBeNull();
});

it("s-x-appearance-display: curated theme presets, top-level Contrast and Reduce motion, without retired controls", () => {
  useUi.setState({ theme: "system", darkPreset: null, lightPreset: null });
  render(<AppearanceSection />);
  expect(within(screen.getByRole("radiogroup", { name: "Light theme" })).getByRole("radio", { name: "Orbyn Light" })).toBeChecked();
  expect(within(screen.getByRole("radiogroup", { name: "Dark theme" })).getByRole("radio", { name: "Orbyn Dark" })).toBeChecked();
  const contrast = screen.getByRole("radiogroup", { name: "Contrast" });
  expect(within(contrast).getByRole("radio", { name: "Standard" })).toBeVisible();
  expect(within(contrast).getByRole("radio", { name: "Higher" })).toBeVisible();
  expect(screen.getByRole("switch", { name: "Reduce motion" })).toBeVisible();
  expect(screen.queryByRole("switch", { name: "Font smoothing" })).toBeNull();
  expect(screen.queryByRole("radiogroup", { name: "Effort display" })).toBeNull();
  expect(screen.queryByText("Theme editor")).toBeNull();
  expect(screen.queryByRole("button", { name: "Edit…" })).toBeNull();
});

it("s-x-appearance-sizes: Interface scale maps to uiSize and Fonts & code size holds chat/code/terminal px fields and Preview", async () => {
  const user = userEvent.setup();
  useUi.getState().setPrefs({ typography: { ...useUi.getState().typography, uiSize: 16, chatSize: 16, codeSize: 13, terminalSize: 12 } });
  render(<AppearanceSection />);
  const scale = screen.getByRole("radiogroup", { name: "Interface scale" });
  expect(within(scale).getByRole("radio", { name: "100%" })).toBeChecked();
  await user.click(screen.getByRole("button", { name: /^Fonts & code size/ }));
  const expected: [string, string][] = [
    ["Chat size", "Messages and tool calls"],
    ["Code size", "Diffs, code blocks and files"],
    ["Terminal size", "The terminal tab"],
  ];
  for (const [title, note] of expected) {
    expect(screen.getByRole("spinbutton", { name: title })).toBeVisible();
    expect(screen.getByText(note)).toBeVisible();
    expect(screen.queryByRole("button", { name: `Reset ${title}` })).toBeNull();
  }
  expect(screen.getByText("Preview")).toBeVisible();
  expect(screen.getByText("The redirect ignores the next parameter.")).toBeVisible();
  expect(screen.getByText('const next = params.get("next");')).toBeVisible();
  const chat = screen.getByRole("spinbutton", { name: "Chat size" });
  fireEvent.change(chat, { target: { value: "18" } });
  const reset = screen.getByRole("button", { name: "Reset Chat size" });
  expect(reset).toBeEnabled();
  await user.click(reset);
  expect(screen.queryByRole("button", { name: "Reset Chat size" })).toBeNull();
});

it("s-x-appearance-env: This device in System & About says it is published to every viewer and offers Default theme and Environment icon without Environment identification", async () => {
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await user.click(screen.getByRole("button", { name: /^This device/ }));
  expect(screen.getByText("Published to every viewer of this computer.")).toBeVisible();
  expect(screen.queryByText("Anyone who opens this computer’s threads from another device sees this theme and icon.")).toBeNull();
  const theme = await screen.findByRole("button", { name: "Default theme" });
  await user.click(theme);
  expect(screen.getByRole("option", { name: "Dark" })).toBeInTheDocument();
  await user.click(theme);
  expect(screen.getByText("The theme a viewer starts with")).toBeVisible();
  const icon = screen.getByRole("button", { name: "Environment icon" });
  await user.click(icon);
  expect(screen.getByRole("option", { name: "Laptop" })).toBeInTheDocument();
  await user.click(icon);
  expect(screen.getByText("Shown next to this computer’s name")).toBeVisible();
  expect(screen.queryByRole("radiogroup", { name: "Environment identification" })).toBeNull();
});

it("s-x-general-lists: Project grouping, Project order, Thread order, Working section, Rows and Activity profile", async () => {
  const user = userEvent.setup();
  render(<GeneralSection />);
  await user.click(await screen.findByRole("button", { name: /^Advanced/ }));
  const grouping = screen.getByRole("radiogroup", { name: "Project grouping" });
  for (const name of ["Repository", "Repository path", "Separate"]) expect(within(grouping).getByRole("radio", { name })).toBeVisible();
  expect(screen.getByText("Choose whether checkouts of the same repository share a folder.")).toBeVisible();
  for (const label of ["Project order", "Thread order"]) {
    const order = screen.getByRole("radiogroup", { name: label });
    expect(within(order).getByRole("radio", { name: "Last user message" })).toBeVisible();
    expect(within(order).getByRole("radio", { name: "Created" })).toBeVisible();
  }
  expect(screen.getByRole("switch", { name: "Working section" })).toBeVisible();
  expect(screen.getByText("Group active threads at the top of the sidebar.")).toBeVisible();
  expect(screen.getByText("Details tab rows")).toBeVisible();
  expect(screen.getByText("Pick which details show in the Details tab.")).toBeVisible();
  expect(screen.getByRole("button", { name: /\d+ of \d+ on$/ })).toBeVisible();
  expect(await screen.findByText(ACTIVITY_PROFILE_DESCRIPTION)).toBeVisible();
  const profile = screen.getByRole("radiogroup", { name: "Activity profile" });
  for (const name of ["Balanced", "Saver", "Performance"]) expect(within(profile).getByRole("radio", { name })).toBeVisible();
});

it("s-x-general-rows: the Rows button opens a checklist of the Details popover's rows with Reset to default", async () => {
  const user = userEvent.setup();
  useUi.getState().setPrefs({ detailsHidden: ["usage"] });
  render(<GeneralSection />);
  await user.click(await screen.findByRole("button", { name: /^Advanced/ }));
  await user.click(screen.getByRole("button", { name: /\d+ of \d+ on$/ }));
  const menu = await screen.findByRole("menu", { name: "Thread details rows" });
  for (const name of ["Branch", "Changes", "Pull requests", "Automations", "Tools", "Local servers", "Limits", "Usage", "Scripts", "Open in an outside editor"]) {
    expect(within(menu).getByRole("menuitemcheckbox", { name })).toBeInTheDocument();
  }
  expect(within(menu).getByRole("menuitemcheckbox", { name: "Usage" })).not.toBeChecked();
  expect(within(menu).getByRole("menuitemcheckbox", { name: "Branch" })).toBeChecked();
  expect(within(menu).getByRole("menuitem", { name: "Reset to default" })).toBeVisible();
});

it("s-x-general-background: the interval fields, provider-update check, keep-awake, Base directory and the Ask before switches", async () => {
  const user = userEvent.setup();
  render(<GeneralSection />);
  await user.click(await screen.findByRole("button", { name: /^Advanced/ }));
  expect(await screen.findByRole("spinbutton", { name: "Git fetch interval" })).toBeVisible();
  expect(screen.getByText("Minutes between automatic background git fetches.")).toBeVisible();
  expect(screen.getByRole("spinbutton", { name: "Provider health interval" })).toBeVisible();
  expect(screen.getByText("Minutes between provider status checks.")).toBeVisible();
  expect(screen.getAllByText("minutes").length).toBeGreaterThanOrEqual(2);
  expect(screen.getByText("Check providers for updates", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByText("Keep the computer awake during runs", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByText("Stop the computer sleeping while a task runs. The screen can still sleep.")).toBeVisible();
  expect(screen.getByText("Base directory")).toBeVisible();
  expect(screen.getByText("Default folder where new projects are created.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Choose…" })).toBeVisible();
  expect(screen.getByText("Ask before")).toBeVisible();
  for (const name of ["Unpin confirmation", "Archive confirmation", "Delete confirmation"]) expect(screen.getByRole("switch", { name })).toBeVisible();
});
