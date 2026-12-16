// @vitest-environment node
import { expect, it } from "vitest";
import { textStepDefault, textStepLabel, textStepName, TEXT_STEP_NAMES } from "./textSteps";

const NAMES = [
  "Extra small",
  "Small",
  "Default",
  "Large",
  "Larger",
  "Extra large",
  "2X large",
  "Accessibility 1",
  "Accessibility 2",
  "Accessibility 3",
  "Accessibility 4",
  "Accessibility 5",
];

it("names every step 1 to 12 on the one shared scale", () => {
  expect(TEXT_STEP_NAMES).toEqual(NAMES);
  NAMES.forEach((name, index) => {
    const step = index + 1;
    expect(textStepName(step)).toBe(name);
    expect(textStepLabel(step)).toBe(`${name} · step ${step} of 12`);
  });
  expect(textStepLabel(4)).toBe("Large · step 4 of 12");
});

it("names iOS step 3 Medium and its default step 4 Large (Default)", () => {
  expect(textStepDefault("ios")).toBe(4);
  expect(textStepDefault("android")).toBe(3);
  expect(textStepName(3, "ios")).toBe("Medium");
  expect(textStepLabel(4, "ios")).toBe("Large (Default) · step 4 of 12");
  expect(textStepName(3, "android")).toBe("Default");
  expect(textStepName(5, "ios")).toBe("Larger");
});

it("reads Unknown outside the 12 steps rather than guessing", () => {
  expect(textStepName(0)).toBeNull();
  expect(textStepName(13)).toBeNull();
  expect(textStepLabel(null)).toBe("Unknown");
});
