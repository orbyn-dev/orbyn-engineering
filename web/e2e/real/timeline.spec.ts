import { expect, test } from "@playwright/test";
import { send, settled, startProject, threadIdOf, type Service } from "./service";

/** Rich turns the real service parsed from engine notifications. */

let service: Service;
let projectId = "";

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ scenes: true }));
});
test.afterAll(() => service.stop());

test("a finished turn folds, groups its tools and shows command output", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:timeline]");
  await expect(page).toHaveURL(/#\/threads\//);
  await settled(service, threadIdOf(page));

  const fold = page.locator("button.work-summary").filter({ hasText: /^Worked for / });
  await expect(page.getByRole("region", { name: "Plan" })).toContainText("1 of 2 done");
  await expect(fold).toBeVisible();
  await expect(page.locator(".msg-assistant").getByText("done")).toBeVisible();
  await expect(page.getByText("I'll look around first.")).toBeHidden();
  await expect(page.getByText("1 file changed")).toBeVisible();

  await fold.click();
  await expect(page.getByText("I'll look around first.")).toBeVisible();
  // The two commands are one group; collapsed, it counts the failed call apart.
  const group = page.locator(".steps.tc").getByRole("button", { name: /^Ran 2 commands · 1 failed/ });
  await group.click();
  await page.getByRole("button", { name: /^cat missing\.txt/ }).click();
  await expect(page.getByText("cat: missing.txt: No such file")).toBeVisible();
  await expect(page.locator(".cf").getByText("exit 1")).toBeVisible();
  await page.getByRole("button", { name: /^ls -la/ }).click();
  const colored = page.locator(".co span", { hasText: "README.md" });
  await expect(colored).toHaveAttribute("style", /--ansi-green/);

  // An opened fold mounts its rows on first open, so highlighting and heights land after the
  // click: wait until the button has not moved for a few frames.
  const inspect = page.getByRole("button", { name: "Raw result" }).first();
  await inspect.evaluate(
    (button) =>
      new Promise<void>((resolve) => {
        let last = button.getBoundingClientRect().top;
        let still = 0;
        const check = () => {
          const now = button.getBoundingClientRect().top;
          still = now === last ? still + 1 : 0;
          last = now;
          if (still >= 20) resolve();
          else requestAnimationFrame(check);
        };
        requestAnimationFrame(check);
      }),
    undefined,
    { timeout: 10_000 },
  );
  await page.getByRole("button", { name: "Raw result" }).first().click();
  const details = page.getByRole("dialog", { name: "Item details" });
  await expect(details).toContainText("exit");
  await page.keyboard.press("Escape");
});

test("a running turn shows its header and streams output; Stop folds it as stopped", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:live]");
  await expect(page.locator(".live-work").getByRole("status").filter({ hasText: /^Running a command$/ })).toBeVisible({ timeout: 15_000 });
  await page.getByRole("button", { name: /^Ran 1 command/ }).or(page.locator("button.tcr").first()).first().click();
  await page.getByRole("button", { name: /Stop/ }).first().click();
  await expect(page.getByRole("button", { name: /^You stopped after/ })).toBeVisible({ timeout: 15_000 });
});

test("a long live tool trace stays one group and keeps the whole newest group in view", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:trace-batch]");
  await expect(page).toHaveURL(/#\/threads\//);
  await expect(page.getByRole("button", { name: /^Ran 43 commands/ })).toBeVisible();
  await expect(page.getByRole("button", { name: /earlier activities/ })).toHaveCount(0);
  // Only the rows near the view are mounted, so walk the thread top to bottom and collect what each
  // window shows: every tool row under its group, and each group's label.
  const walk = () =>
    page.getByRole("log", { name: "Thread messages" }).evaluate(async (log) => {
      const rows = new Set<string>();
      const labels: string[] = [];
      const seen = new Set<string>();
      const settle = () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      log.scrollTop = 0;
      for (let at = 0; ; at += Math.max(200, log.clientHeight - 200)) {
        log.scrollTop = at;
        await settle();
        for (const section of log.querySelectorAll<HTMLElement>("section.steps.tc")) {
          const row = section.closest<HTMLElement>("[data-entry]");
          const sections = [...(row?.querySelectorAll("section.steps.tc") ?? [])];
          const key = `${row?.dataset.entry ?? ""}/${sections.indexOf(section)}`;
          section.querySelectorAll(".tk > .tcw").forEach((_, index) => rows.add(`${key}#${index}`));
          const label = section.querySelector(".tg .tla")?.textContent ?? "";
          if (!seen.has(key) && /^Ran \d+ commands?$/.test(label)) {
            seen.add(key);
            labels.push(label);
          }
        }
        if (at >= log.scrollHeight - log.clientHeight) break;
      }
      return { rows: rows.size, labels };
    });
  // 43 commands form one group; the whole group stays in view, so nothing waits behind a fold.
  const seen = await walk();
  expect(seen.rows).toBe(43);
  expect(seen.labels).toEqual(["Ran 43 commands"]);
  await page.getByRole("button", { name: "Stop", exact: true }).click();
  await settled(service, threadIdOf(page));
});

