import { expect, test } from "@playwright/test";
import { startProject, type Service } from "./service";

/** `orbyn theme set` reaches an open window through the real service without waiting for the window to take focus (O19). */

let service: Service;
let projectId = "";

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({}));
});
test.afterAll(() => service.stop());

/** Sets the published theme the way the CLI does: the preferences route. */
const publish = (theme: string) => service.api("PUT", "/api/preferences", { values: { default_theme: theme } });

test("a theme set from outside flips an open, unfocused window within seconds and again on the next set", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  const root = page.locator("html");
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  await publish("dark");
  await expect(root).toHaveAttribute("data-theme", "dark", { timeout: 5000 });
  // A moment later the next set must still arrive on the same open stream.
  await publish("light");
  await expect(root).toHaveAttribute("data-theme", "light", { timeout: 5000 });
});
