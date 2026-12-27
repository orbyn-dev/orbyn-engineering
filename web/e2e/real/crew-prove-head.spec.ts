import { execFileSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { expect, test } from "@playwright/test";
import { createForge, type ForgeStandIn } from "./crew-forge-stand-in";
import { libraryReady, startService, type Service } from "./service";

/**
 * #2805 (`runpage-stale`): proving a passed Crew task's checks on its pull request's new head against the real `orbynd`
 * service, a real browser, `crew-forge-stand-in.ts`, and a fake Claude worker on macOS or Linux.
 *
 * Crew workers need macOS sandbox-exec or Linux Landlock/bwrap, so this spec skips on unsupported platforms.
 */

const WINDOW = { width: 1500, height: 1000 };
const PAGE_READY = 30_000;

test.skip(process.platform !== "darwin" && process.platform !== "linux", "Crew workers run on macOS and Linux only (Windows and other platforms refuse them).");

const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

const short = (sha: string) => sha.slice(0, 7).toLowerCase();

interface Check {
  id: string;
  kind: "command";
  params: Record<string, string>;
  proves: string;
}

interface StandInPull {
  number: number;
  source: string;
  target: string;
  head: string;
  merged?: boolean;
}

interface StandInState {
  next: number;
  pulls: StandInPull[];
}

interface Harness {
  root: string;
  project: string;
  forge: ForgeStandIn;
  service: Service;
  projectId: string;
  leadThread: string;
  statePath: string;
  setCiPending(pending: boolean): void;
  cleanup(): Promise<void>;
}

/**
 * Wraps `crew-forge-stand-in.ts`'s `gh` so:
 * - `check-runs` can answer `in_progress` while creating a PR, leaving it open rather than merging immediately;
 * - `pr view`, `pr checks`, `pr list`, `api graphql`, `api .../files`, `auth status`, and `--version` answer what the
 *   Pull Request page (`PullDetail` + `RunTab`) reads when opening `#/pulls/<project>/<number>?run=1`.
 * Every other `gh` call (`pr create`, `pr merge`, `repos/o/r/pulls/...`, `repos/o/r/commits/...`) delegates to `forge.bin/gh`.
 */
function wrapForgeGh(root: string, forge: ForgeStandIn) {
  const wrapBin = join(root, "wrap-bin");
  const pendingFlag = join(root, "gh-ci-pending");
  const statePath = join(dirname(forge.log), "gh-state.json");
  const realGh = join(forge.bin, "gh");
  mkdirSync(wrapBin, { recursive: true });

  const ghScript = `#!${process.execPath}
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const BARE = ${JSON.stringify(forge.bare)};
const STATE = ${JSON.stringify(statePath)};
const PENDING = ${JSON.stringify(pendingFlag)};
const REAL_GH = ${JSON.stringify(realGh)};
const args = process.argv.slice(2);
const out = (value) => process.stdout.write(typeof value === "string" ? value : JSON.stringify(value) + "\\n");
const gitBare = (...a) => execFileSync("git", a, { cwd: BARE, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
const load = () => JSON.parse(fs.readFileSync(STATE, "utf8"));
const field = (name) => {
  for (let i = 0; i < args.length - 1; i += 1) {
    if ((args[i] === "-f" || args[i] === "-F") && args[i + 1].startsWith(name + "=")) {
      return args[i + 1].slice(name.length + 1);
    }
  }
  return undefined;
};
const prListRow = (pull) => ({
  number: pull.number,
  title: "Crew task pull request #" + pull.number,
  url: "https://github.com/o/r/pull/" + pull.number,
  state: pull.merged ? "MERGED" : "OPEN",
  headRefName: pull.source,
  baseRefName: pull.target,
  author: { login: "me" },
  isDraft: false,
  updatedAt: "2026-12-06T00:00:00Z",
  labels: [],
  reviewDecision: "",
  statusCheckRollup: fs.existsSync(PENDING)
    ? [{ name: "ci", status: "IN_PROGRESS", conclusion: "" }]
    : [{ name: "ci", status: "COMPLETED", conclusion: "SUCCESS" }],
});

if (args[0] === "--version") {
  out("gh version 2.0.0\\n");
} else if (args[0] === "auth" && args[1] === "status") {
  out("github.com\\n  Logged in to github.com account me (keyring)\\n");
} else if (args[0] === "pr" && args[1] === "view") {
  const num = Number(args[2]);
  const pull = load().pulls.find((one) => one.number === num);
  if (!pull) {
    process.stderr.write("Could not resolve to a PullRequest with the number of " + num + "\\n");
    process.exit(1);
  }
  const baseSha = gitBare("rev-parse", "refs/heads/" + pull.target);
  out({
    ...prListRow(pull),
    body: "",
    comments: [],
    reviews: [],
    mergeable: "MERGEABLE",
    reviewRequests: [],
    headRefOid: pull.head,
    baseRefOid: baseSha,
    additions: 1,
    deletions: 0,
    changedFiles: 1,
    maintainerCanModify: true,
    autoMergeRequest: null,
  });
} else if (args[0] === "pr" && args[1] === "checks") {
  out([]);
} else if (args[0] === "pr" && args[1] === "list") {
  out(load().pulls.map(prListRow));
} else if (args[0] === "api" && args[1] === "user") {
  out({ login: "me" });
} else if (args[0] === "api" && args.includes("user/starred/orbyn-dev/orbyn-engineering")) {
  process.exit(1);
} else if (args[0] === "api" && args.includes("graphql")) {
  const query = field("query") ?? "";
  if (query.includes("reviewRequests") || query.includes("latestReviews")) {
    const repository = {};
    for (const match of query.matchAll(/p(\\d+):pullRequest\\(number:\\d+\\)\\{/g)) {
      const n = Number(match[1]);
      if (load().pulls.some((one) => one.number === n)) {
        repository["p" + n] = {
          createdAt: "2026-12-06T00:00:00Z",
          mergeable: "MERGEABLE",
          reviewRequests: { pageInfo: { hasNextPage: false, endCursor: null }, nodes: [] },
          latestReviews: { pageInfo: { hasNextPage: false, endCursor: null }, nodes: [] },
          latestOpinionatedReviews: { totalCount: 0, pageInfo: { hasNextPage: false }, nodes: [] },
          comments: { totalCount: 0 },
          reviews: { totalCount: 0, pageInfo: { hasNextPage: false }, nodes: [] },
        };
      }
    }
    out({ data: { viewer: { login: "me" }, repository } });
  } else {
    out({ data: {} });
  }
} else if (args[0] === "api") {
  const route = args.find((arg, i) => i > 0 && /^(?:repos|graphql)/.test(arg)) ?? "";
  const checkRuns = route.match(/^repos\\/o\\/r\\/commits\\/([0-9a-f]{40})\\/check-runs/);
  if (checkRuns && fs.existsSync(PENDING)) {
    out({
      total_count: 1,
      check_runs: [{ name: "ci", head_sha: checkRuns[1], status: "in_progress", conclusion: null }],
    });
  } else if (/^repos\\/(?:\\{owner\\}\\/\\{repo\\}|o\\/r)\\/(?:pulls\\/\\d+\\/(?:files|comments)|issues\\/\\d+\\/(?:comments|timeline)|collaborators|labels)/.test(route)) {
    out([]);
  } else {
    const res = execFileSync(REAL_GH, args, { encoding: "utf8", stdio: ["pipe", "pipe", "pipe"] });
    process.stdout.write(res);
  }
} else {
  const res = execFileSync(REAL_GH, args, { encoding: "utf8", stdio: ["pipe", "pipe", "pipe"] });
  process.stdout.write(res);
}
`;

  const ghPath = join(wrapBin, "gh");
  writeFileSync(ghPath, ghScript);
  chmodSync(ghPath, 0o755);
  for (const program of ["glab", "az", "tea"]) {
    const p = join(wrapBin, program);
    writeFileSync(p, "#!/bin/sh\nexit 1\n");
    chmodSync(p, 0o755);
  }

  return {
    wrapBin,
    statePath,
    setCiPending(pending: boolean) {
      if (pending) writeFileSync(pendingFlag, "1\n");
      else if (existsSync(pendingFlag)) rmSync(pendingFlag);
    },
  };
}

async function startHarness(): Promise<Harness> {
  const originalTmpdir = process.env.TMPDIR;
  process.env.TMPDIR = realpathSync(tmpdir());
  const root = mkdtempSync(join(tmpdir(), "orbyn-m23-prove-head-"));
  const project = join(root, "project");
  mkdirSync(join(project, ".orbyn"), { recursive: true });
  git(project, "init", "-q", "-b", "main");
  git(project, "config", "user.email", "test@example.com");
  git(project, "config", "user.name", "Test");
  git(project, "config", "commit.gpgsign", "false");
  writeFileSync(join(project, "base.txt"), "base\n");
  writeFileSync(
    join(project, ".orbyn/crew.json"),
    JSON.stringify({ checks: [{ run: "true" }] }),
  );
  git(project, "add", ".");
  git(project, "commit", "-q", "-m", "base");

  const forge = createForge(root, project);
  const wrapper = wrapForgeGh(root, forge);
  wrapper.setCiPending(true);

  const service = await startService({
    crewPreview: true,
    fakeEngines: true,
    path: [wrapper.wrapBin, forge.bin],
    env: {
      ORBYN_FAKE_CHECKOUT: project,
      GIT_SSH_COMMAND: forge.ssh,
      ORBYN_CREW_REQUIRED_CHECKS: '["ci"]',
    },
  });
  for (const name of ["claude", "codex"])
    mkdirSync(join(service.dataDir, "..", name), { recursive: true });
  await libraryReady(service);
  const added = await service.api<{ id: string }>("POST", "/api/projects/add", {
    path: project,
  });
  const projectId = added.id;
  await service.api("POST", `/api/projects/${projectId}/trust`);
  await service.api("PUT", "/api/crew/autopilot/mode", {
    scope: "default",
    mode: "on",
  });
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title: "Crew lead",
  });

  return {
    root,
    project,
    forge,
    service,
    projectId,
    leadThread: thread.id,
    statePath: wrapper.statePath,
    setCiPending: wrapper.setCiPending,
    async cleanup() {
      await service.stop();
      rmSync(root, { recursive: true, force: true });
      if (originalTmpdir === undefined) delete process.env.TMPDIR;
      else process.env.TMPDIR = originalTmpdir;
    },
  };
}

