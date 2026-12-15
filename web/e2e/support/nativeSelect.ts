import type { Page } from "@playwright/test";

/** Pick a visible option from the named NativeSelect, including its portalled listbox. */
export async function selectNative(page: Page, label: string, option: string) {
  await page.getByRole("button", { name: label, exact: true }).click();
  await page.getByRole("listbox", { name: label, exact: true })
    .getByRole("option", { name: option, exact: true }).click();
}
