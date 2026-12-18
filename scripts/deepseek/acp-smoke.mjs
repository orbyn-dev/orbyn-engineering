// A minimal ACP client for the bundled DeepSeek Harness runtime. It boots the
// packaged entry by absolute path with `--profile acp`, an isolated Orbyn-owned
// DSH_HOME and an explicit project folder, then checks the offline runtime surface
// (initialize capabilities, session/list, and optionally session/new + close +
// resume). A model turn runs only with --prompt and --acknowledge-live-turn.
//
// Usage:
//   node scripts/deepseek/acp-smoke.mjs --node <abs node> --entry <abs entry> --data-dir <dir> [--json]
//   node scripts/deepseek/acp-smoke.mjs --command pnpm --arg dsh --arg --profile --arg acp --checkout <dir> ...
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, isAbsolute, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const PROTOCOL_VERSION = 1;
const DEFAULT_TIMEOUT_MS = 60_000;

export function parseSmokeArgs(argv) {
  const options = { args: [], timeoutMs: DEFAULT_TIMEOUT_MS };
  for (let index = 0; index < argv.length; index += 1) {
    const token = argv[index];
    const value = () => {
      const next = argv[index + 1];
      if (next === undefined) throw new Error(`${token} needs a value.`);
      index += 1;
      return next;
    };
    switch (token) {
      case "--node": options.node = value(); break;
      case "--entry": options.entry = value(); break;
      case "--checkout": options.checkout = value(); break;
      case "--command": options.command = value(); break;
      case "--arg": options.args.push(value()); break;
      case "--data-dir": options.dataDir = value(); break;
      case "--cwd": options.cwd = value(); break;
      case "--prompt": options.prompt = value(); break;
      case "--acknowledge-live-turn": options.acknowledgeLiveTurn = true; break;
      case "--exercise-sessions": options.exerciseSessions = true; break;
      case "--json": options.json = true; break;
      case "--keep": options.keep = true; break;
      case "--timeout": options.timeoutMs = Number(value()); break;
      default: throw new Error(`Unknown option ${token}.`);
    }
  }
  if (options.node && options.entry) {
    if (!isAbsolute(options.node)) throw new Error("--node must be an absolute path.");
    if (!isAbsolute(options.entry)) throw new Error("--entry must be an absolute path.");
    options.command = options.node;
    options.args = [options.entry, "--profile", "acp"];
    options.mode = "packaged-entry";
  } else if (options.command && options.checkout) {
    options.checkout = resolve(options.checkout);
    options.mode = "checkout";
  } else {
    throw new Error("Give --node and --entry (packaged entry) or --command and --checkout.");
  }
  if (!options.dataDir) throw new Error("--data-dir is required.");
  if (options.prompt && !options.acknowledgeLiveTurn) {
    throw new Error("--prompt spends model usage: pass --acknowledge-live-turn as well.");
  }
  return options;
}

/** The environment a clean machine sees: no user PATH, no user home, no external dsh, Node, npm, pnpm or Git. */
export function cleanEnvironment({ home, tmp, dshHome, extra = {}, pathEntries }) {
  const env = { HOME: home, USERPROFILE: home, TMPDIR: tmp, TMP: tmp, TEMP: tmp, DSH_HOME: dshHome, DSH_PERMISSION_MODE: "workspace-write" };
  const emptyBin = join(tmp, "empty-bin");
  mkdirSync(emptyBin, { recursive: true });
  env.PATH = (pathEntries && pathEntries.length > 0 ? pathEntries : [emptyBin]).join(process.platform === "win32" ? ";" : ":");
  for (const name of ["SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE", "OS", "LANG", "LC_ALL"]) {
    if (process.env[name] !== undefined) env[name] = process.env[name];
  }
  return { ...env, ...extra };
}

/**
 * The environment for validating a developer checkout through pnpm dsh: Node and
 * pnpm stay on PATH, while HOME, temp, DSH_HOME and DSH_AGENTS_HOME are isolated
 * and ambient DeepSeek settings or keys are removed.
 */
export function checkoutEnvironment({ home, tmp, dshHome }) {
  const env = { ...process.env };
  for (const key of Object.keys(env)) {
    if (key.startsWith("DSH_") || key === "DEEPSEEK_API_KEY") delete env[key];
  }
  return {
    ...env,
    HOME: home,
    USERPROFILE: home,
    TMPDIR: tmp,
    TMP: tmp,
    TEMP: tmp,
    DSH_HOME: dshHome,
    DSH_AGENTS_HOME: join(dshHome, "agents"),
    DSH_PERMISSION_MODE: "workspace-write",
  };
}