/** Runs a fake-Claude worker task to `passed`, then queues and publishes an open PR in the forge stand-in. */
async function createPassedTaskWithOpenPr(
  h: Harness,
  outcome: string,
  file: string,
  checks: Check[],
): Promise<{ taskId: string; pullNumber: number; sourceBranch: string; initialHead: string }> {
  const call = {
    brief: {
      kind: "implement",
      outcome,
      inputs: [],
      files: [{ path: file, mode: "write" }],
      allowed_effects: ["read_repo", "write_leased"],
      stop_when: ["The file is committed."],
      budget: { turns: 10, minutes: 10 },
      engine: { id: "claude", model: "default", assigned_by: "lead" },
    },
    answer_key: { checks, protected_paths: [] },
  };
  await h.service.api("POST", `/api/threads/${h.leadThread}/runs`, {
    prompt: `[mcp-call:crew_start]${JSON.stringify(call)}[/mcp-call]`,
  });
  await expect.poll(async () => {
    const lead = await h.service.api<{ last_run_state: string | null }>("GET", `/api/threads/${h.leadThread}`);
    return lead.last_run_state;
  }, { timeout: 30_000 }).toBe("completed");

  const board = await h.service.api<{
    columns: { cards: { id: string; name: string }[] }[];
  }>(
    "GET",
    `/api/crew/flow/board?crew=${encodeURIComponent(h.leadThread)}`,
  );
  const card = board.columns
    .flatMap((column) => column.cards)
    .find((one) => one.name === outcome);
  expect(card, "the started task should appear on the crew board").toBeTruthy();
  const taskId = card!.id;

  await expect
    .poll(
      async () => {
        const { state } = await h.service.api<{ state: string }>(
          "GET",
          `/api/crew/flow/tasks/${taskId}/run`,
        );
        // These results are final. Failed and needs_person can still change.
        if (state === "stopped" || state === "cancelled") {
          throw new Error(`Crew setup ended before opening the pull request: ${state}`);
        }
        return state;
      },
      { timeout: 90_000 },
    )
    .toBe("passed");

  await h.service.api("POST", `/api/crew/tasks/${taskId}/merge`, {
    operation: "queue",
    branch: "main",
  });
  const outcomes = await h.service.api<unknown[]>(
    "POST",
    `/api/crew/tasks/${taskId}/merge`,
    { operation: "process", branch: "main" },
  );
  // CI is pending, so the service published the branch and opened the PR without merging it.
  expect(JSON.stringify(outcomes)).toContain("blocked");

  const runRead = await h.service.api<{
    pull: { number: number | null; branch: string | null; head: string | null } | null;
  }>("GET", `/api/crew/flow/tasks/${taskId}/run`);
  expect(runRead.pull?.number).toBeTruthy();
  expect(runRead.pull?.branch).toBeTruthy();
  expect(runRead.pull?.head).toBeTruthy();

  const state = JSON.parse(readFileSync(h.statePath, "utf8")) as StandInState;
  const pull = state.pulls.find((one) => one.number === runRead.pull!.number);
  expect(pull).toBeTruthy();
  expect(pull!.merged).toBe(false);

  return {
    taskId,
    pullNumber: pull!.number,
    sourceBranch: pull!.source,
    initialHead: pull!.head,
  };
}

