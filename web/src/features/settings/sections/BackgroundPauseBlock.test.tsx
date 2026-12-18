import { act, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { BackgroundPause } from "../../../generated/BackgroundPause";
import type { BackgroundPauseRule } from "../../../generated/BackgroundPauseRule";
import type { ShellStatus } from "../../../generated/ShellStatus";
import { ACTIVITY_PROFILE_DESCRIPTION, BackgroundPauseStatus, useBackgroundPause } from "./BackgroundPauseBlock";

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

it("summarises the cadence and pause rules in one concise description", () => {
  expect(ACTIVITY_PROFILE_DESCRIPTION).toContain("Saver");
  expect(ACTIVITY_PROFILE_DESCRIPTION).toContain("Performance");
  expect(ACTIVITY_PROFILE_DESCRIPTION).toContain("screen lock");
});

it("says why background work is paused, by rule", () => {
  for (const rule of Object.keys(PAUSED_TEXT) as BackgroundPauseRule[]) {
    const view = render(<BackgroundPauseStatus state={state(pause({ paused: true, rule }))} />);
    const status = screen.getByRole("status");
    expect(status.textContent).toBe(PAUSED_TEXT[rule]);
    view.unmount();
  }
});

it("draws nothing when background work is not paused", () => {
  const view = render(<BackgroundPauseStatus state={state(pause({ paused: false, rule: null }))} />);
  expect(view.container).toBeEmptyDOMElement();
});

it("draws no paused line for a browser tab", () => {
  const view = render(<BackgroundPauseStatus state={state(pause({ paused: true, rule: "screen_locked" }), false)} />);
  expect(view.container).toBeEmptyDOMElement();
});

function PollingHarness() {
  const background = useBackgroundPause();
  return <BackgroundPauseStatus state={background} />;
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
