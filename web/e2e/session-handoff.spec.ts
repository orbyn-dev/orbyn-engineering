import { expect, test } from "@playwright/test";

test("Session keeps an unconfirmed Crew handoff through reload and detachment", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto("/__mock/scenario/crew?to=/%23/threads/t-done");
  const starts: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname === "/api/crew/tasks") {
      starts.push(request.postData() ?? "");
    }
  });

  const draft = "Leave this question unsent while I check the CSV.";
  const message = page.getByRole("textbox", { name: /^Message/ });
  await message.fill(draft);
  const open = page.getByRole("button", { name: "Session", exact: true });
  const session = page.getByRole("dialog", { name: "Session plan", exact: true });
  await open.click();
  await session.getByRole("button", { name: "Attach plan" }).click();
  const editor = page.getByRole("dialog", { name: "Attach plan", exact: true });
  await editor.getByLabel("Title", { exact: true }).fill("Review invoice exports");
  await editor.getByLabel("Markdown", { exact: true }).fill("Keep this planning note in Solo.");
  await editor.getByLabel("Constraints", { exact: true }).fill("Stay read only.");
  await editor.getByRole("button", { name: "Add step" }).click();
  await editor.getByRole("textbox", { name: "Step 1" }).fill("Check the CSV header");
  await editor.getByRole("button", { name: "Use as session plan" }).click();
  await session.getByRole("button", { name: "Hand off to Crew" }).click();

  const preview = page.getByRole("dialog", { name: "Start a crew" });
  await expect(preview).toContainText("Check the CSV header");
  await expect(preview).toContainText("Stay read only.");
  await expect(preview).not.toContainText("Keep this planning note in Solo.");
  await preview.getByLabel("Brief", { exact: true }).fill("Report any missing columns.");
  expect(starts).toHaveLength(0);
  await preview.getByRole("button", { name: "Start crew", exact: true }).click();
  await expect(preview).toBeHidden();
  const board = "#/crew/activity?task=task-mock-1&project=p-app";
  await expect(session.getByRole("link", { name: "Open on the board" })).toHaveAttribute("href", board);
  expect(starts).toHaveLength(1);
  expect(starts[0]).not.toContain(draft);
  await page.keyboard.press("Escape");
  await expect(session).toBeHidden();
  await expect(message).toHaveValue(draft);

  // Reload the current URL, without resetting the server's scenario or relying on an in-memory receipt.
  await page.reload();
  await expect(message).toHaveValue(draft);
  await open.click();
  const handoffs = session.getByRole("region", { name: "Crew handoffs" });
  await expect(handoffs).toContainText("No dispatch claim reported");
  await expect(handoffs).toContainText("doesn’t confirm worker acceptance");
  await expect(handoffs.getByRole("link", { name: "View Crew task task-mock-1" })).toHaveAttribute("href", board);
  await expect(session).toContainText("0 of 1 complete");
  await expect(session.getByRole("button", { name: "Hand off to Crew" })).toHaveCount(0);
  await session.getByRole("button", { name: "Detach plan" }).click();
  const detach = page.getByRole("dialog", { name: "Detach plan?", exact: true });
  await expect(detach.getByRole("alert")).toContainText("1 active Crew task is linked to this plan");
  await detach.getByRole("button", { name: "Detach plan" }).click();
  await expect(session).toContainText("No plan attached");
  await expect(handoffs).toContainText("Earlier handoff · Revision 1");
  await expect(handoffs).toContainText("New dispatch is blocked");
  await session.getByRole("button", { name: "Compare revisions" }).click();
  const history = page.getByRole("dialog", { name: "Compare revisions" });
  await expect(history.getByLabel("From revision")).toHaveValue("1");
  await expect(history).toContainText("Check the CSV header · Open");
  await expect(history).toContainText("No plan attached");
  await history.getByRole("button", { name: "Back to plan" }).click();
  await expect(handoffs.getByRole("link", { name: "View Crew task task-mock-1" })).toHaveAttribute("href", board);
  await page.keyboard.press("Escape");
  await expect(message).toHaveValue(draft);
  expect(starts).toHaveLength(1);
});