test("a failed non-command tool is excluded from completed action counts", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:tool-outcomes]");
  await expect(page).toHaveURL(/#\/threads\//);
  await settled(service, threadIdOf(page));
  const fold = page.getByRole("button", { name: /^Changed 2 files; 1 tool call failed ·/ });
  await expect(fold).toBeVisible();
  await fold.click();
  await expect(page.getByRole("button", { name: /^files.Write/ })).toBeVisible();
});

test("the four outcomes count apart, and each row says its own outcome", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:tool-rows]");
  await expect(page).toHaveURL(/#\/threads\//);
  await settled(service, threadIdOf(page));

  // The turn's own line names the three outcomes its pass count does not vouch for, in that order.
  const fold = page
    .locator("button.work-summary")
    .filter({ hasText: /^Ran 1 command; 1 tool call failed; 1 tool call with no result reported; 1 tool call with outcome unknown · / });
  await expect(fold).toBeVisible();
  await fold.click();

  // The count line under the turn's work: every call, then the outcomes the engine reported for them.
  await expect(page.locator(".tcmini .cnt")).toHaveText("4 tool calls · 1 succeeded · 1 failed · 1 no result reported · 1 outcome unknown");

  // The group keeps its own count and says how many of its calls failed; only that count is danger colour.
  const group = page.locator(".steps.tc").getByRole("button", { name: /^Ran 4 commands · 1 failed/ });
  await expect(group).toBeVisible();
  await expect(group.locator(".tla")).toHaveText("Ran 4 commands · 1 failed");
  await expect(group.locator(".tla-fail")).toHaveText("1 failed");
  await expect(group).not.toHaveClass(/s-fail/);
  await group.click();

  // The failed call's row says Failed with the exit code the engine sent, and keeps its cross.
  const lint = page.getByRole("button", { name: "npm run lint Failed · exit code 1" });
  await expect(lint).toBeVisible();
  await expect(lint).toHaveClass(/s-fail/);
  await expect(lint.locator(".du .fail")).toHaveText("Failed");
  await expect(lint.locator(".du")).toHaveText("Failed · exit code 1");
  await expect(lint.locator("[aria-label='Tool call failed']")).toBeVisible();

  // A call the engine never answered says so on its own row, and one it finished with no outcome reads unknown.
  const fetch = page.getByRole("button", { name: "git fetch origin No result reported · ended without one" });
  await expect(fetch.locator(".du")).toHaveText("No result reported · ended without one");
  await expect(fetch).not.toHaveClass(/s-fail/);
  await expect(page.getByRole("button", { name: "npm run build Outcome unknown" }).locator(".du")).toHaveText("Outcome unknown");

  // The pass keeps its duration, and the failed call's block still has the output it streamed.
  await expect(page.getByRole("button", { name: /^npm test auth \d/ })).toBeVisible();
  await lint.click();
  await expect(page.getByText("2 problems (1 error)")).toBeVisible();
});

/**
 * The same rows in every theme. The theme is the app's own preference, not a class this spec adds: the
 * `orbyn.prefs.v1` preference is written before the page boots, as `reading-layout.spec.ts` does it, and the app's
 * `applyTheme` writes the scheme it resolved (and Dim's preset) to the root. The body's computed colour then proves
 * the theme's tokens applied, so a window that never took the theme fails here instead of passing on markup.
 */
