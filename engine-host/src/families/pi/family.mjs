import { resolve } from "node:path";
import { createTtlCache, digestValue } from "../shared.mjs";
import {
  ASYNC_SUBAGENT_WAKE_GRACE_MS, CANCEL_GRACE_MS, COMPACT_TIMEOUT_MS, HISTORY_BUDGET_BYTES, ONE_SHOT_TIMEOUT_MS,
  PROBE_TIMEOUT_MS, REQUEST_TIMEOUT_MS, SDK_VERSION, SETTLE_FALLBACK_MS, START_TIMEOUT_MS,
  hostError, normalizeRuntimeMode, owned, parseCompactCommand, verifyLaunch,
} from "./launch.mjs";
import { runPiOneShot } from "./oneShot.mjs";
import { defaultSpawn, num, piModels, piStats, recordContextWindow, str, within } from "./protocol.mjs";
import { createPiRuntime } from "./runtime.mjs";
import { rememberEntries } from "./compaction.mjs";

export function piFamily({
  spawn = defaultSpawn,
  startTimeoutMs = START_TIMEOUT_MS,
  requestTimeoutMs = REQUEST_TIMEOUT_MS,
  probeTimeoutMs = PROBE_TIMEOUT_MS,
  settleFallbackMs = SETTLE_FALLBACK_MS,
  cancelGraceMs = CANCEL_GRACE_MS,
  asyncWakeGraceMs = ASYNC_SUBAGENT_WAKE_GRACE_MS,
  oneShotTimeoutMs = ONE_SHOT_TIMEOUT_MS,
} = {}) {
  return {
    name: "pi",
    sdk: { name: "pi --mode rpc", version: SDK_VERSION },
    capabilities: [
      "steer", "fork", "rollback", "models", "usage", "readHistory",
      "one_shot", "compact", "setRuntimeMode", "setServiceTier", "setPreparedCompaction", "setCompactionPointReporting",
    ],
    create(ctx) {
      const sessions = new Map(); // host sessionId -> session
      const modelsCache = createTtlCache({ ttlMs: 45_000, maxEntries: 32 });
      const {
        sessionOf, runOf, call, failPending, failFrame, finish, lose, finalize, settle,
        startProcess, spawnError, readEntries, branchTurns, applySelection, applyRuntimeMode,
        applyServiceTier, setPreparedCompaction, setCompactionPointReporting, promptPayload,
        throwaway, removeUncutCopy, closeProcess, promptAck, pump, respond, cancelPendingAsks,
        clearAsyncSubagents,
      } = createPiRuntime({ ctx, sessions, spawn, requestTimeoutMs, probeTimeoutMs, settleFallbackMs, asyncWakeGraceMs });

      return {
        async handle(request) {
          switch (request.type) {
            case "open": {
              const { sessionId, cwd, options = {}, operation } = request;
              if (sessions.has(sessionId)) throw hostError("SessionOpen", "this session is already open", "invalid_request");
              if (operation === "fork") throw hostError("UnsupportedFork", "Pi forks through the fork request on an open session, not through open.", "unsupported");
              if (operation === "resume" && typeof request.engineSessionId !== "string") throw hostError("InvalidOpen", "resume needs engineSessionId.", "invalid_request");
              const runtimeMode = normalizeRuntimeMode(options.runtimeMode);
              const session = {
                id: sessionId, cwd, options, proc: undefined, pending: new Map(), nextId: 0, engineSessionId: undefined, leaf: undefined, turns: [],
                run: null, compacting: false, closing: false, broken: false, models: undefined, contextWindow: undefined, confinement: request.confinement,
                resumeFile: operation === "resume" ? request.engineSessionId : undefined,
                runtimeMode, serviceTier: undefined, serviceTierMayBeSet: false, compactionPoint: null,
                asyncSubagents: new Map(), latestAsyncSnapshotRuns: [],
              };
              const launched = await verifyLaunch(options); // immediately before the launch
              session.proc = startProcess(request, session, launched);
              void pump(session);
              void Promise.resolve(session.proc.exited).then((exit) =>
                exit?.error ? lose(session, exit.error, spawnError(exit.error)) : lose(session, new Error(`Pi exited (${exit?.code ?? exit?.signal ?? "unknown"}).`)),
              );
              try {
                const state = await call(session, { type: "get_state" }, startTimeoutMs);
                recordContextWindow(session, state?.model);
                const file = str(state, "sessionFile");
                if (file === undefined) throw hostError("PiSession", "Pi returned no persisted session file.", "engine");
                if (session.resumeFile !== undefined && resolve(cwd ?? ".", file) !== resolve(cwd ?? ".", session.resumeFile)) {
                  throw hostError("PiSessionLost", "Pi opened a different session than the one asked for.", "session_lost");
                }
                session.engineSessionId = file;
                const entries = await readEntries(session);
                rememberEntries(session, entries, false);
                session.leaf = str(entries, "leafId");
                session.turns = branchTurns(entries);
                await applySelection(session, {}, state);
              } catch (cause) {
                await closeProcess(session);
                throw owned.has(cause) ? cause : spawnError(cause);
              }
              sessions.set(sessionId, session);
              return { engineSessionId: session.engineSessionId };
            }
            case "send": {
              const session = sessionOf(request.sessionId);
              const message = request.message;
              const text = typeof message === "string" ? message : message?.text;
              if (typeof text !== "string") throw hostError("InvalidMessage", "message must be text.", "invalid_request");
              const compact = parseCompactCommand(text);
              const wanted = typeof message === "object" ? message.attachments : undefined;
              if (compact && Array.isArray(wanted) && wanted.length > 0) throw hostError("InvalidAttachment", "/compact takes no attachments.", "invalid_request");
              const plain = compact || wanted === undefined || (Array.isArray(wanted) && wanted.length === 0); // no await then: a send stays one synchronous step
              const payload = plain ? { text, images: [] } : await promptPayload(text, wanted);
              // The files are read first; the checks and the run follow with no await between them, so two sends cannot both pass.
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              if (session.run) throw hostError("RunInProgress", "a run is already open on this session", "invalid_request");
              const run = {
                sendId: request.id, kind: compact ? "compact" : "prompt", open: false, buffer: [], done: false, failure: null, usage: undefined,
                cancelling: false, nativeAborted: false, sawActivity: false, pendingPrompts: 0, settling: false, settleAgain: false, settleWhenAcked: false,
              };
              session.run = run;
              try {
                if (compact) {
                  // The response to `compact` comes when compaction ends, so it settles the run and is not awaited here.
                  const record = { type: "compact", ...(compact.customInstructions === undefined ? {} : { customInstructions: compact.customInstructions }) };
                  const pending = call(session, record, COMPACT_TIMEOUT_MS);
                  void pending.then(
                    (data) => {
                      if (run.failure === null && !run.cancelling && !run.nativeAborted && run.compactUsage === undefined) {
                        const afterTokens = num(data, "estimatedTokensAfter") ?? num(data, "tokensAfter");
                        const compactUsage = {
                          compacted: true,
                          ...(afterTokens !== undefined ? { totalTokens: afterTokens } : {}),
                          ...(session.contextWindow !== undefined ? { contextWindow: session.contextWindow } : {}),
                        };
                        if (compactUsage.totalTokens !== undefined || compactUsage.contextWindow !== undefined) {
                          run.compactUsage = compactUsage;
                        }
                      }
                      return finalize(session, run);
                    },
                    // a cancel that stopped Pi ends the run itself
                    (cause) => (run.stopped ? undefined : finalize(session, run, run.cancelling ? { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } } : failFrame(cause))),
                  );
                } else {
                  await applySelection(session, request.options);
                  const ack = await promptAck(session, run, payload.text, payload.images);
                  if (str(ack, "disposition") === "handled" && !run.sawActivity) void settle(session, run); // an extension command: no agent run follows
                }
              } catch (cause) {
                if (session.run === run) session.run = null;
                throw owned.has(cause) ? cause : spawnError(cause);
              }
              setImmediate(() => {
                run.open = true;
                for (const frame of run.buffer.splice(0)) ctx.send(frame);
              });
              return { runId: `run-${request.id}`, engineSessionId: session.engineSessionId };
            }
            case "steer": {
              const session = runOf(request.sendId);
              if (!session || session.broken || session.run.kind !== "prompt" || session.run.cancelling) return { outcome: "rejected", messageId: request.messageId };
              try {
                const ack = await promptAck(session, session.run, request.text);
                return { outcome: str(ack, "disposition") === "queued" ? "queued" : "accepted", messageId: request.messageId };
              } catch (cause) {
                ctx.log({ type: "steerRejected", kind: cause?.kind });
                return { outcome: "rejected", messageId: request.messageId };
              }
            }
            case "cancel": {
              const session = runOf(request.sendId);
              if (!session || session.broken) return { cancelled: false };
              const run = session.run;
              run.cancelling = true;
              cancelPendingAsks(session, run);
              clearAsyncSubagents(session, run);
              if (run.kind === "compact" || session.compacting) {
                // A plain abort misses compaction, so Pi is stopped; the session reopens from its file (T3).
                run.stopped = true;
                session.broken = true;
                failPending(session, hostError("PiServerLost", "Pi was stopped.", "cancelled"));
                await Promise.resolve(session.proc.kill()).catch(() => {});
                finish(session, { ok: true, result: { reason: "cancelled", threadDisposition: "broken" } });
                return { cancelled: true };
              }
              const ended = new Promise((resolveEnded) => (run.ended = resolveEnded));
              // Abort leaves queued steers for Pi's next prompt, so Stop clears them first; older Pi rejects clear_queue.
              await call(session, { type: "clear_queue" }, probeTimeoutMs).catch(() => {});
              try {
                await call(session, { type: "abort" });
              } catch (cause) {
                run.cancelling = false;
                throw cause;
              }
              await within(ended, cancelGraceMs);
              if (session.run === run) await finalize(session, run, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
              return { cancelled: true };
            }
            case "respond": {
              return respond(request);
            }
            case "one_shot": {
              return await runPiOneShot(request, { spawn, requestTimeoutMs, settleFallbackMs, oneShotTimeoutMs });
            }
            case "setRuntimeMode": {
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              await applyRuntimeMode(session, request.runtimeMode);
              return { runtimeMode: session.runtimeMode ?? null };
            }
            case "setServiceTier": {
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              await applyServiceTier(session, request.serviceTier);
              return { serviceTier: session.serviceTier ?? null };
            }
            case "setPreparedCompaction": {
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              await setPreparedCompaction(session, request.compaction);
              return null;
            }
            case "setCompactionPointReporting": {
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              await setCompactionPointReporting(session, Boolean(request.enabled));
              return { compactionPoint: session.compactionPoint };
            }
            case "compact": {
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              if (session.run) throw hostError("RunInProgress", "Cannot compact while a run is active.", "invalid_request");
              const customInstructions = typeof request.customInstructions === "string" && request.customInstructions.trim() !== ""
                ? request.customInstructions.trim()
                : undefined;
              const data = await call(session, { type: "compact", ...(customInstructions === undefined ? {} : { customInstructions }) }, COMPACT_TIMEOUT_MS);
              const afterTokens = num(data, "estimatedTokensAfter") ?? num(data, "tokensAfter");
              const usage = afterTokens !== undefined || session.contextWindow !== undefined
                ? { compacted: true, ...(afterTokens !== undefined ? { totalTokens: afterTokens } : {}), ...(session.contextWindow !== undefined ? { contextWindow: session.contextWindow } : {}) }
                : undefined;
              return { result: data ?? null, ...(usage ? { usage } : {}) };
            }
            case "rollback": {
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              if (session.run) throw hostError("RunInProgress", "Cannot roll back while a run is active.", "invalid_request");
              let entryId;
              let keptCount;
              if (request.beforeTurn !== undefined) {
                if (request.toTurn !== undefined) throw hostError("InvalidRollback", "Specify either toTurn or beforeTurn, not both.", "invalid_request");
                const index = session.turns.indexOf(request.beforeTurn);
                if (index < 0) throw hostError("UnknownTurn", "Pi does not know that turn.", "invalid_request");
                entryId = request.beforeTurn;
                keptCount = index;
              } else {
                const index = session.turns.indexOf(request.toTurn);
                if (index < 0) throw hostError("UnknownTurn", "Pi does not know that turn.", "invalid_request");
                if (index === session.turns.length - 1) return { ok: true, engineSessionId: session.engineSessionId };
                entryId = session.turns[index + 1];
                keptCount = index + 1;
              }
              await verifyLaunch(session.options); // Pi may reload its extensions on a fork: the file is checked again first
              // Pi's fork starts a new session just before the named user message.
              const forked = await call(session, { type: "fork", entryId }, 60_000);
              if (forked?.cancelled === true) return { ok: false };
              const state = await call(session, { type: "get_state" });
              const file = str(state, "sessionFile");
              if (file === undefined) {
                lose(session, new Error("Pi fork returned no session file."));
                throw hostError("PiSession", "Pi fork did not return a persisted session file.", "engine");
              }
              session.engineSessionId = file;
              const entries = await readEntries(session);
              rememberEntries(session, entries, false);
              session.leaf = str(entries, "leafId");
              session.turns = branchTurns(entries).slice(0, keptCount);
              return { ok: true, engineSessionId: file };
            }
            case "models": {
              if (request.sessionId !== undefined) {
                // An open session answers from its own Pi.
                const session = sessionOf(request.sessionId);
                if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
                const [listed, state] = await Promise.all([call(session, { type: "get_available_models" }), call(session, { type: "get_state" })]);
                session.models = listed?.models;
                return piModels(listed, state);
              }
              // Without a session, verify launch options/extension integrity first, then consult the short-TTL models cache.
              const modelsOptions = {
                piPath: request.piPath,
                args: request.args,
                extensionPath: request.extensionPath,
                extensionSha256: request.extensionSha256,
                env: request.options?.env ?? request.env,
              };
              await verifyLaunch(modelsOptions);
              return await modelsCache.get(digestValue({ cwd: request.cwd ?? null, modelsOptions, confinement: request.confinement ?? null }), async () => {
              const session = await throwaway(
                {
                  cwd: request.cwd,
                  options: modelsOptions,
                  confinement: request.confinement,
                },
                { ephemeral: true },
              );
              try {
                const state = await call(session, { type: "get_state" }, startTimeoutMs);
                const inventory = await call(session, { type: "get_available_models" });
                return piModels(inventory, state);
              } catch (cause) {
                throw owned.has(cause) ? cause : spawnError(cause);
              } finally {
                await closeProcess(session);
              }
              }, { bypass: request.refresh === true });
            }
            case "fork": {
              // A copy of the session in a new file (T3 adapter.ts forkThread and forkSessionIntoCwd): a throwaway `pi --fork <file>` is cut
              // before the turn after `atTurn` (or not cut at all), and its session file is the result. The open session is left alone.
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              if (session.run) throw hostError("RunInProgress", "Cannot fork while a run is active.", "invalid_request");
              let before;
              if (request.atTurn !== undefined) {
                const index = session.turns.indexOf(request.atTurn);
                if (index < 0) throw hostError("UnknownTurn", "Pi does not know that turn.", "invalid_request");
                before = session.turns[index + 1]; // nothing after the latest turn: the whole session is copied
              }
              const source = session.engineSessionId;
              const copy = await throwaway({ cwd: session.cwd, options: session.options, confinement: session.confinement }, { forkFrom: source });
              let uncut; // the full copy Pi's own `--fork` writes before the cut; only this process's, only when a cut follows
              let kept;
              try {
                if (before !== undefined) {
                  uncut = str(await call(copy, { type: "get_state" }), "sessionFile");
                  const forked = await call(copy, { type: "fork", entryId: before }, 60_000);
                  if (forked?.cancelled === true) throw hostError("PiForkCancelled", "A Pi extension cancelled the session fork.", "engine");
                }
                const file = str(await call(copy, { type: "get_state" }), "sessionFile");
                if (file === undefined || file === source) throw hostError("PiSession", "Pi fork did not create a distinct session file.", "engine");
                kept = file;
                return { engineSessionId: file };
              } catch (cause) {
                throw owned.has(cause) ? cause : spawnError(cause);
              } finally {
                await closeProcess(copy);
                if (uncut !== undefined) await removeUncutCopy(uncut, source, kept);
              }
            }
            case "usage": {
              // The last finished run's total, plus Pi's own counters from `get_session_stats` (T3 adapter.ts tokenUsageFromStats).
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              let stats = null;
              try {
                stats = piStats(await call(session, { type: "get_session_stats" }, probeTimeoutMs));
                recordContextWindow(session, stats?.contextUsage);
              } catch (cause) {
                if (session.broken) throw cause; // a lost Pi is an error; an older Pi without the command, or a slow one, only has no counters
              }
              return { usage: session.lastUsage ?? null, limits: null, stats };
            }
            case "readHistory": {
              // `get_messages` holds only the active branch (T3 adapter.ts readThreadSnapshot); the messages go back as Pi shaped them.
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              const data = await call(session, { type: "get_messages" });
              if (!Array.isArray(data?.messages)) throw hostError("PiHistory", "Pi returned no message list.", "engine");
              if (JSON.stringify(data.messages).length > HISTORY_BUDGET_BYTES) throw hostError("HistoryTooLarge", "This conversation is too large to read in one piece.", "host");
              return data.messages;
            }
            case "closeSession": {
              const session = sessions.get(request.sessionId);
              if (!session) return null;
              sessions.delete(request.sessionId);
              if (session.run && !session.broken) {
                const run = session.run;
                run.cancelling = true;
                if (run.kind === "prompt") {
                  await call(session, { type: "clear_queue" }, probeTimeoutMs).catch(() => {});
                  await call(session, { type: "abort" }, probeTimeoutMs).catch(() => {});
                }
                finish(session, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
              }
              await closeProcess(session);
              return null;
            }
            default:
              throw hostError("UnsupportedRequest", `unsupported request ${request.type}`, "unsupported");
          }
        },
        async close() {
          for (const session of sessions.values()) await closeProcess(session);
          sessions.clear();
          modelsCache.clear();
        },
      };
    },
  };
}
