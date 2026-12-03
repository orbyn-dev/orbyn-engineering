import { expect, test, type Locator, type Page, type Request, type Response } from "@playwright/test";
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { desktopPerson } from "./desktop-person";
import { openExplorer, startProject, type Service } from "./service";

/**
 * The explorer's drag-move (#2125) against a real orbynd and a real Git checkout. The desktop bridge supplies
 * this launch's person key, so the sidebar's rows can start a move drag.
 *
 * Covered:
 * - a file dragged onto a folder row sends one POST /api/threads/{id}/files/mutate with
 *   {action:"move",path:"<file>",destination:"<folder>/<file>"}; it answers 204, the file is gone from its old
 *   place and present in the folder with its content, and the tree draws it under the unfolded folder;
 * - a file dragged onto the current worktree/root row moves back to the root (destination is the bare name),
 *   checked on disk;
 * - a refused move where a same-named file is already in the target folder: one move is sent, the service
 *   answers 400 {code:"invalid_input",message:"The destination already exists."}, the toast reads
 *   "Couldn’t move it. The destination already exists.", and both files keep their contents;
 * - a folder dragged onto its own parent and onto itself sends no mutate request at all (requests are
 *   counted), and the checkout is unchanged;
 * - a folder holding 20,001 files, written for real on disk, dragged onto another folder: one move is sent, the
 *   service answers 400 {code:"invalid_input",message:"This folder is too large to move here."}, the toast
 *   reads "Couldn’t move it. This folder is too large to move here.", and the folder stays where it was.
 *
 * Each drag starts with locator.dragTo for a native HTML5 drag in Chromium. If dragTo does not fire the
 * dragstart/drop pair — Chromium suppresses drop on a target the page refuses, which is exactly the
 * parent/itself case — the helper dispatches dragstart, dragenter, dragover, drop and dragend with one
 * shared DataTransfer from the page, so the app's own handlers run either way.
 *
 * Not covered: tab retargeting after a move, the mention drag, touch pointers (which never start a move),
 * Escape cancellation, the drag image and reduced motion, another checkout or repository, the rename
 * field's typed-path move, and any other service refusal. Tests run serially and share the checkout: the
 * first test leaves README.md inside docs, and the second moves docs/one.md back to the root.
 */
test.describe.configure({ mode: "serial" });

let service: Service;
let threadId = "";
let personKey = "";

const treeOf = (page: Page) => page.getByRole("tree", { name: "Projects, worktrees and files" });
const quoted = (name: string) => name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const named = (name: string) => new RegExp(`^${quoted(name)}`);
const projectPath = (...parts: string[]) => join(service.repo, ...parts);
const mutatePath = () => `/api/threads/${threadId}/files/mutate`;

function waitForMutate(page: Page): Promise<Response> {
  return page.waitForResponse(
    (response) => response.request().method() === "POST" && new URL(response.url()).pathname === mutatePath(),
  );
}

/** Sends one action from the UI and reads back its body, person key and response. */
async function sendMutate(page: Page, action: unknown, trigger: () => Promise<void>): Promise<Response> {
  const answer = waitForMutate(page);
  await trigger();
  const response = await answer;
  expect(response.request().postDataJSON()).toEqual(action);
  expect((await response.request().allHeaders())["x-orbyn-person"]).toBe(personKey);
  return response;
}

/** Counts the mutate requests a block of UI starts, so a drop that must send nothing can prove it. */
function recordMutates(page: Page): { sent: string[]; stop: () => void } {
  const sent: string[] = [];
  const record = (request: Request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname === mutatePath()) sent.push(request.url());
  };
  page.on("request", record);
  return { sent, stop: () => page.off("request", record) };
}

const dataKeyOf = async (row: Locator): Promise<string> => {
  const key = await row.getAttribute("data-key");
  if (!key) throw new Error("A drag row needs a data-key.");
  return key;
};

interface DragProbe {
  start: number;
  drop: number;
}

type ProbeWindow = Window & { __explorerDragProbe?: DragProbe; __explorerDragProbeInstalled?: boolean };

/** Starts counting this drag's native events, so the helper can tell whether dragTo actually dragged. */
async function resetDragProbe(page: Page): Promise<void> {
  await page.evaluate(() => {
    const host = window as ProbeWindow;
    host.__explorerDragProbe = { start: 0, drop: 0 };
    if (host.__explorerDragProbeInstalled) return;
    host.__explorerDragProbeInstalled = true;
    document.addEventListener("dragstart", () => { host.__explorerDragProbe!.start += 1; }, true);
    document.addEventListener("drop", () => { host.__explorerDragProbe!.drop += 1; }, true);
  });
}

/**
 * One row-to-row move drag. locator.dragTo does the native HTML5 drag first; when Chromium does not fire both
 * the dragstart and the drop (a target the page refuses suppresses the drop), the same event sequence goes
 * through one shared DataTransfer from inside the page.
 */
