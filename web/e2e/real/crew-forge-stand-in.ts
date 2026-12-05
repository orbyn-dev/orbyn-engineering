import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

/**
 * A GitHub-shaped forge for the Crew merge path, on the machine and with no network: a bare Git repository that is the forge's
 * copy of the project, a `gh` that answers what the service asks of the forge (the branch tip, a pull request, its checks) and
 * lands a pull request as a real merge commit in that bare repository, and an SSH program that serves the service's fetch and push
 * from it. The service is not faked: its own lane publishes the branch, opens the pull request, reads the required checks and asks
 * for the merge, and everything it records is read from what the stand-in really did.
 *
 * What the stand-in decides, and nothing else: the repository is `o/r` on `github.com`; a pull request's required check `ci` reports
 * success at the head (the forge's own CI is not run here); `gh pr merge` merges the head into the target with `--no-ff`, or
 * squashes it when `setForgeMergeStyle(forge, "squash")` was called (a forge whose result is not the one the service checked).
 *
 * The earlier stand-in in `crew-needs-you-mac.spec.ts` answers the one read of the branch tip and cannot create a pull request, read
 * a check or merge, so no Crew merge could land through it.
 */

export const FORGE_REMOTE = "git@github.com:o/r.git";

const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

const script = (path: string, body: string) => {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, body);
  chmodSync(path, 0o755);
};

export interface ForgeStandIn {
  /** The folder the service gets on its PATH, with the stand-in `gh`. */
  bin: string;
  /** The `GIT_SSH_COMMAND` program: upload-pack and receive-pack of the bare repository. */
  ssh: string;
  /** The forge's copy of the repository. */
  bare: string;
  /** The stand-in's log of every `gh` call, one line each. */
  log: string;
  /** The file `gh pr merge` reads to know how this forge merges: absent or `merge` is a merge commit, `squash` one commit. */
  style: string;
}

/**
 * How the forge lands a pull request from now on. `merge` (the default) is the `--no-ff` merge commit the service asked for;
 * `squash` is a forge that squashes whatever is asked of it (a repository set to allow only squash merges), so the commit it
 * makes has the checked tree but not the checked parents.
 */
export function setForgeMergeStyle(
  forge: ForgeStandIn,
  style: "merge" | "squash",
): void {
  writeFileSync(forge.style, style);
}

/** The tip the forge holds for a branch. */
export function forgeTip(forge: ForgeStandIn, branch = "main"): string {
  return git(forge.bare, "rev-parse", `refs/heads/${branch}`);
}

/** A commit by someone else on the forge's branch, as a person pushing to the repository would make. */
export function pushPersonCommit(
  forge: ForgeStandIn,
  work: string,
  file: string,
  text: string,
  message: string,
  branch = "main",
): string {
  mkdirSync(work, { recursive: true });
  git(work, "init", "-q", "-b", branch);
  git(work, "config", "user.email", "person@example.com");
  git(work, "config", "user.name", "Person");
  git(work, "config", "commit.gpgsign", "false");
  git(work, "remote", "add", "origin", forge.bare);
  git(work, "pull", "-q", "origin", branch);
  writeFileSync(join(work, file), text);
  git(work, "add", "-A");
  git(work, "commit", "-q", "-m", message);
  git(work, "push", "-q", "origin", `${branch}:${branch}`);
  return git(work, "rev-parse", "HEAD");
}

/**
 * Builds the forge beside `project`: a bare copy of its `main`, `origin` set to a GitHub SSH URL (the service reads the repository
 * from it) and the two programs. The project keeps its own checkout. Returns what the spec needs to start the service with
 * `path: [forge.bin]` and `GIT_SSH_COMMAND: forge.ssh`.
 */