const THEMES = [
  ["light", { theme: "light" }, "light", null, "rgb(255, 255, 255)"],
  ["dark", { theme: "dark", darkPreset: null }, "dark", null, "rgb(0, 0, 0)"],
  ["dim", { theme: "dark", darkPreset: "dim" }, "dark", "dim", "rgb(22, 22, 22)"],
] as const;

for (const [name, prefs, scheme, preset, background] of THEMES) {
  test(`the tool-call rows and the count line read the same in the ${name} theme`, async ({ page }) => {
    await page.addInitScript((stored) => localStorage.setItem("orbyn.prefs.v1", JSON.stringify(stored)), prefs);
    await page.goto(`${service.page}#/new/${projectId}`);

    // The window took this theme: the root carries the scheme (and Dim's preset), and the body its background token.
    const root = page.locator("html");
    await expect(root).toHaveAttribute("data-theme", scheme);
    await expect.poll(() => root.getAttribute("data-preset")).toBe(preset);
    await expect.poll(() => page.evaluate(() => getComputedStyle(document.body).backgroundColor)).toBe(background);

    await send(page, "[scene:tool-rows]");
    await expect(page).toHaveURL(/#\/threads\//);
    await settled(service, threadIdOf(page));

    const fold = page
      .locator("button.work-summary")
      .filter({ hasText: /^Ran 1 command; 1 tool call failed; 1 tool call with no result reported; 1 tool call with outcome unknown · / });
    await expect(fold).toBeVisible();
    await fold.click();

    // The count line keeps all four outcomes, naming the three its pass count does not vouch for.
    await expect(page.locator(".tcmini .cnt")).toHaveText("4 tool calls · 1 succeeded · 1 failed · 1 no result reported · 1 outcome unknown");

    // The group keeps its own count, and the three per-call rows keep their own words in this theme.
    const group = page.locator(".steps.tc").getByRole("button", { name: /^Ran 4 commands · 1 failed/ });
    await expect(group.locator(".tla")).toHaveText("Ran 4 commands · 1 failed");
    await group.click();
    const lint = page.getByRole("button", { name: "npm run lint Failed · exit code 1" });
    await expect(lint.locator(".du")).toHaveText("Failed · exit code 1");
    await expect(lint.locator("[aria-label='Tool call failed']")).toBeVisible();
    await expect(page.getByRole("button", { name: "git fetch origin No result reported · ended without one" }).locator(".du")).toHaveText("No result reported · ended without one");
    await expect(page.getByRole("button", { name: "npm run build Outcome unknown" }).locator(".du")).toHaveText("Outcome unknown");
  });
}

test("a call the engine never answered reads as no result reported, not as a failure", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:tool-no-result]");
  await expect(page).toHaveURL(/#\/threads\//);
  await settled(service, threadIdOf(page));

  const fold = page.locator("button.work-summary").filter({ hasText: /^Ran 1 command; 1 tool call with no result reported · / });
  await expect(fold).toBeVisible();
  await fold.click();
  await expect(page.locator(".tcmini .cnt")).toHaveText("2 tool calls · 1 succeeded · 1 no result reported");

  const group = page.locator(".steps.tc").getByRole("button", { name: /^Ran 2 commands · 1 no result reported/ });
  await expect(group.locator(".tla")).toHaveText("Ran 2 commands · 1 no result reported");
  await expect(group.locator(".tla-fail")).toHaveCount(0);
  await expect(group).not.toHaveClass(/s-fail/);
  await group.click();
  await expect(page.getByRole("button", { name: "git fetch origin No result reported · ended without one" })).toBeVisible();
});

test("a call the engine finished with no outcome reads as unknown, not as unanswered", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:tool-unknown]");
  await expect(page).toHaveURL(/#\/threads\//);
  await settled(service, threadIdOf(page));

  const fold = page.locator("button.work-summary").filter({ hasText: /^Ran 1 command; 1 tool call with outcome unknown · / });
  await expect(fold).toBeVisible();
  await fold.click();
  await expect(page.locator(".tcmini .cnt")).toHaveText("2 tool calls · 1 succeeded · 1 outcome unknown");

  const group = page.locator(".steps.tc").getByRole("button", { name: /^Ran 2 commands · 1 outcome unknown/ });
  await expect(group.locator(".tla")).toHaveText("Ran 2 commands · 1 outcome unknown");
  await expect(group).not.toHaveText(/no result reported/);
  await expect(group).not.toHaveClass(/s-fail/);
  await group.click();
  await expect(page.getByRole("button", { name: "npm run build Outcome unknown" })).toBeVisible();
});

