import { expect, test, type Page } from "@playwright/test";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import type { Thread } from "../../src/api/types";
import type { SessionPlanContinuation } from "../../src/generated/SessionPlanContinuation";
import type { SessionPlanState } from "../../src/generated/SessionPlanState";
import { desktopPerson } from "./desktop-person";
import { openPanelTab, send, startService, type Service } from "./service";

function startFakeService(log: string) {
  mkdirSync(dirname(log), { recursive: true });
  writeFileSync(log, "");
  // startProject uses bearer-only setup and trust calls. Keep enforcement on throughout this fixture.
  return startService({ fakeEngines: true, parentStdin: true, enforcePersonKey: true, crewPreview: false, engineLaunchLog: log });
}

async function trustedSolo(page: Page, service: Service) {
  const person = await desktopPerson(page, service.personKey ?? "");
  const token = new URL(service.page).searchParams.get("token");
  const setup = async (path: string, body?: unknown) => {
    const response = await fetch(service.url + path, {
      method: "POST",
      headers: { Authorization: `Bearer ${token}`, ...person("POST", path), "Content-Type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(10_000),
    });
    if (!response.ok) throw new Error(`Fixture setup failed for ${path} (${response.status})`);
  };
  const workspace = await service.api<{ library?: { snapshot?: boolean } }>("GET", "/api/workspace");
  if (workspace.library?.snapshot) await setup("/api/workspace/setup", {});
  const project = await service.api<{ id: string }>("POST", "/api/projects/add", { path: service.repo });
  await setup(`/api/projects/${project.id}/trust`);
  const source = await service.api<Thread>("POST", "/api/threads", {
    project_id: project.id, title: "Review invoice dates", engine: "codex", model: null, worktree: null, skill_profile: null,
  });
  return { source, project, setup };
}

test("a person continues a saved checklist in an empty Solo session and can return to the original draft", async ({ page }, info) => {
  test.setTimeout(90_000);
  const log = info.outputPath("continuation-launches.ndjson");
  const service = await startFakeService(log);
  try {
    const { project, source } = await trustedSolo(page, service);
    const plan = (id: string) => service.api<SessionPlanState>("GET", `/api/threads/${id}/session-plan`);
    const links = (id: string) => service.api<SessionPlanContinuation[]>("GET", `/api/threads/${id}/session-plan/continuations`);
    const dispatches: string[] = [];
    page.on("request", (request) => {
      const path = new URL(request.url()).pathname;
      if (request.method() === "POST" && /\/(?:runs|queue|steer|continue|crew\/tasks|channel\/post)$/.test(path)) dispatches.push(path);
    });
    await page.setViewportSize({ width: 1280, height: 860 });
    await page.goto(`${service.page}#/threads/${source.id}`);
    const draft = "Keep this question in the original draft.";
    const composer = (title: string) => page.getByRole("textbox", { name: `Message ${title}`, exact: true });
    await composer(source.title).fill(draft);
    const open = page.getByRole("button", { name: "Thread menu", exact: true });
    const session = page.getByRole("dialog", { name: /.+/ }).filter({ has: page.getByLabel("Session metadata") });
    await open.click();
    await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
    await session.getByRole("button", { name: "Attach plan" }).click();
    const editor = page.getByRole("dialog", { name: "Attach plan", exact: true });
    await editor.getByLabel("Title", { exact: true }).fill("Invoice export");
    await editor.getByLabel("Markdown", { exact: true }).fill("Check the exported CSV.");
    await editor.getByLabel("Constraints", { exact: true }).fill("Read only.");
    for (const [index, title] of ["Check columns", "Verify dates"].entries()) {
      await editor.getByRole("button", { name: "Add step" }).click();
      await editor.getByRole("textbox", { name: `Step ${index + 1}`, exact: true }).fill(title);
    }
    await editor.getByRole("checkbox", { name: "Complete step 1" }).check();
    await editor.getByRole("button", { name: "Use as session plan" }).click();
    await expect(session).toContainText("1 of 2 complete");
    const original = await plan(source.id);
    expect(original).toMatchObject({ revision: 1, plan: { title: "Invoice export", markdown: "Check the exported CSV.", constraints: "Read only.",
      steps: [{ title: "Check columns", completed: true }, { title: "Verify dates", completed: false }] } });
    await session.getByRole("button", { name: "Continue in new session…" }).click();
    const preview = page.getByRole("dialog", { name: "Continue in new session", exact: true });
    await expect(preview).toContainText("1 of 2 steps marked complete");
    await expect(preview).not.toContainText(draft);
    expect(await links(source.id)).toEqual([]);
    expect(dispatches).toEqual([]);
    await preview.getByRole("button", { name: "Create linked session" }).click();
    await expect(preview).toContainText("Linked session created. No work started.");
    const savedLinks = await links(source.id);
    expect(savedLinks).toHaveLength(1);
    const link = savedLinks[0]!;
    expect(link).toMatchObject({ source_thread_id: source.id, source_plan_id: original.plan!.id, source_revision: 1 });
    expect(link.target_plan_id).not.toBe(original.plan!.id);
    const target = await service.api<Thread>("GET", `/api/threads/${link.target_thread_id}`);
    expect(target.id).not.toBe(source.id);
    expect(target).toMatchObject({ project_id: project.id, engine: "codex", title: "Plan continuation", cwd: source.cwd, worktree: null,
      lifecycle: { permission_mode: "supervised" }, active_run: null, last_run_state: null });
    expect(await plan(target.id)).toEqual({ revision: 1, plan: { ...original.plan, id: link.target_plan_id } });
    expect(await links(target.id)).toEqual(savedLinks);
    await preview.getByRole("button", { name: "Open linked session" }).click();
    await expect(composer(target.title)).toHaveValue("");
    await page.reload();
    await expect(composer(target.title)).toHaveValue("");
    await open.click();
    await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
    await expect(session).toContainText("1 of 2 complete");
    await expect(session).toContainText("Continued from");
    await session.getByRole("button", { name: source.title, exact: true }).click();
    await expect(composer(source.title)).toHaveValue(draft);
    await page.reload();
    await expect(composer(source.title)).toHaveValue(draft);
    await open.click();
    await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
    await expect(session).toContainText("Continued in");
    await expect(session.getByRole("button", { name: "Continue in new session…" })).toHaveCount(0);
    await session.getByRole("button", { name: target.title, exact: true }).click();
    await expect(composer(target.title)).toHaveValue("");
    // Both copies match. Select the original explicitly and verify the server rechecks its identity.
    const searches: unknown[] = [];
    const urls: string[] = [];
    page.on("request", (request) => {
      const url = new URL(request.url());
      urls.push(url.pathname + url.search);
      if (request.method() === "POST" && url.pathname === `/api/projects/${project.id}/session-plans/search`) {
        searches.push(request.postDataJSON());
      }
    });
    await page.keyboard.press("ControlOrMeta+k");
    const palette = page.getByRole("dialog", { name: "Search chats" });
    await palette.getByRole("button", { name: "Search plan steps" }).click();
    const query = "verify dates";
    await palette.getByRole("combobox", { name: "Search plan steps" }).fill(query);
    await expect(palette.getByRole("button", { name: /^Verify dates · Open · Open session · / })).toHaveCount(2);
    await palette.getByRole("button", { name: /^Verify dates · Open · Open session · .* · Review invoice dates · 1\/2$/ }).click();
    await expect(page).toHaveURL((url) => url.hash === `#/threads/${source.id}`);
    const step = session.locator(".sp-step").filter({ hasText: "Verify dates" });
    await expect(step).toBeFocused();
    await expect(step).toBeInViewport();
    expect(searches).toMatchObject([{ query }, { query, selection: {
      thread_id: source.id, plan_id: original.plan!.id, revision: original.revision, step_id: original.plan!.steps[1]!.id,
    } }]);
    expect(urls.filter((url) => /verify|search\/messages/i.test(url))).toEqual([]);
    await page.keyboard.press("Escape");
    await expect(session).toBeHidden();
    await expect(composer(source.title)).toHaveValue(draft);
    expect(await plan(source.id)).toEqual(original);
    expect(dispatches).toEqual([`/api/threads/${source.id}/session-plan/continue`]);
    const launches = readFileSync(log, "utf8").trim().split("\n").filter(Boolean).map((line) => JSON.parse(line) as { mode: string });
    expect(launches.filter((entry) => entry.mode === "codex-turn")).toHaveLength(0);
  } finally {
    await service.stop();
  }
});

test("Activity matches a Solo plan receipt to the revision included at fake adapter start", async ({ page }, info) => {
  test.setTimeout(90_000);
  const log = info.outputPath("receipt-launches.ndjson");
  const service = await startFakeService(log);
  try {
    const { source, setup } = await trustedSolo(page, service);
    const path = `/api/threads/${source.id}/session-plan`;
    const plan = { id: "", title: "Private objective", markdown: "Private document", constraints: "Only sample data", steps: [] };
    await setup(path, { expected_revision: 0, plan });
    const saved = await service.api<SessionPlanState>("GET", path);
    expect(saved.revision).toBe(1);
    expect(saved.plan?.id).toBeTruthy();
    await page.setViewportSize({ width: 1500, height: 900 });
    await page.goto(`${service.page}#/threads/${source.id}`);
    await send(page, "Reply with a brief greeting.", source);
    const frames = await service.events(source.id, ({ event }) => ["RUN_FINISHED", "RUN_ERROR"].includes(event.type));
    const receipts = frames.filter(({ event }) => event.type === "CUSTOM" &&
      (event.name === "session_plan.prepared" || event.name === "session_plan.included"));
    const stamp = { plan_id: saved.plan!.id, revision: saved.revision, attempt: 1, constraints_masked: false };
    expect(receipts.map(({ event }) => event)).toEqual([
      { type: "CUSTOM", name: "session_plan.prepared", value: stamp },
      { type: "CUSTOM", name: "session_plan.included", value: stamp },
    ]);
    expect(receipts[0]!.run_id).toBeTruthy();
    expect(receipts[1]!.run_id).toBe(receipts[0]!.run_id);
    expect(receipts[0]!.seq).toBeLessThan(receipts[1]!.seq);
    const panel = await openPanelTab(page, "Activity");
    await panel.getByLabel("Search activity").fill("Plan revision");
    await expect(panel.getByText("Plan revision 1 · Included", { exact: true })).toBeVisible();
    await expect(panel.getByText("Attempt 1 · No constraints masked")).toBeVisible();
    await expect(panel.getByText("Plan revision 1 · Prepared")).toHaveCount(0);
    await panel.getByText("Plan receipt", { exact: true }).click();
    await expect(panel.getByText(/The adapter started with this plan revision/)).toContainText("does not confirm model understanding or verification");
    for (const privateText of [saved.plan!.id, plan.title, plan.markdown, plan.constraints]) {
      await expect(panel).not.toContainText(privateText);
    }
    const launches = readFileSync(log, "utf8").trim().split("\n").filter(Boolean).map((line) => JSON.parse(line) as { mode: string });
    expect(launches.filter((entry) => entry.mode === "codex-turn")).toHaveLength(1);
  } finally {
    await service.stop();
  }
});

test("a saved prerequisite blocks stale completion and unlocks only after the required step is done", async ({ page }, info) => {
  test.setTimeout(90_000);
  const service = await startFakeService(info.outputPath("prerequisite-launches.ndjson"));
  try {
    const { source, setup } = await trustedSolo(page, service);
    const path = `/api/threads/${source.id}/session-plan`;
    const read = () => service.api<SessionPlanState>("GET", path);
    await setup(path, { expected_revision: 0, plan: {
      id: "", title: "Improve invoice exports", markdown: "Check invoice dates and verify the exported CSV.",
      constraints: "Keep the current CSV column order.", steps: [
        { id: "dates", title: "Resolve two failed date edits", completed: false },
        { id: "verify", title: "Verify the download", completed: false },
      ],
    } });
    const openSession = async (tab: Page) => {
      await tab.getByRole("button", { name: "Thread menu", exact: true }).click();
      await tab.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
      return tab.getByRole("dialog", { name: /.+/ }).filter({ has: tab.getByLabel("Session metadata") });
    };
    const revise = async (tab: Page) => {
      await tab.getByRole("button", { name: "Revise plan", exact: true }).click();
      return tab.getByRole("dialog", { name: "Revise plan", exact: true });
    };
    const location = `${service.page}#/threads/${source.id}`;
    // Keep a real unsaved completion from before the dependency was added.
    const stale = await page.context().newPage();
    await desktopPerson(stale, service.personKey ?? "");
    await stale.setViewportSize({ width: 1280, height: 860 });
    await stale.goto(location);
    await openSession(stale);
    const oldEditor = await revise(stale);
    await oldEditor.getByRole("checkbox", { name: "Complete step 2", exact: true }).check();

    await page.setViewportSize({ width: 1280, height: 860 });
    await page.goto(location);
    const summary = await openSession(page);
    const editor = await revise(page);
    await editor.getByRole("button", { name: "Prerequisites for step 2", exact: true }).click();
    await editor.getByRole("checkbox", { name: "Resolve two failed date edits", exact: true }).check();
    await expect(editor.getByRole("button", { name: "Remove step 1", exact: true })).toBeDisabled();
    const verify = editor.getByRole("checkbox", { name: "Complete step 2", exact: true });
    await expect(verify).toBeDisabled();
    const save = editor.getByRole("button", { name: "Save revision" });
    await save.click();
    await expect(summary).toContainText("Revision 2 saved");
    const locked = await read();
    expect(locked).toMatchObject({ revision: 2, plan: { steps: [
      { id: "dates", completed: false }, { id: "verify", completed: false, depends_on: ["dates"] },
    ] } });

    const rejected = stale.waitForResponse((response) =>
      response.request().method() === "POST" && new URL(response.url()).pathname === path);
    await oldEditor.getByRole("button", { name: "Save revision" }).click();
    expect((await rejected).status()).toBe(409);
    await expect(stale.getByRole("dialog", { name: "Plan changed" })).toContainText("Nothing was saved");
    expect(await read()).toEqual(locked);
    await stale.close();

    // The service must also reject a client that ignores the disabled control.
    const invalid = locked.plan!.steps.map((step) => step.id === "verify" ? { ...step, completed: true } : step);
    await expect(setup(path, {
      expected_revision: locked.revision, plan: { ...locked.plan, steps: invalid },
    })).rejects.toThrow("(400)");
    expect(await read()).toEqual(locked);
    await page.reload();
    await openSession(page);
    await expect(summary).toContainText("Waiting for Resolve two failed date edits");
    await revise(page);
    await expect(verify).toBeDisabled();
    await expect(verify).not.toBeChecked();
    await editor.getByRole("checkbox", { name: "Complete step 1", exact: true }).check();
    await expect(verify).toBeEnabled();
    await save.click();
    await expect(summary).toContainText("Revision 3 saved");
    await expect(summary).not.toContainText("Waiting for Resolve two failed date edits");
    await expect(summary).toContainText("First open step · Verify the download");
    await revise(page);
    await verify.check();
    await save.click();
    await expect(summary).toContainText("2 of 2 complete");
    expect(await read()).toMatchObject({ revision: 4, plan: { steps: [
      { id: "dates", completed: true }, { id: "verify", completed: true, depends_on: ["dates"] },
    ] } });
  } finally {
    await service.stop();
  }
});

test("two desktop windows review a combined plan without saving until the latest revision is confirmed", async ({ page }, info) => {
  test.setTimeout(90_000);
  const service = await startFakeService(info.outputPath("combined-draft-launches.ndjson"));
  try {
    const { source, setup } = await trustedSolo(page, service);
    const path = `/api/threads/${source.id}/session-plan`;
    const read = () => service.api<SessionPlanState>("GET", path);
    await setup(path, { expected_revision: 0, plan: {
      id: "", title: "Invoice export", markdown: "Review the CSV.", constraints: "Sample data only.",
      steps: [{ id: "check", title: "Check column order", completed: true }],
    } });
    const initial = await read();
    const other = await page.context().newPage();
    await desktopPerson(other, service.personKey ?? "");
    const session = (tab: Page) => tab.getByRole("dialog", { name: /.+/ }).filter({ has: tab.getByLabel("Session metadata") });
    const editor = (tab: Page) => tab.getByRole("dialog", { name: "Revise plan", exact: true });
    const open = async (tab: Page) => {
      await tab.getByRole("button", { name: "Thread menu", exact: true }).click();
      return tab.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
    };
    const revise = (tab: Page) => session(tab).getByRole("button", { name: "Revise plan", exact: true }).click();
    const save = (tab: Page) => editor(tab).getByRole("button", { name: "Save revision", exact: true }).click();
    for (const tab of [page, other]) {
      await tab.setViewportSize({ width: 1280, height: 860 });
      await tab.goto(`${service.page}#/threads/${source.id}`);
      await open(tab);
      await revise(tab);
      await expect(editor(tab)).toContainText("Current revision 1");
    }

    const writes: number[] = [];
    page.on("request", (request) => {
      if (request.method() === "POST" && new URL(request.url()).pathname === path) {
        writes.push(request.postDataJSON().expected_revision);
      }
    });
    const localTitle = "Check invoice date ranges";
    const localMarkdown = "Verify both date boundaries in the exported CSV.";
    await editor(page).getByLabel("Title", { exact: true }).fill(localTitle);
    await editor(page).getByLabel("Markdown", { exact: true }).fill(localMarkdown);
    const remoteSave = async (revision: number, title: string, constraints: string) => {
      await editor(other).getByLabel("Title", { exact: true }).fill(title);
      await editor(other).getByLabel("Constraints", { exact: true }).fill(constraints);
      await save(other);
      await expect(session(other)).toContainText(`Revision ${revision} saved`);
      return read();
    };
    const conflict = page.getByRole("dialog", { name: "Plan changed", exact: true });
    const review = page.getByRole("dialog", { name: "Review combined draft", exact: true });
    const combine = review.getByRole("button", { name: "Use combined draft", exact: true });
    const reviewConflict = async (latest: SessionPlanState) => {
      const response = page.waitForResponse((res) =>
        res.request().method() === "POST" && new URL(res.url()).pathname === path);
      await save(page);
      expect((await response).status()).toBe(409);
      await expect(conflict).toContainText("Nothing was saved");
      await conflict.getByRole("button", { name: "Review combined draft", exact: true }).click();
      await expect(review).toContainText(localTitle);
      await expect(review).toContainText(latest.plan!.title);
      await expect(combine).toBeDisabled();
    };
    const checkDraft = async (latest: SessionPlanState, title: string) => {
      await combine.click();
      await expect(editor(page)).toContainText(`Current revision ${latest.revision}`);
      await expect(editor(page).getByLabel("Title", { exact: true })).toHaveValue(title);
      await expect(editor(page).getByLabel("Markdown", { exact: true })).toHaveValue(localMarkdown);
      await expect(editor(page).getByLabel("Constraints", { exact: true })).toHaveValue(latest.plan!.constraints);
      expect(await read()).toEqual(latest);
    };

    const second = await remoteSave(2, "Review invoice downloads", "Keep column order.");
    await reviewConflict(second);
    await review.getByRole("button", { name: "Back", exact: true }).click();
    const reopen = conflict.getByRole("button", { name: "Review combined draft", exact: true });
    await expect(reopen).toBeFocused();
    await reopen.click();
    const yourDraft = review.getByRole("radio", { name: "Your draft", exact: true });
    await yourDraft.check();
    for (const width of [375, 1280]) {
      await page.setViewportSize({ width, height: 860 });
      await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
      await expect(review).toBeVisible();
      await expect(yourDraft).toBeChecked();
      await expect.poll(() => review.evaluate((dialog) =>
        dialog.scrollWidth <= dialog.clientWidth + 1 && dialog.getBoundingClientRect().left >= -1 &&
        dialog.getBoundingClientRect().right <= window.innerWidth + 1)).toBe(true);
    }
    await checkDraft(second, localTitle);
    expect(writes).toEqual([1]);

    // The other window advances again while the reviewed draft is still unsaved.
    await revise(other);
    const third = await remoteSave(3, "Verify invoice exports", "Keep column order and quoting.");
    await reviewConflict(third);
    await review.getByRole("radio", { name: "Revision 3", exact: true }).check();
    await checkDraft(third, third.plan!.title);
    expect(writes).toEqual([1, 2]);
    await save(page);
    await expect(session(page)).toContainText("Revision 4 saved");
    expect(writes).toEqual([1, 2, 3]);
    expect(await read()).toEqual({ revision: 4, plan: { ...third.plan, markdown: localMarkdown } });
    expect(third.plan!.id).toBe(initial.plan!.id);
    await other.reload();
    await open(other);
    await expect(session(other)).toContainText("Current revision 4");
    await expect(session(other)).toContainText(third.plan!.title);
    await expect(session(other)).toContainText("1 of 1 complete");
    await session(other).getByText("Read plan", { exact: true }).click();
    await expect(session(other)).toContainText(localMarkdown);
    await expect(session(other)).toContainText(third.plan!.constraints);
    await other.close();
  } finally {
    await service.stop();
  }
});

test("acceptance checks carry forward while evidence and dependent completion stay with the source", async ({ page }, info) => {
  test.setTimeout(90_000);
  const service = await startFakeService(info.outputPath("private-evidence-launches.ndjson"));
  try {
    const { source, setup } = await trustedSolo(page, service);
    const path = `/api/threads/${source.id}/session-plan`;
    await setup(path, { expected_revision: 0, plan: {
      id: "", title: "Invoice exports", markdown: "Verify the invoice dates.", constraints: "", steps: [
        { id: "dates", title: "Review dates", completed: false },
        { id: "export", title: "Verify download", completed: false, depends_on: ["dates"] },
      ],
    } });
    await page.setViewportSize({ width: 1280, height: 860 });
    await page.goto(`${service.page}#/threads/${source.id}`);
    const open = page.getByRole("button", { name: "Thread menu", exact: true });
    const session = page.getByRole("dialog", { name: /.+/ }).filter({ has: page.getByLabel("Session metadata") });
    await open.click();
    await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
    await session.getByRole("button", { name: "Revise plan" }).click();
    const editor = page.getByRole("dialog", { name: "Revise plan", exact: true });
    await editor.getByRole("button", { name: "Check and evidence for step 1" }).click();
    const acceptance = "The CSV includes both boundary dates.";
    const evidence = "Private local observation 8312.";
    await editor.getByRole("textbox", { name: "Acceptance check", exact: true }).fill(acceptance);
    const complete = (n: number) => editor.getByRole("checkbox", { name: `Complete step ${n}`, exact: true });
    const note = editor.getByRole("textbox", { name: "Evidence note", exact: true });
    await expect(complete(1)).toBeDisabled();
    await note.fill("   ");
    await expect(complete(1)).toBeDisabled();
    await note.fill(evidence);
    await complete(1).check();
    await complete(2).check();
    await editor.getByRole("button", { name: "Save revision" }).click();
    await expect(session).toContainText("Revision 2 saved");
    const original = await service.api<SessionPlanState>("GET", path);
    expect(original.plan!.steps).toMatchObject([
      { id: "dates", completed: true, acceptance, evidence },
      { id: "export", completed: true, depends_on: ["dates"] },
    ]);

    await page.reload();
    await open.click();
    await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
    await expect(session).toContainText("2 of 2 complete");
    const sourceDetails = session.getByLabel("Step details for Review dates", { exact: true });
    await sourceDetails.focus();
    await expect(sourceDetails).toBeFocused();
    await sourceDetails.press("Enter");
    await expect(session.getByText(acceptance)).toBeVisible();
    await expect(session.getByText(evidence)).toBeVisible();
    await session.getByRole("button", { name: "Continue in new session…" }).click();
    const preview = page.getByRole("dialog", { name: "Continue in new session", exact: true });
    await expect(preview).toContainText(acceptance);
    await expect(preview).not.toContainText(evidence);
    await expect(preview).toContainText("Evidence notes stay in this session");
    await preview.getByRole("button", { name: "Create linked session" }).click();
    await preview.getByRole("button", { name: "Open linked session" }).click();
    await expect(page.getByRole("textbox", { name: "Message Plan continuation", exact: true })).toHaveValue("");
    await open.click();
    await page.getByRole("menuitem", { name: /^Session(?: plan)?$/ }).click();
    await expect(session).toContainText("0 of 2 complete");
    await expect(session).toContainText("Waiting for Review dates");
    await session.getByLabel("Step details for Review dates", { exact: true }).click();
    await expect(session).toContainText(acceptance);
    await expect(session).not.toContainText(evidence);
    const [link] = await service.api<SessionPlanContinuation[]>("GET", path + "/continuations");
    const copy = await service.api<SessionPlanState>("GET", `/api/threads/${link!.target_thread_id}/session-plan`);
    expect(copy.plan!.steps).toMatchObject([
      { id: "dates", completed: false, acceptance },
      { id: "export", completed: false, depends_on: ["dates"] },
    ]);
    expect(copy.plan!.steps[0]).not.toHaveProperty("evidence");
    expect(await service.api<SessionPlanState>("GET", path)).toEqual(original);
  } finally {
    await service.stop();
  }
});

test("a user message revises only the selected saved check without starting another run", async ({ page }, info) => {
  test.setTimeout(90_000);
  const log = info.outputPath("message-correction-launches.ndjson");
  const service = await startFakeService(log);
  try {
    const { source, setup } = await trustedSolo(page, service);
    const path = `/api/threads/${source.id}/session-plan`;
    const read = () => service.api<SessionPlanState>("GET", path);
    await setup(path, { expected_revision: 0, plan: {
      id: "", title: "Invoice export", markdown: "Check the exported CSV.", constraints: "Read only.", steps: [
        { id: "columns", title: "Check columns", completed: true, acceptance: "Keep the original order.", evidence: "Private column review." },
        { id: "dates", title: "Check invoice dates", completed: false, acceptance: "Both dates appear.", depends_on: ["columns"] },
      ],
    } });
    const original = await read();
    expect(original.revision).toBe(1);
    const message = "Both dates should use the invoice time zone. Please confirm.";
    const replacement = "Both dates use the invoice time zone at midnight.";
    await page.setViewportSize({ width: 1280, height: 860 });
    await page.goto(`${service.page}#/threads/${source.id}`);
    await send(page, message, source);
    const events = await service.events(source.id, ({ event }) => ["RUN_FINISHED", "RUN_ERROR"].includes(event.type));
    expect(events.at(-1)?.event.type).toBe("RUN_FINISHED");

    const writes: string[] = [];
    page.on("request", (request) => {
      const url = new URL(request.url()).pathname;
      if (request.method() === "POST" && /\/(?:session-plan|runs|messages|queue|steer|continue|crew\/tasks|channel\/post)$/.test(url)) writes.push(url);
    });
    const action = "Revise plan from message";
    const opener = page.getByRole("button", { name: action, exact: true });
    await expect(opener).toHaveCount(1);
    await opener.press("Enter");
    const correction = page.getByRole("dialog", { name: action, exact: true });
    const choice = correction.getByLabel("Plan step");
    await expect(choice).toHaveText("Choose a step");
    await choice.click();
    await page.getByRole("option", { name: "2. Check invoice dates", exact: true }).click();
    await expect(correction).toContainText("Both dates appear.");
    const check = correction.getByRole("textbox", { name: "Proposed acceptance check" });
    await expect(check).toHaveValue(message);
    await check.fill(replacement);
    await correction.getByRole("button", { name: "Review revision" }).click();
    const editor = page.getByRole("dialog", { name: "Revise plan", exact: true });
    const affected = editor.getByRole("region", { name: "Affected steps" });
    await expect(affected).toContainText("Affected steps · 1");
    await expect(affected).toContainText("Step 2 · Check invoice dates");
    await expect(affected).toContainText(replacement);
    expect(await read()).toEqual(original);
    expect(writes).toEqual([]);

    await editor.getByRole("button", { name: "Save revision" }).click();
    await expect(page.getByText("Revision 2 saved", { exact: true })).toBeVisible();
    await page.reload();
    await opener.press("Enter");
    await choice.click();
    await page.getByRole("option", { name: "2. Check invoice dates", exact: true }).click();
    await expect(correction).toContainText(replacement);
    await expect(check).toHaveValue(message);
    const saved = await read();
    expect(saved.revision).toBe(2);
    expect(saved.plan).toEqual({ ...original.plan, steps: original.plan!.steps.map((step) =>
      step.id === "dates" ? { ...step, acceptance: replacement } : step) });
    expect(writes).toEqual([path]);
    const launches = readFileSync(log, "utf8").trim().split("\n").filter(Boolean).map((line) => JSON.parse(line) as { mode: string });
    expect(launches.filter((entry) => entry.mode === "codex-turn")).toHaveLength(1);
  } finally {
    await service.stop();
  }
});