export function createForge(root: string, project: string): ForgeStandIn {
  const bare = join(root, "remote.git");
  git(root, "init", "-q", "--bare", "-b", "main", bare);
  git(project, "push", "-q", bare, "main:main");
  git(project, "remote", "add", "origin", FORGE_REMOTE);
  // The project has fetched origin's main, as a clone has: the router reads the default branch from it.
  git(project, "update-ref", "refs/remotes/origin/main", "main");
  git(
    project,
    "symbolic-ref",
    "refs/remotes/origin/HEAD",
    "refs/remotes/origin/main",
  );

  const bin = join(root, "bin");
  const log = join(root, "gh-calls.log");
  const state = join(root, "gh-state.json");
  const style = join(root, "gh-merge-style");
  writeFileSync(log, "");
  writeFileSync(state, JSON.stringify({ next: 1, pulls: [] }));
  script(
    join(bin, "gh"),
    `#!${process.execPath}
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const BARE = ${JSON.stringify(bare)};
const STATE = ${JSON.stringify(state)};
const LOG = ${JSON.stringify(log)};
const STYLE = ${JSON.stringify(style)};
const args = process.argv.slice(2);
fs.appendFileSync(LOG, args.join(" ") + "\\n");
const fail = (text) => { process.stderr.write("gh stand-in: " + text + "\\n"); process.exit(1); };
const git = (cwd, ...a) => execFileSync("git", a, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
const bare = (...a) => git(BARE, ...a);
const load = () => JSON.parse(fs.readFileSync(STATE, "utf8"));
const save = (state) => fs.writeFileSync(STATE, JSON.stringify(state));
const flag = (name) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : undefined; };
const repo = { full_name: "o/r" };
const pullJson = (pull) => ({
  number: pull.number,
  state: pull.merged ? "closed" : "open",
  merged: !!pull.merged,
  merge_commit_sha: pull.merge_commit ?? null,
  head: { ref: pull.source, sha: pull.head, repo },
  base: { ref: pull.target, repo },
});
const out = (value) => process.stdout.write(JSON.stringify(value) + "\\n");

if (args[0] === "api") {
  const route = args[1];
  let m;
  if ((m = route.match(/^repos\\/o\\/r\\/commits\\/([^/?]+)$/))) {
    out({ sha: bare("rev-parse", "refs/heads/" + m[1]) });
  } else if ((m = route.match(/^repos\\/o\\/r\\/commits\\/([0-9a-f]{40})\\/check-runs/))) {
    out({ total_count: 1, check_runs: [{ name: "ci", head_sha: m[1], status: "completed", conclusion: "success" }] });
  } else if ((m = route.match(/^repos\\/o\\/r\\/commits\\/([0-9a-f]{40})\\/status/))) {
    out({ sha: m[1], state: "success", total_count: 0, statuses: [] });
  } else if ((m = route.match(/^repos\\/o\\/r\\/pulls\\/(\\d+)$/))) {
    const pull = load().pulls.find((one) => one.number === Number(m[1]));
    if (!pull) fail("no pull " + m[1]);
    out(pullJson(pull));
  } else if (route.startsWith("repos/o/r/pulls?")) {
    out(load().pulls.map(pullJson));
  } else {
    fail("no answer for " + args.join(" "));
  }
} else if (args[0] === "pr" && args[1] === "create") {
  const source = flag("--head");
  const target = flag("--base") ?? "main";
  const state = load();
  let head;
  try { head = bare("rev-parse", "refs/heads/" + source); } catch { fail("the branch " + source + " was not pushed"); }
  const number = state.next++;
  state.pulls.push({ number, source, target, head, merged: false });
  save(state);
  process.stdout.write("https://github.com/o/r/pull/" + number + "\\n");
} else if (args[0] === "pr" && args[1] === "merge") {
  const number = Number(args[2]);
  const state = load();
  const pull = state.pulls.find((one) => one.number === number);
  if (!pull) fail("no pull " + number);
  const expected = flag("--match-head-commit");
  if (expected && expected !== pull.head) fail("head moved");
  const work = fs.mkdtempSync(path.join(os.tmpdir(), "gh-merge-"));
  try {
    git(work, "init", "-q", "-b", pull.target);
    git(work, "remote", "add", "origin", BARE);
    git(work, "fetch", "-q", "origin", pull.target, pull.source);
    git(work, "checkout", "-q", "-B", pull.target, "origin/" + pull.target);
    const who = ["-c", "user.name=GitHub", "-c", "user.email=noreply@github.com", "-c", "commit.gpgsign=false"];
    const squash = fs.existsSync(STYLE) && fs.readFileSync(STYLE, "utf8").trim() === "squash";
    if (squash) {
      git(work, ...who, "merge", "--squash", "-q", pull.head);
      git(work, ...who, "commit", "-q", "-m", "Squash pull request #" + number);
    } else {
      git(work, ...who, "merge", "--no-ff", "-q", "-m", "Merge pull request #" + number, pull.head);
    }
    pull.merge_commit = git(work, "rev-parse", "HEAD");
    git(work, "push", "-q", "origin", pull.target + ":" + pull.target);
  } finally {
    fs.rmSync(work, { recursive: true, force: true });
  }
  pull.merged = true;
  save(state);
} else {
  fail("no answer for " + args.join(" "));
}
`,
  );

  const ssh = join(root, "ssh-bin/ssh");
  script(
    ssh,
    `#!/bin/sh
for last; do :; done
case "$last" in
  *receive-pack*) exec git receive-pack '${bare}' ;;
  *) exec git upload-pack '${bare}' ;;
esac
`,
  );
  return { bin, ssh, bare, log, style };
}
