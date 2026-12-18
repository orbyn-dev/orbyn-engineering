import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { AppearanceSection } from "../pages/Appearance";
import { ACTIVITY_PROFILE_DESCRIPTION } from "./BackgroundPauseBlock";
import { ChatSection } from "./ChatSection";
import { DiffsSection } from "./DiffsSection";
import { GeneralSection } from "./GeneralSection";

/** The sub-frames of the Settings sections (frames s-diffs, s-x-diffs-more, s-x-chat-*, s-x-appearance-*, s-x-general-*). */
beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
});
afterEach(() => vi.restoreAllMocks());

it("s-diffs: Diff view, Ignore whitespace changes and Merge method draw as the design shows, and the planned rows are left out", async () => {
  useUi.getState().setPrefs({ diffLayout: "stacked", diffIgnoreWhitespace: false });
  render(<DiffsSection />);
  const view = screen.getByRole("radiogroup", { name: "Diff view" });
  expect(within(view).getByRole("radio", { name: "Unified" })).toBeChecked();
  expect(within(view).getByRole("radio", { name: "Split" })).toBeVisible();
  expect(screen.getByRole("switch", { name: "Ignore whitespace changes" })).not.toBeChecked();
  const merge = await screen.findByRole("button", { name: "Merge method" });
  await waitFor(() => expect(merge).toHaveTextContent("Squash"));
  // Word-level highlights, Pull request title and body, and Delete the branch after merge are Planned in the design: the app has none of them.
  expect(screen.queryByText("Word-level highlights")).toBeNull();
  expect(screen.queryByText("Pull request title and body")).toBeNull();
  expect(screen.queryByText("Delete the branch after merge")).toBeNull();
});

it("s-x-diffs-more: the pull request link choice, credit stripping and the review guide rows carry the design's words", async () => {
  const user = userEvent.setup();
  render(<DiffsSection />);
  const links = screen.getByRole("radiogroup", { name: "Open pull request links here" });
  expect(within(links).getByRole("radio", { name: "In the app" })).toBeVisible();
  expect(within(links).getByRole("radio", { name: "On the host" })).toBeVisible();
  expect(screen.getByText("In the Pull requests page, or on the host")).toBeVisible();
  expect(await screen.findByText("Remove agent credits on merge", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByText("Strips agent credit lines from the merged commit message")).toBeVisible();
  expect(screen.getByRole("heading", { name: "Review guides" })).toBeVisible();
  expect(screen.getByText("An agent writes a walkthrough for each pull request")).toBeVisible();
  await user.click(screen.getByRole("switch", { name: "Review guides" }));
  expect(await screen.findByText("Guide instructions")).toBeVisible();
  expect(screen.getByText("What the guide should cover")).toBeVisible();
  expect(screen.getByText("Guide model")).toBeVisible();
});

it("s-x-chat-steer: While a turn runs, Enter offers Queues the message and Steers the running turn", async () => {
  const user = userEvent.setup();
  render(<ChatSection />);
  const select = screen.getByRole("button", { name: "While a turn runs, Enter" });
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

it("s-x-chat-display: reading and composer rows carry the design's labels and notes", async () => {
  const user = userEvent.setup();
  render(<ChatSection />);
  await user.click(screen.getByRole("button", { name: "More chat & links" }));
  const stamp = screen.getByRole("radiogroup", { name: "Timestamp format" });
  for (const name of ["System default", "12-hour", "24-hour"]) expect(within(stamp).getByRole("radio", { name })).toBeVisible();
  const rows: [string, string | null][] = [
    ["Word wrap", "Wrap long lines in code"],
    ["Keep checkout and branch visible", "In the composer’s context line"],
    ["Show skills in the slash menu", null],
    ["Float pages agents open", "Float a page over the chat instead of replacing the panel"],
    ["Open Changes after large turns", "Opens the Changes panel by itself"],
  ];
  for (const [name, note] of rows) {
    expect(screen.getByRole("switch", { name })).toBeVisible();
    if (note) expect(screen.getByText(note)).toBeVisible();
  }
});

it("s-x-appearance-display: Light and Dark theme, Contrast, Font smoothing, Effort display, Panel animations and the Theme editor row", async () => {
  const user = userEvent.setup();
  render(<AppearanceSection />);
  await user.click(screen.getByRole("button", { name: /^More appearance/ }));
  expect(screen.getByRole("button", { name: "Light theme" })).toHaveTextContent("Orbyn Light");
  expect(screen.getByRole("button", { name: "Dark theme" })).toHaveTextContent("Orbyn Dark");
  const contrast = screen.getByRole("radiogroup", { name: "Contrast" });
  expect(within(contrast).getByRole("radio", { name: "Standard" })).toBeVisible();
  expect(within(contrast).getByRole("radio", { name: "Higher" })).toBeVisible();
  expect(screen.getByRole("switch", { name: "Font smoothing" })).toBeVisible();
  expect(screen.getByText("Smooth text on macOS")).toBeVisible();
  const effort = screen.getByRole("radiogroup", { name: "Effort display" });
  expect(within(effort).getByRole("radio", { name: "Name" })).toBeVisible();
  expect(within(effort).getByRole("radio", { name: "Bars" })).toBeVisible();
  expect(screen.getByText("How effort shows in the composer")).toBeVisible();
  expect(screen.getByRole("spinbutton", { name: "Panel animations" })).toBeVisible();
  expect(screen.getByText("How long the side panel takes to open. 0 turns it off.")).toBeVisible();
  expect(screen.getByText("Theme editor")).toBeVisible();
  expect(screen.getByText("Edit a theme as a file or token by token")).toBeVisible();
  expect(screen.getByRole("button", { name: "Edit…" })).toBeVisible();
});

it("s-x-appearance-sizes: each size has a px field, hides Reset at default, shows Reset when changed, and updates the Preview card", async () => {
  const user = userEvent.setup();
  useUi.getState().setPrefs({ typography: { ...useUi.getState().typography, uiSize: 16, chatSize: 16, codeSize: 13, terminalSize: 12 } });
  render(<AppearanceSection />);
  const expected: [string, string][] = [
    ["Interface size", "Sidebar, settings and menus. Applied as page zoom: 16 = 100%."],
    ["Chat size", "Messages and tool calls"],
    ["Code size", "Diffs, code blocks and files"],
    ["Terminal size", "The terminal tab"],
  ];
  for (const [title, note] of expected) {
    expect(screen.getByRole("spinbutton", { name: title })).toBeVisible();
    expect(screen.getByText(note)).toBeVisible();
    expect(screen.queryByRole("button", { name: `Reset ${title}` })).toBeNull();
  }
  expect(screen.queryByText(/default 16/)).toBeNull();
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

it("s-x-appearance-env: the environment group says it is published to every viewer and offers Default theme, Environment icon and Environment identification", async () => {
  const user = userEvent.setup();
  render(<AppearanceSection />);
  await user.click(screen.getByRole("button", { name: /^More appearance/ }));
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
  const identification = screen.getByRole("radiogroup", { name: "Environment identification" });
  for (const name of ["Artwork", "Version pill", "None"]) expect(within(identification).getByRole("radio", { name })).toBeVisible();
  expect(screen.getByText("How the sidebar marks a Dev or Nightly build of this environment.")).toBeVisible();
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
