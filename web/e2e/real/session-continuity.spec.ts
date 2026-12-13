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
    const open = page.getByRole("button", { name: "Session", exact: true });
    const session = page.getByRole("dialog", { name: "Session plan", exact: true });
    await open.click();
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
    await expect(session).toContainText("1 of 2 complete");
    await expect(session).toContainText("Continued from");
    await session.getByRole("button", { name: source.title, exact: true }).click();
    await expect(composer(source.title)).toHaveValue(draft);
    await page.reload();
    await expect(composer(source.title)).toHaveValue(draft);
    await open.click();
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
    const palette = page.getByRole("dialog", { name: "Command palette" });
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
      await tab.getByRole("button", { name: "Session", exact: true }).click();
      return tab.getByRole("dialog", { name: "Session plan", exact: true });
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
    await expect(summary).toContainText("Next step · Verify the download");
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
