import { execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { expect, test, type Locator, type Page, type Response, type TestInfo } from "@playwright/test";
import { projectSettingsUrl, startProject, type Service } from "./service";
import { startForgejoStandIn, type ForgejoStandIn } from "./forgejo-standin";
import { LINEAR_STANDIN_TOKEN, startLinearStandIn, type LinearStandIn } from "./tracker-standin";

/**
 * R15, the Repository row of Settings › Source control › Issue trackers driven in a browser against the real service, as evidence for
 * the Designer's twelve `issue-tracker-repository-*` frames. A real `orbynd` with `ORBYN_ISSUES=1`, tokens in memory
 * (`ORBYN_E2E_MEMORY_CREDENTIALS=1`, no keychain), the connect route is the real one, and each tracker is a stand-in behind the debug-only
 * `ORBYN_E2E_TRACKER_ORIGIN_<X>` override (UNVERIFIED against a real tracker). No browser route is mocked: the lists the page draws are
 * the service's own answers, which come from the connection's stored scope and the origin remotes of the person's projects on the
 * connection's host (Forgejo), or from one `OrbynTeams` request (Linear). The remotes are changed with `git remote set-url`.
 *
 * Reached, one test per frame, each saving `${ORBYN_FRAME_EVIDENCE_DIR ?? "test-results/frame-evidence"}/<frame-id>.png` and adding a
 * `frame-compare` annotation with the frame's caption words next to the page's own words:
 *  - empty, set, choose, no-match, refused, none: Forgejo (two project remotes, or none for `none`).
 *  - choose-cut: Forgejo with 101 further projects (102 scopes, the service answers 100 and `truncated`).
 *  - loading, read-failed: Linear (its teams are the only list read from a tracker): the stand-in holds `OrbynTeams` unanswered for
 *    `loading`, and is stopped for `read-failed`.
 *
 * Not reachable on this build: `type-empty`, `type-typed`, `type-refused`. They are the text field a tracker whose service answers
 * `can_list: false` draws, and `tracker_scopes` (crates/orbyn-core/src/issues/scopes_read.rs) answers `can_list: true` for every
 * tracker; the frames say the same ("no tracker shows this variant yet"). The `choose` test asserts the field is absent and the answer
 * says `can_list: true`. Not covered: a real tracker, a real keychain.
 */

test.setTimeout(120_000);

const EVIDENCE = process.env.ORBYN_FRAME_EVIDENCE_DIR ?? "test-results/frame-evidence";
const WINDOW = { width: 1500, height: 1000 };
const HOST = "https://forge.example.test";
const MAIN = "acme/widgets";
const EXTRA = "acme/Gadgets";
const MAIN_REMOTE = `${HOST}/${MAIN}.git`;
const EXTRA_REMOTE = `${HOST}/${EXTRA}.git`;
const FOREIGN_REMOTE = "https://other.example.test/zed/zip.git";
const REFUSED_WORDS = "That scope is not part of this connection.";
const CUT_NOTE = "Showing the first 100. Type to narrow the list.";

interface Scopes {
  tracker: string;
  scopes: string[];
  can_list: boolean;
  truncated: boolean;
}
interface BindingRead {
  binding: { tracker: string; scope: string; connected: boolean } | null;
}

const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", ["-c", "user.name=Test", "-c", "user.email=test@example.com", ...args], { cwd, stdio: "ignore" });

/** A further project: a git folder beside the service's own, with an origin remote and one commit, registered by its path. */
async function addProject(service: Service, name: string, remote: string): Promise<void> {
  const folder = join(dirname(service.folder), name);
  execFileSync("git", ["init", "-q", "-b", "main", folder], { stdio: "ignore" });
  git(folder, "remote", "add", "origin", remote);
  git(folder, "commit", "--allow-empty", "-qm", "First");
  await service.api<{ id: string }>("POST", "/api/projects/add", { path: folder });
}
const folderOf = (service: Service, name: string) => join(dirname(service.folder), name);

const bindingPath = (projectId: string) => `/api/projects/${encodeURIComponent(projectId)}/issue-tracker`;
const readBinding = async (service: Service, projectId: string) => (await service.api<BindingRead>("GET", bindingPath(projectId))).binding;

/** The page's own request to one route, awaited. `match` narrows it (a search text, a method). */
const answered = (page: Page, method: string, path: string, match: (response: Response) => boolean = () => true): Promise<Response> =>
  page.waitForResponse((response) => response.request().method() === method && new URL(response.url()).pathname === path && match(response));
const searched = (text: string) => (response: Response) => new URL(response.url()).searchParams.get("search") === text;

/** Counts the page's own requests to one route from now on. */
function counter(page: Page, method: string, path: string): () => number {
  let count = 0;
  page.on("request", (request) => {
    if (request.method() === method && new URL(request.url()).pathname === path) count += 1;
  });
  return () => count;
}

/** The Repository row of one tracker, with the controls the frames draw. */
function rowOf(page: Page, tracker: string) {
  const row = page.locator(`.trk-repo[data-tracker="${tracker}"]`);
  return {
    row,
    none: row.locator(".trk-repo-none"),
    value: row.locator(".trk-repo-value"),
    choose: row.getByRole("button", { name: "Choose…", exact: true }),
    change: row.getByRole("button", { name: "Change…", exact: true }),
    remove: row.getByRole("button", { name: "Remove", exact: true }),
    save: row.getByRole("button", { name: "Save", exact: true }),
    cancel: row.getByRole("button", { name: "Cancel", exact: true }),
    retry: row.getByRole("button", { name: "Retry", exact: true }),
    filter: row.getByRole("searchbox", { name: "Filter repositories" }),
    list: row.getByRole("radiogroup", { name: "Repository" }),
    radios: row.getByRole("radio"),
    typed: row.getByRole("textbox", { name: "Repository" }),
  };
}

async function openSettings(page: Page, service: Service, projectId: string, tracker: string): Promise<ReturnType<typeof rowOf>> {
  await page.setViewportSize(WINDOW);
  await page.goto(await projectSettingsUrl(service, projectId, "source-control"));
  const parts = rowOf(page, tracker);
  await expect(parts.row).toBeVisible({ timeout: 30_000 });
  return parts;
}

/** One screenshot of the window for a frame, with the Repository row scrolled into view. */
async function evidence(page: Page, row: Locator, frame: string): Promise<void> {
  await row.scrollIntoViewIfNeeded();
  mkdirSync(EVIDENCE, { recursive: true });
  await page.screenshot({ path: join(EVIDENCE, `issue-tracker-repository-${frame}.png`) });
}

/** What the frame says next to what the page shows, for the lead to compare after the run. */
function compare(info: TestInfo, frame: string, says: string, shows: string): void {
  info.annotations.push({ type: "frame-compare", description: `issue-tracker-repository-${frame}: frame says ${says} / build shows ${shows}` });
}

const wordsOf = async (locator: Locator): Promise<string> => ((await locator.innerText()).replace(/\s+/g, " ").trim());

// Forgejo: two listed repositories, from the connection's stored scope and the second project's remote. -----------------------------------

test.describe("Forgejo Repository row", () => {
  let standIn: ForgejoStandIn;
  let service: Service;
  let projectId: string;

  test.beforeAll(async () => {
    standIn = await startForgejoStandIn({ scope: MAIN });
    ({ service, projectId } = await startProject({
      issues: true,
      env: { ORBYN_E2E_TRACKER_ORIGIN_FORGEJO: standIn.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
    }));
    git(service.repo, "remote", "add", "origin", MAIN_REMOTE);
    await addProject(service, "extra-project", EXTRA_REMOTE);
  });
  test.afterAll(async () => {
    await service?.stop();
    await standIn?.stop();
  });

  const connect = (scope: string | null) =>
    service.api("POST", "/api/issues/trackers/forgejo/connect", { host: HOST, token: standIn.token, ...(scope === null ? {} : { scope }) });

  // Every test starts connected with the stored scope, both remotes on the host and no binding.
  test.beforeEach(async () => {
    git(service.repo, "remote", "set-url", "origin", MAIN_REMOTE);
    git(folderOf(service, "extra-project"), "remote", "set-url", "origin", EXTRA_REMOTE);
    await connect(MAIN);
    await service.api("POST", bindingPath(projectId), { tracker: null });
  });

  test("empty: Repository, None chosen, Choose…, and the reason New issue is off; no row for GitHub or an unconnected tracker", async ({ page }, info) => {
    const repo = await openSettings(page, service, projectId, "forgejo");
    await expect(repo.row.locator(".sub").first()).toHaveText("Repository");
    await expect(repo.none).toHaveText("None chosen");
    await expect(repo.row).toContainText("New issue stays off until a repository is chosen.");
    await expect(repo.choose).toBeEnabled();
    await expect(repo.change).toHaveCount(0);
    await expect(repo.remove).toHaveCount(0);
    // Only the connected token tracker has the row: GitHub (its scope comes from the remote) and the three not connected have none.
    await expect(page.locator(".trk-repo")).toHaveCount(1);
    expect(await readBinding(service, projectId)).toBeNull();
    await evidence(page, repo.row, "empty");
    compare(info, "empty", "Repository / None chosen / Choose… / New issue stays off until a repository is chosen.", await wordsOf(repo.row));
  });

  test("set: choosing one writes one bind, then the row shows it with Change… and Remove; Change… preselects it with Save off; Remove unbinds with a 204", async ({ page }, info) => {
    const repo = await openSettings(page, service, projectId, "forgejo");
    const binds = counter(page, "POST", bindingPath(projectId));
    await repo.choose.click();
    await expect(repo.radios).toHaveCount(2);
    await repo.row.getByRole("radio", { name: MAIN, exact: true }).check();
    await expect(repo.save).toBeEnabled();
    const written = answered(page, "POST", bindingPath(projectId));
    await repo.save.click();
    const bind = await written;
    expect(bind.status()).toBe(200);
    expect(bind.request().postDataJSON()).toMatchObject({ tracker: "forgejo", scope: MAIN });
    await expect(repo.value).toHaveText(MAIN);
    await expect(repo.change).toBeVisible();
    await expect(repo.remove).toBeVisible();
    await expect(repo.choose).toHaveCount(0);
    await expect(repo.row).not.toContainText("New issue stays off");
    expect(binds()).toBe(1);
    expect(await readBinding(service, projectId)).toMatchObject({ tracker: "forgejo", scope: MAIN, connected: true });
    await evidence(page, repo.row, "set");
    compare(info, "set", "Repository / group/app / Change… / Remove", await wordsOf(repo.row));

    // Change… reopens the list on the bound one, with Save off until the pick changes.
    await repo.change.click();
    await expect(repo.row.getByRole("radio", { name: MAIN, exact: true })).toBeChecked();
    await expect(repo.save).toBeDisabled();
    await repo.row.getByRole("radio", { name: EXTRA, exact: true }).check();
    await expect(repo.save).toBeEnabled();
    await repo.cancel.click();
    await expect(repo.value).toHaveText(MAIN);
    expect(binds()).toBe(1);

    // Remove unbinds: the service answers 204, and the row is None chosen again.
    const removed = answered(page, "POST", bindingPath(projectId));
    await repo.remove.click();
    const unbind = await removed;
    expect(unbind.status()).toBe(204);
    expect(unbind.request().postDataJSON()).toEqual({ tracker: null });
    await expect(repo.none).toHaveText("None chosen");
    expect(await readBinding(service, projectId)).toBeNull();
  });

  test("choose: the list is the connection's repositories, one pick, Save is off until the pick changes; Cancel writes nothing", async ({ page }, info) => {
    const repo = await openSettings(page, service, projectId, "forgejo");
    const binds = counter(page, "POST", bindingPath(projectId));
    const read = answered(page, "GET", "/api/issues/trackers/forgejo/scopes");
    await repo.choose.click();
    const scopes = (await (await read).json()) as Scopes;
    // The service lists the stored scope and the second project's remote, and says it can list: no text field is drawn.
    expect(scopes).toMatchObject({ tracker: "forgejo", can_list: true, truncated: false });
    expect([...scopes.scopes].sort()).toEqual([EXTRA, MAIN].sort());
    await expect(repo.filter).toBeVisible();
    await expect(repo.list).toBeVisible();
    await expect(repo.radios).toHaveCount(2);
    await expect(repo.row.getByRole("radio", { name: MAIN, exact: true })).not.toBeChecked();
    await expect(repo.row.getByRole("radio", { name: EXTRA, exact: true })).not.toBeChecked();
    await expect(repo.typed).toHaveCount(0);
    await expect(repo.save).toBeDisabled();
    await expect(repo.cancel).toBeEnabled();
    // The editor replaces the value and the buttons while it is open.
    await expect(repo.none).toHaveCount(0);
    await expect(repo.choose).toHaveCount(0);
    await expect(repo.row).not.toContainText(CUT_NOTE);
    await evidence(page, repo.row, "choose");
    compare(info, "choose", "Repository / Filter repositories / three repositories / Cancel / Save", await wordsOf(repo.row));

    await repo.row.getByRole("radio", { name: EXTRA, exact: true }).check();
    await expect(repo.save).toBeEnabled();
    // The filter narrows the list through the same read (search=).
    const narrowed = answered(page, "GET", "/api/issues/trackers/forgejo/scopes", searched("gadg"));
    await repo.filter.fill("gadg");
    expect(((await (await narrowed).json()) as Scopes).scopes).toEqual([EXTRA]);
    await expect(repo.radios).toHaveCount(1);
    await repo.cancel.click();
    await expect(repo.none).toHaveText("None chosen");
    expect(binds()).toBe(0);
    expect(await readBinding(service, projectId)).toBeNull();
  });

  test("no-match: a filter that finds nothing keeps its text, says No repository matches. and Save is off", async ({ page }, info) => {
    const repo = await openSettings(page, service, projectId, "forgejo");
    await repo.choose.click();
    await expect(repo.radios).toHaveCount(2);
    const read = answered(page, "GET", "/api/issues/trackers/forgejo/scopes", searched("zzz"));
    await repo.filter.fill("zzz");
    const none = await read;
    expect(none.status()).toBe(200);
    expect(await none.json()).toMatchObject({ scopes: [], can_list: true, truncated: false });
    await expect(repo.row.getByText("No repository matches.", { exact: true })).toBeVisible();
    await expect(repo.filter).toHaveValue("zzz");
    await expect(repo.radios).toHaveCount(0);
    await expect(repo.save).toBeDisabled();
    await expect(repo.cancel).toBeEnabled();
    await evidence(page, repo.row, "no-match");
    compare(info, "no-match", "Repository / zzz / No repository matches. / Cancel / Save", await wordsOf(repo.row));
  });

  test("none: a connection with no repository says No repository to choose from. with the filter drawn and Save off", async ({ page }, info) => {
    // No stored scope and no project remote on the connection's host: the service lists nothing.
    await connect(null);
    git(service.repo, "remote", "set-url", "origin", FOREIGN_REMOTE);
    git(folderOf(service, "extra-project"), "remote", "set-url", "origin", FOREIGN_REMOTE);
    const repo = await openSettings(page, service, projectId, "forgejo");
    const read = answered(page, "GET", "/api/issues/trackers/forgejo/scopes");
    await repo.choose.click();
    expect(await (await read).json()).toMatchObject({ tracker: "forgejo", scopes: [], can_list: true, truncated: false });
    await expect(repo.row.getByText("No repository to choose from.", { exact: true })).toBeVisible();
    await expect(repo.filter).toBeVisible();
    await expect(repo.filter).toHaveValue("");
    await expect(repo.radios).toHaveCount(0);
    await expect(repo.save).toBeDisabled();
    await expect(repo.cancel).toBeEnabled();
    await evidence(page, repo.row, "none");
    compare(info, "none", "Repository / Filter repositories / No repository to choose from. / Cancel / Save", await wordsOf(repo.row));
  });

  test("refused: the service refuses a pick that left the list, the editor stays open on it and says nothing changed", async ({ page }, info) => {
    const repo = await openSettings(page, service, projectId, "forgejo");
    await repo.choose.click();
    await expect(repo.radios).toHaveCount(2);
    await repo.row.getByRole("radio", { name: EXTRA, exact: true }).check();
    await expect(repo.save).toBeEnabled();
    // The second project's remote moves off the connection's host after the list was read: the pick is no longer one of its scopes.
    git(folderOf(service, "extra-project"), "remote", "set-url", "origin", FOREIGN_REMOTE);
    const written = answered(page, "POST", bindingPath(projectId));
    await repo.save.click();
    const bind = await written;
    expect(bind.status()).toBe(400);
    expect(await bind.json()).toMatchObject({ code: "invalid_input", message: REFUSED_WORDS });
    const said = repo.row.locator(".field-error");
    await expect(said).toHaveText(`${REFUSED_WORDS} Nothing changed.`);
    await expect(said).toHaveAttribute("role", "alert");
    // The list stays open on the pick; nothing was bound.
    await expect(repo.list).toBeVisible();
    await expect(repo.row.getByRole("radio", { name: EXTRA, exact: true })).toBeChecked();
    await expect(repo.save).toBeEnabled();
    await expect(repo.cancel).toBeEnabled();
    expect(await readBinding(service, projectId)).toBeNull();
    await evidence(page, repo.row, "refused");
    compare(info, "refused", `Repository / list / ${REFUSED_WORDS} Nothing changed. / Cancel / Save`, await wordsOf(repo.row));
  });
});

// Forgejo past the cap: 102 scopes, the service answers the first 100 and says so. ---------------------------------------------------

test.describe("Forgejo Repository row, list cut short", () => {
  const MORE = 101;
  const name = (index: number) => `acme/repo-${String(index).padStart(3, "0")}`;
  let standIn: ForgejoStandIn;
  let service: Service;
  let projectId: string;

  test.beforeAll(async () => {
    test.setTimeout(240_000);
    standIn = await startForgejoStandIn({ scope: MAIN });
    ({ service, projectId } = await startProject({
      issues: true,
      env: { ORBYN_E2E_TRACKER_ORIGIN_FORGEJO: standIn.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
    }));
    git(service.repo, "remote", "add", "origin", MAIN_REMOTE);
    // Added in small batches so the service is not asked for everything at once.
    for (let start = 1; start <= MORE; start += 10) {
      const batch = Array.from({ length: Math.min(10, MORE - start + 1) }, (_, offset) => start + offset);
      await Promise.all(batch.map((index) => addProject(service, `more-${index}`, `${HOST}/${name(index)}.git`)));
    }
    await service.api("POST", "/api/issues/trackers/forgejo/connect", { host: HOST, token: standIn.token });
  });
  test.afterAll(async () => {
    await service?.stop();
    await standIn?.stop();
  });
  test.beforeEach(() => service.api("POST", bindingPath(projectId), { tracker: null }));

  test("choose-cut: 100 repositories and a quiet line say the list is cut; the filter (at most 64 characters) reaches one that was cut", async ({ page }, info) => {
    test.setTimeout(180_000);
    const repo = await openSettings(page, service, projectId, "forgejo");
    const read = answered(page, "GET", "/api/issues/trackers/forgejo/scopes");
    await repo.choose.click();
    const first = (await (await read).json()) as Scopes;
    expect(first).toMatchObject({ can_list: true, truncated: true });
    expect(first.scopes).toHaveLength(100);
    await expect(repo.radios).toHaveCount(100);
    const note = repo.row.getByText(CUT_NOTE, { exact: true });
    await expect(note).toBeVisible();
    await expect(repo.filter).toHaveAttribute("maxlength", "64");
    await expect(repo.save).toBeDisabled();
    await note.scrollIntoViewIfNeeded();
    mkdirSync(EVIDENCE, { recursive: true });
    await page.screenshot({ path: join(EVIDENCE, "issue-tracker-repository-choose-cut.png") });
    compare(info, "choose-cut", `Repository / Filter repositories / repositories / ${CUT_NOTE} / Cancel / Save`, `${first.scopes.length} radios, then: ${await wordsOf(note)}`);

    // The two the first answer left out are reachable by typing, and the pick binds.
    const everything = [...Array.from({ length: MORE }, (_, index) => name(index + 1)), MAIN];
    const listed = new Set(first.scopes);
    const hidden = everything.filter((scope) => !listed.has(scope));
    expect(hidden).toHaveLength(2);
    const missing = hidden[0] ?? "";
    const narrowed = answered(page, "GET", "/api/issues/trackers/forgejo/scopes", searched(missing));
    await repo.filter.fill(missing);
    expect(((await (await narrowed).json()) as Scopes).scopes).toEqual([missing]);
    await expect(repo.radios).toHaveCount(1);
    await expect(note).toHaveCount(0);
    await repo.row.getByRole("radio", { name: missing, exact: true }).check();
    const written = answered(page, "POST", bindingPath(projectId));
    await repo.save.click();
    expect((await written).status()).toBe(200);
    await expect(repo.value).toHaveText(missing);
    expect(await readBinding(service, projectId)).toMatchObject({ scope: missing, connected: true });
  });
});

// Linear: the teams are the one list read from a tracker, so it can be slow or fail. ---------------------------------------------------

test.describe("Linear Repository row", () => {
  let linear: LinearStandIn;
  let service: Service;
  let projectId: string;

  test.beforeAll(async () => {
    linear = await startLinearStandIn();
    ({ service, projectId } = await startProject({
      issues: true,
      env: { ORBYN_E2E_TRACKER_ORIGIN_LINEAR: linear.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
    }));
  });
  test.afterAll(async () => {
    await service?.stop();
    await linear?.stop();
  });
  // A fresh connection with no stored team and no binding: connecting also drops the service's cached teams.
  test.beforeEach(async () => {
    await service.api("POST", "/api/issues/trackers/linear/connect", { token: LINEAR_STANDIN_TOKEN });
    await service.api("POST", bindingPath(projectId), { tracker: null });
  });

  test("loading: one quiet Loading repositories… line, no filter and no rows yet, Save off, and Cancel works", async ({ page }, info) => {
    const release = linear.holdOperation("OrbynTeams");
    try {
      const repo = await openSettings(page, service, projectId, "linear");
      await repo.choose.click();
      await expect.poll(() => linear.requests.filter((request) => request.operation === "OrbynTeams").length).toBeGreaterThan(0);
      const status = repo.row.getByRole("status");
      await expect(status).toHaveText("Loading repositories…");
      await expect(repo.filter).toHaveCount(0);
      await expect(repo.radios).toHaveCount(0);
      await expect(repo.save).toBeDisabled();
      await expect(repo.cancel).toBeEnabled();
      await expect(repo.none).toHaveCount(0);
      await expect(repo.choose).toHaveCount(0);
      await evidence(page, repo.row, "loading");
      compare(info, "loading", "Repository / Loading repositories… / Cancel / Save", await wordsOf(repo.row));

      // Cancel leaves the editor and the row is None chosen again.
      await repo.cancel.click();
      await expect(repo.none).toHaveText("None chosen");
      await expect(repo.choose).toBeVisible();
    } finally {
      release();
      // The held read is still the service's to finish: wait until the service answers the teams, so a late read cannot fill the
      // scope cache for the next test's connection.
      await expect.poll(async () => (await service.api<{ scopes?: string[] }>("GET", "/api/issues/trackers/linear/scopes")).scopes?.length ?? 0).toBeGreaterThan(0);
    }
  });

  test("loading ends: once Linear answers the teams are the list and the loading line is gone", async ({ page }) => {
    const release = linear.holdOperation("OrbynTeams");
    try {
      const repo = await openSettings(page, service, projectId, "linear");
      await repo.choose.click();
      await expect(repo.row.getByRole("status")).toHaveText("Loading repositories…");
      release();
      await expect(repo.row.getByRole("status")).toHaveCount(0);
      await expect(repo.filter).toBeVisible();
      await expect(repo.radios.first()).toBeVisible();
      await expect(repo.save).toBeDisabled();
    } finally {
      release();
    }
  });

  test("read-failed: a tracker that does not answer reads Couldn’t read the repositories. with the service's words and Retry; Save is off and the editor stays open", async ({ page }, info) => {
    // Its own stack: the stand-in is stopped, which no other test could survive.
    const gone = await startLinearStandIn();
    const own = await startProject({
      issues: true,
      env: { ORBYN_E2E_TRACKER_ORIGIN_LINEAR: gone.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
    });
    try {
      await own.service.api("POST", "/api/issues/trackers/linear/connect", { token: LINEAR_STANDIN_TOKEN });
      await gone.stop();
      const repo = await openSettings(page, own.service, own.projectId, "linear");
      const read = answered(page, "GET", "/api/issues/trackers/linear/scopes");
      await repo.choose.click();
      const failed = await read;
      expect(failed.status()).toBeGreaterThanOrEqual(400);
      const sentence = ((await failed.json()) as { message?: string }).message ?? "";
      expect(sentence).not.toBe("");
      expect(sentence).not.toContain(LINEAR_STANDIN_TOKEN);

      const alert = repo.row.getByRole("alert");
      await expect(alert).toContainText("Couldn’t read the repositories.");
      await expect(alert).toContainText(sentence);
      await expect(repo.retry).toBeVisible();
      await expect(repo.save).toBeDisabled();
      await expect(repo.cancel).toBeEnabled();
      await expect(repo.filter).toHaveCount(0);
      await expect(repo.radios).toHaveCount(0);
      await evidence(page, repo.row, "read-failed");
      compare(info, "read-failed", "Repository / Couldn’t read the repositories. The tracker did not answer. / Retry / Cancel / Save", await wordsOf(repo.row));

      // Retry reads again (it fails again: Linear is still gone), and the editor is still open.
      const reads = counter(page, "GET", "/api/issues/trackers/linear/scopes");
      const again = answered(page, "GET", "/api/issues/trackers/linear/scopes");
      await repo.retry.click();
      expect((await again).status()).toBeGreaterThanOrEqual(400);
      expect(reads()).toBe(1);
      await expect(alert).toContainText("Couldn’t read the repositories.");
      await expect(repo.save).toBeDisabled();
      expect(await readBinding(own.service, own.projectId)).toBeNull();
    } finally {
      await own.service.stop();
      await gone.stop();
    }
  });
});
