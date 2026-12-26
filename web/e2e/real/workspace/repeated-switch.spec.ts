import { expect, test, type CDPSession } from "@playwright/test";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { desktopPerson } from "../desktop-person";
import { send, settled, startProject } from "../service";

/** Compare like-for-like Chat mounts after warm-up. CDP observes the page without adding app listeners. */
async function sample(cdp: CDPSession, cycle: number) {
  await cdp.send("HeapProfiler.collectGarbage");
  const { usedSize } = await cdp.send("Runtime.getHeapUsage");
  const counters = await cdp.send("Memory.getDOMCounters");
  const { result, exceptionDetails } = await cdp.send("Runtime.evaluate", {
    includeCommandLineAPI: true,
    returnByValue: true,
    expression: `(() => {
      const counts = {};
      for (const [name, target] of [["window", window], ["document", document]]) {
        const listeners = getEventListeners(target);
        for (const type of ["keydown", "pagehide", "beforeunload", "visibilitychange", "hashchange"]) {
          counts[name + "." + type] = (listeners[type] || []).length;
        }
      }
      return counts;
    })()`,
  });
  expect(exceptionDetails).toBeUndefined();
  return { cycle, usedSize, ...counters, listeners: result.value as Record<string, number> };
}

test("50 Chat and Code round trips retain one running turn, draft, caret and checkout terminal", async ({ page }, info) => {
  test.setTimeout(150_000);
  const { service, projectId } = await startProject({ builtUi: true, fakeEngines: true, parentStdin: true });
  try {
    await desktopPerson(page, service.personKey ?? "");
    const file = join(service.repo, "switch.ts");
    const original = "const saved = 1;\n";
    const edited = "const unsaved = 42;";
    const draft = "Keep this pending";
    writeFileSync(file, original);
    const { id } = await service.api<{ id: string }>("POST", "/api/threads", {
      project_id: projectId, engine: "codex", title: "Switch proof", model: null, worktree: null, skill_profile: null,
    });
    const run = async () => (await service.api<{ active_run: { id: string; state: string } | null }>(
      "GET", `/api/threads/${id}`,
    )).active_run;
    const cdp = await page.context().newCDPSession(page);
    const terminalPaths = new Set<string>();
    let openSockets = 0;
    let starts = 0;
    page.on("websocket", socket => {
      if (!/\/worktrees\/[^/]+\/terminals\/[^/]+$/.test(new URL(socket.url()).pathname)) return;
      terminalPaths.add(new URL(socket.url()).pathname);
      openSockets++;
      socket.on("close", () => { openSockets--; });
    });
    page.on("request", request => {
      if (request.method() === "POST" && /\/worktrees\/[^/]+\/terminals$/.test(new URL(request.url()).pathname)) starts++;
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${service.page}#/threads/${id}`);
    const modes = page.getByRole("group", { name: "Workspace mode" });
    const chat = modes.getByRole("button", { name: "Chat", exact: true });
    const code = modes.getByRole("button", { name: "Code", exact: true });
    const workspace = page.getByRole("region", { name: "Code workspace" });
    const message = page.getByRole("textbox", { name: /^Message/ });
    const stop = page.getByRole("button", { name: "Stop", exact: true });
    const editor = workspace.getByRole("textbox", { name: "switch.ts" });
    const caret = workspace.getByRole("button", { name: `Ln 1, Col ${edited.length - 1}`, exact: true });
    const terminals = workspace.getByRole("tablist", { name: "Open terminals" });
    const terminal = terminals.getByRole("tab", { selected: true });
    await expect(message).toBeVisible();
    await code.click();
    // The dock retains the thread while hidden and inert in Code.
    await page.getByRole("button", { name: "Hide Chat pane" }).click();
    await expect(page.locator(".code-checkout-pill")).toHaveAttribute("title", service.repo);
    const explorer = workspace.getByRole("complementary", { name: "Explorer", exact: true });
    await expect(explorer).toBeVisible();
    await explorer.locator('.code-row[title="switch.ts"]').click();
    await editor.focus();
    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.insertText(edited);
    await page.keyboard.press("ArrowLeft");
    await page.keyboard.press("ArrowLeft");
    await expect(caret).toBeVisible();
    await page.getByRole("button", { name: "Toggle Terminal", exact: true }).click();
    await workspace.getByRole("button", { name: "Start terminal" }).click();
    await expect(terminal).toBeVisible();
    await expect.poll(() => openSockets).toBe(1);
    await chat.click();
    await send(page, "[hang]");
    await expect(stop).toBeVisible();
    await expect.poll(async () => (await run())?.state).toBe("running");
    const running = await run();
    await message.fill(draft);

    const measurements: Awaited<ReturnType<typeof sample>>[] = [];
    for (let cycle = 1; cycle <= 50; cycle++) {
      await code.click();
      await expect(editor).toContainText(edited);
      await expect(caret).toBeVisible();
      await expect(terminal).toBeVisible();
      await expect(workspace.locator(".xterm-helper-textarea")).toHaveCount(1);
      await expect(workspace.locator(".xterm-helper-textarea")).not.toBeFocused();
      const dock = page.locator(".ide-thread-pane[hidden][inert]");
      await expect(dock.locator("form.composer")).toHaveCount(1);
      await expect(dock.locator(".transcript")).toHaveCount(1);
      await chat.click();
      await expect(message).toHaveValue(draft);
      await expect(stop).toBeVisible();
      await expect(page.locator(".code-workspace, .cm-editor, .code-pty")).toHaveCount(0);
      if (cycle === 3 || cycle === 25 || cycle === 50) {
        await expect.poll(() => openSockets).toBe(0);
        expect(await run()).toMatchObject({ id: running?.id, state: "running" });
        measurements.push(await sample(cdp, cycle));
      }
    }
    await info.attach("workspace-retention.json", { contentType: "application/json", body: JSON.stringify(measurements) });
    const baseline = measurements[0]!;
    const last = measurements[2]!;
    for (const [key, count] of Object.entries(last.listeners)) {
      expect(count, key).toBeLessThanOrEqual(baseline.listeners[key]!);
    }
    expect(starts).toBe(1);
    expect(readFileSync(file, "utf8")).toBe(original);
    expect(await service.api("GET", "/api/threads")).toMatchObject([{ id }]);
    await stop.click();
    await settled(service, id);
    await expect(message).toHaveValue(draft);
    await code.click();
    await expect(caret).toBeVisible();
    await expect(terminal).toBeVisible();
    await expect(terminals.getByRole("tab")).toHaveCount(1);
    await expect(terminal).not.toContainText("Exited");
    await expect.poll(() => openSockets).toBe(1);
    // Reattaching to another terminal would change the socket path even if its title matched.
    expect(terminalPaths.size).toBe(1);
    await cdp.detach();
  } finally {
    await service.stop();
  }
});
