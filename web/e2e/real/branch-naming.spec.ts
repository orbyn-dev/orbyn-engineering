import { expect, test, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { startProject, type Service } from "./service";

/** F25: a new worktree's branch name follows the naming mode over the real service and real Git, and the draft draws its naming line while the service names it. */

interface Listed {
  id: string;
  title: string;
  worktree: { path: string; branch: string } | null;
}

interface NamingSeen {
  shown: boolean;
  visible: boolean;
  text: string | null;
  role: string | null;
  busy: string | null;
  sendDisabled: boolean | null;
}

let service: Service;
let projectId = "";

const box = (page: Page) => page.getByRole("textbox", { name: /^Message/ });
const checkout = (page: Page) => page.locator(".composer-context");

/** The catalog defaults, so one test's naming mode cannot decide the next one's branch. */
const DEFAULTS = { branch_naming_mode: "static", branch_name_prefix: "feat", branch_name_instructions: "" } as const;

const preferences = (values: Record<string, unknown>) => service.api("PUT", "/api/preferences", { values });

/** A purpose atom, so each new worktree gets its own folder and branch base. */
const newPurpose = (lead: string) => `${lead}-${Date.now().toString(36)}`;

/**
 * Records the naming line as React inserts it: a fast create can finish before a locator poll sees
 * the line, while the service did draw it while its thread create was in flight.
 */
const watchNaming = (page: Page) =>
  page.evaluate(() => {
    const seen: NamingSeen = {
      shown: false,
      visible: false,
      text: null,
      role: null,
      busy: null,
      sendDisabled: null,
    };
    (window as unknown as { namingSeen: NamingSeen }).namingSeen = seen;
    const inspect = () => {
      const line = document.querySelector<HTMLElement>(".draft-naming");
      if (!line) return;
      const form = line.closest("form.composer");
      seen.shown = true;
      seen.visible = line.getBoundingClientRect().height > 0;
      seen.text = line.textContent;
      seen.role = line.getAttribute("role");
      seen.busy = form?.getAttribute("aria-busy") ?? null;
      seen.sendDisabled = form?.querySelector<HTMLButtonElement>('button.send-btn[type="submit"]')?.disabled ?? null;
    };
    new MutationObserver(inspect).observe(document.body, { childList: true, subtree: true });
    inspect();
  });

const namingSeen = (page: Page) =>
  page.evaluate(() => (window as unknown as { namingSeen: NamingSeen }).namingSeen);

const newWorktreeThread = async (
  page: Page,
  purpose: string,
  message: string,
  target: { service: Service; projectId: string } = { service, projectId },
) => {
  // Leave the last thread fully, so its own preference reads cannot answer for the draft's.
  if (page.url() !== "about:blank") await page.goto("about:blank");
  // The line waits for the mode the preference read answers, so submit only after that read.
  const read = page.waitForResponse((response) => {
    const url = new URL(response.url());
    return response.request().method() === "GET"
      && url.pathname === "/api/preferences"
      && url.searchParams.get("project_id") === target.projectId;
  });
  await page.goto(`${target.service.page}#/new/${target.projectId}`);
  await read;
  await expect(box(page)).toBeVisible();
  await checkout(page).getByRole("button", { name: /checkout|worktree/i }).click();
  await page.getByRole("menuitem", { name: "New worktree" }).click();
  await page.getByRole("textbox", { name: "Worktree purpose" }).fill(purpose);
  await box(page).fill(message);
  await watchNaming(page);
  await box(page).press("Enter");
  await expect(page).toHaveURL(/#\/threads\//);
  const id = decodeURIComponent(page.url().split("/threads/")[1] ?? "");
  return {
    thread: await target.service.api<Listed>("GET", `/api/threads/${id}`),
    naming: await namingSeen(page),
  };
};

/** The service's own Git repository has the ref, so the name is a real branch, not a reply field. */
const localBranch = (branch: string, repo = service.repo) =>
  execFileSync("git", ["-C", repo, "rev-parse", "--verify", `refs/heads/${branch}`], { encoding: "utf8" }).trim();

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ scenes: true }));
});
test.afterAll(() => service.stop());
test.beforeEach(async ({ page }) => {
  await preferences(DEFAULTS);
  await page.setViewportSize({ width: 1400, height: 900 });
});

