import { expect, test, type Page } from "@playwright/test";
import { settled, startProject, type Service } from "../service";

const profilePath = (id: string) => `/api/crew/projects/${id}/profile`;
const send = (page: Page) => page.getByRole("button", { name: "Send", exact: true });
const composer = (page: Page) => page.getByRole("textbox", { name: /^Message/ });
const current = { engine: "codex", model: "fake-big", effort: "xhigh" };

async function configure(service: Service, id: string, mode: "team" | "solo") {
  const bot = {
    face_shape: "squircle", face_color: "#4F8EF7", enabled: true, worktree_isolated: false,
    provider: "codex", model: "fake-big", effort: "medium",
  };
  const chief = mode === "team"
    ? { provider: "claude", model: "default", effort: "high" }
    : { provider: "codex", model: current.model, effort: current.effort };
  const saved = await service.api("PUT", profilePath(id), {
    project_id: id, state: "ready", stale_reasons: [], default_thread_mode: mode,
    roster: [
      { ...bot, ...chief, id: "chief", name: "Chief of Staff", role: "architect" },
      { ...bot, id: "builder", name: "Builder", role: "builder" },
    ],
    max_parallel_bots: 4, turn_budget: 20, cleanup_worktrees: true, max_depth: 1,
    checks: [], detected_stack: [],
  });
  expect(saved).toMatchObject({ state: "ready", default_thread_mode: mode, roster: expect.arrayContaining([expect.objectContaining(chief)]) });
}

function observePosts(page: Page) {
  const posts: { path: string; body: unknown }[] = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (request.method() === "POST" && /^\/api\/(?:threads$|threads\/[^/]+\/runs$|crew\/threads\/[^/]+\/channel\/post$)/.test(path)) {
      posts.push({ path, body: request.postDataJSON() });
    }
  });
  return posts;
}

test("an open draft rechecks the saved Chief, even with delegation off, without changing existing sessions", async ({ page }) => {
  const { service, projectId } = await startProject({ fakeEngines: true, crewPreview: true });
  try {
    await service.api("GET", "/api/engines/codex/models");
    await configure(service, projectId, "team");
    const posts = observePosts(page);
    await page.goto(`${service.page}#/new/${projectId}`);
    await expect(page.locator(".composer-chief")).toHaveAttribute("title", "Chief of Staff");
    await expect(page.getByRole("img", { name: "Chief of Staff" })).toBeVisible();
    await expect(page.locator("[data-model-trigger]")).toBeVisible();
    await expect(page.getByRole("tab", { name: "Team" })).toHaveAttribute("aria-selected", "true");
    const text = "@Builder check this once";
    await composer(page).fill(text);
    await configure(service, projectId, "solo");
    await send(page).click();
    await expect(page.getByText(/Chief of Staff settings changed/)).toBeVisible();
    await expect(page.locator("[data-model-trigger]").filter({ hasText: /Fake Big/i })).toBeVisible();
    await expect(page.locator("[data-effort-trigger]")).toHaveAttribute("aria-label", /Effort: (?:Extra high|xhigh)/i);
    await expect(composer(page)).toHaveValue(text);
    expect(posts).toEqual([]);

    const run = page.waitForResponse((response) => response.request().method() === "POST" && /\/threads\/[^/]+\/runs$/.test(response.url()));
    await send(page).click();
    const started = await run;
    expect(started.ok()).toBe(true);
    const id = new URL(started.url()).pathname.split("/")[3]!;
    await settled(service, id);
    expect(posts.map(({ path }) => path)).toEqual(["/api/threads", `/api/crew/threads/${id}/channel/post`, `/api/threads/${id}/runs`]);
    expect(posts[0]!.body).toMatchObject(current);
    expect(posts[1]!.body).toMatchObject({ text, mode: "solo" });
    expect(posts[1]!.body).not.toHaveProperty("target_bot_id");
    expect(posts[1]!.body).not.toHaveProperty("reply_to_task_id");
    expect(posts[2]!.body).toMatchObject({ prompt: text, effort: current.effort });
    await configure(service, projectId, "team");
    await page.reload();
    await page.getByRole("button", { name: "Composer actions", exact: true }).click();
    await expect(page.getByRole("menuitem", { name: /Model.*Fake Big/i })).toBeVisible();
    expect(await service.api("GET", `/api/threads/${id}`)).toMatchObject(current);
    expect(posts).toHaveLength(3);
  } finally { await service.stop(); }
});

test("delayed and unavailable Chief reads block sending and keep the draft through reconnect", async ({ page }) => {
  const { service, projectId } = await startProject({ fakeEngines: true, crewPreview: true });
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  try {
    await service.api("GET", "/api/engines/codex/models");
    await configure(service, projectId, "solo");
    const posts = observePosts(page);
    let offline = true;
    await page.route(`**${profilePath(projectId)}`, async (route) => {
      await gate;
      if (offline) await route.abort("failed");
      else await route.continue();
    });
    await page.goto(`${service.page}#/new/${projectId}`);
    await expect(page.getByText("Checking Chief of Staff…")).toBeVisible();
    const text = "Please retain this draft";
    await composer(page).fill(text);
    await composer(page).press("Enter");
    release();
    await expect(page.getByText(/Chief of Staff is unavailable/).first()).toBeVisible();
    await expect(composer(page)).toHaveValue(text);
    expect(posts).toEqual([]);
    offline = false;
    await page.getByRole("button", { name: "Retry", exact: true }).click();
    await expect(page.locator("[data-model-trigger]").filter({ hasText: /Fake Big/i })).toBeVisible();
    await expect(page.locator("[data-effort-trigger]")).toHaveAttribute("aria-label", /Effort: (?:Extra high|xhigh)/i);
    offline = true;
    await send(page).click();
    await expect(page.getByText(/Chief of Staff is unavailable/).first()).toBeVisible();
    await expect(composer(page)).toHaveValue(text);
    expect(posts).toEqual([]);
  } finally { release(); await service.stop(); }
});