test("a stopped turn calls a call it never answered unknown, not no result reported", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:tool-stopped]");
  await expect(page.locator(".live-work").getByRole("status").filter({ hasText: /^Running a command$/ })).toBeVisible({ timeout: 15_000 });
  // The scene holds only once the call that stays open has started, and the scripted engine answers an
  // interrupt only while it holds: wait for that call's own row before stopping.
  await page.locator("button.tcr").first().click();
  await expect(page.getByRole("button", { name: /^npm run build/ })).toBeVisible({ timeout: 15_000 });
  await page.getByRole("button", { name: /Stop/ }).first().click();
  const fold = page.getByRole("button", { name: /^You stopped after/ });
  await expect(fold).toBeVisible({ timeout: 15_000 });
  await fold.click();

  await expect(page.locator(".tcmini .cnt")).toHaveText("2 tool calls · 1 succeeded · 1 outcome unknown");
  const group = page.locator(".steps.tc").getByRole("button", { name: /^Ran 2 commands · 1 outcome unknown/ });
  await expect(group.locator(".tla")).toHaveText("Ran 2 commands · 1 outcome unknown");
  await expect(page.locator(".steps.tc").getByRole("button", { name: /no result reported/ })).toHaveCount(0);
  if ((await group.getAttribute("aria-expanded")) !== "true") await group.click();
  // The run stopped the call before it answered, so the row names that cause.
  await expect(page.getByRole("button", { name: "npm run build Outcome unknown · run interrupted" })).toBeVisible();
});

/**
 * C4, a failed turn. This closes the "failed or lost state not told apart" note only for a turn that ends
 * FAILED (a `step.end` of `failed` with an error); a lost session state is not driven here. Today the page
 * treats only a run whose outcome is `cancelled` as interrupted (`items.tsx` and `ToolTrail.tsx` pass
 * `run.outcome === "cancelled"` to `callOutcome`), and the projection stamps a `RUN_ERROR` run `failed`
 * (`projection.ts`), so a call the engine never answered in a failed turn reads `no result reported`, the same
 * as in a turn that ended normally, and never `outcome unknown` as in a stopped turn. This test pins that:
 * if failed runs are later told apart, it should fail and be rewritten.
 */
test("a failed turn reads a call it never answered as no result reported, not as unknown", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:tool-failed]");
  await expect(page).toHaveURL(/#\/threads\//);
  await expect(page.getByRole("alert").filter({ hasText: "disk full" })).toBeVisible({ timeout: 15_000 });
  await settled(service, threadIdOf(page));

  // The turn's fold names the open call as unanswered, not as a stop or an unknown outcome.
  const fold = page.locator("button.work-summary").filter({ hasText: /^Ran 1 command; 1 tool call with no result reported/ });
  await expect(fold).toBeVisible();
  await expect(page.getByRole("button", { name: /^You stopped/ })).toHaveCount(0);
  await fold.click();

  // The count line tallies the pass and the unanswered call, and has no unknown part.
  await expect(page.locator(".tcmini .cnt")).toHaveText("2 tool calls · 1 succeeded · 1 no result reported");

  const group = page.locator(".steps.tc").getByRole("button", { name: /^Ran 2 commands · 1 no result reported/ });
  await expect(group.locator(".tla")).toHaveText("Ran 2 commands · 1 no result reported");
  await expect(group.locator(".tla-fail")).toHaveCount(0);
  await expect(group).not.toHaveClass(/s-fail/);
  await group.click();

  // The row says "ended without one", and nowhere does the open list say unknown or interrupted.
  const fetch = page.getByRole("button", { name: "git fetch origin No result reported · ended without one" });
  await expect(fetch.locator(".du")).toHaveText("No result reported · ended without one");
  await expect(page.locator(".steps.tc").getByRole("button", { name: /outcome unknown|run interrupted/i })).toHaveCount(0);
});

