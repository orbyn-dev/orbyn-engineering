// ACP client terminals (`terminal/*`) and policy-gated workspace file access (`fs/*`).

import { spawn as nodeSpawn } from "node:child_process";
import fs from "node:fs/promises";
import path from "node:path";
import {
  acpCanonicalPathForContainment,
  acpCheckablePath,
  acpClientExecuteDisposition,
  acpPathIsWithinRoot,
  acpPermissionDisposition,
  resolveAcpPermissionPath,
  unknownRecord,
} from "./clientPolicy.mjs";

export const MAX_LIVE_TERMINALS = 16;
export const MAX_UNRELEASED_TERMINALS = 64;
export const MAX_RETAINED_TERMINALS = 32;
export const MAX_RETAINED_OUTPUT_BYTES = 16 * 1024 * 1024;
export const DEFAULT_OUTPUT_BYTE_LIMIT = 4 * 1024 * 1024;
export const MAX_OUTPUT_BYTE_LIMIT = 8 * 1024 * 1024;
const OUTPUT_DRAIN_GRACE_MS = 1_000;

export class AcpClientTerminalError extends Error {
  constructor(message, code = -32603, cause = undefined) {
    super(message, cause === undefined ? undefined : { cause });
    this.name = "AcpClientTerminalError";
    this.code = code;
  }
}

function trimOutputStart(state, bytes) {
  let remaining = Math.min(bytes, state.bytes);
  while (remaining > 0 && state.chunks.length > 0) {
    const head = state.chunks[0];
    if (head.byteLength <= remaining) {
      state.chunks.shift();
      state.bytes -= head.byteLength;
      remaining -= head.byteLength;
    } else {
      state.chunks[0] = head.subarray(remaining);
      state.bytes -= remaining;
      remaining = 0;
    }
    state.truncated = true;
  }
}

function appendOutput(state, chunk) {
  if (chunk.byteLength === 0) return;
  state.chunks.push(chunk);
  state.bytes += chunk.byteLength;
  if (state.bytes > state.limit) trimOutputStart(state, state.bytes - state.limit);
}

function readOutput(state) {
  let combined = Buffer.concat(state.chunks, state.bytes);
  if (state.truncated) {
    // Advance past any leading UTF-8 continuation bytes so truncation lands on a char boundary.
    let start = 0;
    while (start < combined.byteLength && (combined[start] & 0b1100_0000) === 0b1000_0000) {
      start += 1;
    }
    combined = combined.subarray(start);
  }
  return combined.toString("utf8");
}

function mergeEnvironments(isWindows, layers) {
  const vars = new Map();
  for (const layer of layers) {
    for (const [name, value] of layer) {
      if (value === undefined) continue;
      vars.set(isWindows ? name.toUpperCase() : name, [name, value]);
    }
  }
  return Object.fromEntries(vars.values());
}

function resolveContainedPath(rawPath, cwd, extraRoots = []) {
  const checkable = acpCheckablePath(rawPath);
  if (checkable === undefined) {
    throw new AcpClientTerminalError("Path is not checkable for workspace containment.", -32602);
  }
  const resolvedRoot = resolveAcpPermissionPath(cwd, process.cwd());
  const canonicalRoot = resolvedRoot === undefined ? undefined : acpCanonicalPathForContainment(resolvedRoot);
  if (canonicalRoot === undefined) {
    throw new AcpClientTerminalError("Workspace root could not be canonicalized.", -32603);
  }
  const roots = [canonicalRoot];
  for (const extra of extraRoots) {
    if (typeof extra !== "string") continue;
    const resolvedExtra = resolveAcpPermissionPath(extra, resolvedRoot);
    const canonicalExtra = resolvedExtra === undefined ? undefined : acpCanonicalPathForContainment(resolvedExtra);
    if (canonicalExtra !== undefined) roots.push(canonicalExtra);
  }
  const resolvedTarget = resolveAcpPermissionPath(checkable, resolvedRoot);
  const canonicalTarget = resolvedTarget === undefined ? undefined : acpCanonicalPathForContainment(resolvedTarget);
  if (canonicalTarget === undefined || !roots.some((root) => acpPathIsWithinRoot(canonicalTarget, root))) {
    throw new AcpClientTerminalError(`Path "${rawPath}" escapes workspace containment.`, -32603);
  }
  return canonicalTarget;
}