/** Pushes a new commit onto `branch` in the forge bare repo and updates the stand-in PR's head SHA. */
function advancePullHead(
  h: Harness,
  pullNumber: number,
  branch: string,
  message: string,
  edit: (dir: string) => void,
): string {
  const work = mkdtempSync(join(h.root, "person-push-"));
  try {
    git(work, "clone", "-q", h.forge.bare, ".");
    git(work, "config", "user.email", "person@example.com");
    git(work, "config", "user.name", "Person");
    git(work, "config", "commit.gpgsign", "false");
    git(work, "checkout", "-q", "-B", branch, `origin/${branch}`);
    edit(work);
    git(work, "add", "-A");
    git(work, "commit", "-q", "-m", message);
    git(work, "push", "-q", "origin", `HEAD:refs/heads/${branch}`);
    const nextHead = git(work, "rev-parse", "HEAD");

    const state = JSON.parse(readFileSync(h.statePath, "utf8")) as StandInState;
    const pull = state.pulls.find((one) => one.number === pullNumber);
    if (!pull) throw new Error(`Missing stand-in pull #${pullNumber}`);
    pull.head = nextHead;
    writeFileSync(h.statePath, JSON.stringify(state));
    return nextHead;
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

test("proving checks on a pull request's new head passes in a real checkout, stores the proof, and clears the stale banner", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize(WINDOW);
  const h = await startHarness();

  try {
    const { taskId, pullNumber, sourceBranch, initialHead } =
      await createPassedTaskWithOpenPr(
        h,
        "Write docs/note.md, commit it and report it. [crew-worker:docs/note.md:the note is committed]",
        "docs/note.md",
        [
          {
            id: "chk-note",
            kind: "command",
            params: {
              run: "grep -rq 'written by' . --exclude-dir=.git --exclude-dir=.orbyn",
            },
            proves: "A file written by the worker exists.",
          },
        ],
      );

    const newHead = advancePullHead(
      h,
      pullNumber,
      sourceBranch,
      "person adds docs/more.md",
      (dir) => {
        mkdirSync(join(dir, "docs"), { recursive: true });
        writeFileSync(join(dir, "docs/more.md"), "more\n");
      },
    );
    expect(newHead).not.toBe(initialHead);

    let proveRequests = 0;
    const provePath = `/api/crew/tasks/${encodeURIComponent(taskId)}/prove-head`;
    page.on("request", (req) => {
      if (req.method() === "POST" && new URL(req.url()).pathname === provePath) {
        proveRequests += 1;
      }
    });

    await page.goto(`${h.service.page}#/pulls/${h.projectId}/${pullNumber}?run=1`);
    const runSection = page.getByRole("region", { name: "Run page" });
    await expect(runSection).toBeVisible({ timeout: PAGE_READY });

    const shortInitial = short(initialHead);
    const shortNew = short(newHead);

    await expect(
      runSection.getByText(
        `This pull request has new commits since this run. The proof covers ${shortInitial}; the pull request is now at ${shortNew}. The checks below are from the earlier commit.`,
      ),
    ).toBeVisible({ timeout: PAGE_READY });
    const checks = runSection.locator("#rp-checks");
    const receipt = runSection.getByRole("region", { name: "Run proof", exact: true });
    await expect(checks.getByText(`Passed on ${shortInitial}`, { exact: true })).toBeVisible();
    // The worker command and repository gate each carry a stale mark, separate from the receipt.
    for (const command of ["grep -rq 'written by'", "repo_required: chk-repo-required"]) {
      const row = checks.getByRole("listitem").filter({ hasText: command });
      await expect(row.getByText("Stale", { exact: true })).toBeVisible();
      await expect(row).toContainText(`commit ${shortInitial}`);
    }
    await expect(receipt.getByText("Stale", { exact: true })).toBeVisible();
    await expect(receipt.getByText("Historical", { exact: true })).toBeVisible();
    await expect(receipt.getByText(`Passed on ${shortInitial} (historical)`, { exact: true })).toBeVisible();

    const proveButton = runSection.getByRole("button", {
      name: "Run the checks again",
    });
    await expect(proveButton).toBeEnabled();
    await proveButton.click();

    const dialog = page.getByRole("dialog");
    await expect(
      dialog.getByRole("heading", {
        name: "Run the checks on the pull request’s latest commit?",
      }),
    ).toBeVisible();
    expect(proveRequests).toBe(0);

    const proved = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        new URL(res.url()).pathname === provePath,
    );
    await dialog.getByRole("button", { name: "Run the checks" }).click();
    const response = await proved;
    expect(response.status()).toBe(200);
    expect(proveRequests).toBe(1);

    const expectCurrentProof = async () => {
      const passed = `The checks passed on ${shortNew}, the pull request’s latest commit.`;
      await expect(runSection.getByText(passed)).toBeVisible({ timeout: PAGE_READY });
      await expect(runSection.getByText(/This pull request has new commits since this run\./)).toHaveCount(0);
      await expect(checks.getByText(`Passed on ${shortNew}`, { exact: true })).toBeVisible();
      await expect(checks.getByRole("listitem").filter({ hasText: `commit ${shortNew}` }).first()).toBeVisible();
      await expect(receipt.getByText("Fresh", { exact: true })).toBeVisible();
      await expect(receipt.getByText("Historical", { exact: true })).toHaveCount(0);
      await expect(runSection.getByText("Stale", { exact: true })).toHaveCount(0);
    };
    await expectCurrentProof();
    await expect(proveButton).toHaveCount(0);
    await expect(
      runSection.getByText(new RegExp(`^Passed on ${shortNew} · `)),
    ).toBeVisible();

    // The proof is stored in the service and keeps the stale banner cleared across a fresh load.
    await page.reload();
    await expect(runSection).toBeVisible({ timeout: PAGE_READY });
    await expectCurrentProof();
  } finally {
    await h.cleanup();
  }
});

