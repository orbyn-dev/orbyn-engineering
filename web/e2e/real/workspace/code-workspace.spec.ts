import { expect, test } from "@playwright/test";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { desktopPerson } from "../desktop-person";
import { startService } from "../service";
import { PERSON_HEADER, sendsPersonKey } from "../../../src/api/personKey";

async function apiWithPerson<T>(
  baseUrl: string,
  token: string,
  personHeaders: (method: string, path: string) => Record<string, string>,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const response = await fetch(`${baseUrl}${path}`, {
    method,
    headers: {
      Authorization: `Bearer ${token}`,
      ...personHeaders(method, path),
      ...(body === undefined ? {} : { "Content-Type": "application/json" }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!response.ok) {
    throw new Error(`${method} ${path}: ${response.status} ${await response.text()}`);
  }
  const text = await response.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

test("Code edits, searches, shows Git changes in DiffPatch and runs a PTY without creating a chat", async ({
  page,
}, info) => {
  test.setTimeout(100_000);
  const service = await startService({ builtUi: true, parentStdin: true });
  try {
    const token = new URL(service.page).searchParams.get("token") ?? "";
    const personHeaders = await desktopPerson(page, service.personKey ?? "");
    const { library } = await apiWithPerson<{ library?: { snapshot?: boolean } }>(
      service.url,
      token,
      personHeaders,
      "GET",
      "/api/workspace",
    );
    if (library?.snapshot) {
      await apiWithPerson(service.url, token, personHeaders, "POST", "/api/workspace/setup", {});
    }
    const project = await apiWithPerson<{ id: string }>(
      service.url,
      token,
      personHeaders,
      "POST",
      "/api/projects/add",
      { path: service.repo },
    );
    await apiWithPerson(
      service.url,
      token,
      personHeaders,
      "POST",
      `/api/projects/${project.id}/trust`,
    );

    const file = join(service.repo, "orbit.ts");
    writeFileSync(file, "const orbit = 1;\n");
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(service.page);

    const modes = page.getByRole("group", { name: "Workspace mode" });
    const code = page.getByRole("region", { name: "Code workspace" });
    const intoCode = () => modes.getByRole("button", { name: "Code", exact: true }).click();
    await expect(modes).toBeVisible();
    await page.screenshot({ path: info.outputPath("chat.png") });

    await intoCode();
    await expect(code).toBeVisible();
    // Unified Code topbar replaces sidebar navigation while keeping the live thread pane docked.
    await expect(page.locator("header.titlebar[data-code='true']")).toBeVisible();
    await expect(page.locator(".code-title")).toHaveCount(0);
    await expect(page.locator(".sidebar")).toHaveCount(0);
    await expect(page.locator(".ide-thread-pane")).toBeVisible();

    const repoCard = code.getByRole("button").filter({ hasText: service.repo }).first();
    const orbitRow = code.locator('button[title="orbit.ts"]').first();
    await expect(orbitRow.or(repoCard).first()).toBeVisible({ timeout: 20_000 });
    if (await repoCard.isVisible()) {
      await repoCard.click();
    }
    await orbitRow.click();

    const editor = code.getByRole("textbox", { name: "orbit.ts" });
    await expect(editor).toBeVisible();
    await editor.focus();
    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.insertText("const orbit = 42;");
    await page.keyboard.press("ControlOrMeta+s");
    await expect.poll(() => readFileSync(file, "utf8").trim()).toBe("const orbit = 42;");
    await page.screenshot({ path: info.outputPath("code.png") });

    await code.getByRole("button", { name: "Search", exact: true }).click();
    await code.getByLabel("Find in files").fill("orbit");
    await expect(code.locator('.code-tools button[title="orbit.ts"]').first()).toBeVisible();

    await code.getByRole("button", { name: "Source Control", exact: true }).click();
    await code.locator('.code-tools button[title="orbit.ts"]').first().click();
    const diffPane = code.locator(".ide-diff-pane");
    await expect(diffPane).toBeVisible();
    await expect(code.locator("pre.code-patch")).toHaveCount(0);
    await expect(diffPane.locator(".d2 .l.add")).toContainText("const orbit = 42;");
    await code.getByRole("button", { name: "Close diff" }).click();

    await page.getByRole("button", { name: "Toggle Terminal", exact: true }).click();
    await code.getByRole("button", { name: "Start terminal" }).click();
    const terminal = code.locator(".xterm-helper-textarea");
    await expect(terminal).toHaveCount(1);
    await expect(code.locator(".xterm-rows")).toContainText(/[$#%>]/);
    await code.locator(".xterm-screen").click();
    await page.keyboard.type("echo ready > terminal-proof.txt");
    await page.keyboard.press("Enter");
    await expect.poll(() => existsSync(join(service.repo, "terminal-proof.txt"))).toBe(true);
    await page.screenshot({ path: info.outputPath("terminal.png") });

    await editor.focus();
    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.insertText("const unsaved = 7;");
    await modes.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(code).toHaveCount(0);
    await intoCode();
    await expect(editor).toContainText("const unsaved = 7;");
    expect(readFileSync(file, "utf8").trim()).toBe("const orbit = 42;");

    await page.reload();
    await expect(editor).toContainText("const unsaved = 7;");
    await expect(code.locator(".xterm-helper-textarea")).toHaveCount(1);
    await expect(page.locator(".sidebar")).toHaveCount(0);
    await expect(page.locator(".ide-thread-pane")).toBeVisible();

    writeFileSync(file, "const external = 9;\n");
    await code.getByRole("button", { name: "Save file", exact: true }).click();
    await expect(code.getByRole("button", { name: "Compare files" })).toBeVisible();
    await expect(editor).toContainText("const unsaved = 7;");
    expect(readFileSync(file, "utf8").trim()).toBe("const external = 9;");
    await page.screenshot({ path: info.outputPath("conflict.png") });

    await page.setViewportSize({ width: 390, height: 800 });
    await expect(code).toBeVisible();
    await expect(page.getByRole("tablist", { name: "Code workspace views" })).toBeVisible();
    await expect(code.getByRole("button", { name: "Compare files" })).toBeInViewport();
    await expect
      .poll(() => page.evaluate(() => document.documentElement.scrollWidth))
      .toBeLessThanOrEqual(390);
    await page.screenshot({ path: info.outputPath("phone-code.png") });

    expect(await service.api("GET", "/api/threads")).toEqual([]);
  } finally {
    await service.stop();
  }
});

test("Plain browser without desktop shell shows honest read-only Code workspace against real orbynd", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const service = await startService({ builtUi: true, parentStdin: true, enforcePersonKey: true });
  try {
    const token = new URL(service.page).searchParams.get("token") ?? "";
    const key = service.personKey ?? "";
    const personHeaders = (method: string, path: string): Record<string, string> =>
      sendsPersonKey(method, path) ? { [PERSON_HEADER]: key } : {};
    const { library } = await apiWithPerson<{ library?: { snapshot?: boolean } }>(
      service.url,
      token,
      personHeaders,
      "GET",
      "/api/workspace",
    );
    if (library?.snapshot) {
      await apiWithPerson(service.url, token, personHeaders, "POST", "/api/workspace/setup", {});
    }
    const project = await apiWithPerson<{ id: string }>(
      service.url,
      token,
      personHeaders,
      "POST",
      "/api/projects/add",
      { path: service.repo },
    );
    await apiWithPerson(
      service.url,
      token,
      personHeaders,
      "POST",
      `/api/projects/${project.id}/trust`,
    );

    const forbidden: string[] = [];
    const ideNotFound: string[] = [];
    const pageErrors: string[] = [];
    page.on("response", (response) => {
      const pathname = new URL(response.url()).pathname;
      if (response.status() === 403 && pathname.startsWith("/api/")) {
        forbidden.push(`${response.request().method()} ${pathname}`);
      }
      const isIdeOrCheckout =
        pathname.startsWith("/api/ide/") ||
        /^\/api\/projects\/[^/]+\/worktrees(?:\/|$)/.test(pathname) ||
        /^\/api\/threads\/[^/]+\/(?:files|paths\/resolve)(?:\/|$)/.test(pathname);
      if (response.status() === 404 && isIdeOrCheckout) {
        ideNotFound.push(`${response.request().method()} ${pathname}`);
      }
    });
    page.on("pageerror", (error) => {
      pageErrors.push(error.message);
    });

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(service.page);
    await page
      .getByRole("group", { name: "Workspace mode" })
      .getByRole("button", { name: "Code", exact: true })
      .click();

    const code = page.getByRole("region", { name: "Code workspace" });
    await expect(code).toBeVisible();
    const repoCard = code.getByRole("button").filter({ hasText: service.repo }).first();
    const readmeRow = code.locator('button[title="README.md"]').first();
    await expect(readmeRow.or(repoCard).first()).toBeVisible({ timeout: 20_000 });
    if (await repoCard.isVisible()) {
      await repoCard.click();
    }

    await expect(
      code.getByText(
        "Viewing in browser — editing, Git staging, and terminals require the Orbyn desktop app.",
      ),
    ).toBeVisible();
    await expect(page.getByRole("button", { name: "Toggle Terminal", exact: true })).toBeDisabled();

    await readmeRow.click();
    const editor = code.getByRole("textbox", { name: "README.md" });
    await expect(editor).toBeVisible();
    await expect(editor).toHaveAttribute("contenteditable", "false");
    await expect(code.getByRole("button", { name: "Save file", exact: true })).toBeDisabled();
    expect(forbidden).toEqual([]);
    expect(ideNotFound).toEqual([]);
    expect(pageErrors).toEqual([]);
  } finally {
    await service.stop();
  }
});
