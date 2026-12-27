import { expect, test } from "@playwright/test";
import {
  THREAD_DONE_TITLE,
  attachPageHealth,
  bootMockApp,
  codeRegion,
  codeTopBar,
  dockedThreadPane,
  editorBox,
  emulatePlainBrowserAuth,
  ensureExplorerOpen,
  enterAppCodeWorkspace,
  explorerRow,
  switchThemeLive,
} from "./helpers";

test.describe("IDE Source Control, Terminal chrome, Plain-browser auth honesty, and Narrow 390px layout", () => {
  test.describe.configure({ timeout: 60_000 });

  test("Source Control renders Commit composer, branch pill, shared DiffPatch (Unified/Split, no ---/+++ miscolor), and stages in place", async ({
    page,
  }) => {
    const health = attachPageHealth(page);
    // Enrich README.md's diff patch with full git file headers (`---` / `+++`) while preserving mock staging state.
    await page.route("**/worktrees/*/diff?*", async (route) => {
      const response = await route.fetch();
      const body = (await response.json()) as Array<{
        path: string;
        patch: string;
        status: string;
        additions: number;
        deletions: number;
      }>;
      const enriched = body.map((entry) =>
        entry.path === "README.md"
          ? {
              ...entry,
              patch: [
                "diff --git a/README.md b/README.md",
                "index 1111111..2222222 100644",
                "--- a/README.md",
                "+++ b/README.md",
                "@@ -1,2 +1,2 @@",
                "-previous",
                "+updated",
                " unchanged line",
              ].join("\n"),
            }
          : entry,
      );
      await route.fulfill({ response, json: enriched });
    });

    await bootMockApp(page, { to: "/?mock=1#/threads/t-done" });
    await enterAppCodeWorkspace(page);

    const code = codeRegion(page);
    await code.getByRole("button", { name: "Source Control", exact: true }).click();
    const scmPane = code.getByRole("complementary", { name: "Source Control", exact: true });
    await expect(scmPane).toBeVisible();

    // Commit composer & branch pill are visible.
    await expect(scmPane.locator(".ide-scm-branch-btn")).toContainText("main");
    await expect(scmPane.getByRole("textbox", { name: "Commit message" })).toBeVisible();
    await expect(scmPane.getByRole("button", { name: "Commit", exact: true })).toBeVisible();

    // Click modified file README.md -> opens shared DiffPatch (.d2) inside .ide-diff-pane.
    const readmeRow = scmPane.locator('button.ide-scm-file-row[title="README.md"]');
    await expect(readmeRow).toBeVisible();
    await readmeRow.click();

    const diffPane = code.locator(".ide-diff-pane");
    await expect(diffPane).toBeVisible();
    await expect(code.locator("pre.code-patch")).toHaveCount(0);

    const diffPatch = diffPane.locator(".d2");
    await expect(diffPatch).toBeVisible();
    await expect(diffPatch).toHaveAttribute("data-layout", "stacked");

    // Verify `--- a/README.md` / `+++ b/README.md` headers are NOT miscolored as `.l.del` or `.l.add` code rows.
    const delLines = diffPatch.locator(".l.del");
    const addLines = diffPatch.locator(".l.add");
    await expect(delLines).toHaveCount(1);
    await expect(addLines).toHaveCount(1);
    await expect(delLines.first()).toContainText("previous");
    await expect(delLines.first()).not.toContainText("--- a/README.md");
    await expect(addLines.first()).toContainText("updated");
    await expect(addLines.first()).not.toContainText("+++ b/README.md");

    // Toggle Unified <-> Split layout cleanly.
    const splitRadio = diffPane.getByRole("radio", { name: "Split", exact: true });
    const unifiedRadio = diffPane.getByRole("radio", { name: "Unified", exact: true });
    await expect(splitRadio).toBeEnabled();
    await splitRadio.click();
    await expect(diffPatch).toHaveAttribute("data-layout", "split");
    await unifiedRadio.click();
    await expect(diffPatch).toHaveAttribute("data-layout", "stacked");

    // Inline "Stage file" keeps DiffViewerPane open in place and flips scope to Staged.
    await expect(diffPane).toHaveAttribute("data-diff-scope", "worktree");
    await diffPane.getByRole("button", { name: "Stage file", exact: true }).click();
    await expect(diffPane).toBeVisible();
    await expect(diffPane).toHaveAttribute("data-diff-scope", "staged");
    await expect(diffPane.locator(".ide-diff-scope-pill")).toHaveText("Staged");
    await expect(diffPane.getByRole("button", { name: "Unstage file", exact: true })).toBeVisible();
    await expect(
      scmPane
        .getByRole("region", { name: "Staged Changes" })
        .locator('button.ide-scm-file-row[title="README.md"]'),
    ).toBeVisible();

    // Unstage in place restores Working tree scope without closing the diff pane.
    await diffPane.getByRole("button", { name: "Unstage file", exact: true }).click();
    await expect(diffPane).toBeVisible();
    await expect(diffPane).toHaveAttribute("data-diff-scope", "worktree");
    await expect(diffPane.getByRole("button", { name: "Stage file", exact: true })).toBeVisible();

    health.assertNoIdeNotFound();
    health.assertNoPageErrors();
  });

  test("Source Control windows 12,000 additions and reaches the last line", async ({ page }) => {
    const health = attachPageHealth(page);
    const body = Array.from({ length: 12_000 }, (_, i) => `+const line_${i} = "${"x".repeat(45)}";`).join("\n");
    const patch = `diff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1 +1,12000 @@\n-previous\n${body}\n`;
    await page.route("**/worktrees/*/diff?*", async (route) => {
      const response = await route.fetch();
      const entries = (await response.json()) as Array<{ path: string }>;
      const json = entries.map((entry) => entry.path === "README.md" ? { ...entry, patch, additions: 12_000, deletions: 1 } : entry);
      await route.fulfill({ response, json });
    });
    await bootMockApp(page, { to: "/?mock=1#/threads/t-done" });
    await enterAppCodeWorkspace(page);
    const code = codeRegion(page);
    await code.getByRole("button", { name: "Source Control", exact: true }).click();
    await code.locator('button.ide-scm-file-row[title="README.md"]').click();
    const pane = code.locator(".ide-diff-pane");
    await pane.getByRole("button", { name: "Load full diff" }).click();
    const scroller = pane.locator(".ide-diff-scroll");
    await expect(scroller.locator('[data-spacer="bottom"]')).toHaveCount(1);
    expect(await scroller.locator(".l").count()).toBeLessThan(150);
    await scroller.evaluate((el) => { el.scrollTop = el.scrollHeight; });
    await expect(scroller.getByText("line_11999", { exact: false })).toBeInViewport();
    expect(await scroller.locator(".l").count()).toBeLessThan(150);
    health.assertNoPageErrors();
  });

  test("Terminal drawer has crisp 36px tab strip, zero <select>, Dark/Light theming, and clean resize/maximize", async ({
    page,
  }) => {
    const health = attachPageHealth(page);
    const themes = page.waitForResponse((response) => new URL(response.url()).pathname === "/api/environment/events");
    await bootMockApp(page, { to: "/?mock=1#/threads/t-done", theme: "dark" });
    expect((await themes).headers()["content-type"]).toContain("text/event-stream");
    await enterAppCodeWorkspace(page);

    const code = codeRegion(page);
    const consoleErrorsBeforeTerminal = health.consoleErrors.length;
    await codeTopBar(page).getByRole("button", { name: "Toggle Terminal", exact: true }).click();

    const pty = code.locator("section.code-pty");
    await expect(pty).toBeVisible();
    await expect(pty.locator("select")).toHaveCount(0);

    // 36px compact header strip.
    const head = pty.locator(".code-pty-head");
    const headBox = await head.boundingBox();
    expect(headBox).not.toBeNull();
    expect(Math.round(headBox!.height)).toBe(36);

    // Dark theme background (#0a0a0a).
    await expect
      .poll(() => pty.evaluate((el) => getComputedStyle(el).backgroundColor))
      .toBe("rgb(10, 10, 10)");

    // Start a mock checkout terminal tab (verify tab strip + zero <select>).
    await pty.getByRole("button", { name: "Start terminal", exact: true }).click();
    const tabList = pty.getByRole("tablist", { name: "Open terminals" });
    await expect(tabList.getByRole("tab", { name: /zsh 1/ })).toBeVisible();
    await expect(pty.locator("select")).toHaveCount(0);
    await expect(pty.locator(".xterm")).toBeVisible();

    // Verify resize handle works cleanly and persists height change to localStorage.
    const terminalHeight = () =>
      code
        .locator(".code-terminal")
        .boundingBox()
        .then((box) => box?.height ?? 0);
    const heightBeforeResize = await terminalHeight();
    expect(heightBeforeResize).toBeGreaterThan(0);
    const resizer = code.locator(".term-resizer");
    await expect(resizer).toBeVisible();
    await resizer.focus();
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("ArrowUp");
    await expect.poll(terminalHeight).toBeGreaterThan(heightBeforeResize);
    const heightAfterResize = await terminalHeight();
    await expect
      .poll(() =>
        page.evaluate(() => Number(localStorage.getItem("orbyn.ide.terminalHeight") ?? "NaN")),
      )
      .toBe(Math.round(heightAfterResize));

    // Maximize & restore terminal cleanly.
    const maxBtn = pty.getByRole("button", { name: "Maximize terminal", exact: true });
    await maxBtn.click();
    await expect(pty).toHaveAttribute("data-expanded", "true");
    await expect.poll(async () => (await pty.boundingBox())?.height ?? 0).toBeGreaterThan(heightAfterResize);

    await pty.getByRole("button", { name: "Restore terminal", exact: true }).click();
    await expect(pty).not.toHaveAttribute("data-expanded");

    // Switch live to Light theme (#ffffff background) without errors.
    await switchThemeLive(page, "light");
    await expect
      .poll(() => pty.evaluate((el) => getComputedStyle(el).backgroundColor))
      .toBe("rgb(255, 255, 255)");

    health.assertNoIdeNotFound();
    health.assertNoPageErrors();
    // Mock Vite dev server does not upgrade checkout PTY WebSockets; live PTY execution is
    // covered end-to-end by `e2e/real/workspace/code-workspace.spec.ts`. Filter only the
    // expected browser WebSocket upgrade failure so real 403/404/500/protocol errors surface.
    const terminalConsoleErrors = health.consoleErrors
      .slice(consoleErrorsBeforeTerminal)
      .filter((msg) => !(msg.includes("WebSocket connection to") && msg.includes("/ws/projects/")));
    expect(terminalConsoleErrors, "Unexpected console errors in Terminal flow").toEqual([]);
  });

  test("Plain-browser context without desktop person key presents honest read-only UI with zero write 403s", async ({
    page,
  }) => {
    const health = attachPageHealth(page);
    const mutatingCheckoutRequests: string[] = [];
    page.on("request", (request) => {
      const pathname = new URL(request.url()).pathname;
      if (
        request.method() !== "GET" &&
        /^\/api\/projects\/[^/]+\/worktrees\//.test(pathname)
      ) {
        mutatingCheckoutRequests.push(`${request.method()} ${pathname}`);
      }
    });

    await emulatePlainBrowserAuth(page);
    await bootMockApp(page, { to: "/?mock=1#/threads/t-done" });
    await enterAppCodeWorkspace(page);

    const code = codeRegion(page);
    // Honest plain-browser banner explains why mutations & terminals are unavailable.
    await expect(
      code.getByText(
        "Viewing in browser — editing, Git staging, and terminals require the Orbyn desktop app.",
      ),
    ).toBeVisible();
    await expect(code.locator(".code-status")).toContainText("Read only");

    // The hosted workspace exposes the terminal toggle only in the top bar.
    await expect(code.locator(".code-status").getByRole("button", { name: "Terminal" })).toHaveCount(0);
    const terminal = codeTopBar(page).getByRole("button", { name: "Toggle Terminal", exact: true });
    await expect(terminal).toBeDisabled();
    await expect(terminal).toHaveAttribute("title", "Terminals require the Orbyn desktop app.");

    // Explorer file mutation controls are disabled, while reading files still works cleanly.
    const explorer = await ensureExplorerOpen(page);
    await expect(explorer.getByRole("button", { name: "New file", exact: true })).toBeDisabled();
    await expect(explorer.getByRole("button", { name: "New folder", exact: true })).toBeDisabled();

    await explorerRow(page, "README.md").click();
    const editor = editorBox(page, "README.md");
    await expect(editor).toBeVisible();
    await expect(editor).toHaveAttribute("contenteditable", "false");
    await expect(code.getByRole("button", { name: "Save file", exact: true })).toBeDisabled();

    // Source Control allows inspecting diffs read-only while disabling Stage, Commit, Pull, and Push.
    await code.getByRole("button", { name: "Source Control", exact: true }).click();
    const scmPane = code.getByRole("complementary", { name: "Source Control", exact: true });
    await expect(scmPane.getByRole("button", { name: "Commit", exact: true })).toBeDisabled();
    await expect(scmPane.getByRole("button", { name: "Pull", exact: true })).toBeDisabled();
    await expect(scmPane.getByRole("button", { name: "Push", exact: true })).toBeDisabled();
    await expect(
      scmPane.getByRole("button", { name: "Stage all changes", exact: true }),
    ).toBeDisabled();
    await expect(
      scmPane.getByRole("button", { name: "Unstage all changes", exact: true }),
    ).toBeDisabled();
    await scmPane.locator('button.ide-scm-file-row[title="README.md"]').click();
    await expect(
      code.locator(".ide-diff-pane").getByRole("button", { name: "Stage file", exact: true }),
    ).toBeDisabled();

    expect(mutatingCheckoutRequests, "Plain browser must never fire unguarded writes").toEqual([]);
    expect(health.forbiddenRoutes, "Plain browser must trigger zero 403 responses").toEqual([]);
    health.assertNoIdeNotFound();
    health.assertNoPageErrors();
  });

  test("Multi-viewport (1440x900, 1024x768, 390x844) keeps zero horizontal overflow and crisp 4-tab narrow layout", async ({
    page,
  }) => {
    const health = attachPageHealth(page);
    await bootMockApp(page, {
      to: "/?mock=1#/threads/t-done",
      viewport: { width: 1440, height: 900 },
    });
    await enterAppCodeWorkspace(page);
    await ensureExplorerOpen(page);
    await explorerRow(page, "README.md").click();
    await expect(editorBox(page, "README.md")).toBeVisible();

    // Desktop 1440x900 and medium-desktop 1024x768 checks.
    for (const size of [
      { width: 1440, height: 900 },
      { width: 1024, height: 768 },
    ]) {
      await page.setViewportSize(size);
      await expect(codeTopBar(page)).toBeVisible();
      await expect(
        codeTopBar(page).getByRole("group", { name: "Workspace panes" }),
      ).toBeVisible();
      await expect(dockedThreadPane(page)).toBeVisible();
      await expect(page.getByRole("tablist", { name: "Code workspace views" })).toHaveCount(0);
      await expect
        .poll(() => page.evaluate(() => document.documentElement.scrollWidth), {
          message: `No horizontal overflow at ${size.width}x${size.height}`,
        })
        .toBeLessThanOrEqual(size.width);
    }

    // Narrow phone viewport: 390x844 with 4-tab switcher (Explorer, Editor, Terminal, Chat).
    await page.setViewportSize({ width: 390, height: 844 });
    const tabList = page.getByRole("tablist", { name: "Code workspace views" });
    await expect(tabList).toBeVisible();

    const expectedTabs = ["Explorer", "Editor", "Terminal", "Chat"] as const;
    await expect(tabList.getByRole("tab")).toHaveCount(4);
    for (const name of expectedTabs) {
      const tab = tabList.getByRole("tab", { name, exact: true });
      await expect(tab).toBeVisible();
      const box = await tab.boundingBox();
      expect(box, `Tab ${name} must have bounding box`).not.toBeNull();
      expect(box!.height, `Tab ${name} touch target height >= 44px`).toBeGreaterThanOrEqual(44);
    }

    // 1. Explorer tab: close button must be >=44px and must NOT overlap drawer header.
    await tabList.getByRole("tab", { name: "Explorer", exact: true }).click();
    await expect(tabList.getByRole("tab", { name: "Explorer", exact: true })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    const narrowClose = codeRegion(page).locator("button.code-narrow-close");
    const explorerHeading = codeRegion(page).locator(".code-tools .code-heading");
    await expect(narrowClose).toBeVisible();
    await expect(explorerHeading).toBeVisible();

    const closeBox = await narrowClose.boundingBox();
    const headingBox = await explorerHeading.boundingBox();
    expect(closeBox).not.toBeNull();
    expect(headingBox).not.toBeNull();
    expect(closeBox!.width, "Explorer close button width >= 44px").toBeGreaterThanOrEqual(44);
    expect(closeBox!.height, "Explorer close button height >= 44px").toBeGreaterThanOrEqual(44);
    const overlaps =
      closeBox!.x < headingBox!.x + headingBox!.width &&
      closeBox!.x + closeBox!.width > headingBox!.x &&
      closeBox!.y < headingBox!.y + headingBox!.height &&
      closeBox!.y + closeBox!.height > headingBox!.y;
    expect(overlaps, "Explorer close button must not overlap drawer header").toBe(false);
    await expect
      .poll(() => page.evaluate(() => document.documentElement.scrollWidth))
      .toBeLessThanOrEqual(390);

    // 2. Editor tab
    await tabList.getByRole("tab", { name: "Editor", exact: true }).click();
    await expect(tabList.getByRole("tab", { name: "Editor", exact: true })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await expect(narrowClose).toHaveCount(0);
    await expect(editorBox(page, "README.md")).toBeVisible();
    await expect
      .poll(() => page.evaluate(() => document.documentElement.scrollWidth))
      .toBeLessThanOrEqual(390);

    // 3. Terminal tab
    await tabList.getByRole("tab", { name: "Terminal", exact: true }).click();
    await expect(tabList.getByRole("tab", { name: "Terminal", exact: true })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await expect(codeRegion(page).locator("section.code-pty")).toBeVisible();
    await expect
      .poll(() => page.evaluate(() => document.documentElement.scrollWidth))
      .toBeLessThanOrEqual(390);

    // 4. Chat tab
    await tabList.getByRole("tab", { name: "Chat", exact: true }).click();
    await expect(tabList.getByRole("tab", { name: "Chat", exact: true })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await expect(dockedThreadPane(page)).toBeVisible();
    await expect(page.locator(".ide-workspace-pane")).toHaveAttribute("hidden");
    await expect(dockedThreadPane(page).getByRole("heading", { name: THREAD_DONE_TITLE })).toBeVisible();
    await expect
      .poll(() => page.evaluate(() => document.documentElement.scrollWidth))
      .toBeLessThanOrEqual(390);

    health.assertNoIdeNotFound();
    health.assertNoPageErrors();
  });
});