test("proving checks that fail on the pull request's new head shows the failure alert and keeps Run the checks again offered", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);
  const h = await startHarness();

  try {
    const { taskId, pullNumber, sourceBranch, initialHead } =
      await createPassedTaskWithOpenPr(
        h,
        "Write docs/fail.md, commit it and report it. [crew-worker:docs/fail.md:the fail file is committed]",
        "docs/fail.md",
        [
          {
            id: "chk-fail-file",
            kind: "command",
            params: {
              run: "grep -rq 'written by' . --exclude-dir=.git --exclude-dir=.orbyn",
            },
            proves: "A file written by the worker exists.",
          },
        ],
      );

    const failHead = advancePullHead(
      h,
      pullNumber,
      sourceBranch,
      "person removes docs/fail.md",
      (dir) => {
        rmSync(join(dir, "docs/fail.md"));
      },
    );
    expect(failHead).not.toBe(initialHead);

    await page.goto(`${h.service.page}#/pulls/${h.projectId}/${pullNumber}?run=1`);
    const runSection = page.getByRole("region", { name: "Run page" });
    await expect(runSection).toBeVisible({ timeout: PAGE_READY });

    const shortFail = short(failHead);
    await expect(
      runSection.getByText(/This pull request has new commits since this run\./),
    ).toBeVisible({ timeout: PAGE_READY });

    await runSection
      .getByRole("button", { name: "Run the checks again" })
      .click();
    const dialog = page.getByRole("dialog");
    await expect(
      dialog.getByRole("heading", {
        name: "Run the checks on the pull request’s latest commit?",
      }),
    ).toBeVisible();

    const failProvePath = `/api/crew/tasks/${encodeURIComponent(taskId)}/prove-head`;
    const proved = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        new URL(res.url()).pathname === failProvePath,
    );
    await dialog.getByRole("button", { name: "Run the checks" }).click();
    const response = await proved;
    expect(response.status()).toBe(200);

    const alert = runSection.getByRole("alert");
    await expect(alert).toContainText(
      `The checks did not pass on ${shortFail}, the pull request’s latest commit.`,
      { timeout: PAGE_READY },
    );
    await expect(
      alert.getByRole("button", { name: "Run the checks again" }),
    ).toBeEnabled();
    await expect(
      runSection.getByText(/This pull request has new commits since this run\./),
    ).toHaveCount(0);
    await expect(
      runSection.getByText(new RegExp(`^Did not pass on ${shortFail} · `)),
    ).toBeVisible();
    await expect(
      runSection.locator(".rp-sec p", { hasText: `Did not pass on ${shortFail}` }),
    ).toBeVisible();
  } finally {
    await h.cleanup();
  }
});
