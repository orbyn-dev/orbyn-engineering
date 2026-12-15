import { expect, test, type Locator } from "@playwright/test";

const path = "/api/threads/t-done/session-plan";
const secret = "PRIVATE source CSV observation";
const steps = [
  { id: "dates", title: "Review dates", completed: true, acceptance: "Check timezone", evidence: secret },
  { id: "export", title: "Create CSV", completed: true, depends_on: ["dates"] },
  { id: "verify", title: "Verify totals", completed: true, depends_on: ["export"] },
  { id: "docs", title: "Read docs", completed: true },
  { id: "review", title: "Review with Finance", completed: false },
  { id: "share", title: "Share export", completed: false, depends_on: ["review"] },
];

async function fits(dialog: Locator) {
  const clipped = await dialog.evaluate((root) => {
    const boxes = [root, ...root.querySelectorAll(".dialog-body, .dialog-foot, details[open], li, button")];
    return boxes.filter((box) => {
      const rect = box.getBoundingClientRect();
      return rect.left < -1 || rect.right > innerWidth + 1 || box.scrollWidth > box.clientWidth + 1;
    }).map((box) => box.className || box.tagName);
  });
  expect(clipped).toEqual([]);
}

for (const width of [375, 1280]) {
  test(`Plan summary and linked progress preview are keyboard accessible at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 820 });
    await page.goto("/__mock/scenario/crew?to=/%23/threads/t-done");
    const seed = await page.request.post(path, { data: {
      expected_revision: 0, plan: { id: "", title: "Invoice exports", markdown: "Review CSV.", constraints: "", steps },
    } });
    expect(seed.status()).toBe(200);
    const { plan } = await seed.json();
    await page.route("**" + path + "/assignments", (route) => route.fulfill({ json: [{
      task_id: "task-invoice", plan_id: plan.id, revision: 1, step_id: "review", task_state: "running",
      active: true, stale: false, claimed_at: null, started_at: null, accepted_at: null,
    }] }));
    const writes: string[] = [];
    page.on("request", (request) => {
      const url = new URL(request.url()).pathname;
      if (["POST", "PUT", "DELETE", "PATCH"].includes(request.method()) &&
        /^\/api\/(?:threads(?:$|\/[^/]+\/(?:session-plan|runs|messages)(?:\/|$))|crew\/(?:tasks|threads\/[^/]+\/channel\/post))/.test(url)) {
        writes.push(request.method() + " " + url);
      }
    });
    if (width === 375) {
      await page.getByRole("button", { name: "Thread menu", exact: true }).click();
      await page.getByRole("menuitem", { name: "Session", exact: true }).click();
    } else await page.getByRole("button", { name: "Session", exact: true }).click();
    const session = page.getByRole("dialog", { name: "Explain how the event log resumes", exact: true });
    const toggle = session.getByText("Plan summary", { exact: true });
    await toggle.focus();
    await expect(toggle).toBeFocused();
    await page.keyboard.press(width === 375 ? "Space" : "Enter");
    const summary = toggle.locator("..");
    await expect(summary.getByRole("region", { name: "Held by Crew" })).toContainText("Step 5 · Review with Finance · Open");
    for (const label of ["Marked complete · 4", "Blocked by prerequisites · 1", "Ready to start · 0", "Held by Crew · 1"]) {
      await expect(summary.getByText(label, { exact: true })).toBeVisible();
    }
    await expect(summary.getByRole("listitem")).toHaveCount(6);
    await expect(summary).not.toContainText(secret);
    await fits(session);
    const trigger = session.getByRole("button", { name: "Continue in new session…", exact: true });
    await trigger.press("Enter");
    const preview = page.getByRole("dialog", { name: "Continue in new session", exact: true });
    await expect(preview.getByRole("button", { name: "Cancel" })).toBeFocused();
    await expect(preview).toContainText("1 of 6 steps marked complete · 5 remaining · 3 reopen");
    await expect(preview).toContainText("Its private evidence note stays in this session.");
    await expect(preview.getByText("A prerequisite reopens.", { exact: true })).toHaveCount(2);
    await expect(preview).toContainText("Read docs · Complete");
    await expect(preview).toContainText("Review with Finance · Open");
    await expect(preview).not.toContainText(secret);
    await fits(preview);
    await page.keyboard.press("Escape");
    await expect(trigger).toBeFocused();
    await expect(summary).toHaveJSProperty("open", true);
    expect(writes).toEqual([]);
    await trigger.press("Enter");
    await preview.getByRole("button", { name: "Create linked session" }).press("Enter");
    await expect(preview).toContainText("No work started");
    await expect(page).toHaveURL(/#\/threads\/t-done$/);
    expect(writes).toEqual(["POST " + path + "/continue"]);
    const [link] = await (await page.request.get(path + "/continuations")).json();
    const target = await (await page.request.get("/api/threads/" + link.target_thread_id + "/session-plan")).json();
    expect(JSON.stringify(target)).not.toContain(secret);
    expect(target.plan.steps).toMatchObject([false, false, false, true, false, false].map((completed) => ({ completed })));
    expect(await (await page.request.get(path)).json()).toMatchObject({ revision: 1, plan: { steps } });
  });
}
