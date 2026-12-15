import { expect, test, type Locator } from "@playwright/test";

const action = "Save as memory";
const draft = "Unsent question about an invoice";
const title = "Export dates";
const lesson = "Use the local date in the CSV.";
const message = "Check the invoice dates and verify the exported CSV.";
const reply = "Two edits failed. Review the invoice dates before changing the export.";

async function fits(dialog: Locator) {
  const clipped = await dialog.evaluate((root) => {
    const nodes = [root, ...root.querySelectorAll(".dialog-body, .dialog-foot, input, textarea, button, fieldset")];
    return nodes.filter((node) => {
      const rect = node.getBoundingClientRect();
      return rect.left < -1 || rect.right > innerWidth + 1 || node.scrollWidth > node.clientWidth + 1;
    }).map((node) => node.className || node.tagName);
  });
  expect(clipped).toEqual([]);
}

for (const width of [375, 1280]) {
  test(`Review a chat memory with the keyboard and preserve the composer at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 820 });
    const writes: string[] = [];
    const saved: unknown[] = [];
    await page.route("**/api/memory", async (route) => {
      const request = route.request();
      if (request.method() !== "POST") return route.fallback();
      const body = request.postDataJSON();
      saved.push(body);
      await route.fulfill({ status: 201, json: {
        ...body, id: "mock-memory", saved_by: "user", status: "approved", why: body.why ?? "",
        created_at: "2026-07-10T00:00:00Z", updated_at: "2026-07-10T00:00:00Z", checked_at: null,
      } });
    });
    page.on("request", (request) => {
      const path = new URL(request.url()).pathname;
      if (["POST", "PUT", "PATCH", "DELETE"].includes(request.method()) &&
          /^\/api\/(?:memory|attachments|threads(?:$|\/[^/]+\/(?:session-plan|runs|messages|rewind|attachments)(?:\/|$))|crew\/(?:tasks|threads\/[^/]+\/channel\/post))/.test(path)) {
        writes.push(request.method() + " " + path);
      }
    });
    await page.goto("/__mock/scenario/invoice-plan?to=/%23/threads/t-done");
    const composer = page.getByRole("textbox", { name: /^Message/ });
    await composer.fill(draft);
    const opener = (role: string) => page.locator(".msg-" + role).getByRole("button", { name: action, exact: true });
    const dialog = page.getByRole("dialog", { name: action, exact: true });
    const heading = dialog.getByRole("textbox", { name: "Title" });
    const text = dialog.getByRole("textbox", { name: "Lesson" });
    const project = dialog.getByRole("radio", { name: "This project" });
    const personal = dialog.getByRole("radio", { name: "Personal" });
    const save = dialog.getByRole("button", { name: "Save memory" });
    for (const role of ["user", "assistant"]) {
      const trigger = opener(role);
      await expect(trigger).toHaveCount(1);
      await trigger.focus();
      await expect(trigger).toBeFocused();
      await page.keyboard.press("Enter");
      await expect(heading).toBeFocused();
      await expect(heading).toHaveValue("");
      await expect(text).toHaveValue(role === "user" ? message : reply);
      await expect(save).toBeDisabled();
      await expect(project).toBeChecked();
      await expect(dialog).toContainText("Only available in orbyn-engineering-app.");
      await heading.fill(title);
      await heading.press("Enter");
      await expect(dialog).toBeVisible();
      await text.fill(lesson);
      await project.press("ArrowRight");
      await expect(personal).toBeChecked();
      await expect(personal).toBeFocused();
      await expect(dialog).toContainText("Personal memory is available across projects.");
      await fits(dialog);
      expect(writes).toEqual([]);
      if (role === "user") {
        await page.keyboard.press("Escape");
      } else {
        if (width === 1280) {
          await personal.press("ArrowLeft");
          await expect(project).toBeChecked();
          await expect(project).toBeFocused();
        }
        await save.press("Enter");
      }
      await expect(dialog).toBeHidden();
      await expect(trigger).toBeFocused();
      await expect(composer).toHaveValue(draft);
      await expect(page).toHaveURL(/#\/threads\/t-done$/);
    }
    expect(writes).toEqual(["POST /api/memory"]);
    expect(saved).toEqual([{ title, lesson, why: null, scope: width === 375 ? "personal" : "project",
      project_id: width === 375 ? null : "p-app" }]);
  });
}
