import { expect, type Page } from "@playwright/test";
import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { once } from "node:events";
import { SCRIPTED_ENGINE, USAGE_ENGINE } from "./engine-scripts";
import { editForgeState, readForgeState } from "./forge-state";
import type { WireThreadEvent } from "../../src/api/types";

const WEB = resolve(import.meta.dirname, "../..");
const BIN = process.env.ORBYN_BIN ?? resolve(WEB, "../target/debug/orbynd");
/** The protocol double the fake engines run, beside the service binary. */
export const FAKE_ENGINE = resolve(BIN, "../orbyn-fake-engine");

/** The shell from `npm run test:e2e:install`, so the service's previews never open an installed browser. */
function headlessShell(): string {
  const explicit = process.env.ORBYN_E2E_HEADLESS_SHELL;
  if (explicit) {
    if (!existsSync(explicit)) throw new Error("The explicit test headless shell does not exist.");
    return resolve(explicit);
  }
  const root = resolve(WEB, "node_modules/playwright-core/.local-browsers");
  const dir = existsSync(root) ? readdirSync(root).find((name) => name.startsWith("chromium_headless_shell-")) : undefined;
  const build = dir && join(root, dir);
  const inner = build && readdirSync(build).find((name) => name.startsWith("chrome-headless-shell"));
  const binary = inner && build && join(build, inner, process.platform === "win32" ? "chrome-headless-shell.exe" : "chrome-headless-shell");
  if (!binary || !existsSync(binary)) throw new Error("Install the headless shell first: npm run test:e2e:install");
  return binary;
}

/** The shell needs its GPU work in-process here, and the service passes no such flag itself. */
function previewBrowser(dir: string): string {
  const shell = headlessShell();
  if (process.platform === "win32") return shell;
  const wrapper = join(dir, "preview-browser");
  // Linux runners restrict user namespaces, which the shell's sandbox needs; Playwright drops it the same way.
  const flags = process.platform === "linux" ? "--in-process-gpu --no-sandbox" : "--in-process-gpu";
  // The service gets a scrubbed environment, and the build box keeps the shell's libnss3 and libnspr4 outside
  // the loader's paths, so the wrapper hands the shell the library path the test process was given.
  const libs = process.env.LD_LIBRARY_PATH
    ? `export LD_LIBRARY_PATH='${process.env.LD_LIBRARY_PATH.replace(/'/g, "'\\''")}'\n`
    : "";
  // Kept only in a startup-failure diagnostic, so CI can verify the wrapper's actual flags.
  writeFileSync(wrapper, `#!/bin/sh\nprintf '%s\\n' 'E2E preview flags: ${flags}' >&2\n${libs}exec "${shell}" ${flags} "$@"\n`, { mode: 0o755 });
  return wrapper;
}

export interface PullFixture {
  number: number;
  title: string;
  [field: string]: unknown;
}

const pullRow = ({ number, ...rest }: PullFixture) => ({
  number,
  url: `https://github.com/o/r/pull/${number}`,
  state: "OPEN",
  headRefName: "h",
  baseRefName: "main",
  author: { login: "a" },
  isDraft: false,
  updatedAt: "2026-10-01T00:00:00Z",
  labels: [],
  reviewDecision: "",
  statusCheckRollup: [],
  body: "",
  ...rest,
});

/** One issue the stand-in `gh` answers for (docs/issues.md): the fields GitHub's own `gh issue list` and `gh issue view` print. */
export interface IssueFixture {
  number: number;
  title: string;
  [field: string]: unknown;
}

/**
 * The issues the stand-in `gh` holds: two open and one closed, with a body, a comment, labels and an assignee, so the
 * Issues pages have something to list, filter and read. The scope is the repository the fixture project's tracker reads.
 */
const STAND_IN_ISSUES: IssueFixture[] = [
  {
    number: 7,
    title: "Retry the queue",
    url: "https://github.com/o/r/issues/7",
    state: "OPEN",
    stateReason: "",
    createdAt: "2026-10-01T00:00:00Z",
    updatedAt: "2026-10-02T00:00:00Z",
    closedAt: "",
    author: { login: "grace" },
    assignees: [{ login: "me" }],
    labels: [{ name: "bug" }],
    body: "The queue stalls when the worker restarts.",
    comments: [{ id: 71, author: { login: "ada" }, body: "I can reproduce it.", createdAt: "2026-10-01T01:00:00Z" }],
  },
  {
    number: 12,
    title: "Tidy the docs",
    url: "https://github.com/o/r/issues/12",
    state: "OPEN",
    stateReason: "",
    createdAt: "2026-09-28T00:00:00Z",
    updatedAt: "2026-09-30T00:00:00Z",
    closedAt: "",
    author: { login: "ada" },
    assignees: [],
    labels: [{ name: "docs" }],
    body: "The Getting started page names the old command.",
    comments: [],
  },
  {
    number: 9,
    title: "Old cache bug",
    url: "https://github.com/o/r/issues/9",
    state: "CLOSED",
    stateReason: "COMPLETED",
    createdAt: "2026-09-01T00:00:00Z",
    updatedAt: "2026-09-20T00:00:00Z",
    closedAt: "2026-09-20T00:00:00Z",
    author: { login: "grace" },
    assignees: [],
    labels: [],
    body: "The cache kept the first answer.",
    comments: [],
  },
];

