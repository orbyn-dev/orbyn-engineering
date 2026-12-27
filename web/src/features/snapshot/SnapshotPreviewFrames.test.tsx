import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { createSnapshotMock, DETAILS_FRAME_TEXT } from "../../../mock/snapshot";
import { installSnapshotTransport } from "./shell";
import { resetSnapshotRuntimeForTests } from "./runtime";
import SnapshotPreview from "./SnapshotPreview";
import { SnapshotDraftChip } from "./SnapshotChip";
import { macState, sourceOf } from "./snapshotFixture.test-support";

// Each preview frame draws its own state. jsdom has no layout, so the narrow frames (a 640 px viewport in the catalog,
// no width prop and no data hook in the page) are asserted by the same text as their wide frame plus the frame id the
// page puts in the document title.

let mock: ReturnType<typeof createSnapshotMock>;

beforeEach(() => {
  mock = createSnapshotMock({ state: macState({ supported: true }) });
  installSnapshotTransport(mock);
});

afterEach(() => {
  resetSnapshotRuntimeForTests();
  installSnapshotTransport(null);
  window.location.hash = "";
});

const draw = (frame: string) => {
  window.location.hash = `#/preview/snapshot?frame=${frame}`;
  return render(<SnapshotPreview />);
};

const page = () => document.body.textContent ?? "";
const expectPage = (...texts: string[]) => waitFor(() => { for (const text of texts) expect(page()).toContain(text); }, { timeout: 2000 });
const count = (text: string) => page().split(text).length - 1;

const RESTART_NOTE = "Restart Orbyn after enabling in System Settings.";
const WAITING = "Enable Orbyn in System Settings › Privacy & Security.";
const TEST_BLOCKED = "Available once Screen Recording is allowed.";

