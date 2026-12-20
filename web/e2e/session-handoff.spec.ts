import { expect, test } from "@playwright/test";

test("Session keeps an unconfirmed Crew handoff through reload and detachment", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.goto("/__mock/scenario/crew-empty?to=/%23/threads/t-done");
  const starts: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname === "/api/crew/tasks") {
      starts.push(request.postData() ?? "");
    }
  });

  const draft = "Leave this question unsent while I check the CSV.";
  const message = page.getByRole("textbox", { name: /^Message/ });
  await message.fill(draft);
  const open = page.getByRole("button", { name: "Thread menu", exact: true });
  const session = page.getByRole("dialog", { name: "Explain how the event log resumes", exact: true });
  await open.click();
  await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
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
  await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
  const handoffs = session.getByRole("region", { name: "Crew handoffs" });
  await expect(handoffs).toContainText("No dispatch claim reported");
  await expect(handoffs).toContainText("Dispatch and acceptance don’t mark a step verified");
  await expect(handoffs).toContainText("Worker acceptance unconfirmed");
  await expect(handoffs.getByRole("link", { name: "View Crew task task-mock-1" })).toHaveAttribute("href", board);
  await expect(session).toContainText("0 of 1 complete");
  await expect(session.getByRole("button", { name: "Hand off to Crew" })).toHaveCount(0);
  await session.getByRole("button", { name: "Detach plan" }).click();
  const detach = page.getByRole("dialog", { name: "Detach plan?", exact: true });
  await expect(detach.getByRole("alert")).toContainText("1 active Crew task linked; detaching won’t cancel running work");
  await detach.getByRole("button", { name: "Detach plan" }).click();
  await expect(session).toContainText("No plan attached");
  await expect(handoffs).toContainText("Earlier handoff · Revision 1");
  await expect(handoffs).toContainText("Outdated revision; new dispatch is blocked");
  await session.getByRole("button", { name: "Compare revisions" }).click();
  const history = page.getByRole("dialog", { name: "Compare revisions" });
  await expect(history.getByLabel("From revision")).toHaveText("Revision 1");
  await expect(history).toContainText("Check the CSV header · Open");
  await expect(history).toContainText("No plan attached");
  await history.getByRole("button", { name: "Back to plan" }).click();
  await expect(handoffs.getByRole("link", { name: "View Crew task task-mock-1" })).toHaveAttribute("href", board);
  await page.keyboard.press("Escape");
  await expect(message).toHaveValue(draft);
  expect(starts).toHaveLength(1);
});

test("refresh shows a worker’s explicit acceptance without completing or reissuing the step", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 820 });
  await page.goto("/__mock/scenario/crew-empty?to=/%23/threads/t-done");
  const path = "/api/threads/t-done/session-plan";
  const step = { id: "header", title: "Check the CSV header", completed: false };
  const seed = await page.request.post(path, { data: { expected_revision: 0, plan: {
    id: "", title: "Invoice export", markdown: "", constraints: "", steps: [step],
  } } });
  expect(seed.status()).toBe(200);
  const { plan } = await seed.json();
  const writes: string[] = [];
  page.on("request", (request) => {
    const url = new URL(request.url());
    if (request.method() === "POST" && (url.pathname === "/api/crew/tasks" || url.pathname === path)) writes.push(url.pathname);
  });
  let accepted: string | null = null;
  await page.route("**" + path + "/assignments", async (route) => {
    await route.fulfill({ json: [{
      task_id: "task-header", plan_id: plan.id, step_id: step.id, revision: 1, task_state: "running",
      active: true, stale: false, claimed_at: "2026-12-13T03:04:00Z", started_at: "2026-12-13T03:04:02Z", accepted_at: accepted,
    }] });
  });
  await page.getByRole("button", { name: "Thread menu", exact: true }).click();
  await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
  const session = page.getByRole("dialog", { name: "Explain how the event log resumes", exact: true });
  const handoffs = session.getByRole("region", { name: "Crew handoffs" });
  const stepDetails = session.getByLabel("Step details for Check the CSV header", { exact: true });
  await stepDetails.press("Space");
  await expect(handoffs).toContainText("Engine start reported");
  await expect(handoffs).toContainText("Worker acceptance unconfirmed");
  accepted = "2026-12-13T03:04:05Z";
  await handoffs.getByRole("button", { name: "Refresh handoffs" }).click();
  for (const area of [handoffs, stepDetails.locator("..")]) {
    await expect(area.getByText(/Worker accepted revision 1/)).toBeVisible();
    await expect(area.locator("time")).toHaveAttribute("datetime", accepted);
    await expect(area).not.toContainText("Worker acceptance unconfirmed");
  }
  await expect(session).toContainText("0 of 1 complete");
  await expect(session.getByRole("button", { name: "Hand off to Crew" })).toHaveCount(0);
  expect(await session.locator(".dialog-body").evaluate((body) => body.scrollWidth - body.clientWidth)).toBeLessThanOrEqual(1);
  expect(writes).toEqual([]);
});
