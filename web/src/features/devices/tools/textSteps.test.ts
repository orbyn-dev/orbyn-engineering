import { expect, it } from "vitest";
import { textStepLabel, textStepName, TEXT_STEP_NAMES } from "./textSteps";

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

it("reads Unknown outside the 12 steps rather than guessing", () => {
  expect(textStepName(0)).toBeNull();
  expect(textStepName(13)).toBeNull();
  expect(textStepLabel(null)).toBe("Unknown");
});