async function dragRow(page: Page, source: Locator, target: Locator): Promise<void> {
  await source.scrollIntoViewIfNeeded();
  await target.scrollIntoViewIfNeeded();
  // Read before the attempt: a mouseup on the target can unfold it and add a row with the same name.
  const fromKey = await dataKeyOf(source);
  const ontoKey = await dataKeyOf(target);
  await resetDragProbe(page);
  try {
    await source.dragTo(target);
  } catch {
    // The fallback below sends the same drag; an attempt that cannot start is not itself the assertion.
  }
  const native = await page.evaluate(() => {
    const probe = (window as ProbeWindow).__explorerDragProbe;
    return probe !== undefined && probe.start > 0 && probe.drop > 0;
  });
  if (native) return;

  await page.evaluate(({ fromKey, ontoKey }) => {
    const rowFor = (key: string) => [...document.querySelectorAll<HTMLElement>("[data-key]")].find((row) => row.dataset.key === key);
    const from = rowFor(fromKey);
    const onto = rowFor(ontoKey);
    if (!from || !onto) throw new Error("Both ends of the drag must still be on the page.");
    const data = new DataTransfer();
    // A constructed transfer has no browser drag image; the image is not what this spec covers.
    Object.defineProperty(data, "setDragImage", { value: () => undefined });
    const send = (element: Element, type: string) => {
      element.dispatchEvent(new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer: data }));
    };
    send(from, "dragstart");
    send(onto, "dragenter");
    send(onto, "dragover");
    send(onto, "drop");
    send(from, "dragend");
  }, { fromKey, ontoKey });
}

test.beforeAll(async () => {
  const started = await startProject({ fakeEngines: true, parentStdin: true });
  service = started.service;
  personKey = service.personKey ?? "";
  if (!personKey) throw new Error("The desktop fixture did not receive a person key.");

  // Seeded before the page opens. A thread with no worktree runs in the project folder itself.
  writeFileSync(projectPath("README.md"), "# Explorer drag moves\n");
  mkdirSync(projectPath("docs"));
  writeFileSync(projectPath("docs", "one.md"), "first\n");
  writeFileSync(projectPath("docs", "two.md"), "second\n");
  // The root file and the target folder's file share a name, so the move into docs is refused.
  writeFileSync(projectPath("blocked.txt"), "source stays\n");
  writeFileSync(projectPath("docs", "blocked.txt"), "target stays\n");

  const made = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: started.projectId,
    engine: started.engines[0]?.id ?? "codex",
    title: "Explorer drag moves",
    model: null,
    worktree: null,
    skill_profile: null,
  });
  threadId = made.id;
});
test.afterAll(() => service.stop());

test.beforeEach(async ({ page }) => {
  test.setTimeout(60_000);
  await page.setViewportSize({ width: 1400, height: 900 });
  await desktopPerson(page, personKey);
  await page.goto(`${service.page}#/threads/${threadId}`);
  const tree = await openExplorer(page);
  const docs = tree.getByRole("treeitem", { name: "docs", exact: true });
  await expect(docs).toBeVisible();
  // A folder of the open thread's own checkout becomes draggable once the thread and its person key are ready.
  await expect(docs).toHaveAttribute("draggable", "true");
});

test("a file dragged onto a folder sends one move and lands under the unfolded folder", async ({ page }) => {
  const tree = treeOf(page);
  const readme = tree.getByRole("treeitem", { name: named("README.md") });
  await expect(readme).toBeVisible();
  const docs = tree.getByRole("treeitem", { name: "docs", exact: true });
  await expect(docs).toHaveAttribute("aria-expanded", "false");
  const docsKey = await dataKeyOf(docs);

  const response = await sendMutate(
    page,
    { action: "move", path: "README.md", destination: "docs/README.md" },
    () => dragRow(page, readme, docs),
  );

  expect(response.status()).toBe(204);
  expect(existsSync(projectPath("README.md"))).toBe(false);
  expect(readFileSync(projectPath("docs", "README.md"), "utf8")).toBe("# Explorer drag moves\n");
  await expect(docs).toHaveAttribute("aria-expanded", "true");
  // The row now lives under docs: its key says so, and it is drawn one level below the folder.
  const moved = page.locator(`[data-key="${docsKey.replace(/^d:/, "f:")}/README.md"]`);
  await expect(moved).toHaveAttribute("role", "treeitem");
  await expect(moved).toBeVisible();
  expect(Number(await moved.getAttribute("aria-level"))).toBe(Number(await docs.getAttribute("aria-level")) + 1);
  // README.md was committed, so Git still lists the old path: it is drawn deleted (struck through, marked D),
  // not gone, until the move is committed.
  const rootKey = docsKey.replace(/^d:/, "f:").replace(/:docs$/, "");
  await expect(page.locator(`[data-key="${rootKey}:README.md"]`)).toHaveClass(/xg-d/);
});