test("rich Markdown renders: table, math, diagram, links, image and details", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  // The browser now loads the authenticated proxy, not the upstream URL.
  await page.route("**/api/media/image?**", (route) => {
    expect(new URL(route.request().url()).searchParams.get("url")).toBe("https://example.com/square.png");
    return route.fulfill({
      contentType: "image/png",
      body: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAACgAAAAoCAIAAAADnC86AAAALUlEQVR4nO3NMQkAAAwDsPo3vckolED+5JKKzioWi8VisVgsFovFYrFYLB6NH6r1OhvW1o1iAAAAAElFTkSuQmCC", "base64"),
    });
  });
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:markdown]");
  await expect(page).toHaveURL(/#\/threads\//);
  await settled(service, threadIdOf(page));

  await expect(page.locator(".md table th").nth(1)).toHaveCSS("text-align", "right");
  await expect(page.getByText("Inline math $e^{i\\pi} + 1 = 0$", { exact: false })).toBeVisible();
  await page.goto(`${service.page}#/settings/chat`);
  await page.getByRole("button", { name: "More chat & links", exact: true }).click();
  await page.getByRole("switch", { name: "Render maths" }).check();
  await page.goBack();
  await expect(page.locator(".katex").first()).toBeVisible();
  await expect(page.locator(".md-math .katex-display")).toBeVisible();
  await expect(page.getByText("costs $5 and $6 to print")).toBeVisible();

  await expect(page.locator(".md-diagram svg")).toBeVisible({ timeout: 15_000 });

  await page.getByRole("button", { name: "Expand a square" }).click();
  const box = page.getByRole("dialog", { name: "a square" });
  await box.getByRole("button", { name: "Zoom in" }).click();
  await expect(box.locator("output")).toHaveText("125%");
  await box.getByRole("button", { name: "Close", exact: true }).click();

  await page.getByRole("link", { name: "the docs" }).click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "Copy link" })).toBeVisible();
  await page.keyboard.press("Escape");
  await page.mouse.click(10, 10);

  await page.getByRole("button", { name: "More notes" }).click();
  await expect(page.getByText("Hidden detail")).toBeVisible();

  const threadLink = page.getByRole("link", { name: "another thread" });
  await expect(threadLink).toHaveAttribute("href", "#/threads/THREAD");

  await page.getByRole("button", { name: "the readme" }).click();
  const code = page.getByRole("region", { name: "Code workspace" });
  await expect(code.getByRole("tab", { name: "README.md" })).toHaveAttribute("aria-selected", "true");
  await expect(code.getByRole("textbox", { name: "README.md" })).toContainText("# Repo");
});

test("a proposed plan shows as a card and can be implemented or saved", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:plan]");
  await expect(page).toHaveURL(/#\/threads\//);
  const id = threadIdOf(page);
  await settled(service, id);
  const card = page.getByRole("region", { name: "Proposed plan" });
  await expect(card.getByText("Tidy the readme")).toBeVisible();
  await expect(card.locator(".plan-card-body")).toHaveAttribute("data-clipped", "true");
  await card.getByRole("button", { name: "Expand plan" }).click();
  await expect(card.getByText("Step 30")).toBeVisible();

  await card.getByRole("button", { name: "Plan actions" }).click();
  await page.getByRole("menuitem", { name: "Save to workspace" }).click();
  const dialog = page.getByRole("dialog", { name: "Save plan to workspace" });
  await expect(dialog.getByRole("textbox")).toHaveValue("tidy-the-readme.md");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();

  // The proposed plan is a card in the timeline only: no follow-up banner offers to act on it (B66).
  await expect(page.getByRole("status").filter({ hasText: "Plan ready" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Approve and start" })).toHaveCount(0);
  await settled(service, id);
});

test("the minimap goes to a prompt and the error banner retries and dismisses", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 500 });
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:plan] first prompt");
  await expect(page).toHaveURL(/#\/threads\//);
  const id = threadIdOf(page);
  await settled(service, id);
  await send(page, "[scene:failure] second prompt");
  await expect(page.locator(".thread-error")).toContainText("disk full", { timeout: 15_000 });
  await settled(service, id);
  const map = page.getByRole("navigation", { name: "Prompts in this thread" });
  await expect(map.getByRole("button")).toHaveCount(2);
  // No stray ticks over the conversation until the pointer reaches the edge.
  const edge = page.locator(".minimap-zone");
  await expect(edge).toHaveCSS("opacity", "0");
  await edge.hover();
  await expect(edge).toHaveCSS("opacity", "1");
  await map.getByRole("button").first().click();
  await expect(page.locator(".msg-user").first()).toBeInViewport();

  await page.locator(".thread-error").getByRole("button", { name: "Retry" }).click();
  await settled(service, id);
  await expect(page.locator(".msg-user")).toHaveCount(3);
  await page.locator(".thread-error").getByRole("button", { name: "Dismiss error" }).click();
  await expect(page.locator(".thread-error")).toBeHidden();
});

