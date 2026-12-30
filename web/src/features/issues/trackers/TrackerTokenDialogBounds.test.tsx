import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createIssuesMock } from "../../../../mock/issues";
import { applyTheme, useUi } from "../../../product/state/ui";
import { setIssuesApi } from "../api";
import type { TrackerRow } from "../contract";
import { IssueTrackersSettings } from "./TrackerTokens";

let prevStyle: string | null = null;
let prevDataset: Record<string, string | undefined> = {};
let prevTypography = useUi.getState().typography;
let prevDarkPreset = useUi.getState().darkPreset;
let prevInnerWidth = window.innerWidth;

beforeEach(() => {
  const root = document.documentElement;
  prevStyle = root.getAttribute("style");
  prevDataset = { ...root.dataset };
  prevTypography = useUi.getState().typography;
  prevDarkPreset = useUi.getState().darkPreset;
  prevInnerWidth = window.innerWidth;
});

afterEach(() => {
  setIssuesApi(null);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: prevInnerWidth });
  useUi.setState({ typography: prevTypography, darkPreset: prevDarkPreset });
  const root = document.documentElement;
  if (prevStyle === null) root.removeAttribute("style");
  else root.setAttribute("style", prevStyle);
  for (const key of Object.keys(root.dataset)) {
    if (!(key in prevDataset)) delete root.dataset[key];
  }
  for (const [key, value] of Object.entries(prevDataset)) {
    if (value === undefined) delete root.dataset[key];
    else root.dataset[key] = value;
  }
});

const TOKEN = "glpat-SECRET-0123456789";
const rowOf = (name: string) => screen.getByText(name, { selector: ".name" }).closest("[role=row]") as HTMLElement;
const table = () => screen.findByRole("table", { name: "Issue trackers" });
const none: TrackerRow[] = [
  { tracker: "github", connected: true },
  { tracker: "gitlab", connected: false },
  { tracker: "azure_devops", connected: false },
  { tracker: "forgejo", connected: false },
  { tracker: "linear", connected: false },
];

it("constrains address token dialogs and forms to --ui-scale width, shrinks inputs, and wraps help text and footers", () => {
  const trackersCss = readFileSync(join(process.cwd(), "src/features/issues/trackers/trackers.css"), "utf8");
  const fieldsCss = readFileSync(join(process.cwd(), "src/product/ui/styles/fields-dialogs.css"), "utf8");

  const addressDialogRule = /\.dialog\.trk-dialog-address\s*\{([^}]*)\}/.exec(trackersCss)?.[1] ?? "";
  expect(addressDialogRule).toContain("box-sizing: border-box;");
  expect(addressDialogRule).toContain("width: min(480px, calc((100vw - 32px) / var(--ui-scale, 1)));");
  expect(addressDialogRule).toContain("max-width: calc((100vw - 32px) / var(--ui-scale, 1));");
  expect(addressDialogRule).not.toContain("calc(100vw - 32px)");

  expect(trackersCss).toMatch(/\.dialog\.trk-dialog-address \.dialog-body,\s*\.dialog\.trk-dialog-address \.dialog-foot\s*\{[^}]*box-sizing:\s*border-box;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
  expect(trackersCss).toMatch(/\.dialog\.trk-dialog-address \.dialog-foot\s*\{[^}]*flex-wrap:\s*wrap;/s);

  expect(trackersCss).toMatch(/\.trk-token-form\s*\{[^}]*box-sizing:\s*border-box;[^}]*width:\s*100%;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
  expect(trackersCss).toMatch(/\.trk-token-form > p,\s*\.trk-token-form \.setting-line-desc,\s*\.trk-token-form \.field-error\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*white-space:\s*normal;[^}]*overflow-wrap:\s*anywhere;/s);
  expect(trackersCss).toMatch(/\.trk-field\s*\{[^}]*box-sizing:\s*border-box;[^}]*width:\s*100%;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
  expect(trackersCss).toMatch(/\.trk-field > span\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*white-space:\s*normal;[^}]*overflow-wrap:\s*anywhere;/s);
  expect(trackersCss).toMatch(/\.trk-field input\s*\{[^}]*box-sizing:\s*border-box;[^}]*width:\s*100%;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);

  expect(fieldsCss).toMatch(/\.dialog-head\s*\{[^}]*min-width:\s*0;/s);
  expect(fieldsCss).toMatch(/\.dialog-head h2\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*overflow-wrap:\s*anywhere;/s);
  expect(fieldsCss).toMatch(/\.dialog-body\s*\{[^}]*min-width:\s*0;/s);
  expect(fieldsCss).toMatch(/\.dialog-foot\s*\{[^}]*flex-wrap:\s*wrap;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
  expect(fieldsCss).toMatch(/\.dialog-foot \.btn\s*\{[^}]*max-width:\s*100%;/s);
});