test("a file dragged onto the current worktree row moves to the root with the bare name", async ({ page }) => {
  const tree = treeOf(page);
  const docs = tree.getByRole("treeitem", { name: "docs", exact: true });
  await docs.click();
  const one = tree.getByRole("treeitem", { name: named("one.md") });
  await expect(one).toBeVisible();
  const docsKey = await dataKeyOf(docs);
  const root = tree.getByRole("treeitem", { name: named("main") });
  const rootKey = await dataKeyOf(root);
  expect(rootKey.startsWith("w:")).toBe(true);

  const response = await sendMutate(
    page,
    { action: "move", path: "docs/one.md", destination: "one.md" },
    () => dragRow(page, one, root),
  );

  expect(response.status()).toBe(204);
  expect(existsSync(projectPath("docs", "one.md"))).toBe(false);
  expect(readFileSync(projectPath("one.md"), "utf8")).toBe("first\n");
  const moved = page.locator(`[data-key="${rootKey.replace(/^w:/, "f:")}:one.md"]`);
  await expect(moved).toHaveAttribute("role", "treeitem");
  await expect(moved).toBeVisible();
  await expect(page.locator(`[data-key="${docsKey.replace(/^d:/, "f:")}/one.md"]`)).toHaveCount(0);
});

test("a move onto an occupied name is refused with a toast and moves nothing", async ({ page }) => {
  const tree = treeOf(page);
  const source = tree.getByRole("treeitem", { name: named("blocked.txt") });
  await expect(source).toBeVisible();
  const docs = tree.getByRole("treeitem", { name: "docs", exact: true });
  await expect(docs).toHaveAttribute("aria-expanded", "false");
  const mutates = recordMutates(page);
  try {
    const refused = await sendMutate(
      page,
      { action: "move", path: "blocked.txt", destination: "docs/blocked.txt" },
      () => dragRow(page, source, docs),
    );

    expect(refused.status()).toBe(400);
    expect(await refused.json()).toMatchObject({ code: "invalid_input", message: "The destination already exists." });
    await expect(
      page.getByRole("status").filter({ hasText: "Couldn’t move it. The destination already exists." }),
    ).toBeVisible();
    expect(mutates.sent).toHaveLength(1);
  } finally {
    mutates.stop();
  }
  expect(readFileSync(projectPath("blocked.txt"), "utf8")).toBe("source stays\n");
  expect(readFileSync(projectPath("docs", "blocked.txt"), "utf8")).toBe("target stays\n");
});

test("a folder dragged onto its parent or itself sends nothing and leaves the checkout alone", async ({ page }) => {
  const tree = treeOf(page);
  const docs = tree.getByRole("treeitem", { name: "docs", exact: true });
  const root = tree.getByRole("treeitem", { name: named("main") });
  const docsBefore = readdirSync(projectPath("docs")).sort();
  const blockedBefore = readFileSync(projectPath("blocked.txt"), "utf8");
  const mutates = recordMutates(page);
  try {
    // Its own parent: the folder that already holds it.
    await dragRow(page, docs, root);
    await page.waitForTimeout(500);
    expect(mutates.sent).toHaveLength(0);
    // Itself: a folder cannot move into itself.
    await dragRow(page, docs, docs);
    await page.waitForTimeout(500);
    expect(mutates.sent).toHaveLength(0);
  } finally {
    mutates.stop();
  }

  expect(readdirSync(projectPath("docs")).sort()).toEqual(docsBefore);
  expect(readFileSync(projectPath("docs", "two.md"), "utf8")).toBe("second\n");
  expect(readFileSync(projectPath("docs", "blocked.txt"), "utf8")).toBe("target stays\n");
  expect(readFileSync(projectPath("blocked.txt"), "utf8")).toBe(blockedBefore);
  await expect(docs).toBeVisible();
});

test("a folder over the 20,000-entry limit is refused with the service's sentence and stays", async ({ page }) => {
  test.setTimeout(120_000);
  const big = projectPath("big");
  mkdirSync(big);
  for (let n = 0; n <= 20_000; n += 1) writeFileSync(join(big, `f${n}.txt`), "");
  await page.reload();
  const tree = await openExplorer(page);
  const source = tree.getByRole("treeitem", { name: "big", exact: true });
  await expect(source).toBeVisible();
  const docs = tree.getByRole("treeitem", { name: "docs", exact: true });
  const mutates = recordMutates(page);
  try {
    const refused = await sendMutate(
      page,
      { action: "move", path: "big", destination: "docs/big" },
      () => dragRow(page, source, docs),
    );

    expect(refused.status()).toBe(400);
    expect(await refused.json()).toMatchObject({ code: "invalid_input", message: "This folder is too large to move here." });
    await expect(
      page.getByRole("status").filter({ hasText: "Couldn’t move it. This folder is too large to move here." }),
    ).toBeVisible();
    expect(mutates.sent).toHaveLength(1);
  } finally {
    mutates.stop();
  }
  expect(existsSync(join(big, "f20000.txt"))).toBe(true);
  expect(existsSync(projectPath("docs", "big"))).toBe(false);
  expect(readdirSync(big)).toHaveLength(20_001);
});
