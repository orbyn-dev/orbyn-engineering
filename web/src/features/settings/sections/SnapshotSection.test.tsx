import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { createSnapshotMock } from "../../../../mock/snapshot";
import { useUi } from "../../../product/state/ui";
import { installSnapshotTransport } from "../../snapshot/shell";
import { resetSnapshotRuntimeForTests, useSnapshot } from "../../snapshot/runtime";
import { SnapshotDraftChip, SnapshotRuntime, SnapshotSettingsSection } from "../../snapshot";
import { DEFAULT_SETTINGS, macState, sourceOf } from "../../snapshot/snapshotFixture.test-support";

import { searchSettings } from "../settingsSearch";

it("finds Screen Recording under Point and Chat and its capture aliases", () => {
  for (const query of ["Point and Chat", "snapshot", "snap shot", "screenshot", "screen capture"]) {
    expect(searchSettings(query, true)[0]?.id).toBe("general-screen-recording");
  }
});

let mock: ReturnType<typeof createSnapshotMock>;

const view = () => render(<><SnapshotRuntime /><SnapshotSettingsSection /></>);

beforeEach(() => {
  useUi.setState(useUi.getInitialState(), true);
  mock = createSnapshotMock({ manual: true });
  installSnapshotTransport(mock);
});

afterEach(() => {
  resetSnapshotRuntimeForTests();
  installSnapshotTransport(null);
});

describe("when the shell is not there", () => {
  it("draws no Point and Chat section, no Planned label and no disabled row", async () => {
    installSnapshotTransport(null);
    view();
    await waitFor(() => expect(useSnapshot.getState().status).toBe("hidden"));
    expect(screen.queryByText("Point and Chat")).toBeNull();
    expect(screen.queryByText("Planned")).toBeNull();
  });

  it("draws nothing when the shell answers supported:false", async () => {
    mock.setState({ supported: false });
    view();
    await waitFor(() => expect(useSnapshot.getState().status).toBe("hidden"));
    expect(screen.queryByText("Point and Chat")).toBeNull();
  });

  it("draws nothing when snapshot_state throws", async () => {
    installSnapshotTransport({
      async invoke() {
        throw new Error("no");
      },
      async listen() {
        return () => undefined;
      },
    });
    view();
    await waitFor(() => expect(useSnapshot.getState().status).toBe("hidden"));
    expect(screen.queryByText("Point and Chat")).toBeNull();
  });
});