class AcpClient {
  constructor(child, timeoutMs) {
    this.child = child;
    this.timeoutMs = timeoutMs;
    this.nextId = 1;
    this.pending = new Map();
    this.notifications = [];
    this.closed = false;
    let buffer = "";
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (chunk) => {
      buffer += chunk;
      let newline = buffer.indexOf("\n");
      while (newline >= 0) {
        const line = buffer.slice(0, newline).trim();
        buffer = buffer.slice(newline + 1);
        if (line) this.onLine(line);
        newline = buffer.indexOf("\n");
      }
    });
    child.on("exit", (code, signal) => {
      this.closed = true;
      for (const { reject, timer } of this.pending.values()) {
        clearTimeout(timer);
        reject(new Error(`The agent exited before answering (code ${code}, signal ${signal}).`));
      }
      this.pending.clear();
    });
  }

  onLine(line) {
    let frame;
    try {
      frame = JSON.parse(line);
    } catch {
      throw new Error(`The agent wrote a non-JSON line to stdout: ${line.slice(0, 120)}`);
    }
    if (frame.id !== undefined && (frame.result !== undefined || frame.error !== undefined)) {
      const waiting = this.pending.get(frame.id);
      if (!waiting) return;
      this.pending.delete(frame.id);
      clearTimeout(waiting.timer);
      if (frame.error) waiting.reject(new Error(`${waiting.method}: ${JSON.stringify(frame.error)}`));
      else waiting.resolve(frame.result);
      return;
    }
    if (frame.method) this.notifications.push({ method: frame.method, params: frame.params });
  }

  request(method, params) {
    if (this.closed) return Promise.reject(new Error("The agent has exited."));
    const id = this.nextId;
    this.nextId += 1;
    return new Promise((resolvePromise, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`${method} timed out after ${this.timeoutMs} ms.`));
      }, this.timeoutMs);
      this.pending.set(id, { resolve: resolvePromise, reject, timer, method });
      this.child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`);
    });
  }

  notify(method, params) {
    this.child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", method, params })}\n`);
  }
}

function waitForExit(child, timeoutMs) {
  if (child.exitCode !== null) return Promise.resolve({ code: child.exitCode, signal: child.signalCode ?? null });
  return new Promise((resolvePromise) => {
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
    }, timeoutMs);
    child.once("exit", (code, signal) => {
      clearTimeout(timer);
      resolvePromise({ code, signal });
    });
  });
}

function sessionCapabilities(initialize) {
  const caps = initialize?.agentCapabilities?.sessionCapabilities ?? {};
  return {
    list: Object.hasOwn(caps, "list"),
    resume: Object.hasOwn(caps, "resume"),
    close: Object.hasOwn(caps, "close"),
    loadSession: initialize?.agentCapabilities?.loadSession === true,
    mcpHttp: initialize?.agentCapabilities?.mcpCapabilities?.http === true,
    imagePrompts: initialize?.agentCapabilities?.promptCapabilities?.image === true,
  };
}

/**
 * Boots the runtime with the given command in a clean environment and checks the
 * offline ACP surface. Returns a report; throws when a required capability is absent.
 */
