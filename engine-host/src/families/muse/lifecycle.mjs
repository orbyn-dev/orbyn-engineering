import { spawn as childProcessSpawn } from "node:child_process";
import { mergeOptionEnv, resolveWindowsLaunch as museLaunch } from "../shared.mjs";
import {
  START_TIMEOUT_MS,
  hostError,
  museError,
  museInitializeParams,
  museServeArgs,
  notFound,
  owned,
  programMissing,
} from "./helpers.mjs";

/**
 * Resolves confinement prefix, filtered environment, serve flags, and Windows launcher
 * for a single `muse serve` child process.
 */
export function buildMuseLaunchSpec({ cwd, options = {}, confinement, readOnly = false, sessionLogging = false, log }) {
  const prefix = confinement?.argvPrefix;
  if (prefix !== undefined && !(Array.isArray(prefix) && prefix.length > 0 && prefix.every((p) => typeof p === "string" && p.length > 0))) {
    throw hostError("InvalidConfinement", "confinement.argvPrefix must be a list of non-empty strings.", "invalid_request");
  }
  const fromCore = confinement?.env !== undefined;
  const env = {};
  for (const [k, v] of Object.entries(fromCore ? confinement.env : process.env)) {
    if (typeof v !== "string") continue;
    if (!fromCore && k.toUpperCase() === "META_API_KEY") continue; // the core, not this host, supplies credentials
    env[k] = v;
  }
  const added = mergeOptionEnv(env, options.env, { makeError: hostError });
  if (env.MUSE_NO_AUTO_UPDATE === undefined) {
    env.MUSE_NO_AUTO_UPDATE = "1";
    added.push("MUSE_NO_AUTO_UPDATE");
  }
  if (added.length > 0) {
    log?.({ type: "envAdded", keys: added });
  }
  const serve = museServeArgs({
    readOnly,
    sessionLogging,
    mode: options.mode,
    disableSandbox: options.disableSandbox === true,
  });
  // Under a confinement prefix the prefix is the program; the Windows launcher applies to a bare muse.
  const binary = options.musePath ?? "muse";
  const launch = prefix === undefined ? museLaunch(binary, env) : { command: binary, args: [] };
  const [command, ...args] = [...(prefix ?? []), launch.command, ...launch.args, ...serve];
  return { command, args, cwd: confinement?.cwd ?? cwd, env, prefix, binary, explicit: options.musePath !== undefined };
}

/**
 * Spawns an MSP handshake while hooking raw child spawn PID and raw child `exit`
 * (before inherited stdio drains). Works with `@muse-code/sdk` `MuseServeChild.spawn`
 * without editing `package.json`, and falls back gracefully for injected test mocks.
 */
export function spawnMuseWithLifecycle(sdkModule, spawnOptions, { onProcessSpawn, onProcessExit } = {}) {
  let spawnNotified = false;
  const notifySpawn = (pid) => {
    if (spawnNotified || typeof pid !== "number") return;
    spawnNotified = true;
    onProcessSpawn?.(pid);
  };
  let exitNotified = false;
  const notifyExit = (exit) => {
    if (exitNotified) return;
    exitNotified = true;
    onProcessExit?.({ code: exit?.code ?? null, signal: exit?.signal ?? null });
  };

  const optsWithHooks = {
    ...spawnOptions,
    ...(onProcessSpawn ? { onProcessSpawn: notifySpawn } : {}),
    ...(onProcessExit ? { onProcessExit: notifyExit } : {}),
  };

  const serveChildClass = sdkModule?.MuseServeChild;
  let handshake;
  if (serveChildClass && typeof serveChildClass.spawn === "function") {
    const originalSpawn = serveChildClass.spawn;
    serveChildClass.spawn = (childOpts) => {
      const baseSpawn = childOpts.spawnFn ?? childProcessSpawn;
      return originalSpawn.call(serveChildClass, {
        ...childOpts,
        spawnFn: (bin, childArgs, childSpawnOpts) => {
          const child = baseSpawn(bin, childArgs, childSpawnOpts);
          notifySpawn(child?.pid);
          child?.once?.("exit", (code, signal) => notifyExit({ code, signal }));
          return child;
        },
      });
    };
    try {
      handshake = sdkModule.spawnMspConnection(optsWithHooks);
    } finally {
      serveChildClass.spawn = originalSpawn;
    }
  } else {
    handshake = sdkModule.spawnMspConnection(optsWithHooks);
  }

  // Graceful fallback for injected test mocks that expose `handshake.child` directly.
  if (!spawnNotified && typeof handshake?.child?.pid === "number") {
    notifySpawn(handshake.child.pid);
  }
  if (!exitNotified && typeof handshake?.child?.once === "function") {
    handshake.child.once("exit", (code, signal) => notifyExit({ code, signal }));
  }

  return handshake;
}

