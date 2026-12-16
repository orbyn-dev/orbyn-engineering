import { expect, type Page } from "@playwright/test";

const detail = (page: Page, title: string) => page.getByRole("article", { name: title });

export async function reviewSwitch(page: Page, address: string) {
  await page.goto(address);
  const list = page.getByRole("listbox", { name: "Pull requests" });
  const selected = list.getByRole("option", { selected: true });
  await expect(selected).toHaveCount(1);
  const first = await selected.locator(".pulls-rail-title").innerText();
  await expect(detail(page, first)).toBeVisible();
  const filter = page.getByLabel("Filter pull requests", { exact: true });
  await filter.fill("layer");
  await expect(list.getByRole("option")).toHaveCount(2);
  await list.evaluate((node) => node.setAttribute("data-before", "true"));
  const one = list.getByRole("option", { name: /First layer/ });
  const two = list.getByRole("option", { name: /Second layer/ });
  await one.press("Enter");
  await expect(detail(page, "First layer").getByRole("tab", { name: "Summary" })).toBeVisible();
  let release!: () => void;
  const delayed = new Promise<void>((resolve) => { release = resolve; });
  await page.route((url) => url.pathname.endsWith("/pulls/1"), async (route) => {
    await delayed;
    await route.continue().catch(() => {});
  });
  await two.click();
  await expect(detail(page, "Second layer")).toBeVisible();
  await one.click();
  await expect(detail(page, "First layer").getByText("Checking for updates…")).toBeVisible();
  await expect(page.getByRole("button", { name: "More actions" })).toHaveCount(0);
  await two.click();
  release();
  await expect(detail(page, "Second layer").getByRole("tab", { name: "Summary" })).toBeVisible();
  await expect(detail(page, "First layer")).toHaveCount(0);
  await page.getByRole("button", { name: "Refresh reviews" }).click();
  await expect(list).toHaveAttribute("data-before", "true");
  await expect(filter).toHaveValue("layer");
  await page.goBack();
  await expect(detail(page, "First layer")).toBeVisible();
  await page.goForward();
  await expect(detail(page, "Second layer")).toBeVisible();
}

export async function keepReviewEdit(page: Page, address: string) {
  await page.goto(address);
  const rail = page.getByRole("listbox", { name: "Pull requests" });
  const filter = page.getByLabel("Filter pull requests", { exact: true });
  await filter.fill("layer");
  const selected = rail.getByRole("option", { selected: true });
  const title = await selected.locator(".pulls-rail-title").innerText();
  const other = title === "First layer" ? "Second layer" : "First layer";
  const article = detail(page, title);
  await article.getByRole("button", { name: "Edit description" }).click();
  const draft = article.getByLabel("Description");
  await draft.fill("Unsaved review notes");
  let release!: () => void;
  const delayed = new Promise<void>((resolve) => { release = resolve; });
  await page.route((url) => url.pathname === "/api/pulls" && url.searchParams.has("refresh"), async (route) => {
    const response = await route.fetch();
    const data = await response.json();
    for (const { pull } of data.pulls) pull.updated_at = pull.title === other ? "2099-01-01T00:00:00Z" : "2001-01-01T00:00:00Z";
    await delayed;
    await route.fulfill({ response, json: data });
  });
  const refresh = page.getByRole("button", { name: "Refresh reviews" });
  await refresh.click();
  await expect(refresh).toHaveAttribute("aria-busy", "true");
  await expect(draft).toHaveValue("Unsaved review notes");
  release();
  await expect(rail.getByRole("option").first()).toContainText(other);
  await expect(refresh).toHaveAttribute("aria-busy", "false");
  await expect(selected).toContainText(title);
  await expect(draft).toHaveValue("Unsaved review notes");
  await article.getByRole("button", { name: "Cancel", exact: true }).click();
  await filter.fill(other);
  await expect(selected).toContainText(other);
  await expect(detail(page, other)).toBeVisible();
}