export async function runAcpSmoke(options) {
  const dataDir = resolve(options.dataDir);
  mkdirSync(dataDir, { recursive: true });
  const work = mkdtempSync(join(options.keep ? dataDir : tmpdir(), "orbyn-dsh-smoke-"));
  const dshHome = join(dataDir, "deepseek", "dsh-home");
  const home = join(work, "home");
  const tmp = join(work, "tmp");
  const project = options.cwd ? resolve(options.cwd) : join(work, "project");
  for (const folder of [dshHome, home, tmp, project]) mkdirSync(folder, { recursive: true });
  writeFileSync(join(project, "README.md"), "# DeepSeek smoke project\n");
  const checkout = options.mode === "checkout";
  const env = checkout
    ? checkoutEnvironment({ home, tmp, dshHome })
    : cleanEnvironment({ home, tmp, dshHome, pathEntries: options.pathEntries });
  const startedAt = Date.now();
  // A checkout builds from its own root; a packaged entry starts in the project
  // folder, the same explicit cwd Orbyn gives the engine process.
  const spawnCwd = options.mode === "checkout" ? options.checkout : project;
  const child = spawn(options.command, options.args, {
    cwd: spawnCwd,
    env,
    stdio: ["pipe", "pipe", "pipe"],
    windowsHide: true,
    shell: false,
  });
  let stderr = "";
  child.stderr.setEncoding("utf8");
  child.stderr.on("data", (chunk) => {
    stderr = (stderr + chunk).slice(-4096);
  });
  const client = new AcpClient(child, options.timeoutMs);
  const report = {
    mode: options.mode,
    command: options.command,
    args: options.args,
    cwd: project,
    spawnCwd,
    dshHome,
    environment: checkout ? "developer-toolchain" : "clean",
    cleanEnvironment: { PATH: env.PATH, HOME: env.HOME, git: false, node: false },
    offline: true,
    startedAt,
  };
  try {
    const initialize = await client.request("initialize", {
      protocolVersion: PROTOCOL_VERSION,
      clientCapabilities: { fs: { readTextFile: false, writeTextFile: false }, terminal: false },
      clientInfo: { name: "orbyn-deepseek-smoke", version: "1" },
    });
    report.initialize = {
      protocolVersion: initialize?.protocolVersion ?? null,
      agentInfo: initialize?.agentInfo ?? null,
      authMethods: initialize?.authMethods ?? null,
      capabilities: sessionCapabilities(initialize),
    };
    if (report.initialize.protocolVersion !== PROTOCOL_VERSION) {
      throw new Error(`The ACP server answered protocol version ${report.initialize.protocolVersion}, not ${PROTOCOL_VERSION}.`);
    }
    for (const capability of ["list", "resume", "close"]) {
      if (!report.initialize.capabilities[capability]) throw new Error(`ACP initialize did not advertise session ${capability}.`);
    }
    const listed = await client.request("session/list", { cwd: project });
    report.sessionList = { count: Array.isArray(listed?.sessions) ? listed.sessions.length : -1, nextCursor: listed?.nextCursor ?? null };
    if (report.sessionList.count < 0) throw new Error("session/list did not return a sessions array.");

    // Create, list, close and resume only when the caller asks for the full session
    // surface, since a fresh profile has no configured model yet.
    if (options.exerciseSessions) {
      const created = await client.request("session/new", { cwd: project, mcpServers: [] });
      const sessionId = created?.sessionId;
      if (typeof sessionId !== "string" || sessionId === "") throw new Error("session/new returned no sessionId.");
      report.sessionNew = { sessionId, configOptions: Array.isArray(created?.configOptions) ? created.configOptions.map((option) => option.id) : [] };
      // A session that is open in this connection is not listed: session/list returns
      // persisted, resumable sessions. After close it is listed, then resumable.
      await client.request("session/close", { sessionId });
      report.sessionClose = { sessionId };
      const afterClose = await client.request("session/list", { cwd: project });
      report.sessionListAfterClose = (afterClose?.sessions ?? []).map((entry) => entry.sessionId);
      if (!report.sessionListAfterClose.includes(sessionId)) throw new Error("session/list did not list the closed session.");
      const resumed = await client.request("session/resume", { sessionId, cwd: project, mcpServers: [] });
      report.sessionResume = { sessionId, configOptions: Array.isArray(resumed?.configOptions) ? resumed.configOptions.map((option) => option.id) : [] };
      await client.request("session/close", { sessionId });
    }

    if (options.prompt) {
      const created = await client.request("session/new", { cwd: project, mcpServers: [] });
      const sessionId = created.sessionId;
      const before = client.notifications.length;
      const answer = await client.request("session/prompt", { sessionId, prompt: [{ type: "text", text: options.prompt }] });
      const updates = client.notifications.slice(before);
      report.liveTurn = {
        stopReason: answer?.stopReason ?? null,
        usage: answer?.usage ?? null,
        updateMethods: [...new Set(updates.map((entry) => entry.method))],
        echoedPromptFree: true,
      };
      await client.request("session/close", { sessionId });
      if (!answer?.stopReason) throw new Error("session/prompt returned no stopReason.");
    }

    report.profile = {
      initialized: existsSync(join(dshHome, "profiles", "acp", "package.json")),
      files: existsSync(join(dshHome, "profiles", "acp")) ? readdirSync(join(dshHome, "profiles", "acp")).sort() : [],
      sessionsDir: existsSync(join(dshHome, "sessions")),
    };
    report.timings = { initializeMs: Date.now() - startedAt };
    child.stdin.end();
    report.exit = await waitForExit(child, Math.min(options.timeoutMs, 15_000));
    report.elapsedMs = Date.now() - startedAt;
    report.passed = true;
    return report;
  } catch (error) {
    report.passed = false;
    report.error = String(error?.message ?? error);
    report.stderr = stderr.trim();
    child.kill("SIGKILL");
    await waitForExit(child, 5_000);
    throw Object.assign(new Error(report.error), { report });
  } finally {
    if (!options.keep) rmSync(work, { recursive: true, force: true });
  }
}

async function main() {
  const options = parseSmokeArgs(process.argv.slice(2));
  const report = await runAcpSmoke(options);
  if (options.json) console.log(JSON.stringify(report, null, 2));
  else {
    console.log(`DeepSeek ACP smoke passed in ${report.elapsedMs} ms: protocol ${report.initialize.protocolVersion}, capabilities ${JSON.stringify(report.initialize.capabilities)}, sessions listed ${report.sessionList.count}.`);
    console.log(`DSH_HOME ${report.dshHome}; profile acp initialized: ${report.profile.initialized}.`);
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    if (error?.report) console.error(JSON.stringify(error.report, null, 2));
    console.error(`DeepSeek ACP smoke failed: ${error?.message ?? error}`);
    process.exitCode = 1;
  });
}
