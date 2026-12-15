import { expect, test, type Locator } from "@playwright/test";
import type { SessionPlanState } from "../src/generated/SessionPlanState";

const endpoint = "/api/threads/t-done/session-plan";
const tasks = "/api/crew/tasks";
const privateNotes = /PRIVATE-(?:FIRST|LATEST|OTHER)-NOTE/;

async function fits(dialog: Locator) {
  const overflow = await dialog.evaluate((root) => {
    const boxes = [document.documentElement, root, ...root.querySelectorAll(
      ".dialog-body, .dialog-foot, .start-crew-step, .sp-pair, .sp-source, button",
    )];
    return boxes.filter((box) => {
      const rect = box.getBoundingClientRect();
      return rect.left < -1 || rect.right > innerWidth + 1 || box.scrollWidth > box.clientWidth + 1;
    }).map((box) => box.className || box.tagName);
  });
  expect(overflow).toEqual([]);
}

for (const width of [375, 1440]) {
  test(`Crew recovers a stale handoff only after explicit review and resubmission at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 820 });
    await page.goto("/__mock/scenario/crew?to=/%23/threads/t-done");
    const other = { id: "columns", title: "Review column order", completed: false, evidence: "PRIVATE-OTHER-NOTE" };
    const first = { id: "dates", title: "Review invoice dates", completed: false,
      acceptance: "Check the date format.", evidence: "PRIVATE-FIRST-NOTE" };
    const plan = { id: "", title: "Invoice export", markdown: "Source checklist", constraints: "Read only.", steps: [other, first] };
    const seed = await page.request.post(endpoint, { data: { expected_revision: 0, plan } });
    expect(seed.status()).toBe(200);
    const saved: SessionPlanState = await seed.json();
    const planId = saved.plan!.id;
    const goal = "Inspect the dates in the exported CSV";
    const brief = "Compare the header and sample dates.\nReport discrepancies here.";
    const expected = (revision: number) => ({ project: "p-app", goal, brief,
      plan_step: { source_thread_id: "t-done", plan_id: planId, step_id: first.id, revision } });
    const starts: unknown[] = [];
    const writes: string[] = [];
    page.on("request", (request) => {
      if (request.method() !== "POST") return;
      const path = new URL(request.url()).pathname;
      if (path === tasks) starts.push(request.postDataJSON());
      if (/^\/api\/(?:threads(?:$|\/[^/]+\/(?:session-plan|runs|messages)(?:\/|$))|crew\/(?:tasks|threads\/[^/]+\/channel\/post))/.test(path)) {
        writes.push(path);
      }
    });

    if (width === 375) {
      await page.getByRole("button", { name: "Thread menu", exact: true }).click();
      await page.getByRole("menuitem", { name: "Session", exact: true }).click();
    } else await page.getByRole("button", { name: "Session", exact: true }).click();
    const session = page.getByRole("dialog", { name: "Explain how the event log resumes", exact: true });
    await session.getByRole("button", { name: "Open step for Crew" }).click();
    await page.getByRole("option", { name: first.title, exact: true }).click();
    await session.getByRole("button", { name: "Hand off to Crew" }).click();
    const preview = page.getByRole("dialog", { name: "Start a crew" });
    const start = preview.getByRole("button", { name: "Start crew", exact: true });
    const goalField = preview.getByLabel("Goal", { exact: true });
    const briefField = preview.getByLabel("Brief", { exact: true });
    for (const text of ["Revision 1", first.title, first.acceptance, plan.constraints]) await expect(preview).toContainText(text);
    await expect(preview).not.toContainText(privateNotes);
    await goalField.fill(goal);
    await briefField.fill(brief);

    // Another client changes the same stable step. The open dialog still references revision one.
    const latest = { ...first, title: "Review invoice dates in UTC", acceptance: "Check midnight at both UTC boundaries.",
      evidence: "PRIVATE-LATEST-NOTE" };
    const constraints = "Use the sample export only. Do not change production data.";
    const changed = await page.request.post(endpoint, { data: {
      expected_revision: 1, plan: { ...plan, id: planId, constraints, steps: [other, latest] },
    } });
    expect(changed.status()).toBe(200);
    expect(writes).toEqual([]);
    const rejected = page.waitForResponse((r) => new URL(r.url()).pathname === tasks && r.request().method() === "POST");
    await start.click();
    expect((await rejected).status()).toBe(409);
    await expect(start).toBeDisabled();
    await expect(goalField).toHaveValue(goal);
    await expect(briefField).toHaveValue(brief);
    await preview.getByRole("button", { name: "Compare revisions" }).click();
    for (const text of [first.acceptance, latest.title, latest.acceptance, constraints]) await expect(preview).toContainText(text);
    await expect(preview).not.toContainText(privateNotes);
    await fits(preview);
    expect(starts).toEqual([expected(1)]);
    expect(await (await page.request.get(endpoint + "/assignments")).json()).toEqual([]);

    await preview.getByRole("button", { name: "Review with my draft" }).click();
    for (const text of ["Revision 2", latest.title, latest.acceptance, constraints]) await expect(preview).toContainText(text);
    await expect(preview).not.toContainText(first.acceptance);
    await expect(preview).not.toContainText(other.title);
    await expect(preview).not.toContainText(privateNotes);
    await expect(goalField).toHaveValue(goal);
    await expect(briefField).toHaveValue(brief);
    await expect(start).toBeEnabled();
    await fits(preview);
    expect(writes).toEqual([tasks]);
    await start.click();
    await expect(preview).toBeHidden();
    await expect(session.getByRole("link", { name: "Open on the board" })).toBeVisible();
    expect(writes).toEqual([tasks, tasks]);
    expect(starts).toEqual([expected(1), expected(2)]);
    expect(await (await page.request.get(endpoint + "/assignments")).json()).toEqual([
      expect.objectContaining({ plan_id: planId, step_id: first.id, revision: 2, active: true }),
    ]);
  });
}