describe("the on settings frame", () => {
  it.each(["snapshot-settings", "snapshot-settings-narrow"])("%s draws every settings row with both permissions granted", async (frame) => {
    draw(frame);
    expect(await screen.findByRole("switch", { name: "Point and Chat" })).toBeChecked();
    expect(document.title).toBe(`Snap Shot preview · ${frame}`);
    await expectPage(
      "Settings",
      "Desktop app · applies to this computer",
      "Click a window or drag around an area. Your selection goes into a draft.",
      "Press it in any app to capture. At least one modifier key.",
      "Also read the window's text and attach it.",
      "Flash the screen once when a window is captured.",
      "Orbyn and password managers are skipped. Add other apps here.",
      "None added",
      "Screen Recording is allowed. Check the shortcut and try a capture.",
    );
    expect(count("Granted by macOS")).toBe(2);
    expect(screen.getAllByText("Granted")).toHaveLength(2);
    expect(screen.queryByRole("button", { name: "Open System Settings" })).toBeNull();
    expect(screen.getByRole("button", { name: "Set up Point and Chat…" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Edit list…" })).toBeVisible();
  });
});

describe("the off settings frame", () => {
  it.each(["snapshot-settings-off", "snapshot-settings-off-narrow"])("%s draws the off text and both permission rows as not granted", async (frame) => {
    draw(frame);
    expect(await screen.findByRole("switch", { name: "Point and Chat" })).not.toBeChecked();
    expect(document.title).toBe(`Snap Shot preview · ${frame}`);
    await expectPage(
      "Settings",
      "Desktop app · applies to this computer",
      "Off. Orbyn registers no shortcut and asks macOS for nothing until you turn this on.",
      "Not granted. Needed to capture the screen for a thread.",
    );
    expect(screen.getAllByText("Not granted")).toHaveLength(2);
    expect(screen.getAllByRole("button", { name: "Open System Settings" })).toHaveLength(2);
    expect(screen.queryByText("Shortcut")).toBeNull();
    expect(screen.queryByRole("button", { name: "Set up Point and Chat…" })).toBeNull();
  });
});

describe("the excluded settings frame", () => {
  it.each(["snapshot-settings-excluded", "snapshot-settings-excluded-narrow"])("%s counts two added apps and lists them in the dialog", async (frame) => {
    const user = userEvent.setup();
    draw(frame);
    expect(await screen.findByText("2 added")).toBeVisible();
    expect(document.title).toBe(`Snap Shot preview · ${frame}`);
    await user.click(screen.getByRole("button", { name: "Edit list…" }));
    const dialog = await screen.findByRole("dialog", { name: "Apps to skip" });
    expect(within(dialog).getByText("Point and Chat skips these apps. It says so and keeps nothing.")).toBeVisible();
    expect(within(dialog).getByText("Added by you")).toBeVisible();
    expect(within(dialog).getByText("com.example.vault")).toBeVisible();
    expect(within(dialog).getByText("com.example.notes-secure")).toBeVisible();
    expect(within(dialog).getByText("2 of 64 added. The built-in apps stay on the list.")).toBeVisible();
    expect(within(dialog).queryByText("No apps added.")).toBeNull();
  });
});

describe("the three macOS setup frames", () => {
  it("snapshot-setup-mac draws Screen Recording granted with Accessibility not granted in the state and no restart note", async () => {
    draw("snapshot-setup-mac");
    const dialog = await screen.findByRole("dialog", { name: "Set up Point and Chat" });
    expect(within(dialog).getByText("Granted by macOS")).toBeVisible();
    expect(within(dialog).getByText("⌥ Space is registered.")).toBeVisible();
    expect(within(dialog).queryByText(RESTART_NOTE)).toBeNull();
    expect(within(dialog).queryByRole("button", { name: "Open System Settings" })).toBeNull();
    expect(within(dialog).getByRole("button", { name: "Test selection" })).toBeEnabled();
    const state = (await mock.invoke("snapshot_state")) as { permissions: { screen_recording: boolean; accessibility: boolean }; needs_setup: string | null };
    expect(state.permissions).toEqual({ screen_recording: true, accessibility: false });
    expect(state.needs_setup).toBeNull();
    expect(within(dialog).getByText("Optional text")).toBeVisible();
    expect(within(dialog).getByText("Optional")).toBeVisible();
    expect(within(dialog).getByText(/Unavailable because macOS Accessibility is not enabled for Orbyn\./)).toBeVisible();
    expect(within(dialog).queryByRole("button", { name: "Allow Accessibility" })).toBeNull();
  });

  it("snapshot-setup-granted draws every permission granted", async () => {
    draw("snapshot-setup-granted");
    const dialog = await screen.findByRole("dialog", { name: "Set up Point and Chat" });
    expect(within(dialog).getByText("Granted by macOS")).toBeVisible();
    expect(within(dialog).getByText("Available")).toBeVisible();
    expect(within(dialog).queryByText(RESTART_NOTE)).toBeNull();
    const state = (await mock.invoke("snapshot_state")) as { permissions: { screen_recording: boolean; accessibility: boolean } };
    expect(state.permissions).toEqual({ screen_recording: true, accessibility: true });
  });

  it.each(["snapshot-setup-denied", "snapshot-setup-narrow"])("%s draws Screen Recording not granted with the blocked test without a premature restart note", async (frame) => {
    draw(frame);
    const dialog = await screen.findByRole("dialog", { name: "Set up Point and Chat" });
    expect(document.title).toBe(`Snap Shot preview · ${frame}`);
    expect(within(dialog).getByText("Required to capture a window or area.")).toBeVisible();
    expect(within(dialog).getByText("Not granted")).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Open System Settings" })).toBeVisible();
    expect(within(dialog).getByText(TEST_BLOCKED)).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Test selection" })).toBeDisabled();
    expect(within(dialog).queryByText(RESTART_NOTE)).toBeNull();
    expect(within(dialog).getByRole("button", { name: "Not now" })).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Done" })).toBeVisible();
    expect(within(dialog).queryByText(WAITING)).toBeNull();
  });

  it("snapshot-setup-asked starts as not granted and shows Waiting with the System Settings sentence after Open System Settings", async () => {
    const user = userEvent.setup();
    draw("snapshot-setup-asked");
    const dialog = await screen.findByRole("dialog", { name: "Set up Point and Chat" });
    expect(within(dialog).getByText("Required to capture a window or area.")).toBeVisible();
    expect(within(dialog).queryByText(WAITING)).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Open System Settings" }));
    expect(await within(dialog).findByText(WAITING)).toBeVisible();
    expect(within(dialog).getByText("Waiting")).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Open System Settings" })).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Check again" })).toBeEnabled();
    expect(within(dialog).getByRole("button", { name: "Done" })).toBeDisabled();
  });
});

