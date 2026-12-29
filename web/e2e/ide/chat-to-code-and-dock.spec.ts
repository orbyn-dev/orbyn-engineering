import { expect, test } from "@playwright/test";
import {
  APP_PROJECT_NAME,
  THREAD_DONE_FILE,
  THREAD_DONE_TITLE,
  WORKSPACE_LOAD_TIMEOUT,
  attachPageHealth,
  bootMockApp,
  codeRegion,
  codeTopBar,
  dockedThreadPane,
  editorBox,
  explorerPane,
  explorerRow,
} from "./helpers";

test.describe("IDE Chat-to-Code navigation, unified topbar, docked thread, and Switch Folder", () => {
  test.describe.configure({ timeout: 60_000 });

  test("mock boot has zero IDE/checkout 404s, Alt+Click opens Quick peek, 1-click jumps to Code with live docked ThreadView and Fix with Orbyn", async ({
    page,
  }) => {
    const health = attachPageHealth(page);
    await bootMockApp(page, { to: "/?mock=1" });

    // Select the seeded thread containing a real relative file link in its transcript.
    const sidebarLink = page
      .getByRole("navigation", { name: "Workspace" })
      .getByRole("link", { name: new RegExp(THREAD_DONE_TITLE) })
      .first();
    await expect(sidebarLink).toBeVisible();
    await sidebarLink.click();
    await expect(page.getByRole("heading", { name: THREAD_DONE_TITLE })).toBeVisible({ timeout: WORKSPACE_LOAD_TIMEOUT });

    const fileLink = page.locator(`button.md-file-link[title="${THREAD_DONE_FILE}"]`).first();
    await expect(fileLink).toBeVisible();

    // 1. Alt+Click opens syntax-highlighted Quick peek dialog instead of leaving Chat.
    await fileLink.click({ modifiers: ["Alt"] });
    const previewDialog = page.locator("dialog.file-link-preview-dialog[open]");
    await expect(previewDialog).toBeVisible();
    await expect(previewDialog.getByRole("heading", { name: "Quick peek" })).toBeVisible();
    await expect(previewDialog.locator(".file-link-preview-path")).toHaveText(THREAD_DONE_FILE);
    await expect(previewDialog.locator(".file-link-preview-code")).toContainText(
      "compare_and_set_previous_state_transition",
    );
    await expect
      .poll(() =>
        previewDialog.locator('.file-link-preview-code code span[style*="color"]').count(),
      )
      .toBeGreaterThan(0);
    await expect(previewDialog.getByRole("button", { name: "Copy", exact: true })).toBeVisible();
    await expect(
      previewDialog.getByRole("button", { name: "Open in Code", exact: true }),
    ).toBeVisible();
    await expect(codeRegion(page)).toHaveCount(0);

    // Close Quick peek to test direct 1-click jump from Chat.
    await previewDialog
      .locator(".file-link-preview-footer")
      .getByRole("button", { name: "Close", exact: true })
      .click();
    await expect(previewDialog).toHaveCount(0);

    // Seed a live draft and mark the ThreadView DOM node to prove zero unmount across Chat -> Code -> Chat.
    const chatComposer = page.getByRole("textbox", { name: `Message ${THREAD_DONE_TITLE}` });
    await chatComposer.fill("keep my live draft across code mode");
    const marked = await page.evaluate(() => {
      const node = document.querySelector(".thread-layout") as
        | (HTMLElement & { __orbynLiveMarker?: string })
        | null;
      if (!node) return false;
      node.__orbynLiveMarker = "live-thread-instance";
      return true;
    });
    expect(marked).toBe(true);

    // 2. Plain 1-click jumps directly into Code mode (zero Quick peek modal).
    await fileLink.click();
    await expect(page.locator("dialog.file-link-preview-dialog")).toHaveCount(0);
    await expect(codeRegion(page)).toBeVisible({ timeout: WORKSPACE_LOAD_TIMEOUT });

    // Editor tab & file content open immediately.
    const fileTab = codeRegion(page).getByRole("tab", {
      name: "compare_and_set_previous_state_transition.rs",
    });
    await expect(fileTab).toBeVisible();
    await expect(fileTab).toHaveAttribute("aria-selected", "true");
    const editor = editorBox(page, THREAD_DONE_FILE);
    await expect(editor).toBeVisible();
    await expect(editor).toContainText("pub fn compare_and_set_previous_state_transition(");

    // Explorer auto-expanded the deep nested folder chain and highlighted the target file.
    const explorer = explorerPane(page);
    await expect(explorer).toBeVisible();
    const targetRow = explorerRow(page, THREAD_DONE_FILE);
    await expect(targetRow).toBeVisible();
    await expect(targetRow).toHaveAttribute("data-current", "true");

    // Live ThreadView stays docked on the right with zero unmount and preserved composer draft.
    const threadPane = dockedThreadPane(page);
    await expect(threadPane).toBeVisible();
    await expect(threadPane).not.toHaveAttribute("hidden");
    const sameThreadNode = await page.evaluate(() => {
      const node = document.querySelector(".ide-thread-pane .thread-layout") as
        | (HTMLElement & { __orbynLiveMarker?: string })
        | null;
      return node?.__orbynLiveMarker === "live-thread-instance";
    });
    expect(sameThreadNode, "ThreadView must stay mounted (zero Chat unmount)").toBe(true);
    await expect(
      threadPane.getByRole("textbox", { name: `Message ${THREAD_DONE_TITLE}` }),
    ).toHaveValue("keep my live draft across code mode");

    // 3. Unified 44px topbar assertions: zero Logo, zero stacked .code-title, single pill, Back to Chat.
    const bar = codeTopBar(page);
    await expect(bar).toBeVisible();
    const barBox = await bar.boundingBox();
    expect(barBox).not.toBeNull();
    expect(Math.round(barBox!.height)).toBe(44);
    await expect(bar.locator(".logo")).toHaveCount(0);
    await expect(page.locator(".code-title")).toHaveCount(0);

    const pill = bar.locator(".code-checkout-pill");
    await expect(pill).toBeVisible();
    const pillLabel = await pill.getAttribute("aria-label");
    expect(pillLabel).toBe(`${APP_PROJECT_NAME} · main`);
    const pillText = (await pill.innerText()).trim();
    expect((pillText.match(new RegExp(APP_PROJECT_NAME, "g")) ?? []).length).toBe(1);

    const backToChat = bar.getByRole("button", { name: "Back to Chat" });
    await expect(backToChat).toBeVisible();

    // A live chat exposes the active file through the Fix action in its own header.
    const fixButton = threadPane.getByRole("group", { name: "Layout" }).getByRole("button", { name: "Fix with Orbyn" });
    await expect(fixButton).toHaveAttribute("title", /compare_and_set_previous_state_transition\.rs/);
    await expect(fixButton).toBeEnabled();
    await fixButton.click();

    const attachedChip = threadPane.locator('ul.context-chips li[data-kind="file"]').first();
    await expect(attachedChip).toBeVisible();
    await expect(attachedChip).toContainText("compare_and_set_previous_state_transition.rs");
    // Clicking Fix with Orbyn stays in Code mode rather than kicking back to Chat.
    await expect(codeRegion(page)).toBeVisible();

    // Back to Chat preserves the exact live ThreadView instance, draft, and attached chip.
    await backToChat.click();
    await expect(codeRegion(page)).toHaveCount(0);
    const stillSameNode = await page.evaluate(() => {
      const node = document.querySelector(".thread-layout") as
        | (HTMLElement & { __orbynLiveMarker?: string })
        | null;
      return node?.__orbynLiveMarker === "live-thread-instance";
    });
    expect(stillSameNode).toBe(true);
    await expect(
      page.getByRole("textbox", { name: `Message ${THREAD_DONE_TITLE}` }),
    ).toHaveValue("keep my live draft across code mode");
    await expect(page.locator('ul.context-chips li[data-kind="file"]').first()).toContainText(
      "compare_and_set_previous_state_transition.rs",
    );

    // Zero 404 responses on /api/ide/* and checkout routes (and /api/ide/status responded 200).
    expect(
      health.ideStatuses.some((entry) => entry.path === "/api/ide/status" && entry.status === 200),
    ).toBe(true);
    health.assertNoIdeNotFound();
    health.assertNoPageErrors();
  });

  test("Switch Folder dialog renders Open folder and Clone repository fully visible (IDE-001)", async ({
    page,
  }) => {
    const health = attachPageHealth(page);
    await bootMockApp(page, { to: "/?mock=1#/threads/t-done" });

    // Enter Code mode via Workspace mode switch (inherits p-app automatically).
    await page
      .getByRole("group", { name: "Workspace mode" })
      .getByRole("button", { name: "Code", exact: true })
      .click();
    await expect(codeRegion(page)).toBeVisible();

    // Open unified checkout switcher popover and choose Switch folder…
    const pill = codeTopBar(page).locator(".code-checkout-pill");
    await expect(pill).toContainText(APP_PROJECT_NAME);
    await pill.click();

    const popover = page.getByRole("dialog", { name: "Switch folder or checkout" });
    await expect(popover).toBeVisible();
    await popover.getByRole("button", { name: /Switch folder/ }).click();

    const dialog = page.getByRole("dialog", { name: "Switch folder" });
    await expect(dialog).toBeVisible();
    // Must use .code-root-actions (never global .code-actions which hides controls at opacity: 0).
    await expect(dialog.locator(".code-actions")).toHaveCount(0);
    const actionsRow = dialog.locator(".code-root-actions");
    await expect(actionsRow).toBeVisible();

    const openFolderBtn = dialog.getByRole("button", { name: "Open folder", exact: true });
    const cloneRepoBtn = dialog.getByRole("button", { name: "Clone repository", exact: true });
    await expect(openFolderBtn).toBeVisible();
    await expect(cloneRepoBtn).toBeVisible();

    const opacities = await Promise.all(
      [actionsRow, openFolderBtn, cloneRepoBtn].map((locator) =>
        locator.evaluate((el) => Number.parseFloat(getComputedStyle(el).opacity)),
      ),
    );
    for (const opacity of opacities) {
      expect(opacity).toBeGreaterThan(0.9);
    }

    health.assertNoIdeNotFound();
    health.assertNoPageErrors();
  });
});