const STAND_IN_GH = resolve(WEB, "e2e/real/stand-in-gh.mjs");
/** The stand-in imports this beside itself; a copy on Windows needs it copied too. */
const STAND_IN_GH_LOCK = resolve(WEB, "e2e/real/forge-lock.mjs");

/**
 * A program named `gh` on the fixture PATH. Linux runs the linked script itself. Windows cannot run a shebang and may
 * refuse a file symlink without Developer Mode, so the stand-in is linked when the OS allows it and copied, with the lock
 * module its relative import needs, when it does not. Either way an npm-style `.cmd` shim is what the service resolves
 * and follows to Node without a shell, so the forge probe really runs the stand-in.
 */
function standInGhProgram(bin: string): void {
  if (process.platform !== "win32") {
    symlinkSync(STAND_IN_GH, join(bin, "gh"));
    return;
  }
  const launcher = join(bin, "gh.mjs");
  try {
    symlinkSync(STAND_IN_GH, launcher);
  } catch (error) {
    // A stock Windows box refuses a file symlink without Developer Mode (EPERM, or EACCES when a policy takes the
    // right away). The copy runs from the fixture folder, so copy the lock module it imports beside it.
    const code = (error as NodeJS.ErrnoException).code;
    if (code !== "EPERM" && code !== "EACCES") throw error;
    copyFileSync(STAND_IN_GH, launcher);
    copyFileSync(STAND_IN_GH_LOCK, join(bin, "forge-lock.mjs"));
  }
  writeFileSync(join(bin, "gh.cmd"), '@echo off\r\nnode "%~dp0\\gh.mjs" %*\r\n');
}

/** A GitHub-only fixture: `gh` keeps state, and discovery of other forges fails locally. */
function standInGh(dir: string, pulls: PullFixture[], starred = false): { bin: string; state: string; log: string } {
  const bin = join(dir, "bin");
  mkdirSync(bin);
  const state = join(dir, "gh-state.json");
  const log = join(dir, "gh-calls.log");
  writeFileSync(log, "");
  writeFileSync(state, JSON.stringify({ starred, pulls: pulls.map(pullRow), repos: [], next: 100, people: ["ada", "grace"], labels: [{ name: "bug", color: "d73a4a", description: "About bug" }, { name: "docs", color: "0075ca", description: "About docs" }], template: pullRow({ number: 0, title: "" }), issues: STAND_IN_ISSUES }));
  standInGhProgram(bin);
  // /api/forges probes every forge. Never let this GitHub fixture reach an installed non-GitHub CLI.
  for (const program of ["glab", "az", "tea"]) {
    if (process.platform === "win32") {
      writeFileSync(join(bin, `${program}.mjs`), "process.exit(1);\n");
      writeFileSync(join(bin, `${program}.cmd`), `@echo off\r\nnode "%~dp0${program}.mjs" %*\r\n`);
    } else {
      writeFileSync(join(bin, program), "#!/usr/bin/env node\nprocess.exit(1);\n", { mode: 0o755 });
    }
  }
  return { bin, state, log };
}

const git = (cwd: string, ...args: string[]) => execFileSync("git", args, { cwd, stdio: "ignore" });