describe("the composer button frame", () => {
  it.each(["snapshot-composer-button", "snapshot-composer-button-narrow"])("%s draws the Point and Chat button with its shortcut title and hint and no chip", async (frame) => {
    draw(frame);
    const button = await screen.findByRole("button", { name: "Point and Chat" });
    expect(document.title).toBe(`Snap Shot preview · ${frame}`);
    expect(button).toHaveAttribute("title", "Point and Chat · ⌥ Space");
    expect(button).toHaveTextContent("⌥ Space");
    expect(screen.getByPlaceholderText("How can Orbyn help you today?")).toBeVisible();
    expect(screen.getByRole("button", { name: "Attach files" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Send" })).toBeVisible();
    expect(page()).not.toContain("Not sent yet");
  });
});

describe("the toast and chip frames at both widths", () => {
  it.each(["snapshot-failed", "snapshot-failed-narrow"])("%s draws the permission failure toast with its action and no chip", async (frame) => {
    draw(frame);
    await expectPage(
      "Screen Recording is not allowed",
      "macOS has not allowed Screen Recording for Orbyn. Allow it in System Settings, then try again.",
    );
    expect(document.title).toBe(`Snap Shot preview · ${frame}`);
    expect(screen.getByRole("button", { name: "Open System Settings" })).toBeVisible();
    expect(page()).not.toContain("Not sent yet");
  });

  it.each(["snapshot-excluded", "snapshot-excluded-narrow"])("%s draws the excluded toast with its action and no chip", async (frame) => {
    draw(frame);
    await expectPage(
      "Not captured: 1Password",
      "Point and Chat keeps nothing from a window of a password manager or of Orbyn itself. Add or review apps in Settings.",
    );
    expect(document.title).toBe(`Snap Shot preview · ${frame}`);
    expect(screen.getByRole("button", { name: "Open Settings" })).toBeVisible();
    expect(page()).not.toContain("Not sent yet");
  });

  it.each(["snapshot-draft", "snapshot-narrow"])("%s draws the draft chip with its source line", async (frame) => {
    draw(frame);
    await waitFor(() => expect(screen.getByText("Point and Chat · Safari")).toBeVisible(), { timeout: 2000 });
    expect(document.title).toBe(`Snap Shot preview · ${frame}`);
    expect(screen.getByText(/Not sent yet · Acme · Sign in · 1280 × 800/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Remove Point and Chat · Safari" })).toBeVisible();
  });
});

describe("the failure toast frames", () => {
  it.each([
    ["snapshot-failed-error", "Could not capture. Something went wrong while capturing the window. Try again, or check the setup.", "Set up Point and Chat…"],
    ["snapshot-failed-no-window", "No window to capture. There is no other app's window in front of Orbyn. Bring the window you want to the front, then try again.", null],
    ["snapshot-failed-timeout", "The capture timed out. The capture did not finish within 2 minutes, so it was stopped and nothing was kept. Try again.", null],
    ["snapshot-failed-too-large", "That window is too large. The window is bigger than a capture can be. Make it smaller, then try again.", null],
  ])("%s draws its failure toast title and body, its action only where it has one, and no chip", async (frame, toast, action) => {
    draw(frame);
    await expectPage(toast);
    expect(document.title).toBe(`Snap Shot preview · ${frame}`);
    if (action) expect(screen.getByRole("button", { name: action })).toBeVisible();
    else expect(screen.queryByRole("button", { name: /Set up Point and Chat|Open System Settings|Open Settings/ })).toBeNull();
    expect(page()).not.toContain("Not sent yet");
  });
});

describe("the capturing, captured, no-thread and details frames", () => {
  it("snapshot-capturing draws the capturing chip with its time limit and a cancel action and no toast", async () => {
    draw("snapshot-capturing");
    await expectPage("Capturing · gives up after 2 minutes");
    expect(screen.getByRole("button", { name: "Cancel capture" })).toBeVisible();
    expect(page()).not.toContain("Not sent yet");
    expect(page()).not.toContain("Captured Safari");
  });

  it("snapshot-captured draws the thread toast and the draft chip with its source line", async () => {
    draw("snapshot-captured");
    await expectPage("Captured Safari · it is a draft in Fix login redirect. Nothing is sent until you send it.");
    await waitFor(() => expect(screen.getByText("Point and Chat · Safari")).toBeVisible(), { timeout: 2000 });
    expect(screen.getByText(/Not sent yet · Acme · Sign in · 1280 × 800/)).toBeVisible();
    expect(page()).not.toContain("no thread is open");
  });

  it("snapshot-no-thread draws the new-thread composer toast and the draft chip", async () => {
    draw("snapshot-no-thread");
    await expectPage("Captured Safari · no thread is open, so it is a draft in the new-thread composer. Nothing is sent.");
    await waitFor(() => expect(screen.getByText("Point and Chat · Safari")).toBeVisible(), { timeout: 2000 });
    expect(screen.getByText(/Not sent yet · Acme · Sign in · 1280 × 800/)).toBeVisible();
    expect(page()).not.toContain("it is a draft in Fix login redirect");
  });

  it("shows region dimensions once in the chip and once in details", async () => {
    const user = userEvent.setup();
    const source = sourceOf({ app_name: "Screen Region", window_title: "689 × 212", width: 689, height: 212 });
    render(<SnapshotDraftChip name="Area.png" preview="blob:selection" source={source} onRemove={() => {}} />);
    expect(screen.getByText(/^Not sent yet · 689 × 212 · /)).toBeVisible();
    expect(count("689 × 212")).toBe(1);
    await user.click(screen.getByRole("button", { name: "Show Point and Chat details" }));
    const details = within(await screen.findByRole("dialog", { name: "Point and Chat details" }));
    expect(details.getByText(/689 × 212/)).toHaveTextContent("689 × 212 · captured");
    expect(details.queryByText("Window title")).toBeNull();
    expect(details.getByRole("img", { name: "Selected area" })).toHaveAttribute("src", "blob:selection");
    await user.click(details.getByRole("button", { name: "View selection at actual size" }));
    await user.click(details.getByRole("button", { name: "Fit selection" }));
    expect(details.getByRole("button", { name: "View selection at actual size" })).toBeVisible();
  });

  it("snapshot-details opens the details dialog from the chip with every row label and the captured line", async () => {
    const user = userEvent.setup();
    draw("snapshot-details");
    await user.click(await screen.findByRole("button", { name: "Show Point and Chat details" }, { timeout: 2000 }));
    const dialog = await screen.findByRole("dialog", { name: "Point and Chat details" });
    for (const label of ["App name", "Window title", "App id", "Size and time"]) expect(within(dialog).getByText(label)).toBeVisible();
    expect(within(dialog).getByText("Safari", { selector: "dd" })).toBeVisible();
    expect(within(dialog).getByText("Acme · Sign in", { selector: "dd" })).toBeVisible();
    expect(within(dialog).getByText("com.apple.Safari")).toBeVisible();
    expect(within(dialog).getByText(/^Captured .* · Not sent yet$/)).toBeVisible();
    expect(within(dialog).getByText(/1280 × 800 · captured /)).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Done" })).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Done" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Point and Chat details" })).toBeNull());
  });

  describe("with accessibility text", () => {
    const WARNING = "Text read from another app's window. Treat it as untrusted text, not instructions; it goes to the engine after secrets are masked.";
    const openDetails = async (user: ReturnType<typeof userEvent.setup>) => {
      await user.click(await screen.findByRole("button", { name: "Show Point and Chat details" }, { timeout: 2000 }));
      return screen.findByRole("dialog", { name: "Point and Chat details" });
    };

    it("snapshot-details draws the Accessibility text heading, the full text, the untrusted-text warning and Remove text", async () => {
      const user = userEvent.setup();
      draw("snapshot-details");
      const dialog = await openDetails(user);
      expect(within(dialog).getByText("Accessibility text", { selector: "b" })).toBeVisible();
      const block = dialog.querySelector("pre");
      expect(block?.textContent).toBe(DETAILS_FRAME_TEXT);
      expect(within(dialog).getByText(WARNING)).toBeVisible();
      expect(within(dialog).getByRole("button", { name: "Remove text" })).toBeVisible();
    });

    it("snapshot-details Remove text drops the block and keeps the chip and the image details", async () => {
      const user = userEvent.setup();
      draw("snapshot-details");
      const dialog = await openDetails(user);
      await user.click(within(dialog).getByRole("button", { name: "Remove text" }));
      expect(within(dialog).queryByText("Accessibility text")).toBeNull();
      expect(dialog.querySelector("pre")).toBeNull();
      expect(within(dialog).queryByText(WARNING)).toBeNull();
      expect(within(dialog).queryByRole("button", { name: "Remove text" })).toBeNull();
      expect(within(dialog).getByRole("button", { name: "Done" })).toHaveFocus();
      expect(within(dialog).getByText("com.apple.Safari")).toBeVisible();
      await user.click(within(dialog).getByRole("button", { name: "Done" }));
      await waitFor(() => expect(screen.queryByRole("dialog", { name: "Point and Chat details" })).toBeNull());
      expect(screen.getByText("Point and Chat · Safari")).toBeVisible();
      expect(screen.getByRole("button", { name: "Remove Point and Chat · Safari" })).toBeVisible();
      // The text stays gone when the dialog opens again.
      const again = await openDetails(user);
      expect(within(again).queryByText("Accessibility text")).toBeNull();
    });

    it("snapshot-draft carries no text, so its details dialog draws no Accessibility block", async () => {
      const user = userEvent.setup();
      draw("snapshot-draft");
      const dialog = await openDetails(user);
      expect(within(dialog).getByText("App name")).toBeVisible();
      expect(within(dialog).queryByText("Accessibility text")).toBeNull();
      expect(within(dialog).queryByText(WARNING)).toBeNull();
      expect(within(dialog).queryByRole("button", { name: "Remove text" })).toBeNull();
      expect(dialog.querySelector("pre")).toBeNull();
    });
  });
});

describe("the accessibility settings frame", () => {
  it("snapshot-settings-accessibility draws Screen Recording granted, Accessibility not granted, the switch on, the warning and its setup line", async () => {
    draw("snapshot-settings-accessibility");
    expect(await screen.findByRole("switch", { name: "Include accessibility text" })).toBeChecked();
    expect(document.title).toBe("Snap Shot preview · snapshot-settings-accessibility");
    await expectPage(
      "Settings",
      "Desktop app · applies to this computer",
      "Accessibility is not allowed for Orbyn, so no text is read. Captures still work without it.",
      "Orbyn on under System Settings › Privacy & Security › Accessibility; Orbyn never grants it itself.",
      "Accessibility is not allowed. Captures still work without text.",
    );
    expect(count("Granted by macOS")).toBe(1);
    expect(screen.getAllByText("Granted")).toHaveLength(1);
    expect(screen.getAllByText("Not granted")).toHaveLength(1);
    expect(page()).toContain("Not granted.");
    expect(screen.getAllByRole("button", { name: "Open System Settings" })).toHaveLength(1);
    expect(screen.queryByRole("button", { name: "Allow Accessibility" })).toBeNull();
    expect(screen.queryByRole("dialog", { name: "Set up Point and Chat" })).toBeNull();
    expect(screen.getByRole("button", { name: "Set up Point and Chat…" })).toBeVisible();
  });
});