test("changed files list per turn and open the diff; a delegated thread runs on its own", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:timeline]");
  await expect(page).toHaveURL(/#\/threads\//);
  const id = threadIdOf(page);
  await settled(service, id);
  await page.getByRole("button", { name: "1 file changed" }).click();
  await page.getByRole("list", { name: "Changed files" }).getByRole("button").click();
  await expect(page.getByRole("button", { name: /^Scope: / })).toBeVisible();

  const child = await service.api<{ id: string }>("POST", `/api/threads/${id}/delegate`, { prompt: "[scene:usage] help" });
  await page.goto(`${service.page}#/threads/${child.id}`);
  await expect(page.getByText("Runs on its own")).toBeVisible();
  await page.getByRole("button", { name: "Open parent" }).click();
  await expect(page).toHaveURL(new RegExp(id));
});

test("a large turn opens Changes when asked to, and another thread's finish is announced", async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 800 });
  await page.goto(`${service.page}#/settings/chat`);
  await page.getByRole("button", { name: "More chat & links", exact: true }).click();
  await page.getByRole("switch", { name: "Open Changes after large turns" }).check();
  await page.keyboard.press("Escape");
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:large]");
  await expect(page).toHaveURL(/#\/threads\//);
  await expect(page.getByRole("button", { name: /^Scope: / })).toBeVisible({ timeout: 15_000 });

  const engines = await service.api<{ id: string }[]>("GET", "/api/engines");
  const other = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: engines[0]?.id,
    model: null,
    title: "Quiet one",
    worktree: null,
    skill_profile: null,
  });
  await expect(page.locator("li[data-thread-item]").filter({ hasText: "Quiet one" })).toBeVisible();
  await service.api("POST", `/api/threads/${other.id}/runs`, { prompt: "[scene:usage] elsewhere" });
  await expect(page.getByRole("status", { name: "Background threads" })).toHaveText(/^Quiet one (finished|failed)$/, { timeout: 20_000 });
});

test("the view follows new output until you scroll up, then offers the way back", async ({ page }) => {
  await page.setViewportSize({ width: 1200, height: 420 });
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:plan] one");
  await expect(page).toHaveURL(/#\/threads\//);
  await settled(service, threadIdOf(page));
  await page.getByRole("button", { name: "Expand plan" }).click();
  const log = page.getByRole("log", { name: "Thread messages" });
  await log.evaluate((element) => {
    element.scrollTop = 0;
  });
  await page.getByRole("button", { name: "Jump to latest" }).click();
  await expect
    .poll(() => log.evaluate((element) => element.scrollHeight - element.scrollTop - element.clientHeight))
    .toBeLessThan(80);
});

test("a failed turn keeps its error in view and a command with no output says so", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:failure]");
  await expect(page.getByRole("alert").filter({ hasText: "disk full" })).toBeVisible({ timeout: 15_000 });
  await settled(service, threadIdOf(page));
  await send(page, "[scene:empty]");
  await page.getByRole("button", { name: /^Ran 1 command ·/ }).last().click();
  await page.getByRole("button", { name: /^true/ }).click();
  await expect(page.getByText("No output", { exact: true })).toBeVisible();
});

test("a link to a commit here opens it in Diff", async ({ page }) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, "[scene:commitlink]");
  await expect(page).toHaveURL(/#\/threads\//);
  await page.getByRole("link", { name: "this commit" }).click();
  await expect(page.getByRole("button", { name: "Scope: Commit" })).toBeVisible();
  // The commit the link names is the one the pair reads, and the picker lists it checked.
  await page.getByRole("button", { name: /^Compare \w+\^ to \w+$/ }).click();
  const picked = page.getByRole("menu", { name: "Commit" }).getByRole("menuitem", { name: /First/ });
  await expect(picked).toHaveAttribute("aria-current", "true");
});