/**
 * Starts and initializes a `muse serve` host with startup timeout, optional abort signal,
 * raw spawn/exit lifecycle hooks, and deduplicated `close()` via `closePromise`.
 */
export async function startMuseProcess({
  sdkModule,
  request,
  ctx,
  readOnly = false,
  sessionLogging = false,
  startTimeoutMs = START_TIMEOUT_MS,
  signal,
  onProcessSpawn,
  onProcessExit,
}) {
  if (signal?.aborted) {
    throw museError(signal.reason ?? hostError("MuseAborted", "Muse Code startup was aborted.", "cancelled"));
  }
  const spec = buildMuseLaunchSpec({
    cwd: request.cwd,
    options: request.options,
    confinement: request.confinement,
    readOnly,
    sessionLogging,
    log: ctx?.log,
  });

  const handshake = spawnMuseWithLifecycle(
    sdkModule,
    {
      command: spec.command,
      args: spec.args,
      cwd: spec.cwd,
      env: spec.env,
      shutdownTimeoutMs: 10_000,
      onStderr: (chunk) => process.stderr.write(chunk),
    },
    { onProcessSpawn, onProcessExit },
  );

  let activeClose = () => handshake.close();
  let closePromise;
  let rejectStartup = () => {};
  const onAbort = () => {
    rejectStartup(signal?.reason ?? hostError("MuseAborted", "Muse Code startup was aborted.", "cancelled"));
    void close().catch(() => {});
  };
  const close = () => {
    signal?.removeEventListener?.("abort", onAbort);
    return (closePromise ??= Promise.resolve()
      .then(() => activeClose())
      .then(() => undefined));
  };

  const interrupted = new Promise((_, reject) => {
    rejectStartup = reject;
  });
  signal?.addEventListener?.("abort", onAbort, { once: true });
  if (signal?.aborted) onAbort();

  const timer = setTimeout(
    () => rejectStartup(hostError("MuseNotReady", "Timed out waiting for Muse Code to start.", "network")),
    startTimeoutMs,
  );
  timer.unref?.();

  try {
    const host = await Promise.race([
      handshake.initialize(museInitializeParams(readOnly)),
      interrupted,
    ]);
    if (typeof host?.close === "function") {
      activeClose = () => host.close();
    }
    if (host.initializeResult?.schema?.version !== 1) {
      throw hostError("MuseProtocol", "Muse Code speaks a protocol this app does not know. Update Muse Code.", "engine");
    }
    return {
      connection: host.connection,
      child: host.child ?? handshake.child,
      initializeResult: host.initializeResult,
      exited: host.exited ?? handshake.exited,
      close,
    };
  } catch (cause) {
    await close().catch(() => {});
    const spawnGone = cause?.failure?.kind === "spawnFailed" && cause.failure.error?.code === "ENOENT";
    if (!owned.has(cause) && spec.prefix === undefined && (spawnGone || cause?.code === "EPIPE") && (spawnGone || (await programMissing(spec.binary, spec.env)))) {
      throw notFound(spec.binary, spec.explicit);
    }
    throw museError(cause);
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener?.("abort", onAbort);
  }
}
