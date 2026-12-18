import { lstat, open as openFile, readFile, realpath, stat, unlink } from "node:fs/promises";
import { basename, dirname, extname } from "node:path";
import { mergeOptionEnv, resolveWindowsLaunch as piLaunch } from "../shared.mjs";
import {
  EXTENSION_PATH_ENV, IMAGE_TYPES, MAX_ATTACHMENTS, MAX_IMAGE_BYTES, NATIVE_IMAGES, PROBE_ATTEMPTS, PROBE_RETRY_MS,
  COMPACTION_POINT_COMMAND, PREPARED_COMPACTION_COMMAND, RUNTIME_MODE_COMMAND, RUNTIME_MODE_ENV, SERVICE_TIER_COMMAND,
  T3_RUNTIME_MODE_ENV, THINKING_LEVELS, hostError, normalizeRuntimeMode, owned, sameFile, t3RuntimeMode, verifyLaunch,
  withoutToolAndExtensionArgs,
} from "./launch.mjs";
import {
  delay, isObject, kindOf, num, piError, recordContextWindow, recordFramer, resolveModelSlug, retryFor, str, summarize, unsupportedThinkingLevelMessage, usageOf,
} from "./protocol.mjs";
import { createPiUiBridge } from "./ui.mjs";
import { beginCompactionProbe, clearCompactionProbe, compactedUpdate, rememberEntries } from "./compaction.mjs";

