/**
 * The one 12-step text-size scale both platforms share (docs/devices.md, H26). Android's default is step 3. iOS ships at
 * step 4 (`large`), so on iOS step 3 reads "Medium" and step 4 "Large (Default)".
 */
export const TEXT_STEP_NAMES = [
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
] as const;

export const TEXT_STEP_COUNT = TEXT_STEP_NAMES.length;
export const TEXT_STEP_DEFAULT = 3;

type Platform = "android" | "ios" | null | undefined;

/** The step a platform ships at: iOS's `large` is step 4, Android's `font_scale` 1.0 is step 3. */
export function textStepDefault(platform: Platform): number {
  return platform === "ios" ? 4 : TEXT_STEP_DEFAULT;
}

/** The service's fixed name for a step, or `null` outside 1 to 12. */
export function textStepName(step: number | null | undefined, platform?: Platform): string | null {
  if (typeof step !== "number" || !Number.isInteger(step) || step < 1 || step > TEXT_STEP_COUNT) return null;
  if (platform === "ios" && step === 3) return "Medium";
  if (platform === "ios" && step === 4) return "Large (Default)";
  return TEXT_STEP_NAMES[step - 1] ?? null;
}

/** The row's muted value: `<name> · step N of 12`, or Unknown when the service did not send a usable step. */
export function textStepLabel(step: number | null | undefined, platform?: Platform): string {
  const name = textStepName(step, platform);
  return name === null ? "Unknown" : `${name} · step ${step} of ${TEXT_STEP_COUNT}`;
}