function makeLibrary(root: string): string {
  const library = join(root, "library");
  mkdirSync(join(library, "skills/how"), { recursive: true });
  writeFileSync(join(library, "AGENTS.md"), "# Library\n");
  writeFileSync(join(library, "skills/catalog.json"), '{"skills":[{"name":"how","category":"Engineering practice"}]}\n');
  writeFileSync(join(library, "skills/how/SKILL.md"), '---\nname: how\ndescription: "Trace behavior"\n---\n\n# how\n');
  for (const host of [".claude", ".agents"]) {
    mkdirSync(join(library, host, "skills"), { recursive: true });
    // Windows refuses a symbolic link without Developer Mode; a directory junction needs no privilege and
    // reads the same, so a machine that has neither can still start the service.
    try {
      symlinkSync("../../skills/how", join(library, host, "skills/how"));
    } catch (error) {
      if (process.platform !== "win32") throw error;
      symlinkSync(join(library, "skills/how"), join(library, host, "skills/how"), "junction");
    }
  }
  writeFileSync(join(library, ".gitignore"), "repo/\n");
  git(library, "init", "-q", "-b", "main");
  git(library, "add", ".");
  git(library, "-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "Library");
  return library;
}

export interface Service {
  /** The dev server in front of the real service, token included. */
  page: string;
  /** The service itself, for callers from outside the UI. */
  url: string;
  /** Where the service keeps its data. */
  dataDir: string;
  /** A folder on the service's PATH, for stand-in tools. Only with `forge`. */
  binDir: string;
  /** A plain folder outside any library, for the add-folder flow. */
  folder: string;
  /** A small Git repository outside the library. */
  repo: string;
  api<T>(method: string, path: string, body?: unknown): Promise<T>;
  stop(): Promise<void>;
  /** This launch's person key, only when a shell owns the service (`parentStdin`). */
  personKey?: string;
  /** Writes one JSON line to the service as the desktop shell would (`parentStdin` only). */
  shell(message: Record<string, unknown>): void;
  /** What the stand-in `gh` was asked, oldest first. */
  ghCalls(): string[][];
  /** What the stand-in holds for one pull request now. */
  ghPull(number: number): Record<string, unknown>;
  /** Changes what the stand-in holds for one pull request, or for the whole forge with `number` 0. */
  ghEdit(number: number, patch: Record<string, unknown>): void;
  /** The stand-in's bare remote, for specs that read what was pushed. */
  remote: string;
  /** The protocol double this launch's engines are (crates/orbynd/src/bin/orbyn-fake-engine). */
  fakeEngine: string;
  /**
   * The thread's own event log, read from the service over SSE until `stop` matches: the replay and the live
   * frames the page's stream receives, straight from the service rather than from the page.
   */
  events(threadId: string, stop: (event: WireThreadEvent) => boolean, timeoutMs?: number): Promise<WireThreadEvent[]>;
}

export interface ServiceOptions {
  /**
   * Which UI the real service serves. `true` is the production build, served by the service itself; `false` is a Vite dev
   * server. Left out, the production build is served unless ORBYN_E2E_BUILT_UI=0 asks for the dev server. A build is made once per run by
   * e2e/global-setup.ts (set ORBYN_E2E_BUILT_UI=0 to skip it). A spec that needs a dev-only behaviour
   * (the dev-preview person key under `__ORBYN_PREVIEWS__`, modules imported from `/src`) passes `false`.
   */
  builtUi?: boolean;
  /** Records only protocol-double launches, for controlled ordering assertions. */
  engineLaunchLog?: string;
  /**
   * The real `orbyn-engine-host` program the service runs hosts with (`ORBYN_ENGINE_HOST`), and the
   * families it may serve: `claude`, `cursor`, `pi`, and `acp` are on by default as the service has them (pass `false`
   * to opt out). Stop, restart and Try again are then the service's own routes, not a stand-in.
   */
  engineHost?: { program: string; claude?: boolean; cursor?: boolean; pi?: boolean; acp?: boolean };
  /** Use production automatic provider discovery only in controlled lifecycle tests. */
  discoverKnownEngines?: boolean;
  starred?: boolean;
  fakeEngines?: boolean;
  /**
   * The protocol double's one-shot prompt file (`ORBYN_FAKE_ONE_SHOT_FILE`). A directory makes the
   * double fail its one-shot before it can answer, which exercises the service's fallback.
   */
  fakeOneShotFile?: string;
  /** Enables desktop shell stdio semantics; closing stdin requests graceful shutdown. */
  parentStdin?: boolean;
  /** Fake engines, with this usage report added to each Claude turn's result. */
  claudeUsage?: Record<string, unknown>;
  scenes?: boolean;
  /** Selects the GitHub-only stand-in, with these pull requests on the forge. */
  forge?: boolean | PullFixture[];
  registry?: string;
  /** A folder holding the protocol double's saved ACP sessions (`sessions.json`). */
  nativeSessions?: string;
  /**
   * Keeps the person key enforced, as in a release build a desktop shell owns: omits
   * `ORBYN_DEV_DISABLE_PERSON_KEY`, so a Person route needs this launch's `x-orbyn-person`
   * key and a browser gets `desktop_required`. With `parentStdin`, the key itself arrives
   * as `personKey`. Without `parentStdin` a service has no key, so every Person route is
   * `desktop_required`.
   */
  enforcePersonKey?: boolean;
  /** Extra stand-in folders ahead of host PATH; the selected GitHub fixture takes precedence. */
  path?: string[];
  /** Controls `ORBYN_CREW_PREVIEW` (default-on in `orbynd`; pass `false` to opt out with `"0"`). */
  crewPreview?: boolean;
  /**
   * Runs the background listener tick at this interval in seconds (60 to 86400), the service's own
   * `ORBYN_CREW_BACKGROUND_WATCH_INTERVAL_SECS`: a spec needs a watch checked without waiting for a real schedule.
   */
  backgroundWatchIntervalSecs?: number;
  /**
   * Debug builds only: overrides the background listener tick interval in milliseconds (50 to 86400000) via
   * `ORBYN_DEV_BACKGROUND_WATCH_INTERVAL_MS`, so multi-window watch specs finish in seconds.
   */
  devBackgroundWatchIntervalMs?: number;
  /**
   * Shortens a watch's window to this many seconds (`ORBYN_CREW_WATCH_WINDOW_SECS`) instead of `every_hours` hours. Only a
   * debug service reads it; a spec that passes it needs the debug binary `BIN` points at by default.
   */
  watchWindowSecs?: number;
  /** Runs a debug service with `ORBYN_DEV_SEED_PROPOSALS=1`, so `POST /api/crew/dev/seed-proposal` exists (404 otherwise). */
  seedProposals?: boolean;
  /** Runs a debug service with `ORBYN_DEV_SEED_MERGES=1`, so `POST /api/crew/dev/seed-merges` exists (404 otherwise). */
  seedMerges?: boolean;
  /**
   * Runs a debug service with no usable keychain (`ORBYN_E2E_KEYCHAIN_UNAVAILABLE=1`): every keychain call
   * answers unavailable, as on a machine without one, so a Library env set reads Planned everywhere.
   */
  keychainUnavailable?: boolean;
  /** Controls `ORBYN_ISSUES` (default-on in `orbynd`; pass `false` to opt out with `"0"`). */
  issues?: boolean;
  /** Controls `ORBYN_MULTI_REPO` (default-on in `orbynd`; pass `false` to opt out with `"0"`). */
  multiRepo?: boolean;
  /** Debug builds with `--features engine-client` only: local Engine URL (`ORBYN_ENGINE_URL`). */
  engineUrl?: string;
  /** Extra environment entries for the service process, such as a debug-only override. */
  env?: Record<string, string>;
}

/** A port nothing holds, so two checkouts or specs can never answer for each other. */
async function freePort(): Promise<number> {
  const server = createServer().listen(0, "127.0.0.1");
  await once(server, "listening");
  const address = server.address();
  if (address === null || typeof address === "string") throw new Error("no port");
  server.close();
  await once(server, "close");
  return address.port;
}

/** Resolves when this Vite says it listens, and fails if it exits first. */
function viteReady(vite: ChildProcess, port: number): Promise<void> {
  return new Promise((done, fail) => {
    vite.once("exit", (code) => fail(new Error(`vite on ${port} exited with ${code}`)));
    if (!vite.stdout) throw new Error("vite has no output");
    createInterface({ input: vite.stdout }).on("line", (line) => {
      if (line.includes(`:${port}/`)) done();
    });
  });
}

/**
 * Deletes a run's temp directory once its processes have exited. Windows can still hold the service's
 * workspace for a moment longer than the exit wait, and a busy box stretches that out (EBUSY), so retry
 * there; a directory a stale child still holds after that is left to the OS rather than failing the run.
 */
async function removeRunDir(dir: string) {
  const deadline = process.platform === "win32" ? Date.now() + 10_000 : 0;
  for (;;) {
    try {
      rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
      return;
    } catch (error) {
      if (process.platform !== "win32" || (error as NodeJS.ErrnoException).code !== "EBUSY") throw error;
      if (Date.now() >= deadline) return;
      await new Promise((done) => setTimeout(done, 250));
    }
  }
}

/** A real `orbynd` on a fresh data directory, with the dev UI proxied to it. */
export async function startService(options: ServiceOptions = {}): Promise<Service> {
  if (!existsSync(BIN)) throw new Error(`Build the service first: cargo build -p orbynd (${BIN})`);
  const dir = mkdtempSync(join(tmpdir(), "orbyn-e2e-"));
  const fake = resolve(BIN, "../orbyn-fake-engine");
  const engines = options.scenes
    ? { ORBYN_CLAUDE_BIN: join(dir, "no-claude"), ORBYN_CODEX_BIN: SCRIPTED_ENGINE, ORBYN_E2E_FAKE: fake }
    : options.claudeUsage
      ? { ORBYN_CLAUDE_BIN: USAGE_ENGINE, ORBYN_CODEX_BIN: fake, ORBYN_E2E_FAKE: fake, ORBYN_E2E_USAGE: JSON.stringify(options.claudeUsage) }
      : options.fakeEngines
      ? { ORBYN_CLAUDE_BIN: fake, ORBYN_CODEX_BIN: fake }
      : // Never an installed engine, so a run reads the same on every machine.
        { ORBYN_CLAUDE_BIN: join(dir, "no-claude"), ORBYN_CODEX_BIN: join(dir, "no-codex") };
  if (options.engineLaunchLog) Object.assign(engines, { ORBYN_FAKE_LAUNCH_FILE: options.engineLaunchLog });
  if (options.nativeSessions) Object.assign(engines, { ORBYN_FAKE_ACP_NATIVE: options.nativeSessions });
  if (options.fakeOneShotFile) Object.assign(engines, { ORBYN_FAKE_ONE_SHOT_FILE: options.fakeOneShotFile });
  const forge = options.forge
    ? standInGh(dir, options.forge === true ? [{ number: 42, title: "Fix the login" }, { number: 77, title: "Tidy the docs" }] : options.forge, options.starred)
    : null;
  const inherited: NodeJS.ProcessEnv = {};
  for (const name of ["PATH", "Path", "SystemRoot", "SystemDrive", "WINDIR", "COMSPEC", "PATHEXT", "TEMP", "TMP", "TMPDIR", "LANG", "LC_ALL"]) {
    if (process.env[name] !== undefined) inherited[name] = process.env[name];
  }
  const profile = {
    HOME: dir, USERPROFILE: dir, CFFIXED_USER_HOME: dir,
    XDG_CONFIG_HOME: join(dir, ".config"), XDG_CACHE_HOME: join(dir, ".cache"),
    XDG_DATA_HOME: join(dir, ".local/share"), XDG_STATE_HOME: join(dir, ".local/state"),
    XDG_RUNTIME_DIR: join(dir, ".run"), APPDATA: join(dir, ".appdata/roaming"), LOCALAPPDATA: join(dir, ".appdata/local"),
  };
  for (const path of Object.values(profile)) mkdirSync(path, { recursive: true, mode: 0o700 });
  const ui = (options.builtUi ?? process.env.ORBYN_E2E_BUILT_UI !== "0") ? resolve(WEB, "dist") : null;
  if (ui && !existsSync(join(ui, "index.html"))) throw new Error("Build this checkout's production UI first: npm run build (it is built once per run unless ORBYN_E2E_BUILT_UI=0)");
  const engineHostEnv = options.engineHost
    ? {
        ORBYN_ENGINE_HOST: options.engineHost.program,
        ...(options.engineHost.claude !== undefined ? { ORBYN_ENGINE_HOST_CLAUDE: options.engineHost.claude ? "1" : "0" } : {}),
        ...(options.engineHost.cursor !== undefined ? { ORBYN_ENGINE_HOST_CURSOR: options.engineHost.cursor ? "1" : "0" } : {}),
        ...(options.engineHost.pi !== undefined ? { ORBYN_ENGINE_HOST_PI: options.engineHost.pi ? "1" : "0" } : {}),
        ...(options.engineHost.acp !== undefined ? { ORBYN_ENGINE_HOST_ACP: options.engineHost.acp ? "1" : "0" } : {}),
      }
    : {};
  const service = spawn(BIN, ["serve", "--data-dir", join(dir, "data"), "--workspace-url", makeLibrary(dir), ...(options.parentStdin ? ["--parent-stdin"] : []), ...(ui ? ["--ui-dir", ui] : [])], {
    // A home of its own, so no real engine history or login is read.
    env: { ...inherited, ...profile, ...engines, ...(options.crewPreview === false ? { ORBYN_CREW_PREVIEW: "0" } : options.crewPreview === true ? { ORBYN_CREW_PREVIEW: "1" } : {}), ...(options.backgroundWatchIntervalSecs ? { ORBYN_CREW_BACKGROUND_WATCH_INTERVAL_SECS: String(options.backgroundWatchIntervalSecs) } : {}), ...(options.devBackgroundWatchIntervalMs ? { ORBYN_DEV_BACKGROUND_WATCH_INTERVAL_MS: String(options.devBackgroundWatchIntervalMs) } : {}), ...(options.watchWindowSecs ? { ORBYN_CREW_WATCH_WINDOW_SECS: String(options.watchWindowSecs) } : {}), ...(options.seedProposals ? { ORBYN_DEV_SEED_PROPOSALS: "1" } : {}), ...(options.seedMerges ? { ORBYN_DEV_SEED_MERGES: "1" } : {}), ...(options.keychainUnavailable ? { ORBYN_E2E_KEYCHAIN_UNAVAILABLE: "1" } : {}), ...(options.issues === false ? { ORBYN_ISSUES: "0" } : options.issues === true ? { ORBYN_ISSUES: "1" } : {}), ...(options.multiRepo === false ? { ORBYN_MULTI_REPO: "0" } : options.multiRepo === true ? { ORBYN_MULTI_REPO: "1" } : {}), ...(options.engineUrl !== undefined ? { ORBYN_ENGINE_URL: options.engineUrl } : {}), ...engineHostEnv, ...(options.env ?? {}), ORBYN_KNOWN_ENGINE_IDS: options.discoverKnownEngines ? undefined : "[]", ...(options.registry ? { ORBYN_ACP_REGISTRY_URL: options.registry } : {}), PATH: `${forge ? `${forge.bin}${delimiter}` : ""}${(options.path ?? []).map((dir) => `${dir}${delimiter}`).join("")}${process.env.PATH}`, ORBYN_GH_STATE: forge?.state ?? "", ORBYN_GH_LOG: forge?.log ?? "", ORBYN_BROWSER: previewBrowser(dir), ORBYN_BROWSER_HEADLESS: "1", ORBYN_OFFLINE: "1", ...(options.enforcePersonKey ? {} : { ORBYN_DEV_DISABLE_PERSON_KEY: "1" }), GIT_AUTHOR_NAME: "Test", GIT_AUTHOR_EMAIL: "test@example.com", GIT_COMMITTER_NAME: "Test", GIT_COMMITTER_EMAIL: "test@example.com", CLAUDE_CONFIG_DIR: join(dir, "claude"), CODEX_HOME: join(dir, "codex") },
    stdio: ["pipe", "pipe", "inherit"],
  });
  const ready = await new Promise<{ url: string; token: string; person_key?: string }>((done, fail) => {
    service.once("exit", (code) => fail(new Error(`orbynd exited with ${code}`)));
    createInterface({ input: service.stdout }).once("line", (line) => done(JSON.parse(line) as never));
  });
  const port = ui ? null : await freePort();
  const vite = ui ? null : spawn(process.execPath, [resolve(WEB, "node_modules/vite/bin/vite.js"), "--port", String(port), "--strictPort", "--bypass-lock"], {
    cwd: WEB,
    env: { ...process.env, ORBYN_API: ready.url, NO_COLOR: "1" },
    stdio: ["ignore", "pipe", "ignore"],
  });
  if (vite && port !== null) await viteReady(vite, port);
  const folder = join(dir, "my-folder");
  mkdirSync(folder);
  const repo = join(dir, "my-repo");
  mkdirSync(repo);
  writeFileSync(join(repo, "README.md"), "# Repo\n");
  git(repo, "init", "-q", "-b", "main");
  git(repo, "add", ".");
  git(repo, "-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-qm", "First");
  if (options.forge) {
    // A real remote on disk, named so the service takes it for GitHub.
    const remote = join(dir, "github.com/o/r.git");
    execFileSync("git", ["init", "-q", "--bare", "-b", "main", remote]);
    git(repo, "remote", "add", "origin", remote);
    git(repo, "push", "-q", "origin", "main");
    git(repo, "fetch", "-q", "origin");
  }
  return {
    url: ready.url,
    dataDir: join(dir, "data"),
    binDir: join(dir, "bin"),
    folder,
    repo,
    remote: join(dir, "github.com/o/r.git"),
    fakeEngine: fake,
    personKey: ready.person_key,
    shell: (message) => {
      if (!options.parentStdin || !service.stdin) throw new Error("shell() needs a service started with parentStdin.");
      service.stdin.write(`${JSON.stringify(message)}\n`);
    },
    ghPull: (number) =>
      readForgeState(forge?.state ?? "").pulls.find((pull) => pull.number === number) ?? {},
    ghEdit: (number, patch) => {
      editForgeState(forge?.state ?? "", number, patch);
    },
    ghCalls: () =>
      forge
        ? readFileSync(forge.log, "utf8")
            .split("\n")
            .filter(Boolean)
            .map((line) => JSON.parse(line) as string[])
        : [],
    page: ui ? `${ready.url}/?token=${ready.token}` : `http://localhost:${port}/?token=${ready.token}`,
    async api<T>(method: string, path: string, body?: unknown) {
      const response = await fetch(`${ready.url}${path}`, {
        method,
        headers: {
          Authorization: `Bearer ${ready.token}`,
          ...(body === undefined ? {} : { "Content-Type": "application/json" }),
        },
        body: body === undefined ? undefined : JSON.stringify(body),
      });
      if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${await response.text()}`);
      const text = await response.text();
      return (text ? JSON.parse(text) : undefined) as T;
    },
    async events(threadId, stop, timeoutMs = 20_000) {
      const controller = new AbortController();
      const timer = setTimeout(() => controller.abort(), timeoutMs);
      const frames: WireThreadEvent[] = [];
      try {
        // A fresh stream with no Last-Event-ID replays from the thread's first event, then follows live.
        const response = await fetch(`${ready.url}/api/threads/${encodeURIComponent(threadId)}/events`, {
          signal: controller.signal,
          headers: { Authorization: `Bearer ${ready.token}`, Accept: "text/event-stream" },
        });
        if (!response.ok || !response.body) throw new Error(`events ${threadId}: ${response.status}`);
        const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
        let buffer = "";
        for (;;) {
          const { value, done } = await reader.read();
          if (done) break;
          buffer += value;
          for (let at = buffer.indexOf("\n"); at >= 0; at = buffer.indexOf("\n")) {
            const line = buffer.slice(0, at).replace(/\r$/, "");
            buffer = buffer.slice(at + 1);
            if (!line.startsWith("data:")) continue;
            const payload = line.slice(5).trim();
            if (!payload) continue;
            const event = JSON.parse(payload) as WireThreadEvent;
            frames.push(event);
            if (stop(event)) {
              controller.abort();
              return frames;
            }
          }
        }
      } finally {
        clearTimeout(timer);
      }
      throw new Error(`the service's log for thread ${threadId} did not reach the expected event (${frames.length} frames)`);
    },
    async stop() {
      const children = [service, ...(vite ? [vite] : [])];
      const gone = children.filter((child) => child.exitCode === null).map((child) => once(child, "exit"));
      if (options.parentStdin) service.stdin?.end();
      else service.kill();
      vite?.kill();
      await Promise.all(gone);
      // An engine or preview the service just stopped can still be closing its files.
      await removeRunDir(dir);
    },
  };
}

/** The service provisions its own library; this only covers one that hasn't. */
export async function libraryReady(service: Service) {
  // A service starts on an empty library here, with no bundle and offline.
  const { library } = await service.api<{ library?: { snapshot?: boolean } }>("GET", "/api/workspace");
  if (library?.snapshot) await service.api("POST", "/api/workspace/setup", {});
}

/** A running service with one trusted repository, for specs that start from a thread. */
export async function startProject(options: ServiceOptions = {}) {
  const service = await startService(options);
  await libraryReady(service);
  const project = await service.api<{ id: string }>("POST", "/api/projects/add", { path: service.repo });
  await service.api("POST", `/api/projects/${project.id}/trust`);
  const engines = await service.api<{ id: string; name: string }[]>("GET", "/api/engines");
  return { service, projectId: project.id, engines };
}

/** A write that starts a turn on a thread: the routes the composer's Send reaches. The id is captured, not skipped. */
const THREAD_WRITE = /^\/api\/threads\/([^/]+)\/(?:runs|queue|steer)$/;

/**
 * Sends from the composer and waits for the service to take the prompt. Until then
 * the thread still reads as idle, so `settled` would pass before the run began.
 * A slash command stays in the client.
 *
 * With `thread`, both halves of the send belong to that thread. The composer's field is named for the thread it is
 * bound to (`Message <title>`), so the field this types into is that thread's own composer: a window still showing the
 * thread it was on, or still saying "Loading thread", has no such field and the send waits. The response it waits for
 * is a write to that thread's own route, so a response that belongs to another thread cannot satisfy it.
 */
export async function send(page: Page, text: string, thread?: { id: string; title: string }) {
  const box = thread
    ? page.getByRole("textbox", { name: `Message ${thread.title}`, exact: true })
    : page.getByRole("textbox", { name: /^Message/ });
  await box.fill(text);
  // The composer ignores Enter until it can send: the draft's Send control stays disabled while
  // the model defaults, the engine list and the checkout load, and a press made in that window is
  // dropped, so no run request ever leaves. Wait for the control itself to say the composer is ready.
  const composer = page.locator("form.composer").filter({ has: box });
  await expect(composer.locator('button.send-btn[type="submit"]')).toBeEnabled();
  const taken = text.startsWith("/")
    ? null
    : page.waitForResponse((response) => {
        if (response.request().method() !== "POST") return false;
        const wrote = THREAD_WRITE.exec(new URL(response.url()).pathname);
        if (wrote === null) return false;
        return thread === undefined || decodeURIComponent(wrote[1] ?? "") === thread.id;
      });
  await box.press("Enter");
  await taken;
}

export const threadIdOf = (page: Page) => decodeURIComponent(page.url().split("/threads/")[1] ?? "");

/** Waits until the thread has no run going. */
export async function settled(service: Service, id: string) {
  await expect
    .poll(async () => (await service.api<{ active_run: unknown }>("GET", `/api/threads/${id}`)).active_run, { timeout: 15_000 })
    .toBeNull();
}

/** Open the reference's selected project detail rather than an all-projects card. */
export async function projectSettingsUrl(service: Service, projectId: string, section = "projects"): Promise<string> {
  const catalog = await service.api<import("../../src/generated/ProjectScopeCatalog").ProjectScopeCatalog>("POST", "/api/settings/project-scopes", {});
  const group = catalog.groups.find((entry) => entry.members.some((member) => member.project_id === projectId));
  if (!group) throw new Error("Fixture project is missing from its settings catalog");
  return `${service.page}#/settings/${section}?project=${encodeURIComponent(group.key)}&checkout=${encodeURIComponent(projectId)}`;
}

/**
 * Waits for any slide animation on `.context[data-moves]` or `.drawer[data-moves]` to finish so callers measuring
 * bounds right after opening do not read mid-transition coordinates.
 */
async function waitForContextSettled(page: Page) {
  await page.evaluate(async () => {
    await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
    const targets = document.querySelectorAll<HTMLElement>(".context[data-moves], .drawer[data-moves]");
    await Promise.all(
      [...targets].flatMap((el) => el.getAnimations({ subtree: false }).map((a) => a.finished.catch(() => undefined))),
    );
  });
}

/**
 * Opens the thread's Details tab in the right panel and returns its Thread details group.
 */
export async function openDetails(page: Page) {
  const card = page.getByRole("group", { name: "Thread details" });
  if (!(await card.isVisible())) {
    const menu = page.getByRole("button", { name: "Thread menu", exact: true });
    // A freshly started dev server compiles the page on its first load.
    await expect(menu).toBeVisible({ timeout: 30_000 });
    await menu.click();
    await page.getByRole("menuitem", { name: "Details", exact: true }).click();
  }
  await expect(card).toBeVisible();
  await waitForContextSettled(page);
  return card;
}

/**
 * Toggles the thread's Terminal drawer from the thread header's Thread menu.
 */
export async function toggleTerminal(page: Page) {
  const menu = page.getByRole("button", { name: "Thread menu", exact: true });
  // A freshly started dev server compiles the page on its first load.
  await expect(menu).toBeVisible({ timeout: 30_000 });
  await menu.click();
  await page.getByRole("menuitem", { name: "Terminal", exact: true }).click();
  await waitForContextSettled(page);
}

/**
 * Switches the left bar to Files, the explorer, and returns its tree. Files of the checkout open from it as tabs in the side
 * panel; there is no Files tab in the panel itself.
 */
export async function openExplorer(page: Page) {
  const switcher = page.getByRole("tablist", { name: "Left bar view" });
  await expect(switcher).toBeVisible({ timeout: 30_000 });
  const files = switcher.getByRole("tab", { name: "Files", exact: true });
  if ((await files.getAttribute("aria-selected")) !== "true") await files.click();
  const tree = page.getByRole("tree", { name: "Projects, worktrees and files" });
  await expect(tree).toBeVisible();
  return tree;
}

/**
 * Opens the thread's side panel if it is closed and, when a tab is named ("Diff" for Changes, "Browser", "Activity",
 * "Side chat", "Tools"), selects it. Returns the panel. The panel is closed on a narrower window until the
 * title bar's Show side panel button turns it on.
 */
export async function openPanelTab(page: Page, name?: string) {
  const toggle = page.getByRole("button", { name: "Show side panel", exact: true });
  // A freshly started dev server compiles the page on its first load.
  await expect(toggle).toBeVisible({ timeout: 30_000 });
  if ((await toggle.getAttribute("aria-pressed")) !== "true") await toggle.click();
  const panel = page.getByRole("complementary", { name: "Thread context" });
  await expect(panel).toBeVisible();
  await waitForContextSettled(page);
  if (name === undefined) return panel;
  // The panel starts with no tab: a tab that is not in the strip opens from the + launcher. The Diff tab is named Changes.
  const label = name === "Diff" ? "Changes" : name;
  const tab = panel.getByRole("tab", { name: label, exact: true });
  if ((await tab.count()) === 0) {
    await panel.getByRole("button", { name: "Open a tab", exact: true }).click();
    await page.getByRole("menuitem", { name: label }).click();
  }
  await expect(tab).toBeVisible();
  if ((await tab.getAttribute("aria-selected")) !== "true") await tab.click();
  await expect(tab).toHaveAttribute("aria-selected", "true");
  return panel;
}