export function createPiRuntime({ ctx, sessions, spawn, requestTimeoutMs, probeTimeoutMs, settleFallbackMs, asyncWakeGraceMs }) {
  // Frames for a run wait until the send response is written, so a fast engine never lets a delta or runDone overtake the
  // response that announces the run.
  const emit = (run, frame) => (run.open ? ctx.send(frame) : run.buffer.push(frame));

  const sessionOf = (id) => {
    const session = sessions.get(id);
    if (!session) throw hostError("UnknownSession", "unknown session", "invalid_request");
    return session;
  };
  const runOf = (sendId) => [...sessions.values()].find((s) => s.run?.sendId === sendId);

  // ---- wire ---------------------------------------------------------------------------------------------------------
  const failPending = (session, error) => {
    for (const [, p] of session.pending) {
      clearTimeout(p.timer);
      p.reject(error);
    }
    session.pending.clear();
  };

  const write = (session, record) => {
    try {
      session.proc.write(`${JSON.stringify(record)}\n`);
    } catch (cause) {
      throw piError("write", String(cause?.message ?? cause), "engine");
    }
  };

  /** One command and its `response`; the data of a success, or a PiRpcError. */
  const call = (session, record, timeoutMs = requestTimeoutMs) => {
    if (session.broken || session.closing) return Promise.reject(hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost"));
    const id = `orbyn-${++session.nextId}`;
    return new Promise((resolveCall, rejectCall) => {
      const timer = setTimeout(() => {
        session.pending.delete(id);
        rejectCall(piError(record.type, `timed out after ${timeoutMs}ms`, "network"));
      }, timeoutMs);
      session.pending.set(id, { command: record.type, resolve: resolveCall, reject: rejectCall, timer });
      try {
        write(session, { ...record, id });
      } catch (cause) {
        clearTimeout(timer);
        session.pending.delete(id);
        rejectCall(cause);
      }
    });
  };

  const onResponse = (session, record) => {
    const command = str(record, "command");
    let id = str(record, "id");
    // Pi echoes the id; a response without one belongs to the oldest request of that command (T3 answers prompts this way).
    if (id === undefined || !session.pending.has(id)) {
      id = [...session.pending].find(([, p]) => p.command === command && str(record, "id") === undefined)?.[0];
    }
    const pending = id === undefined ? undefined : session.pending.get(id);
    if (!pending) return ctx.log({ type: "unmatchedResponse", command });
    session.pending.delete(id);
    clearTimeout(pending.timer);
    if (record.success === true) pending.resolve(record.data);
    else pending.reject(piError(command ?? "request", summarize(record.error)));
  };

  // ---- run end ------------------------------------------------------------------------------------------------------
  const failFrame = (error, extra = {}) => {
    const retry = retryFor(error.message);
    return {
      ok: false,
      result: { reason: "failed", threadDisposition: "reusable", ...(retry ? { retry } : {}), ...extra },
      error: { method: "send", cause: { name: error.name ?? "Error", message: error.message ?? String(error), kind: error.kind } },
    };
  };

  const finish = (session, frame) => {
    const run = session.run;
    if (!run || run.done) return;
    run.done = true;
    clearCompactionProbe(session);
    clearTimeout(run.settleTimer);
    ui.cancelPendingAsks(session, run);
    ui.clearAsyncSubagents(session, run);
    session.run = null;
    const usage = run.compactUsage ?? usageOf(run.usage, session.contextWindow);
    const withUsage = usage && frame.result ? { ...frame, result: { ...frame.result, usage } } : frame;
    if (withUsage.result?.usage) session.lastUsage = withUsage.result.usage;
    emit(run, { type: "runDone", sendId: run.sendId, ...withUsage });
    run.ended?.();
  };

  const resultFrame = (run) => {
    if (run.cancelling || run.nativeAborted) return { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } };
    if (run.failure !== null) {
      const error = Object.assign(new Error(run.failure), { name: "PiTurnError", kind: kindOf(run.failure) });
      return failFrame(error);
    }
    return { ok: true, result: { reason: "completed", threadDisposition: "reusable" } };
  };

  const lose = (session, cause, error = hostError("PiServerLost", "Pi stopped. Your work in the project is kept; send your message again.", "engine")) => {
    if (session.closing || session.broken) return;
    session.broken = true;
    ctx.log({ type: "piLost", message: String(cause?.message ?? cause) });
    ui.cancelPendingAsks(session);
    ui.clearAsyncSubagents(session);
    failPending(session, error);
    if (session.run) finish(session, failFrame(error, { threadDisposition: "broken" }));
    void Promise.resolve(session.proc.kill()).catch(() => {});
  };

  const isUserEntry = (entry) => entry?.type === "message" && str(entry.message, "role") === "user" && typeof entry.id === "string";

  /**
   * Reads the entries the run added: the first user message is the run's turn id (Pi exposes no native turn id), and the
   * leaf moves on. A failed read leaves the leaf unknown, so the next capture only re-syncs it and names no turn.
   */
  const capture = async (session) => {
    const since = session.leaf;
    try {
      const data = await call(session, { type: "get_entries", ...(since === undefined ? {} : { since }) }, 5_000);
      rememberEntries(session, data, since !== undefined);
      if (typeof data?.leafId === "string") session.leaf = data.leafId;
      if (since === undefined) return undefined;
      const users = (Array.isArray(data?.entries) ? data.entries : []).filter(isUserEntry);
      return users[0]?.id;
    } catch (cause) {
      ctx.log({ type: "entriesFailed", message: String(cause?.message ?? cause) });
      session.leaf = undefined;
      session.branch = undefined;
      return undefined;
    }
  };

  const finalize = async (session, run, frame) => {
    if (session.run !== run || run.finalizing) return;
    run.finalizing = true;
    const turnId = await capture(session);
    if (session.run !== run) return;
    if (turnId !== undefined) session.turns.push(turnId);
    if (turnId !== undefined || run.sessionChanged) emit(run, { type: "session", sendId: run.sendId, engineSessionId: session.engineSessionId, ...(turnId === undefined ? {} : { turnId }) });
    finish(session, frame ?? resultFrame(run));
  };

  /** After `agent_settled`: Pi is done only when it says it is idle with nothing queued (T3 settle probe). */
  const probeState = async (session, run) => {
    for (let attempt = 1; ; attempt += 1) {
      try {
        const state = await call(session, { type: "get_state" }, probeTimeoutMs);
        recordContextWindow(session, state?.model);
        return state;
      } catch (cause) {
        if (session.run !== run) return undefined;
        if (attempt >= PROBE_ATTEMPTS) {
          ctx.log({ type: "settleProbeFailed", message: String(cause?.message ?? cause) });
          const error = hostError("PiSettleProbe", "Pi did not answer after the turn; its process was stopped.", "engine");
          session.broken = true;
          failPending(session, error);
          finish(session, failFrame(error, { threadDisposition: "broken" }));
          void Promise.resolve(session.proc.kill()).catch(() => {});
          return undefined;
        }
        await delay(PROBE_RETRY_MS);
      }
    }
  };

  const settle = async (session, run) => {
    if (run.settling) {
      run.settleAgain = true;
      return;
    }
    run.settling = true;
    try {
      for (;;) {
        run.settleAgain = false;
        const state = await probeState(session, run);
        if (state === undefined || session.run !== run) return;
        const busy = state.isStreaming === true || state.isCompacting === true || (num(state, "pendingMessageCount") ?? 0) > 0;
        const file = str(state, "sessionFile");
        // An extension may move the thread to another session file (ctx.newSession); the core is told.
        if (file !== undefined && file !== session.engineSessionId) {
          session.engineSessionId = file;
          run.sessionChanged = true;
        }
        if (run.settleAgain) continue;
        if (busy || run.pendingPrompts > 0) {
          run.settleWhenAcked = run.pendingPrompts > 0; // otherwise the next agent_settled probes again
          return;
        }
        if (ui.hasPendingAsyncSubagents(session, run)) {
          run.waitingForAsyncSubagents = true;
          return;
        }
        return void (await finalize(session, run));
      }
    } finally {
      run.settling = false;
    }
  };

  const ui = createPiUiBridge({
    ctx,
    write,
    emit,
    asyncWakeGraceMs,
    onWakeGraceExpired: (session, run) => void settle(session, run),
  });

  // ---- events -------------------------------------------------------------------------------------------------------
  const handleEvent = (session, event) => {
    const type = str(event, "type");
    if (type === "response") return onResponse(session, event);
    if (type === "extension_ui_request") return ui.onExtensionUi(session, event);
    const run = session.run;
    if (type === "compaction_start") {
      session.compacting = true;
      if (run?.kind === "prompt") {
        // Auto compaction may keep current-run entries not yet in the incremental log: snapshot the full branch now.
        beginCompactionProbe(
          session,
          () => call(session, { type: "get_entries" }, 5_000),
          (cause) => ctx.log({ type: "compactionEntriesFailed", message: String(cause?.message ?? cause) }),
        );
      }
    }
    if (type === "compaction_end") session.compacting = false;
    if (!run) {
      if (type === "compaction_end") clearCompactionProbe(session);
      // Agent work Pi began on its own (an extension): its tools would run unseen, so the session is stopped (T3).
      if (type === "agent_start") {
        lose(session, new Error("Pi started agent work outside a run."));
      }
      return;
    }
    if (type === "compaction_end") {
      const errorMessage = str(event, "errorMessage")?.trim();
      if (event.aborted === true) {
        if (run.cancelling) run.nativeAborted = true;
        else run.failure ??= errorMessage || "Context compaction was aborted.";
      } else if (errorMessage) {
        run.failure = errorMessage;
      } else if (run.kind === "compact") {
        const afterTokens = num(event.result, "estimatedTokensAfter") ?? num(event.result, "tokensAfter");
        const compactUsage = {
          compacted: true,
          ...(afterTokens !== undefined ? { totalTokens: afterTokens } : {}),
          ...(session.contextWindow !== undefined ? { contextWindow: session.contextWindow } : {}),
        };
        if (compactUsage.totalTokens !== undefined || compactUsage.contextWindow !== undefined) {
          run.compactUsage = compactUsage;
        }
      }
    }
    if (type === "agent_start") {
      run.sawActivity = true;
      run.nativeAborted = false;
      clearTimeout(run.settleTimer);
      clearTimeout(run.asyncWakeTimer);
      run.asyncWakeTimer = undefined;
      run.waitingForAsyncSubagents = false;
    }
    if (type === "tool_execution_update" || type === "tool_execution_end") {
      ui.trackAsyncSubagentTool(session, run, event);
    }
    if (type === "message_end" && str(event.message, "role") === "assistant") {
      const u = event.message.usage;
      if (isObject(u)) {
        const sum = (run.usage ??= { input: 0, output: 0, cacheRead: 0, reasoning: 0 });
        sum.input += num(u, "input") ?? 0;
        sum.output += num(u, "output") ?? 0;
        sum.cacheRead += num(u, "cacheRead") ?? 0;
        sum.reasoning += num(u, "reasoning") ?? 0;
      }
      if (str(event.message, "stopReason") === "error") run.failure = str(event.message, "errorMessage") ?? "Pi reported a model error.";
    }
    // Pi retries a failed provider request itself; a retry that succeeds supersedes the failure.
    if (type === "auto_retry_end") run.failure = event.success === true ? null : (str(event, "finalError") ?? "Pi auto-retry failed.");
    // Pi committed compactions carry coveredItemsSource: "derived"; coveredItems only when firstKeptEntryId is pinned.
    const enriched = type === "compaction_end" ? compactedUpdate(session, event) : undefined;
    if (type === "compaction_end") clearCompactionProbe(session);
    // agent_end repeats the whole conversation (every message already streamed as its own event): it would grow without
    // bound toward the 8 MiB frame limit, so only its type is forwarded.
    const update = type === "agent_end" ? { type: "agent_end" } : (enriched ?? event);
    emit(run, { type: "delta", sendId: run.sendId, update });
    if (type === "agent_end" && run.kind === "prompt") {
      // An older Pi (0.73.1 was observed) has no agent_settled; if none follows, the settle probe still decides whether Pi is idle.
      clearTimeout(run.settleTimer);
      run.settleTimer = setTimeout(() => void settle(session, run), settleFallbackMs);
      run.settleTimer.unref?.();
    }
    if (type === "agent_settled") {
      clearTimeout(run.settleTimer);
      if (event.aborted === true) run.nativeAborted = true;
      if (run.kind === "prompt") void settle(session, run);
    }
  };

  const pump = async (session) => {
    const frame = recordFramer();
    try {
      for await (const chunk of session.proc.stdout) {
        const { lines, dropped } = frame(String(chunk));
        if (dropped > 0) ctx.log({ type: "recordDropped", count: dropped });
        for (const line of lines) {
          let record;
          try {
            record = JSON.parse(line);
          } catch {
            ctx.log({ type: "nonJsonLine", length: line.length });
            continue;
          }
          if (isObject(record)) handleEvent(session, record);
        }
      }
    } catch (cause) {
      return lose(session, cause);
    }
    lose(session, new Error("Pi closed its output."));
  };

  // ---- session ------------------------------------------------------------------------------------------------------
  const spawnError = (cause) => {
    if (owned.has(cause)) return cause;
    if (cause?.code === "ENOENT") return hostError("PiNotFound", "Pi is not installed or not on PATH.", "engine");
    return hostError("PiStartFailed", `Pi did not start${cause?.message ? `: ${cause.message}` : "."}`, "engine", cause);
  };

  const startProcess = (request, session, launched) => {
    const { cwd, confinement } = request;
    const prefix = confinement?.argvPrefix;
    if (prefix !== undefined && !(Array.isArray(prefix) && prefix.length > 0 && prefix.every((p) => typeof p === "string" && p.length > 0))) {
      throw hostError("InvalidConfinement", "confinement.argvPrefix must be a list of non-empty strings.", "invalid_request");
    }
    const forking = session.forkFrom !== undefined;
    const extra = forking ? withoutToolAndExtensionArgs(launched.args) : [...launched.args, ...(launched.extensionPath === undefined ? [] : ["--extension", launched.extensionPath])];
    const fromCore = confinement?.env !== undefined;
    const env = {};
    for (const [name, value] of Object.entries(fromCore ? confinement.env : process.env)) if (typeof value === "string") env[name] = value;
    const added = mergeOptionEnv(env, request.options?.env, { makeError: hostError });
    if (added.length > 0) ctx.log({ type: "envAdded", keys: added });
    // The extension's own variables (endpoint file, path, runtime mode); a fork or ephemeral process runs no extension.
    if (!forking && !session.ephemeral) {
      Object.assign(env, launched.extensionEnv);
      if (launched.extensionPath !== undefined) env[EXTENSION_PATH_ENV] = launched.extensionPath;
      if (session.runtimeMode !== undefined) {
        env[RUNTIME_MODE_ENV] = session.runtimeMode;
        env[T3_RUNTIME_MODE_ENV] = t3RuntimeMode(session.runtimeMode);
      }
    }
    const binary = request.options?.piPath ?? "pi";
    const launch = prefix === undefined ? piLaunch(binary, env) : { command: binary, args: [] };
    const [command, ...head] = prefix === undefined ? [launch.command, ...launch.args] : [...prefix, binary];
    // A throwaway process (the model list) keeps no session file and stays off the network of its own (T3 mcpInjection.ts).
    const args = [
      ...head,
      "--mode",
      "rpc",
      ...(session.ephemeral === true ? ["--no-session"] : session.resumeFile === undefined ? [] : ["--session", session.resumeFile]),
      ...extra,
      ...((session.ephemeral === true || forking) && !extra.includes("--offline") ? ["--offline"] : []),
      // A fork reads and writes a session file only: no extension, no tool (T3 forkSessionIntoCwd, `--fork` uses Pi's own session copy).
      ...(forking ? ["--no-extensions", "--no-tools", "--fork", session.forkFrom] : []),
    ];
    try {
      return spawn({ command, args, cwd: confinement?.cwd ?? cwd, env });
    } catch (cause) {
      throw spawnError(cause);
    }
  };

  /**
   * The session tree at open and rollback. A Pi without `get_entries` (observed on 0.73.1, which answers "Unknown command" without an id)
   * cannot give the turn list, so it is refused by name instead of failing as a bare RPC error.
   */
  const readEntries = async (session) => {
    try {
      return await call(session, { type: "get_entries" });
    } catch (cause) {
      if (/unknown command/i.test(String(cause?.message))) {
        throw hostError("PiTooOld", "This Pi does not support get_entries, which Orbyn reads the session tree with. Update Pi.", "engine", cause);
      }
      throw cause;
    }
  };

  /** Every user message on the active branch, oldest first: after a resume each counts as a turn (steered ones too). */
  const branchTurns = (data) => {
    const entries = Array.isArray(data?.entries) ? data.entries : [];
    const byId = new Map(entries.filter((e) => typeof e?.id === "string").map((e) => [e.id, e]));
    const chain = [];
    for (let id = str(data, "leafId"); id !== undefined && byId.has(id) && chain.length <= entries.length; ) {
      chain.push(byId.get(id));
      id = byId.get(id).parentId ?? undefined;
    }
    return chain.reverse().filter(isUserEntry).map((e) => e.id);
  };

  const sendExtensionCommand = async (session, commandLine) => {
    try {
      await call(session, { type: "prompt", message: commandLine });
    } catch (cause) {
      if (session.broken || session.closing) throw cause;
      ctx.log({ type: "extensionCommandIgnored", command: commandLine.split(" ")[0] });
    }
  };

  const applyRuntimeMode = async (session, requested) => {
    const nextMode = normalizeRuntimeMode(requested);
    if (nextMode === undefined || nextMode === session.runtimeMode) return;
    session.runtimeMode = nextMode;
    await sendExtensionCommand(session, `/${RUNTIME_MODE_COMMAND} ${nextMode}`);
  };

  const applyServiceTier = async (session, requested) => {
    const raw = typeof requested === "string" ? requested.trim() : "";
    const nextTier = raw.length > 0 && raw.toLowerCase() !== "standard" ? raw : undefined;
    if (nextTier === undefined && !session.serviceTierMayBeSet) return;
    if (nextTier === session.serviceTier && (nextTier !== undefined || !session.serviceTierMayBeSet)) return;
    session.serviceTierMayBeSet = true;
    await sendExtensionCommand(session, nextTier ? `/${SERVICE_TIER_COMMAND} ${nextTier}` : `/${SERVICE_TIER_COMMAND}`);
    session.serviceTier = nextTier;
    session.serviceTierMayBeSet = nextTier !== undefined;
  };

  const setPreparedCompaction = async (session, compaction) => {
    if (compaction === undefined || compaction === null) {
      await sendExtensionCommand(session, `/${PREPARED_COMPACTION_COMMAND}`);
      return;
    }
    if (!isObject(compaction)) throw hostError("InvalidCompaction", "compaction must be an object or null.", "invalid_request");
    const encoded = Buffer.from(JSON.stringify(compaction), "utf8").toString("base64");
    await sendExtensionCommand(session, `/${PREPARED_COMPACTION_COMMAND} ${encoded}`);
  };

  const setCompactionPointReporting = async (session, enabled) => {
    await sendExtensionCommand(session, enabled ? `/${COMPACTION_POINT_COMMAND}` : `/${COMPACTION_POINT_COMMAND} off`);
  };

  /** Makes Pi use the model, thinking level, service tier, and runtime mode asked for. */
  const applySelection = async (session, selection = {}, known) => {
    const model = selection.model ?? session.options.model;
    const effort = selection.effort ?? session.options.effort;
    const hasServiceTier = "serviceTier" in selection || session.options.serviceTier !== undefined;
    const serviceTier = "serviceTier" in selection ? selection.serviceTier : session.options.serviceTier;
    if ("runtimeMode" in selection && selection.runtimeMode !== undefined) {
      await applyRuntimeMode(session, selection.runtimeMode);
    }
    if (model !== undefined || effort !== undefined) {
      if (effort !== undefined && !THINKING_LEVELS.has(effort)) throw hostError("InvalidEffort", `Pi does not know the thinking level '${effort}'.`, "invalid_request");
      const state = known ?? (await call(session, { type: "get_state" }));
      recordContextWindow(session, state?.model);
      let resetThinking = false;
      let selectedModel = state?.model;
      if (model !== undefined) {
        const live = `${str(state.model, "provider")}/${str(state.model, "id")}`;
        if (live !== model) {
          let parsed = resolveModelSlug(model, session.models);
          if (parsed === null || !session.models?.some((m) => `${str(m, "provider")}/${str(m, "id")}` === model)) {
            session.models = (await call(session, { type: "get_available_models" }))?.models;
            parsed = resolveModelSlug(model, session.models);
          }
          if (parsed === null) throw hostError("InvalidModel", `Pi model '${model}' must use provider/model format.`, "invalid_request");
          const selected = await call(session, { type: "set_model", provider: parsed.provider, modelId: parsed.modelId });
          recordContextWindow(session, selected);
          selectedModel = isObject(selected) ? { provider: parsed.provider, id: parsed.modelId, ...selected } : { provider: parsed.provider, id: parsed.modelId };
          resetThinking = true; // Pi resets thinking to the new model's default (T3)
        }
      }
      const unsupported = effort === undefined ? undefined : unsupportedThinkingLevelMessage(selectedModel, effort, { models: session.models, requestedModel: model });
      if (unsupported !== undefined) throw hostError("InvalidEffort", unsupported, "invalid_request");
      if (effort !== undefined && (resetThinking || str(state, "thinkingLevel") !== effort)) await call(session, { type: "set_thinking_level", level: effort });
    }
    if (hasServiceTier) await applyServiceTier(session, serviceTier);
  };

  /**
   * The prompt text with each attachment's path listed after it, and the native images (T3 adapter.ts resolvePromptPayload and
   * provider-core attachmentPrompt.ts): a gif, jpeg, png or webp also goes to Pi as `{type: "image", data: base64, mimeType}`.
   */
  const promptPayload = async (text, attachments) => {
    if (attachments === undefined) return { text, images: [] };
    if (!Array.isArray(attachments)) throw hostError("InvalidMessage", "message.attachments must be a list.", "invalid_request");
    if (attachments.length > MAX_ATTACHMENTS) throw hostError("InvalidAttachment", `At most ${MAX_ATTACHMENTS} attachments are allowed.`, "invalid_request");
    const images = [];
    let message = text;
    for (const attachment of attachments) {
      const path = typeof attachment === "string" ? attachment : attachment?.path;
      if (typeof path !== "string" || path === "") throw hostError("InvalidAttachment", "an attachment needs a path.", "invalid_request");
      const given = typeof attachment === "object" ? attachment.mimeType : undefined;
      const mimeType = (typeof given === "string" && given !== "" ? given : IMAGE_TYPES.get(extname(path).toLowerCase()))?.toLowerCase();
      const native = mimeType !== undefined && NATIVE_IMAGES.has(mimeType);
      const name = typeof attachment === "object" && typeof attachment.name === "string" && attachment.name !== "" ? attachment.name : basename(path);
      if (native) {
        try {
          if ((await stat(path)).size > MAX_IMAGE_BYTES) throw hostError("InvalidAttachment", `The image ${name} is over 10 MiB.`, "invalid_request");
          images.push({ type: "image", data: (await readFile(path)).toString("base64"), mimeType });
        } catch (cause) {
          throw owned.has(cause) ? cause : hostError("InvalidAttachment", `Could not read attachment ${name}.`, "invalid_request");
        }
      } else {
        // Pi gets only the path of a file; it must at least exist so the model is not pointed at nothing.
        await stat(path).catch(() => {
          throw hostError("InvalidAttachment", `Could not read attachment ${name}.`, "invalid_request");
        });
      }
      const context = `[Attached ${native ? "image" : "file"} "${name}" is saved at: ${path}]`;
      message = message ? `${message}\n\n${context}` : context;
    }
    return { text: message, images };
  };

  /** A short-lived Pi process (the model list, a fork) with its own pending table, started now and read by `pump`. */
  const throwaway = async (request, flags) => {
    const launched = await verifyLaunch(request.options);
    const session = {
      id: undefined, cwd: request.cwd, options: {}, proc: undefined, pending: new Map(), nextId: 0, run: null, compacting: false,
      closing: false, broken: false, asyncSubagents: new Map(), latestAsyncSnapshotRuns: [], ...flags,
    };
    session.proc = startProcess(request, session, launched);
    void pump(session);
    void Promise.resolve(session.proc.exited).then((exit) =>
      exit?.error ? lose(session, exit.error, spawnError(exit.error)) : lose(session, new Error(`Pi exited (${exit?.code ?? exit?.signal ?? "unknown"}).`)),
    );
    return session;
  };

  /**
   * Removes the uncut copy a `pi --fork` leaves beside the cut file (issue #2732). Only a regular file in the source's own sessions
   * folder that is a session of its own (a header id that is neither the source's nor the kept file's) and is not the kept file or
   * the source is ever removed; anything else is left and logged.
   */
  const removeUncutCopy = async (uncut, source, kept) => {
    const skip = (reason) => ctx.log({ type: "forkCopyKept", reason });
    try {
      if (uncut === source || uncut === kept || !uncut.endsWith(".jsonl")) return skip("not a separate copy");
      const folder = await realpath(dirname(uncut));
      if (!sameFile(folder, await realpath(dirname(source)))) return skip("outside the session folder");
      if (!(await lstat(uncut)).isFile()) return skip("not a regular file");
      const headerId = async (file) => {
        const handle = await openFile(file, "r");
        try {
          const { bytesRead, buffer } = await handle.read(Buffer.alloc(65_536), 0, 65_536, 0);
          const header = JSON.parse(buffer.toString("utf8", 0, bytesRead).split("\n")[0]);
          return header?.type === "session" && typeof header.id === "string" ? header.id : undefined;
        } finally {
          await handle.close();
        }
      };
      const id = await headerId(uncut);
      if (id === undefined) return skip("no session header");
      if (id === (await headerId(source).catch(() => undefined)) || (kept !== undefined && id === (await headerId(kept).catch(() => undefined)))) return skip("same session id");
      await unlink(uncut);
    } catch (cause) {
      skip(cause?.code ?? "unreadable");
    }
  };

  const closeProcess = async (session) => {
    session.closing = true;
    ui.cancelPendingAsks(session);
    ui.clearAsyncSubagents(session);
    failPending(session, hostError("PiServerLost", "Pi was closed.", "session_lost"));
    await Promise.resolve(session.proc.kill()).catch(() => {});
  };

  /** Sends a prompt (Pi queues it as a steer if the agent is running) and waits for Pi to accept or refuse it. */
  const promptAck = async (session, run, text, images = []) => {
    run.pendingPrompts += 1;
    try {
      return await call(session, { type: "prompt", message: text, streamingBehavior: "steer", ...(images.length === 0 ? {} : { images }) });
    } finally {
      run.pendingPrompts -= 1;
      if (run.pendingPrompts === 0 && run.settleWhenAcked && session.run === run && !run.done) {
        run.settleWhenAcked = false;
        void settle(session, run);
      }
    }
  };

  return {
    sessionOf, runOf, call, failPending, failFrame, finish, lose, finalize, settle,
    startProcess, spawnError, readEntries, branchTurns, applySelection, applyRuntimeMode,
    applyServiceTier, setPreparedCompaction, setCompactionPointReporting, promptPayload,
    throwaway, removeUncutCopy, closeProcess, promptAck, pump, respond: ui.respond,
    cancelPendingAsks: ui.cancelPendingAsks, clearAsyncSubagents: ui.clearAsyncSubagents,
  };
}