describe("the settings, off and on", () => {
  it("starts enabled by default with the Alt+Space chord and hides shortcut when switched off", async () => {
    const user = userEvent.setup();
    view();
    const snap = await screen.findByRole("switch", { name: "Point and Chat" });
    expect(snap).toBeChecked();
    expect(useUi.getState().snapshotShortcut).toEqual(DEFAULT_SETTINGS.snapshot_shortcut);
    expect(useUi.getState().snapshotEnabled).toBe(true);
    expect(screen.getByText("Shortcut")).toBeVisible();

    await user.click(snap);
    expect(snap).not.toBeChecked();
    expect(screen.queryByText("Shortcut")).toBeNull();
    expect(useUi.getState().snapshotEnabled).toBe(false);
    expect(screen.getByText(/Orbyn registers no shortcut and asks macOS for nothing/)).toBeVisible();
  });

  it("turns on, sends the full settings and opens the Screen Recording setup", async () => {
    useUi.getState().setPrefs({ snapshotEnabled: false });
    const user = userEvent.setup();
    view();
    const snap = await screen.findByRole("switch", { name: "Point and Chat" });
    await user.click(snap);
    await waitFor(() => expect(mock.configured.at(-1)?.snapshot_enabled).toBe(true));
    expect(Object.keys(mock.configured.at(-1)!).sort()).toEqual(Object.keys(DEFAULT_SETTINGS).sort());
    const dialog = await screen.findByRole("dialog", { name: "Set up Point and Chat" });
    expect(useSnapshot.getState().setupOpen).toBe(true);
    expect(mock.calls.some((call) => call.command === "snapshot_setup")).toBe(false);
    await user.click(within(dialog).getByRole("button", { name: "Done" }));
    expect(await screen.findByRole("button", { name: "Set up Point and Chat…" })).toBeVisible();
  });

  it("does not offer an Allow Accessibility action", async () => {
    mock.setState(macState({ supported: true, enabled: true, permissions: { screen_recording: true, accessibility: false }, needs_setup: "accessibility" }));
    useUi.getState().setPrefs({ snapshotEnabled: true, snapshotIncludeAccessibility: true });
    view();
    expect(await screen.findByText(/Accessibility is not allowed for Orbyn/)).toBeVisible();
    const dialog = await screen.findByRole("dialog", { name: "Set up Point and Chat" });
    expect(screen.queryByRole("button", { name: "Allow Accessibility" })).toBeNull();
    expect(within(dialog).queryByText("Accessibility")).toBeNull();
    expect(within(dialog).queryByRole("button", { name: "Turn off the text" })).toBeNull();
  });

  it("shows the accessibility warning in plain words, off by default", async () => {
    mock.setState(macState({ supported: true, enabled: true, permissions: { screen_recording: true, accessibility: false } }));
    view();
    const ax = await screen.findByRole("switch", { name: "Include accessibility text" });
    expect(ax).not.toBeChecked();
    expect(screen.getByText(/Off by default: it sends what is in another app's window/)).toBeVisible();
  });

  it("sends every change with the full eight settings", async () => {
    mock.setState(macState({ supported: true }));
    const user = userEvent.setup();
    view();
    await waitFor(() => expect(mock.configured.at(-1)?.snapshot_enabled).toBe(true));
    const count = mock.configured.length;

    await user.click(screen.getByRole("switch", { name: "Flash" }));
    await waitFor(() => expect(mock.configured.length).toBeGreaterThan(count));
    expect(mock.configured.at(-1)).toMatchObject({ snapshot_flash: false });
    expect(Object.keys(mock.configured.at(-1)!).sort()).toEqual(Object.keys(DEFAULT_SETTINGS).sort());

    expect(screen.queryByRole("switch", { name: "Animations" })).toBeNull();
    expect(screen.queryByRole("switch", { name: "Play a sound" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Sound" })).toBeNull();

    await user.click(screen.getByRole("switch", { name: "Include accessibility text" }));
    await waitFor(() => expect(mock.configured.at(-1)).toMatchObject({ snapshot_include_accessibility: true }));
  });
});

describe("the shortcut recorder", () => {
  it("refuses a chord with no modifier and keeps recording", async () => {
    mock.setState(macState({ supported: true }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("button", { name: "Change" }));
    const recorder = screen.getByRole("group", { name: "Shortcut recorder" });
    fireEvent.keyDown(recorder, { key: "9" });
    expect(screen.getByRole("alert")).toHaveTextContent("Press the keys you want, with at least one modifier. Escape cancels.");
    expect(screen.getByRole("group", { name: "Shortcut recorder" })).toBeVisible();
    expect(useUi.getState().snapshotShortcut).toEqual(DEFAULT_SETTINGS.snapshot_shortcut);
  });

  it("takes a chord with a modifier, saves it and sends it", async () => {
    mock.setState(macState({ supported: true }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("button", { name: "Change" }));
    const recorder = screen.getByRole("group", { name: "Shortcut recorder" });
    // Shift turns the 9 key into "(" in the browser; the physical key is what the chord records.
    fireEvent.keyDown(recorder, { key: "(", code: "Digit9", metaKey: true, shiftKey: true });
    await waitFor(() =>
      expect(useUi.getState().snapshotShortcut).toEqual({ kind: "chord", key: "9", mod: true, shift: true, alt: false, ctrl: false }),
    );
    await waitFor(() => expect(mock.configured.at(-1)?.snapshot_shortcut.key).toBe("9"));
    expect(screen.queryByRole("group", { name: "Shortcut recorder" })).toBeNull();
  });

  it("restores Option+Space when WebKit produces a nonbreaking space", async () => {
    mock.setState(macState({ supported: true }));
    useUi.getState().setPrefs({ snapshotShortcut: { kind: "chord", key: "9", mod: true, shift: true, alt: false, ctrl: false } });
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("button", { name: "Change" }));
    fireEvent.keyDown(screen.getByRole("group", { name: "Shortcut recorder" }), { key: "\u00a0", code: "Space", altKey: true });
    expect(useUi.getState().snapshotShortcut).toEqual(DEFAULT_SETTINGS.snapshot_shortcut);
    expect(screen.getByText("Space")).toBeVisible();
    await waitFor(() => expect(mock.configured.at(-1)?.snapshot_shortcut).toEqual(DEFAULT_SETTINGS.snapshot_shortcut));
  });

  it("cancels with Escape and changes nothing", async () => {
    mock.setState(macState({ supported: true }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("button", { name: "Change" }));
    fireEvent.keyDown(screen.getByRole("group", { name: "Shortcut recorder" }), { key: "Escape" });
    expect(screen.queryByRole("group", { name: "Shortcut recorder" })).toBeNull();
    expect(useUi.getState().snapshotShortcut).toEqual(DEFAULT_SETTINGS.snapshot_shortcut);
    expect(screen.getByRole("button", { name: "Change" })).toHaveFocus();
  });

  it("lets Tab reach Cancel and restores focus to Change on Cancel or recorded chord", async () => {
    mock.setState(macState({ supported: true }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("button", { name: "Change" }));
    const recorder = screen.getByRole("group", { name: "Shortcut recorder" });
    expect(recorder).toHaveFocus();

    await user.tab();
    const cancel = screen.getByRole("button", { name: "Cancel" });
    expect(cancel).toHaveFocus();
    expect(screen.queryByRole("alert")).toBeNull();

    await user.keyboard("{Enter}");
    expect(screen.queryByRole("group", { name: "Shortcut recorder" })).toBeNull();
    expect(screen.getByRole("button", { name: "Change" })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Change" }));
    fireEvent.keyDown(screen.getByRole("group", { name: "Shortcut recorder" }), {
      key: "(",
      code: "Digit9",
      metaKey: true,
      shiftKey: true,
    });
    expect(screen.queryByRole("group", { name: "Shortcut recorder" })).toBeNull();
    expect(screen.getByRole("button", { name: "Change" })).toHaveFocus();
  });

  it("omits unimplemented modifier-only shortcut stubs when recording", async () => {
    mock.setState(macState({ supported: true }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("button", { name: "Change" }));
    expect(screen.queryByRole("button", { name: "Both Shift keys" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Modifier pair" })).toBeNull();
    expect(screen.queryByText("Planned")).toBeNull();
    expect(screen.queryByText("Other kinds")).toBeNull();
  });
});

describe("the shell's state", () => {
  it("shows a shortcut the shell could not register, its reason, and asks it to try again", async () => {
    mock.setState(macState({ supported: true, shortcut_registered: false, shortcut_message: "Another app uses Option+Space.", permissions: { screen_recording: true, accessibility: true }, needs_setup: null }));
    useUi.getState().setPrefs({ snapshotEnabled: true });
    const user = userEvent.setup();
    view();
    expect(await screen.findByText("Another app uses Option+Space.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(mock.calls).toContainEqual({ command: "snapshot_setup", args: { action: "retry_shortcut" } }));
  });
});

describe("the exclusion list", () => {
  it("shows the built-in apps as read-only and adds and removes a person's app", async () => {
    mock.setState(macState({ supported: true }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("button", { name: "Edit list…" }));
    const dialog = await screen.findByRole("dialog", { name: "Apps to skip" });
    for (const name of ["Orbyn (its own windows)", "1Password", "Keychain Access", "Passwords"]) {
      expect(within(dialog).getByText(name)).toBeVisible();
    }
    expect(within(dialog).queryByRole("button", { name: /Remove 1Password/ })).toBeNull();
    expect(within(dialog).getAllByText("Built in. Cannot be removed.")).toHaveLength(8);

    await user.type(within(dialog).getByLabelText("App id"), "com.example.vault");
    await user.click(within(dialog).getByRole("button", { name: "Add" }));
    expect(within(dialog).getByText("com.example.vault")).toBeVisible();
    expect(useUi.getState().snapshotExcludedApps).toEqual(["com.example.vault"]);
    await waitFor(() => expect(mock.configured.at(-1)?.snapshot_excluded_apps).toEqual(["com.example.vault"]));

    await user.click(within(dialog).getByRole("button", { name: "Remove com.example.vault" }));
    expect(useUi.getState().snapshotExcludedApps).toEqual([]);
    expect(within(dialog).getByLabelText("App id")).toHaveFocus();
  });

  it("submits App id on Enter and moves focus to the next row or input when removing", async () => {
    mock.setState(macState({ supported: true }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("button", { name: "Edit list…" }));
    const dialog = await screen.findByRole("dialog", { name: "Apps to skip" });
    const input = within(dialog).getByLabelText("App id");

    await user.type(input, "com.example.one{Enter}");
    await user.type(input, "com.example.two{Enter}");
    expect(useUi.getState().snapshotExcludedApps).toEqual(["com.example.one", "com.example.two"]);

    await user.click(within(dialog).getByRole("button", { name: "Remove com.example.one" }));
    expect(within(dialog).getByRole("button", { name: "Remove com.example.two" })).toHaveFocus();

    await user.click(within(dialog).getByRole("button", { name: "Remove com.example.two" }));
    expect(input).toHaveFocus();
  });

  it("refuses a 65th entry and one over 255 characters", async () => {
    useUi.getState().setPrefs({ snapshotEnabled: true, snapshotExcludedApps: Array.from({ length: 64 }, (_, i) => `com.example.app${i}`) });
    mock.setState(macState({ supported: true, enabled: true }));
    const user = userEvent.setup();
    view();
    await user.click(await screen.findByRole("button", { name: "Edit list…" }));
    const dialog = await screen.findByRole("dialog", { name: "Apps to skip" });
    await user.type(within(dialog).getByLabelText("App id"), "com.example.one-too-many");
    await user.click(within(dialog).getByRole("button", { name: "Add" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("The list holds at most 64 apps.");

    useUi.getState().setPrefs({ snapshotExcludedApps: [] });
    const input = within(dialog).getByLabelText("App id");
    fireEvent.change(input, { target: { value: "a".repeat(256) } });
    await user.click(within(dialog).getByRole("button", { name: "Add" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("An app id can be at most 255 characters.");
  });

  it("UX-708: keeps saved identifiers complete with short visible Remove labels, distinguishable accessible names, and return focus", async () => {
    const shortId = "app";
    const longId = "com.example.enterprise.internal.super-long-bundle-identifier.workspace";
    useUi.getState().setPrefs({ snapshotEnabled: true, snapshotExcludedApps: [shortId, longId] });
    mock.setState(macState({ supported: true, enabled: true }));
    const user = userEvent.setup();
    view();

    const opener = await screen.findByRole("button", { name: "Edit list…" });
    await user.click(opener);
    const dialog = await screen.findByRole("dialog", { name: "Apps to skip" });

    expect(within(dialog).getByText(shortId)).toBeVisible();
    expect(within(dialog).getByText(longId)).toBeVisible();

    const removeShort = within(dialog).getByRole("button", { name: `Remove ${shortId}` });
    const removeLong = within(dialog).getByRole("button", { name: `Remove ${longId}` });
    expect(removeShort).toHaveTextContent(/^Remove$/);
    expect(removeLong).toHaveTextContent(/^Remove$/);

    // Native <dialog> cancel on Escape returns focus to the opener button.
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Apps to skip" })).toBeNull());
    await waitFor(() => expect(opener).toHaveFocus());

    // Re-open, navigate to Done, and close cleanly with return focus.
    await user.click(opener);
    const reopened = await screen.findByRole("dialog", { name: "Apps to skip" });
    await user.click(within(reopened).getByRole("button", { name: "Done" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Apps to skip" })).toBeNull());
    await waitFor(() => expect(opener).toHaveFocus());
  });

  it.each([
    ["empty", [] as string[]],
    ["populated", ["com.example.vault", "com.example.notes-secure"]],
  ])("UX-707 (%s list): links the complete App id example via aria-describedby while keeping name and keyboard focus", async (_label, entries) => {
    useUi.getState().setPrefs({ snapshotEnabled: true, snapshotExcludedApps: entries });
    mock.setState(macState({ supported: true, enabled: true }));
    const user = userEvent.setup();
    view();

    const opener = await screen.findByRole("button", { name: "Edit list…" });
    await user.click(opener);
    const dialog = await screen.findByRole("dialog", { name: "Apps to skip" });

    const input = within(dialog).getByRole("textbox", { name: "App id" });
    expect(input).toHaveAttribute("placeholder", "App id");
    const describedByIds = (input.getAttribute("aria-describedby") ?? "").split(/\s+/).filter(Boolean);
    expect(describedByIds).toHaveLength(1);
    const hint = document.getElementById(describedByIds[0]!);
    expect(hint).not.toBeNull();
    expect(hint).toBeVisible();
    expect(hint).toHaveTextContent("com.example.app");

    // Validation alert appends to aria-describedby without dropping the example helper text.
    await user.click(within(dialog).getByRole("button", { name: "Add" }));
    const alert = await within(dialog).findByRole("alert");
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect((input.getAttribute("aria-describedby") ?? "").split(/\s+/)).toEqual([alert.id, hint!.id]);
    expect(hint).toBeVisible();

    // Keyboard reachability and focus return.
    input.focus();
    expect(input).toHaveFocus();
    await user.tab();
    expect(within(dialog).getByRole("button", { name: "Add" })).toHaveFocus();
    await user.tab();
    expect(within(dialog).getByRole("button", { name: "Done" })).toHaveFocus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Apps to skip" })).toBeNull());
    await waitFor(() => expect(opener).toHaveFocus());
  });

  it("enforces wrapping and non-squeezing CSS rules for exclusion rows and the App id form", () => {
    const css = readFileSync(join(process.cwd(), "src/features/snapshot/snapshot.css"), "utf8");
    expect(css).toMatch(/\.snapshot-excluded-list li\s*\{[^}]*flex-wrap:\s*wrap;/s);
    expect(css).toMatch(/\.snapshot-excluded-list li > span:first-child\s*\{[^}]*flex:\s*1 1 140px;[^}]*min-width:\s*0;/s);
    expect(css).toMatch(/\.snapshot-excluded-list b\s*\{[^}]*overflow-wrap:\s*anywhere;/s);
    expect(css).toMatch(/\.snapshot-excluded-list small\s*\{[^}]*overflow-wrap:\s*anywhere;/s);
    expect(css).toMatch(/\.snapshot-excluded-list li > :last-child\s*\{[^}]*max-width:\s*100%;/s);
    expect(css).toMatch(/\.snapshot-excluded-add\s*\{[^}]*flex-wrap:\s*wrap;/s);
    expect(css).toMatch(/\.snapshot-excluded-add input\s*\{[^}]*flex:\s*1 1 160px;[^}]*min-width:\s*0;/s);
    expect(css).toMatch(/\.snapshot-excluded-hint\s*\{[^}]*overflow-wrap:\s*anywhere;/s);
  });
});

describe("the draft chip details dialog", () => {
  it("focuses Done after Remove text unmounts the accessibility section", async () => {
    const user = userEvent.setup();
    render(
      <SnapshotDraftChip
        name="Snap Shot · Safari.png"
        preview={null}
        source={sourceOf({ accessible_text: "Sign in to continue" })}
        onRemove={() => undefined}
      />,
    );
    await user.click(screen.getByRole("button", { name: "Show Point and Chat details" }));
    const dialog = await screen.findByRole("dialog", { name: "Point and Chat details" });
    await user.click(within(dialog).getByRole("button", { name: "Remove text" }));
    expect(within(dialog).queryByText("Accessibility text")).toBeNull();
    expect(within(dialog).getByRole("button", { name: "Done" })).toHaveFocus();
  });
});