test("static naming keeps the prefix and the purpose", async ({ page }) => {
  await preferences({ branch_naming_mode: "static", branch_name_prefix: "team" });
  const purpose = newPurpose("static-one");
  const { thread, naming } = await newWorktreeThread(page, purpose, "Static proof");
  expect(naming.shown).toBe(false);
  expect(naming.text).toBeNull();
  expect(thread.worktree?.branch).toBe(`team/${purpose}`);
  expect(localBranch(`team/${purpose}`)).not.toBe("");
});

test("semantic naming draws the naming line and uses the service's slug", async ({ page }) => {
  await preferences({ branch_naming_mode: "semantic" });
  const { thread, naming } = await newWorktreeThread(page, newPurpose("line-one"), "Ship the checkout flow");
  expect(naming).toMatchObject({
    shown: true,
    visible: true,
    text: "Naming the branch…",
    role: "status",
    busy: "true",
    sendDisabled: true,
  });
  expect(thread.worktree?.branch).toBe("feat/ship-the-checkout-flow");
  expect(localBranch("feat/ship-the-checkout-flow")).not.toBe("");
});

test("semantic naming slugs the draft's title and numbers a collision", async ({ page }) => {
  await preferences({ branch_naming_mode: "semantic" });
  const { thread: first } = await newWorktreeThread(page, newPurpose("login-one"), "Ship the login flow");
  expect(first.worktree?.branch).toBe("feat/ship-the-login-flow");
  const { thread: second } = await newWorktreeThread(page, newPurpose("login-two"), "Ship the login flow");
  expect(second.worktree?.branch).toBe("feat/ship-the-login-flow-2");
  expect(localBranch("feat/ship-the-login-flow")).not.toBe("");
  expect(localBranch("feat/ship-the-login-flow-2")).not.toBe("");
});

test("custom naming draws the line while the engine's one-shot names the branch and its collision keeps the purpose", async ({ page }) => {
  await preferences({
    branch_naming_mode: "custom",
    branch_name_instructions: "Use release/ and the issue number 42.",
  });
  // The protocol double answers every branch-name prompt with this name unless
  // ORBYN_FAKE_BRANCH_NAME overrides it (crates/orbynd/src/bin/orbyn_fake_engine/one_shot.rs).
  const { thread: first, naming: firstNaming } = await newWorktreeThread(page, newPurpose("custom-one"), "Rewrite the login");
  expect(firstNaming).toMatchObject({
    shown: true,
    visible: true,
    text: "Naming the branch…",
    role: "status",
    busy: "true",
    sendDisabled: true,
  });
  expect(first.worktree?.branch).toBe("release/rewrite-login");
  expect(localBranch("release/rewrite-login")).not.toBe("");

  // The same complete name is already a branch, so the second worktree keeps its purpose.
  const secondPurpose = newPurpose("custom-two");
  const { thread: second, naming: secondNaming } = await newWorktreeThread(page, secondPurpose, "Rewrite the login");
  expect(secondNaming.shown).toBe(true);
  expect(second.worktree?.branch).toBe(secondPurpose);
  expect(localBranch(secondPurpose)).not.toBe("");
});

test("a failed branch-name one-shot draws the line and keeps the purpose", async ({ page }) => {
  test.setTimeout(60_000);
  // A directory can never be the double's one-shot prompt file, so it exits before answering.
  // The service, not a mock, sees the one-shot fail and names the branch from the purpose.
  let failing: Awaited<ReturnType<typeof startProject>> | undefined;
  try {
    failing = await startProject({ fakeEngines: true, fakeOneShotFile: tmpdir() });
    await failing.service.api("PUT", "/api/preferences", {
      values: {
        branch_naming_mode: "custom",
        branch_name_prefix: "feat",
        branch_name_instructions: "Use release/.",
      },
    });
    const purpose = newPurpose("failed-shot");
    const { thread, naming } = await newWorktreeThread(page, purpose, "Rewrite the login", failing);
    expect(naming).toMatchObject({
      shown: true,
      visible: true,
      text: "Naming the branch…",
      role: "status",
      busy: "true",
      sendDisabled: true,
    });
    expect(thread.title).toBe("New thread");
    expect(thread.worktree?.branch).toBe(purpose);
    expect(localBranch(purpose, failing.service.repo)).not.toBe("");
    await expect(page.getByText("Naming the branch…")).toHaveCount(0);
    // The attempt was audited before it failed, so the one-shot was asked, not skipped.
    const audit = await failing.service.api<{ action: string; detail: { purpose?: string } }[]>("GET", "/api/audit?limit=100");
    expect(audit.some((row) => row.action === "engine.one_shot" && row.detail?.purpose === "branch_name")).toBe(true);
  } finally {
    if (failing) await failing.service.stop();
  }
});