it("supports Add, Replace, and Remove across all four token trackers with Escape and focus return without submitting credentials, and keeps GitHub on gh sign-in", async () => {
  const mock = createIssuesMock({ trackers: none });
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssueTrackersSettings />);
  await table();

  expect(within(rowOf("GitHub")).getByText("Signed in")).toBeVisible();
  expect(within(rowOf("GitHub")).getByText("Uses the gh sign-in on this computer")).toBeVisible();
  expect(within(rowOf("GitHub")).queryByRole("button")).toBeNull();

  const cases = [
    {
      tracker: "gitlab" as const,
      name: "GitLab",
      title: "GitLab API token",
      addressLabel: "GitLab address",
      addressInitial: "gitlab.com",
      addressInput: "gitlab.example.com",
      savedHost: "https://gitlab.example.com",
      hint: "Leave gitlab.com, or enter your own server, for example gitlab.example.com.",
    },
    {
      tracker: "forgejo" as const,
      name: "Forgejo",
      title: "Forgejo address and token",
      addressLabel: "Forgejo address",
      addressInitial: "",
      addressInput: "git.orbyn.dev",
      savedHost: "https://git.orbyn.dev",
      hint: "Your own Forgejo server, or codeberg.org.",
    },
    {
      tracker: "azure_devops" as const,
      name: "Azure DevOps",
      title: "Azure DevOps organisation and token",
      addressLabel: "Organisation URL",
      addressInitial: "",
      addressInput: "dev.azure.com/orbyn",
      savedHost: "https://dev.azure.com/orbyn",
      hint: "The address of your organisation, as dev.azure.com/name.",
    },
    {
      tracker: "linear" as const,
      name: "Linear",
      title: "Linear API token",
      addressLabel: null,
      addressInitial: null,
      addressInput: null,
      savedHost: "https://api.linear.app",
      hint: "Linear team key (e.g. ORB).",
    },
  ];

  for (const entry of cases) {
    const writesBeforeAdd = mock.writes.length;
    await user.click(within(rowOf(entry.name)).getByRole("button", { name: /^Add token…/ }));
    let dialog = await screen.findByRole("dialog", { name: entry.title });
    expect(dialog.querySelector("form.trk-token-form")).not.toBeNull();
    if (entry.addressLabel !== null) expect(dialog).toHaveClass("trk-dialog-address");
    else expect(dialog).not.toHaveClass("trk-dialog-address");
    expect(within(dialog).getByText("Paste the token. Orbyn saves it in your keychain and does not show it again.")).toBeVisible();
    expect(within(dialog).getByText(entry.hint)).toBeVisible();
    expect(within(dialog).getByText("Hidden while you type. Never written to a file or a log.")).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Save token" })).toBeDisabled();

    if (entry.addressLabel !== null && entry.addressInput !== null) {
      const addressField = within(dialog).getByLabelText(entry.addressLabel);
      expect(addressField).toHaveValue(entry.addressInitial ?? "");
      if (entry.addressInitial) await user.clear(addressField);
      await user.type(addressField, entry.addressInput);
    }
    await user.type(within(dialog).getByLabelText("API token"), TOKEN);

    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await Promise.resolve();
    expect(mock.writes).toHaveLength(writesBeforeAdd);
    expect(within(rowOf(entry.name)).getByRole("button", { name: /^Add token…/ })).toHaveFocus();
    expect(document.body.innerHTML).not.toContain(TOKEN);

    await user.click(within(rowOf(entry.name)).getByRole("button", { name: /^Add token…/ }));
    dialog = await screen.findByRole("dialog", { name: entry.title });
    if (entry.addressLabel !== null && entry.addressInput !== null) {
      const addressField = within(dialog).getByLabelText(entry.addressLabel);
      if (entry.addressInitial) await user.clear(addressField);
      await user.type(addressField, entry.addressInput);
    }
    await user.type(within(dialog).getByLabelText("API token"), TOKEN);
    await user.click(within(dialog).getByRole("button", { name: "Save token" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(mock.writes.at(-1)).toBe(`connect:${entry.tracker}:${entry.addressLabel !== null ? entry.savedHost : ""}`);
    expect(within(rowOf(entry.name)).getByText("Saved")).toBeVisible();
    expect(within(rowOf(entry.name)).getByText(`Saved in your keychain · ${entry.savedHost}`)).toBeVisible();

    const writesBeforeReplace = mock.writes.length;
    await user.click(within(rowOf(entry.name)).getByRole("button", { name: /^Replace…/ }));
    dialog = await screen.findByRole("dialog", { name: entry.title });
    expect(within(dialog).getByText("Paste the new token. The saved token stays until the new one is saved.")).toBeVisible();
    if (entry.addressLabel !== null) expect(within(dialog).getByLabelText(entry.addressLabel)).toHaveValue(entry.savedHost);
    await user.type(within(dialog).getByLabelText("API token"), TOKEN);

    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await Promise.resolve();
    expect(mock.writes).toHaveLength(writesBeforeReplace);
    expect(within(rowOf(entry.name)).getByRole("button", { name: /^Replace…/ })).toHaveFocus();
    expect(document.body.innerHTML).not.toContain(TOKEN);

    await user.click(within(rowOf(entry.name)).getByRole("button", { name: /^Replace…/ }));
    dialog = await screen.findByRole("dialog", { name: entry.title });
    await user.type(within(dialog).getByLabelText("API token"), TOKEN);
    await user.click(within(dialog).getByRole("button", { name: "Save token" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(mock.writes.at(-1)).toBe(`connect:${entry.tracker}:${entry.addressLabel !== null ? entry.savedHost : ""}`);

    const writesBeforeRemove = mock.writes.length;
    await user.click(within(rowOf(entry.name)).getByRole("button", { name: /^Remove…/ }));
    dialog = await screen.findByRole("dialog", { name: `Remove ${entry.name}’s token from the keychain?` });
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
    expect(within(dialog).getByText(`Orbyn deletes the token it saved. ${entry.name} issues stop showing; linked threads stay.`)).toBeVisible();

    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await Promise.resolve();
    expect(mock.writes).toHaveLength(writesBeforeRemove);
    expect(within(rowOf(entry.name)).getByRole("button", { name: /^Remove…/ })).toHaveFocus();

    await user.click(within(rowOf(entry.name)).getByRole("button", { name: /^Remove…/ }));
    dialog = await screen.findByRole("dialog", { name: `Remove ${entry.name}’s token from the keychain?` });
    await user.click(within(dialog).getByRole("button", { name: "Remove token" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(mock.writes.at(-1)).toBe(`disconnect:${entry.tracker}`);
    expect(within(rowOf(entry.name)).getByText("Not connected")).toBeVisible();
  }
});

it("syncs --ui-scale and returns focus on Escape without submitting credentials across UI sizes 14/16/18/20, narrow/desktop widths, and light/dark/dim themes", async () => {
  const root = document.documentElement;
  const mock = createIssuesMock({ trackers: none });
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<IssueTrackersSettings />);
  await table();

  const matrix: {
    width: number;
    uiSize: number;
    zoom: string;
    scale: string;
    theme: "light" | "dark";
    darkPreset: "dim" | null;
  }[] = [
    { width: 320, uiSize: 14, zoom: "0.875", scale: "0.875", theme: "light", darkPreset: null },
    { width: 320, uiSize: 16, zoom: "", scale: "1", theme: "dark", darkPreset: "dim" },
    { width: 320, uiSize: 18, zoom: "1.125", scale: "1.125", theme: "light", darkPreset: null },
    { width: 320, uiSize: 20, zoom: "1.25", scale: "1.25", theme: "dark", darkPreset: "dim" },
    { width: 390, uiSize: 18, zoom: "1.125", scale: "1.125", theme: "dark", darkPreset: null },
    { width: 390, uiSize: 20, zoom: "1.25", scale: "1.25", theme: "light", darkPreset: null },
    { width: 599, uiSize: 20, zoom: "1.25", scale: "1.25", theme: "dark", darkPreset: "dim" },
    { width: 1280, uiSize: 16, zoom: "", scale: "1", theme: "light", darkPreset: null },
    { width: 1280, uiSize: 20, zoom: "1.25", scale: "1.25", theme: "dark", darkPreset: "dim" },
  ];

  for (const { width, uiSize, zoom, scale, theme, darkPreset } of matrix) {
    Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: width });
    useUi.setState({ typography: { ...prevTypography, uiSize }, darkPreset });
    applyTheme(theme);
    expect(root.dataset.theme).toBe(theme);
    expect(root.dataset.preset).toBe(theme === "dark" && darkPreset ? darkPreset : undefined);
    expect(root.style.getPropertyValue("zoom")).toBe(zoom);
    expect(root.style.getPropertyValue("--ui-scale")).toBe(scale);

    for (const [name, title, hint] of [
      ["GitLab", "GitLab API token", "Leave gitlab.com, or enter your own server, for example gitlab.example.com."],
      ["Forgejo", "Forgejo address and token", "Your own Forgejo server, or codeberg.org."],
      ["Azure DevOps", "Azure DevOps organisation and token", "The address of your organisation, as dev.azure.com/name."],
      ["Linear", "Linear API token", "Linear team key (e.g. ORB)."],
    ] as const) {
      const draftSecret = "pat-99";
      await user.click(within(rowOf(name)).getByRole("button", { name: /^Add token…/ }));
      const dialog = await screen.findByRole("dialog", { name: title });
      expect(root.style.getPropertyValue("--ui-scale")).toBe(scale);
      expect(dialog.querySelector("form.trk-token-form")).not.toBeNull();
      expect(within(dialog).getByText(hint)).toBeVisible();
      expect(within(dialog).getByRole("button", { name: "Save token" })).toBeVisible();

      await user.type(within(dialog).getByLabelText("API token"), draftSecret);
      fireEvent(dialog, new Event("cancel", { cancelable: true }));
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      await Promise.resolve();

      expect(mock.writes).toEqual([]);
      expect(within(rowOf(name)).getByRole("button", { name: /^Add token…/ })).toHaveFocus();
      expect(document.body.innerHTML).not.toContain(draftSecret);
    }
  }
});
