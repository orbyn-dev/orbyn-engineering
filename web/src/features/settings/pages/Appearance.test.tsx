import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { MOTION } from "../../../lib/motion";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { AppearanceSection } from "./Appearance";

beforeEach(() => {
  installMockFetch();
  useUi.setState({
    theme: "dark",
    darkPreset: null,
    lightPreset: null,
    contrast: "normal",
    panelAnimationMs: 180,
    multilineRows: false,
    typography: { uiFont: "", uiSize: 16, chatSize: 16, codeFont: "", codeSize: 13, terminalSize: 12 },
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

it("unifies Theme into System, Light, and Dark cards with curated preset chips and no Dim card conflict", async () => {
  const user = userEvent.setup();
  render(<AppearanceSection />);

  const theme = screen.getByRole("radiogroup", { name: "Theme" });
  expect(within(theme).getAllByRole("radio").map((radio) => radio.textContent)).toEqual(["System", "Light", "Dark"]);
  expect(within(theme).getByRole("radio", { name: "Dark" })).toHaveAttribute("aria-checked", "true");
  expect(screen.queryByRole("switch", { name: "Match system appearance" })).toBeNull();

  const darkPresets = screen.getByRole("radiogroup", { name: "Dark theme" });
  expect(within(darkPresets).getAllByRole("radio").map((chip) => chip.textContent)).toEqual([
    "Orbyn Dark",
    "Dim",
    "Dusk",
    "Forest",
    "Ember",
  ]);
  await user.click(within(darkPresets).getByRole("radio", { name: "Dim" }));
  expect(useUi.getState().theme).toBe("dark");
  expect(useUi.getState().darkPreset).toBe("dim");
  expect(screen.queryByRole("radiogroup", { name: "Light theme" })).toBeNull();

  await user.click(within(theme).getByRole("radio", { name: "Light" }));
  expect(useUi.getState().theme).toBe("light");
  const lightPresets = screen.getByRole("radiogroup", { name: "Light theme" });
  expect(within(lightPresets).getAllByRole("radio").map((chip) => chip.textContent)).toEqual([
    "Orbyn Light",
    "Paper",
    "Mist",
  ]);
  await user.click(within(lightPresets).getByRole("radio", { name: "Paper" }));
  expect(useUi.getState().lightPreset).toBe("paper");

  await user.click(within(theme).getByRole("radio", { name: "System" }));
  expect(useUi.getState().theme).toBe("system");
  expect(screen.getByRole("radiogroup", { name: "Light theme" })).toBeVisible();
  expect(screen.getByRole("radiogroup", { name: "Dark theme" })).toBeVisible();
});

it("exposes Interface scale, Contrast, and Reduce motion at top level and removes bloat", async () => {
  const user = userEvent.setup();
  render(<AppearanceSection />);

  const scale = screen.getByRole("radiogroup", { name: "Interface scale" });
  expect(within(scale).getAllByRole("radio").map((radio) => radio.textContent)).toEqual(["90%", "100%", "110%", "125%"]);
  expect(within(scale).getByRole("radio", { name: "100%" })).toHaveAttribute("aria-checked", "true");
  await user.click(within(scale).getByRole("radio", { name: "110%" }));
  expect(useUi.getState().typography.uiSize).toBe(18);
  await user.click(within(scale).getByRole("radio", { name: "90%" }));
  expect(useUi.getState().typography.uiSize).toBe(14);
  await user.click(within(scale).getByRole("radio", { name: "125%" }));
  expect(useUi.getState().typography.uiSize).toBe(20);

  const contrast = screen.getByRole("radiogroup", { name: "Contrast" });
  await user.click(within(contrast).getByRole("radio", { name: "Higher" }));
  expect(useUi.getState().contrast).toBe("more");

  const reduceMotion = screen.getByRole("switch", { name: "Reduce motion" });
  expect(reduceMotion).not.toBeChecked();
  expect(screen.getByText("Turns off panel slide animations.")).toBeVisible();
  await user.click(reduceMotion);
  expect(useUi.getState().panelAnimationMs).toBe(0);
  await user.click(reduceMotion);
  expect(useUi.getState().panelAnimationMs).toBe(180);

  expect(screen.queryByRole("switch", { name: "Show sidebar" })).toBeNull();
  expect(screen.queryByRole("switch", { name: "Font smoothing" })).toBeNull();
  expect(screen.queryByRole("radiogroup", { name: "Effort display" })).toBeNull();
  expect(screen.queryByRole("radiogroup", { name: "Environment identification" })).toBeNull();
  expect(screen.queryByText("Theme editor")).toBeNull();
});

it("honors OS prefers-reduced-motion on the Reduce motion switch", () => {
  const original = window.matchMedia;
  vi.spyOn(window, "matchMedia").mockImplementation((query: string) => ({
    ...original(query),
    matches: query === "(prefers-reduced-motion: reduce)",
    media: query,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }));

  render(<AppearanceSection />);
  const reduceMotion = screen.getByRole("switch", { name: "Reduce motion" });
  expect(reduceMotion).toBeChecked();
  expect(reduceMotion).toBeDisabled();
  expect(screen.getByText("Following your system’s Reduce Motion setting.")).toBeVisible();
});

it("tucks fonts, chat/code/terminal sizes, and environment settings inside Fonts & code size", async () => {
  const user = userEvent.setup();
  render(<AppearanceSection />);

  expect(screen.queryByRole("textbox", { name: "Interface font" })).toBeNull();
  expect(screen.queryByRole("spinbutton", { name: "Code size" })).toBeNull();

  await user.click(screen.getByRole("button", { name: /^Fonts & code size/ }));
  expect(screen.getByRole("textbox", { name: "Interface font" })).toBeVisible();
  expect(screen.getByRole("textbox", { name: "Code font" })).toBeVisible();
  const codeSize = screen.getByRole("spinbutton", { name: "Code size" });
  expect(codeSize).toBeVisible();
  expect(screen.getByRole("spinbutton", { name: "Terminal size" })).toBeVisible();

  fireEvent.change(codeSize, { target: { value: "15" } });
  expect(useUi.getState().typography.codeSize).toBe(15);
  await user.click(screen.getByRole("button", { name: "Reset Code size" }));
  expect(useUi.getState().typography.codeSize).toBe(13);
  expect(codeSize).toHaveFocus();

  const uiFont = screen.getByRole("textbox", { name: "Interface font" });
  await user.type(uiFont, "Inter{Enter}");
  await user.click(screen.getByRole("button", { name: "Reset to default: Interface font" }));
  expect(uiFont).toHaveFocus();

  expect(screen.queryByRole("radiogroup", { name: "Environment identification" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Edit…" })).toBeNull();
});

it("restores MOTION.slow when Reduce motion starts on, and keeps preset chips tab-reachable for unknown presets", async () => {
  const user = userEvent.setup();
  useUi.setState({ panelAnimationMs: 0, theme: "dark", darkPreset: "retired-preset" });
  render(<AppearanceSection />);

  const darkPresets = screen.getByRole("radiogroup", { name: "Dark theme" });
  const radios = within(darkPresets).getAllByRole("radio");
  expect(radios[0]).toHaveAttribute("tabindex", "0");
  expect(radios.slice(1).every((radio) => radio.getAttribute("tabindex") === "-1")).toBe(true);

  const reduceMotion = screen.getByRole("switch", { name: "Reduce motion" });
  expect(reduceMotion).toBeChecked();
  await user.click(reduceMotion);
  expect(useUi.getState().panelAnimationMs).toBe(MOTION.slow);
});
