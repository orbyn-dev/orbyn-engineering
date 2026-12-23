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

it("s-general: Startup, notifications and quitting show New threads start in, the four-way Thread notifications choice, In-app notifications and Quit confirmation", async () => {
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

  expect(screen.getByText("In-app notifications", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByText("A toast when another thread finishes, fails or needs input")).toBeVisible();

  // The mock service is a macOS one, so the ⌘Q row is drawn.
  expect(await screen.findByText("Quit confirmation")).toBeVisible();
  expect(screen.getByText("How ⌘Q quits the desktop app on macOS. The Quit menu item quits.")).toBeVisible();
  const quit = screen.getByRole("radiogroup", { name: "Quit confirmation" });
  for (const name of ["Quit at once", "Hold ⌘Q", "Press ⌘Q twice"]) expect(within(quit).getByRole("radio", { name })).toBeVisible();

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

it("s-chat: merged Chat & Threads draws Composer & reading, New threads & access, Thread lifecycle, and Advanced", async () => {
  const user = userEvent.setup();
  useUi.setState({ chatWidth: "comfortable", sendShortcut: "enter", followUpBehavior: "queue" });
  render(<ChatSection />);
  expect(screen.getByRole("heading", { name: "Composer & reading (this device)" })).toBeVisible();
  const width = screen.getByRole("radiogroup", { name: "Chat width" });
  for (const name of ["Comfortable", "Wide", "Full"]) expect(within(width).getByRole("radio", { name })).toBeVisible();

  expect(screen.getByText("What sends a message")).toBeVisible();
  expect(screen.getByRole("button", { name: "Send shortcut" })).toHaveTextContent("Enter");

  expect(screen.getByText("Enter while running")).toBeVisible();
  expect(screen.getByText("Steer sends it into the turn that is running.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Enter while running" })).toHaveTextContent("Queues the message");
  expect(screen.getByRole("switch", { name: "Word wrap" })).toBeVisible();
  expect(screen.getByRole("switch", { name: "Context window indicator" })).toBeVisible();

  expect(await screen.findByRole("heading", { name: "New threads & access" })).toBeVisible();
  await waitFor(() => expect(screen.getByRole("button", { name: "Default access mode" })).toHaveTextContent("Full access"));
  expect(screen.getByRole("button", { name: "New threads start in" })).toHaveTextContent("Current checkout");

  expect(screen.getByRole("heading", { name: "Thread lifecycle" })).toBeVisible();
  expect(screen.getByRole("switch", { name: "Name new threads automatically" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Settle idle threads" })).toBeVisible();

  // Secondary controls stay tucked inside Advanced until expanded.
  expect(screen.queryByRole("switch", { name: "Open Changes after large turns" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Advanced" }));
  expect(screen.getByRole("switch", { name: "Open Changes after large turns" })).toBeVisible();
  expect(screen.getByRole("switch", { name: "Recover context automatically" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Import…" })).toBeVisible();
});
