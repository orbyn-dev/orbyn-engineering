import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { AppearanceSection } from "../pages/Appearance";
import { ChatSection } from "./ChatSection";
import { GeneralSection } from "./GeneralSection";

/** The section pages of Settings, drawn as the Engineer designs show them (frames s-general, s-appearance, s-chat). */
beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
});
afterEach(() => vi.restoreAllMocks());

it("s-general: Notifications and App & power show Thread notifications, In-app toasts, Scheduled run alerts, Terminal agents waiting, New threads start in, Quit confirmation, and Activity profile", async () => {
  const user = userEvent.setup();
  useUi.setState({ threadNotifications: false, threadSound: false });
  render(<GeneralSection />);
  const start = await screen.findByRole("button", { name: "New threads start in" });
  await user.click(start);
  expect(screen.getByRole("option", { name: "Current checkout" })).toBeInTheDocument();
  expect(screen.getByRole("option", { name: "A new worktree" })).toBeInTheDocument();
  await user.click(start);

  expect(screen.getByText("Thread notifications")).toBeVisible();
  expect(screen.getByText("When a thread finishes, fails or needs you")).toBeVisible();
  const notifications = screen.getByRole("radiogroup", { name: "Thread notifications" });
  for (const name of ["Off", "Notifications", "Sound", "Both"]) expect(within(notifications).getByRole("radio", { name })).toBeVisible();
  expect(within(notifications).getByRole("radio", { name: "Off" })).toBeChecked();

  expect(screen.getByText("In-app toasts", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByText("A toast when another thread finishes, fails or needs input")).toBeVisible();
  expect(screen.getByRole("switch", { name: "Scheduled run alerts" })).toBeVisible();
  expect(await screen.findByRole("switch", { name: "Terminal agents waiting for you" })).toBeVisible();

  // The mock service is a macOS one, so the ⌘Q row is drawn.
  expect(await screen.findByText("Quit confirmation")).toBeVisible();
  expect(screen.getByText("How ⌘Q quits the desktop app on macOS. The Quit menu item quits.")).toBeVisible();
  const quit = screen.getByRole("radiogroup", { name: "Quit confirmation" });
  for (const name of ["Quit at once", "Hold ⌘Q", "Press ⌘Q twice"]) expect(within(quit).getByRole("radio", { name })).toBeVisible();

  const profile = screen.getByRole("radiogroup", { name: "Activity profile" });
  for (const name of ["Balanced", "Saver", "Performance"]) expect(within(profile).getByRole("radio", { name })).toBeVisible();

  // Open at launch and Send anonymous crash reports are Planned in the design: the app has neither row.
  expect(screen.queryByText("Open at launch")).toBeNull();
  expect(screen.queryByText("Send anonymous crash reports")).toBeNull();
});

it("s-appearance: Theme, Readability and the two font fields read cleanly, and Accent colour stays hidden", async () => {
  useUi.setState({ theme: "system", workspaceLayout: "console" });
  render(<AppearanceSection />);
  const theme = screen.getByRole("radiogroup", { name: "Theme" });
  for (const name of ["System", "Light", "Dark"]) expect(within(theme).getByRole("radio", { name })).toBeVisible();
  expect(within(theme).getByRole("radio", { name: "System" })).toBeChecked();
  expect(screen.queryByRole("switch", { name: "Match system appearance" })).toBeNull();

  expect(screen.queryByRole("radiogroup", { name: "Layout" })).toBeNull();
  expect(screen.queryByRole("switch", { name: "Show sidebar" })).toBeNull();
  expect(screen.getByRole("radiogroup", { name: "Interface scale" })).toBeVisible();
  expect(screen.getByRole("radiogroup", { name: "Contrast" })).toBeVisible();
  expect(screen.getByRole("switch", { name: "Reduce motion" })).toBeVisible();
  expect(screen.getByRole("switch", { name: "Wrap long chat titles" })).toBeVisible();

  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: /^Fonts & code size/ }));
  expect(screen.getByText("Interface font")).toBeVisible();
  expect(screen.getByText("Code font")).toBeVisible();
  expect(screen.getAllByText("Any installed font name")).toHaveLength(2);
  const code = screen.getByRole("textbox", { name: "Code font" });
  expect(code).toHaveAttribute("placeholder", "Any installed font");
  // An empty field draws no button; once a font is set, Reset to default returns to the app font.
  expect(screen.queryByRole("button", { name: "Reset Interface font to default" })).toBeNull();
  const ui = screen.getByRole("textbox", { name: "Interface font" });
  await user.type(ui, "Geist");
  await user.tab();
  await user.click(await screen.findByRole("button", { name: "Reset Interface font to default" }));
  expect(useUi.getState().typography.uiFont).toBe("");

  // Accent colour has no app setting yet, so it stays hidden until it does.
  expect(screen.queryByText("Accent colour")).toBeNull();
});

it("s-chat: Chat width, Send shortcut, While a turn runs, Show answers and Default access mode draw with the design's choices", async () => {
  const user = userEvent.setup();
  useUi.setState({ chatWidth: "comfortable", sendShortcut: "enter", followUpBehavior: "queue" });
  render(<ChatSection />);
  const width = screen.getByRole("radiogroup", { name: "Chat width" });
  for (const name of ["Comfortable", "Wide", "Full"]) expect(within(width).getByRole("radio", { name })).toBeVisible();

  expect(screen.getByText("What sends a message")).toBeVisible();
  expect(screen.getByRole("button", { name: "Send shortcut" })).toHaveTextContent("Enter");

  expect(screen.getByText("While a turn runs, Enter")).toBeVisible();
  expect(screen.getByText("Steer sends it into the turn that is running.")).toBeVisible();
  expect(screen.getByRole("button", { name: "While a turn runs, Enter" })).toHaveTextContent("Queues the message");

  const answers = await screen.findByRole("button", { name: "Show answers" });
  await user.click(answers);
  expect(screen.getByRole("option", { name: "By paragraph" })).toBeInTheDocument();
  expect(screen.getByRole("option", { name: "When the turn ends" })).toBeInTheDocument();
  await user.click(answers);
  await waitFor(() => expect(screen.getByRole("button", { name: "Default access mode" })).toHaveTextContent("Full access"));

  // Secondary chat controls stay tucked inside More chat until expanded.
  expect(screen.queryByRole("switch", { name: "Render maths" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "More chat" }));
  expect(screen.getByRole("switch", { name: "Render maths" })).toBeVisible();
});
