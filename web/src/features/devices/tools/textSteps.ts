/** The one 12-step text-size scale both platforms share (docs/devices.md, H26). Default is step 3. */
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

/** The service's fixed name for a step, or `null` outside 1 to 12. */
export function textStepName(step: number | null | undefined): string | null {
  if (typeof step !== "number" || !Number.isInteger(step) || step < 1 || step > TEXT_STEP_COUNT) return null;
  return TEXT_STEP_NAMES[step - 1] ?? null;
}

/** The row's muted value: `<name> · step N of 12`, or Unknown when the service did not send a usable step. */
export function textStepLabel(step: number | null | undefined): string {
  const name = textStepName(step);
  return name === null ? "Unknown" : `${name} · step ${step} of ${TEXT_STEP_COUNT}`;
}
