import { act, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { BackgroundPause } from "../../../generated/BackgroundPause";
import type { BackgroundPauseRule } from "../../../generated/BackgroundPauseRule";
import type { ShellStatus } from "../../../generated/ShellStatus";
import { BackgroundPauseBlock, BackgroundPauseStatus, useBackgroundPause } from "./BackgroundPauseBlock";

const CADENCE = "Saver waits 3 times longer, Performance half as long, never under one minute; a time set to 0 turns that job off.";
const RULES = "Background work waits while the screen is locked. Saver also waits on battery power or Low Power Mode. Running threads keep running. These rules are fixed by the profile, with no switches.";

const ROW_TITLES: Record<BackgroundPauseRule, string> = {
  screen_locked: "Screen locked",
  on_battery: "On battery power",
  low_power: "Low Power Mode",
};

const PAUSED_TEXT: Record<BackgroundPauseRule, string> = {
  screen_locked: "Background work is paused: the screen is locked. It resumes when you unlock.",
  on_battery: "Background work is paused: the computer is on battery power. It resumes when it is plugged in.",
  low_power: "Background work is paused: Low Power Mode is on. It resumes when you turn it off.",
};

const pause = (overrides: Partial<BackgroundPause> = {}): BackgroundPause => ({
  paused: false,
  rule: null,
  profile: "balanced",
  ...overrides,
});

const state = (background = pause(), attached = true) => ({ background, attached });

const shell = (background: BackgroundPause, attached = true): ShellStatus => ({
  attached,
  windows: 1,
  facts: { cli: null, permissions: [] },
  background,
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it("prints the cadence sentence and the fixed pause rules verbatim", () => {
  render(<BackgroundPauseBlock state={state()} macos />);
  expect(screen.getByText("Pause background work")).toBeVisible();
  expect(screen.getByText(CADENCE)).toBeVisible();
  expect(screen.getByText(RULES)).toBeVisible();
});

it("shows only the Screen locked row for Balanced", () => {
  render(<BackgroundPauseBlock state={state(pause({ profile: "balanced" }))} macos />);
  expect(screen.getByText("Screen locked")).toBeVisible();
  expect(screen.queryByText("On battery power")).toBeNull();
  expect(screen.queryByText("Low Power Mode")).toBeNull();
});

it("shows all three rows for Saver", () => {
  render(<BackgroundPauseBlock state={state(pause({ profile: "saver" }))} macos />);
  for (const title of Object.values(ROW_TITLES)) expect(screen.getByText(title)).toBeVisible();
});

it("marks only the row whose rule holds now", () => {
  for (const rule of Object.keys(ROW_TITLES) as BackgroundPauseRule[]) {
    const view = render(<BackgroundPauseBlock state={state(pause({ paused: true, rule, profile: "saver" }))} macos />);
    const row = screen.getByText(ROW_TITLES[rule]).closest(".setting-line");
    expect(row).not.toBeNull();
    expect(within(row as HTMLElement).getByText("Paused now")).toBeVisible();
    expect(screen.getAllByText("Paused now")).toHaveLength(1);
    view.unmount();
  }
});

it("says why background work is paused, by rule", () => {
  for (const rule of Object.keys(PAUSED_TEXT) as BackgroundPauseRule[]) {
    const view = render(<BackgroundPauseStatus state={state(pause({ paused: true, rule }))} />);
    const status = screen.getByRole("status");
    expect(status.textContent).toBe(PAUSED_TEXT[rule]);
    view.unmount();
  }
});

it("draws no paused line for a browser tab", () => {
  const view = render(<BackgroundPauseStatus state={state(pause({ paused: true, rule: "screen_locked" }), false)} />);
  expect(view.container).toBeEmptyDOMElement();
});

it("in a browser tab shows Needs the desktop app, with no rows, controls or paused line", () => {
  const browser = state(pause({ paused: true, rule: "on_battery", profile: "saver" }), false);
  const view = render(<><BackgroundPauseStatus state={browser} /><BackgroundPauseBlock state={browser} macos /></>);
  expect(screen.getByText("Needs the desktop app")).toBeVisible();
  expect(screen.getByText(RULES)).toBeVisible();
  for (const title of Object.values(ROW_TITLES)) expect(screen.queryByText(title)).toBeNull();
  expect(screen.queryByText("Paused now")).toBeNull();
  expect(screen.queryByRole("status")).toBeNull();
  expect(screen.queryByRole("switch")).toBeNull();
  expect(screen.queryByRole("button")).toBeNull();
  expect(view.container.querySelectorAll(".setting-line")).toHaveLength(0);
});

it("says macOS only on the two Saver-only rows off macOS", () => {
  const saver = render(<BackgroundPauseBlock state={state(pause({ profile: "saver" }))} macos={false} />);
  expect(screen.getAllByText("macOS only")).toHaveLength(2);
  saver.unmount();
  render(<BackgroundPauseBlock state={state(pause({ profile: "balanced" }))} macos={false} />);
  expect(screen.queryByText("macOS only")).toBeNull();
});

function PollingHarness() {
  const background = useBackgroundPause();
  return <><BackgroundPauseStatus state={background} /><BackgroundPauseBlock state={background} macos /></>;
}

it("reads on mount, on focus, and every 15 seconds, and clears the interval on unmount", async () => {
  vi.useFakeTimers();
  const read = vi.spyOn(api, "shell").mockResolvedValue(shell(pause()));
  const view = render(<PollingHarness />);
  await act(async () => { await Promise.resolve(); });
  expect(read).toHaveBeenCalledTimes(1);
  const signal = read.mock.calls[0]?.[0];
  expect(signal?.aborted).toBe(false);

  act(() => { window.dispatchEvent(new Event("focus")); });
  expect(read).toHaveBeenCalledTimes(2);

  await act(async () => { await vi.advanceTimersByTimeAsync(15_000); });
  expect(read).toHaveBeenCalledTimes(3);

  view.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => { await vi.advanceTimersByTimeAsync(60_000); });
  expect(read).toHaveBeenCalledTimes(3);
});
