import { expect, test } from "@playwright/test";
import { send, settled, startProject, threadIdOf, type Service } from "./service";

/** What a sent message carried stays readable and reachable after the turn. */

let service: Service;
let projectId = "";

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ scenes: true, forge: true }));
});
test.afterAll(() => service.stop());

test("sent files and typed paths stay as chips that still open", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  // The shell mounts its own hidden transcript-import picker before the composer does, so the first
  // file input on the page is not the composer's Attach files control. Attach through the draft
  // composer's own input, by its label, so the spec follows the path a person's paperclip uses.
  await page
    .getByRole("region", { name: "New chat" })
    .locator('input[type="file"][aria-label="Attach files"]')
    .setInputFiles({
      name: "notes.txt",
      mimeType: "text/plain",
      buffer: Buffer.from("sent context\n"),
    });
  await expect(page.getByRole("list", { name: "Attachments" })).toContainText("notes.txt");

  await send(page, "read @README.md with the notes");
  await expect(page).toHaveURL(/#\/threads\//);
  const id = threadIdOf(page);
  await settled(service, id);

  const chips = page.getByRole("list", { name: "Sent with this message" });
  await expect(chips.getByRole("button", { name: "Open notes.txt" })).toBeVisible();
  await expect(chips.getByRole("button", { name: "Show README.md" })).toBeVisible();

  await chips.getByRole("button", { name: "Open notes.txt" }).click();
  const preview = page.getByRole("tabpanel", { name: "notes.txt" });
  const reader = preview.getByRole("region", { name: "Read notes.txt", exact: true });
  await expect(reader).toBeVisible();
  // Exclude the gutter and preserve the trailing newline in the rendered text.
  await expect.poll(async () => (await reader.locator(".fv-txt").allTextContents()).join("")).toBe("sent context\n");
  await page.getByRole("button", { name: "Close notes.txt" }).click();
  await expect(preview).toBeHidden();

  await chips.getByRole("button", { name: "Show README.md" }).click();
  const code = page.getByRole("region", { name: "Code workspace" });
  await expect(code.getByRole("tab", { name: "README.md" })).toHaveAttribute("aria-selected", "true");
  await expect(code.getByRole("textbox", { name: "README.md" })).toContainText("# Repo");
});