export function createClientTerminals({
  cwd,
  policy,
  grants,
  shellCommands = false,
  env,
  getTurnKey,
  forceKillAfterMs = 5_000,
  spawnImpl = nodeSpawn,
  isWindows = process.platform === "win32",
} = {}) {
  const terminals = new Map();
  let nextTerminalNumber = 1;

  const extraRoots = () => [
    ...(Array.isArray(policy?.sandboxPolicy?.writableRoots) ? policy.sandboxPolicy.writableRoots : []),
    ...(Array.isArray(policy?.workspace?.extraRoots) ? policy.workspace.extraRoots : []),
  ];

  const enforceTotalOutputLimit = () => {
    let total = 0;
    for (const terminal of terminals.values()) total += terminal.buffer.bytes;
    let excess = total - MAX_RETAINED_OUTPUT_BYTES;
    if (excess <= 0) return;
    for (const terminal of terminals.values()) {
      const before = terminal.buffer.bytes;
      trimOutputStart(terminal.buffer, excess);
      excess -= before - terminal.buffer.bytes;
      if (excess <= 0) return;
    }
  };

  const pruneReleasedSnapshots = () => {
    const released = [...terminals.values()].filter((terminal) => terminal.released);
    let retainedBytes = released.reduce((sum, terminal) => sum + terminal.buffer.bytes, 0);
    while (released.length > MAX_RETAINED_TERMINALS || retainedBytes > MAX_RETAINED_OUTPUT_BYTES) {
      const oldest = released.shift();
      if (oldest === undefined) break;
      retainedBytes -= oldest.buffer.bytes;
      terminals.delete(oldest.terminalId);
    }
  };

  const requireTerminal = (sessionId, terminalId, operation) => {
    const terminal = terminals.get(terminalId);
    if (terminal === undefined || terminal.sessionId !== sessionId || terminal.released) {
      throw new AcpClientTerminalError(
        `ACP ${operation} received an unknown terminal ID '${terminalId}'.`,
        -32602,
      );
    }
    return terminal;
  };

  const assertExecuteAllowed = () => {
    if (!policy) return;
    const disposition = acpClientExecuteDisposition(policy);
    if (disposition === "allow") return;
    const turnKey = typeof getTurnKey === "function" ? getTurnKey() : null;
    if (disposition === "ask" && grants?.allowsExecute(turnKey) === true) return;
    throw new AcpClientTerminalError("Terminal execution is not permitted by client policy.", -32603);
  };

  const create = async (request) => {
    const req = unknownRecord(request);
    if (req === undefined || typeof req.command !== "string" || req.command.trim().length === 0) {
      throw new AcpClientTerminalError("ACP terminal/create requires a command.", -32602);
    }
    assertExecuteAllowed();

    let liveCount = 0;
    let unreleasedCount = 0;
    for (const terminal of terminals.values()) {
      if (!terminal.released) {
        unreleasedCount += 1;
        if (terminal.exitStatus === undefined) liveCount += 1;
      }
    }
    if (unreleasedCount >= MAX_UNRELEASED_TERMINALS) {
      throw new AcpClientTerminalError(
        `ACP terminal/create exceeded the limit of ${MAX_UNRELEASED_TERMINALS} unreleased terminals.`,
      );
    }
    if (liveCount >= MAX_LIVE_TERMINALS) {
      throw new AcpClientTerminalError(
        `ACP terminal/create exceeded the limit of ${MAX_LIVE_TERMINALS} concurrent terminals.`,
      );
    }

    const baseCwd = cwd ?? process.cwd();
    const terminalCwd =
      typeof req.cwd === "string" && req.cwd.trim().length > 0
        ? resolveContainedPath(req.cwd, baseCwd, extraRoots())
        : baseCwd;

    const args = Array.isArray(req.args) ? req.args.filter((arg) => typeof arg === "string") : [];
    const reqEnv = Array.isArray(req.env)
      ? req.env
          .filter((entry) => unknownRecord(entry) && typeof entry.name === "string" && typeof entry.value === "string")
          .map((entry) => [entry.name, entry.value])
      : [];
    const mergedEnv = mergeEnvironments(isWindows, [
      Object.entries(env ?? process.env),
      reqEnv,
    ]);
    const isShellSource = shellCommands === true && args.length === 0;

    let child;
    try {
      child = spawnImpl(req.command, args, {
        cwd: terminalCwd,
        env: mergedEnv,
        shell: isShellSource,
        stdio: ["ignore", "pipe", "pipe"],
      });
    } catch (cause) {
      throw new AcpClientTerminalError(`Could not start terminal command '${req.command}'.`, -32603, cause);
    }

    const terminalId = `orbyn-term-${nextTerminalNumber++}`;
    const limit = Math.max(
      1,
      Math.min(
        typeof req.outputByteLimit === "number" && Number.isFinite(req.outputByteLimit)
          ? Math.floor(req.outputByteLimit)
          : DEFAULT_OUTPUT_BYTE_LIMIT,
        MAX_OUTPUT_BYTE_LIMIT,
      ),
    );
    const buffer = { chunks: [], bytes: 0, truncated: false, limit };

    let resolveExit;
    const exitPromise = new Promise((resolve) => {
      resolveExit = resolve;
    });

    const record = {
      terminalId,
      sessionId: typeof req.sessionId === "string" ? req.sessionId : "",
      commandLine: [req.command, ...args].join(" "),
      buffer,
      exitPromise,
      exitStatus: undefined,
      released: false,
      killTimer: undefined,
      kill() {
        if (record.exitStatus !== undefined) return;
        try {
          child.kill("SIGTERM");
        } catch {
          // ignore
        }
        if (record.killTimer === undefined) {
          record.killTimer = setTimeout(() => {
            if (record.exitStatus !== undefined) return;
            try {
              child.kill("SIGKILL");
            } catch {
              // ignore
            }
          }, forceKillAfterMs);
          record.killTimer.unref?.();
        }
      },
    };
    terminals.set(terminalId, record);

    const onChunk = (chunk) => {
      const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
      appendOutput(record.buffer, buf);
      enforceTotalOutputLimit();
    };
    const stdoutEnded = new Promise((resolve) => {
      if (!child.stdout) return resolve();
      child.stdout.on("data", onChunk);
      child.stdout.once("end", resolve);
      child.stdout.once("close", resolve);
      child.stdout.once("error", resolve);
    });
    const stderrEnded = new Promise((resolve) => {
      if (!child.stderr) return resolve();
      child.stderr.on("data", onChunk);
      child.stderr.once("end", resolve);
      child.stderr.once("close", resolve);
      child.stderr.once("error", resolve);
    });

    const finalizeExit = async (status) => {
      if (record.killTimer !== undefined) {
        clearTimeout(record.killTimer);
        record.killTimer = undefined;
      }
      await Promise.race([
        Promise.all([stdoutEnded, stderrEnded]),
        new Promise((resolve) => setTimeout(resolve, OUTPUT_DRAIN_GRACE_MS).unref?.()),
      ]);
      if (record.exitStatus === undefined) {
        record.exitStatus = status;
        resolveExit(status);
      }
    };

    child.once("exit", (code, signal) => {
      void finalizeExit({
        exitCode: typeof code === "number" ? code : null,
        signal: typeof signal === "string" ? signal : null,
      });
    });
    child.once("error", () => {
      void finalizeExit({ exitCode: null, signal: null });
    });

    return { terminalId };
  };

  const output = async (request) => {
    const req = unknownRecord(request) ?? {};
    const terminal = requireTerminal(req.sessionId ?? "", req.terminalId, "terminal/output");
    return {
      output: readOutput(terminal.buffer),
      truncated: terminal.buffer.truncated,
      ...(terminal.exitStatus === undefined ? {} : { exitStatus: terminal.exitStatus }),
    };
  };

  const waitForExit = async (request) => {
    const req = unknownRecord(request) ?? {};
    const terminal = requireTerminal(req.sessionId ?? "", req.terminalId, "terminal/wait_for_exit");
    return await terminal.exitPromise;
  };

  const kill = async (request) => {
    const req = unknownRecord(request) ?? {};
    const terminal = requireTerminal(req.sessionId ?? "", req.terminalId, "terminal/kill");
    terminal.kill();
    return {};
  };

  const release = async (request) => {
    const req = unknownRecord(request) ?? {};
    const terminal = requireTerminal(req.sessionId ?? "", req.terminalId, "terminal/release");
    terminal.released = true;
    terminal.kill();
    await Promise.race([
      terminal.exitPromise,
      new Promise((resolve) => setTimeout(resolve, forceKillAfterMs + OUTPUT_DRAIN_GRACE_MS).unref?.()),
    ]);
    pruneReleasedSnapshots();
    return {};
  };

  const readOutputSnapshot = (sessionId, terminalId) => {
    const terminal = terminals.get(terminalId);
    if (terminal === undefined || terminal.sessionId !== sessionId) return undefined;
    return {
      output: readOutput(terminal.buffer),
      truncated: terminal.buffer.truncated,
      exitStatus: terminal.exitStatus,
    };
  };

  const readCommandLine = (terminalId) => terminals.get(terminalId)?.commandLine;

  const dispose = async () => {
    const all = [...terminals.values()];
    for (const terminal of all) {
      terminal.released = true;
      terminal.kill();
    }
    await Promise.race([
      Promise.allSettled(all.map((terminal) => terminal.exitPromise)),
      new Promise((resolve) => setTimeout(resolve, forceKillAfterMs + OUTPUT_DRAIN_GRACE_MS).unref?.()),
    ]);
    pruneReleasedSnapshots();
  };

  const readTextFile = async (request) => {
    const req = unknownRecord(request);
    if (req === undefined || typeof req.path !== "string") {
      throw new AcpClientTerminalError("ACP fs/read_text_file requires a path.", -32602);
    }
    if (policy) {
      const disposition = acpPermissionDisposition(policy, {
        toolCall: { kind: "read", locations: [{ path: req.path }] },
      });
      if (disposition !== "allow") {
        throw new AcpClientTerminalError("Reading files is not permitted by client policy.", -32603);
      }
    }
    const canonical = resolveContainedPath(req.path, cwd ?? process.cwd(), extraRoots());
    let content;
    try {
      content = await fs.readFile(canonical, "utf8");
    } catch (cause) {
      throw new AcpClientTerminalError(`Could not read file "${req.path}".`, -32603, cause);
    }
    if (typeof req.line === "number" || typeof req.limit === "number") {
      const lines = content.split(/\r?\n/);
      const start = typeof req.line === "number" && Number.isFinite(req.line) ? Math.max(0, Math.floor(req.line) - 1) : 0;
      const end =
        typeof req.limit === "number" && Number.isFinite(req.limit)
          ? start + Math.max(0, Math.floor(req.limit))
          : lines.length;
      content = lines.slice(start, end).join("\n");
    }
    return { content };
  };

  const writeTextFile = async (request) => {
    const req = unknownRecord(request);
    if (req === undefined || typeof req.path !== "string" || typeof req.content !== "string") {
      throw new AcpClientTerminalError("ACP fs/write_text_file requires path and content.", -32602);
    }
    const canonical = resolveContainedPath(req.path, cwd ?? process.cwd(), extraRoots());
    if (policy) {
      const disposition = acpPermissionDisposition(policy, {
        toolCall: { kind: "edit", locations: [{ path: req.path }] },
      });
      if (disposition !== "allow") {
        throw new AcpClientTerminalError("Writing files is not permitted by client policy.", -32603);
      }
    }
    try {
      await fs.mkdir(path.dirname(canonical), { recursive: true });
      await fs.writeFile(canonical, req.content, "utf8");
    } catch (cause) {
      throw new AcpClientTerminalError(`Could not write file "${req.path}".`, -32603, cause);
    }
    return {};
  };

  return {
    create,
    output,
    waitForExit,
    kill,
    release,
    readOutputSnapshot,
    readCommandLine,
    dispose,
    readTextFile,
    writeTextFile,
  };
}

export function resolveEmbeddedTerminalContent(update, sessionId, readOutputSnapshot) {
  if (!unknownRecord(update) || (update.sessionUpdate !== "tool_call" && update.sessionUpdate !== "tool_call_update")) {
    return update;
  }
  if (!Array.isArray(update.content) || !update.content.some((entry) => entry?.type === "terminal")) {
    return update;
  }
  const content = update.content.map((entry) => {
    if (entry?.type !== "terminal") return entry;
    const snapshot = readOutputSnapshot(sessionId, entry.terminalId);
    return {
      type: "content",
      content: {
        type: "text",
        text: snapshot === undefined ? `[terminal ${entry.terminalId}]` : snapshot.output,
      },
    };
  });
  return { ...update, content };
}
