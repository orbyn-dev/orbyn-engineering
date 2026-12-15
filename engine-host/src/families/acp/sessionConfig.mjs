// Session configuration, model/effort/mode selection, Kiro autopilot enforcement, and session startup.

import {
  acpAgentHooks,
  KIRO_AGENT_CONFIG_ID,
  KIRO_AUTOPILOT_CONFIG_ID,
  KIRO_AUTOPILOT_OFF,
  KIRO_EFFORT_CONFIG_ID,
  KIRO_MODEL_CONFIG_ID,
} from "../acpAgents.mjs";
import { resolveWindowsLaunch } from "../shared.mjs";
import {
  ACP_PROTOCOL_VERSION,
  isRecord,
  text,
  hostError,
  deleteEnvKey,
  acpAgentArgs,
  appendStderrTail,
  acpStderrExcerpt,
  acpError,
} from "./process.mjs";
import {
  acpModelCatalog,
  normalizeConfigOptions,
  findModelConfigOption,
  findProviderConfigOption,
  findThoughtLevelConfigOption,
  collectConfigOptionValues,
} from "./catalog.mjs";
import { connect, normalizeInitialize, mergeSessionMeta, acpMcpServers, modeStateOf, isKiro } from "./protocol.mjs";
import { resolveCommandsWaiters } from "./events.mjs";
import { buildInitializeCapabilities } from "../acpRegistry/dispatch.mjs";

const SENTINEL_MODELS = new Set(["default", "Default", "antigravity-default"]);

const spawnArgValue = (args, flag) => {
  for (let i = 0; i < args.length; i++) {
    if (args[i] === flag && typeof args[i + 1] === "string" && args[i + 1]) return args[i + 1];
    if (typeof args[i] === "string" && args[i].startsWith(`${flag}=`)) return args[i].slice(flag.length + 1) || undefined;
  }
  return undefined;
};

const withRuntimeRequest = async (session, fn) => {
  session.inFlightRuntimeRequests = (session.inFlightRuntimeRequests ?? 0) + 1;
  try { return await fn(); } finally { session.inFlightRuntimeRequests -= 1; }
};

export function createSessionConfigOps({
  ctx,
  spawn,
  startTimeoutMs,
  requestTimeoutMs,
  platform,
  onAgentRequest,
  onAgentNotification,
  finish,
  failRun,
}) {
  /**
   * The session's catalog. Mistral Vibe advertises `thinking` levels for its current model
   * only; keep the levels each model last advertised so a switch away and back does not lose
   * them (T3's applyAcpRegistryLiveConfiguration keeps them per model).
   */
  const catalogFor = (session, setup) => {
    const next = acpModelCatalog(setup, session.agent.id);
    if (session.hooks.modelEfforts !== "current-model") return next;
    const currentId = next.models.find((model) => model.isDefault)?.id;
    const models = next.models.map((model) => {
      if (model.id === currentId || model.efforts.length > 0) return model;
      const known = session.modelEfforts.get(model.id);
      if (known === undefined) return model;
      return {
        ...model,
        efforts: known.efforts.map((effort) => ({ ...effort })),
        ...(known.defaultEffort === undefined ? {} : { defaultEffort: known.defaultEffort }),
      };
    });
    for (const model of models) {
      if (model.efforts.length === 0) {
        if (model.id === currentId) session.modelEfforts.delete(model.id);
        continue;
      }
      session.modelEfforts.set(model.id, { efforts: model.efforts.map((effort) => ({ ...effort })), defaultEffort: model.defaultEffort });
    }
    return { ...next, models };
  };

  const refreshConfig = (session, configOptions, { preserveMissing = false } = {}) => {
    const normalized = normalizeConfigOptions(configOptions);
    if (normalized === undefined) return;
    // Kiro's model write can answer before its config_option_update advertises effortLevel;
    // keep an option a notification already delivered when the older response omits it.
    session.configOptions = preserveMissing
      ? [...normalized, ...session.configOptions.filter((option) => !normalized.some((candidate) => candidate.id === option.id))]
      : normalized;
    session.modes = modeStateOf({ configOptions: session.configOptions }) ?? session.modes;
    session.models = catalogFor(session, { configOptions: session.configOptions, models: session.modelState, modes: session.modes });
    session.permissionModes = session.models.permissionModes;
    for (const [configId, waiters] of session.configWaiters) {
      const option = session.configOptions.find((candidate) => candidate.id === configId);
      if (option === undefined) continue;
      for (const waiter of [...waiters]) waiter(option);
    }
  };

  /** Wait until the agent advertises a config option (Kiro's effortLevel arrives late). */
  const waitForConfigOption = (session, configId, timeoutMs) => {
    const existing = session.configOptions.find((candidate) => candidate.id === configId);
    if (existing !== undefined) return Promise.resolve(existing);
    return new Promise((resolve) => {
      let timer;
      const done = (option) => {
        if (timer !== undefined) clearTimeout(timer);
        const waiters = session.configWaiters.get(configId);
        waiters?.delete(done);
        resolve(option);
      };
      const waiters = session.configWaiters.get(configId) ?? new Set();
      waiters.add(done);
      session.configWaiters.set(configId, waiters);
      timer = setTimeout(() => done(undefined), timeoutMs);
      timer.unref?.();
    });
  };

  const setConfigOption = async (session, configId, value, { allowUnlisted = false } = {}) => {
    const option = session.configOptions.find((candidate) => candidate?.id === configId);
    if (option !== undefined) {
      if (option.type === "boolean" && typeof value !== "boolean") throw hostError("AcpConfigValue", `The agent expects a boolean for ${configId}.`, "invalid_request");
      if (option.type === "select" && typeof value === "string" && !allowUnlisted) {
        const values = collectConfigOptionValues(option);
        if (values.length > 0 && !values.includes(value)) throw hostError("AcpConfigValue", `The agent does not offer ${value} for ${configId}.`, "invalid_request");
      }
    }
    const params = { sessionId: session.engineSessionId, configId, ...(typeof value === "boolean" ? { type: "boolean" } : {}), value };
    const result = await withRuntimeRequest(session, () => session.connection.request("session/set_config_option", params));
    refreshConfig(session, result?.configOptions, { preserveMissing: isKiro(session) });
    return result;
  };

  const isSentinelModel = (session, modelId) =>
    SENTINEL_MODELS.has(modelId) ||
    (typeof session.hooks.defaultModelSentinel === "string" && modelId === session.hooks.defaultModelSentinel);

  const resolveModeId = (session, modeId, availableValues) => {
    if (typeof session.hooks.resolveWireMode === "function") return session.hooks.resolveWireMode(modeId, availableValues);
    if (availableValues.includes(modeId)) return modeId;
    const { modeMap, modeAliases } = session.hooks;
    if (isRecord(modeMap) && typeof modeMap[modeId] === "string") {
      const mapped = modeMap[modeId];
      if (availableValues.length === 0 || availableValues.includes(mapped)) return mapped;
    }
    if (isRecord(modeAliases) && Array.isArray(modeAliases[modeId])) {
      for (const alias of modeAliases[modeId]) {
        if (typeof alias === "string" && availableValues.includes(alias)) return alias;
      }
    }
    return modeId;
  };

  const resolveEffortValue = (session, effort, availableValues) => {
    if (availableValues.length === 0 || availableValues.includes(effort)) return effort;
    const aliases = session.hooks.effortAliases?.[effort];
    if (Array.isArray(aliases)) {
      for (const alias of aliases) {
        if (typeof alias === "string" && availableValues.includes(alias)) return alias;
      }
    }
    return effort;
  };

  const setModel = async (session, modelId) => {
    if (isSentinelModel(session, modelId)) return;
    if (isKiro(session)) {
      const option = session.configOptions.find((candidate) => candidate.id === KIRO_MODEL_CONFIG_ID) ?? findModelConfigOption(session.configOptions, session.hooks);
      if (option?.type === "select" && option.currentValue === modelId) return;
      // Kiro writes the model even before it advertises the option and for unlisted ids; it
      // fails the next prompt on a model it cannot run (T3's applyKiroModel).
      await setConfigOption(session, option?.id ?? KIRO_MODEL_CONFIG_ID, modelId, { allowUnlisted: true });
      return;
    }
    let targetModel = modelId;
    let changedProvider = false;
    let originalProvider;
    let originalModel;
    let providerOptionId;
    const sep = session.hooks.backendSeparator;
    if (typeof sep === "string" && sep.length > 0) {
      const sepAt = modelId.indexOf(sep);
      if (sepAt > 0 && sepAt + sep.length < modelId.length) {
        const provider = modelId.slice(0, sepAt);
        const model = modelId.slice(sepAt + sep.length);
        const providerOption = findProviderConfigOption(session.configOptions);
        const modelOptionBefore = findModelConfigOption(session.configOptions, session.hooks);
        if (providerOption !== undefined) {
          originalProvider = providerOption.currentValue;
          originalModel = modelOptionBefore?.currentValue;
          providerOptionId = providerOption.id;
          if (providerOption.currentValue !== provider) {
            await setConfigOption(session, providerOption.id, provider);
            changedProvider = true;
          }
        }
        targetModel = model;
      }
    }
    const allowUnlisted = session.hooks.allowUnlistedModel === true;
    const rollbackProvider = async () => {
      if (!changedProvider || providerOptionId === undefined || originalProvider === undefined) return;
      try {
        await setConfigOption(session, providerOptionId, originalProvider);
        const restoredModel = findModelConfigOption(session.configOptions, session.hooks);
        if (restoredModel !== undefined && originalModel !== undefined && restoredModel.currentValue !== originalModel) {
          await setConfigOption(session, restoredModel.id, originalModel, { allowUnlisted });
        }
      } catch (rollbackCause) {
        ctx.log({ type: "providerRollbackFailed", sessionId: session.id, kind: acpError(rollbackCause).kind });
      }
    };
    try {
      const option = findModelConfigOption(session.configOptions, session.hooks);
      if (option !== undefined) {
        const values = collectConfigOptionValues(option);
        const valueToWrite =
          targetModel !== modelId && values.length > 0 && !values.includes(targetModel) && values.includes(modelId)
            ? modelId
            : targetModel;
        await setConfigOption(session, option.id, valueToWrite, { allowUnlisted });
        return;
      }
      const available = Array.isArray(session.modelState?.availableModels) ? session.modelState.availableModels : [];
      if (available.length === 0) return; // no catalog to check against: the agent validates
      const candidateModel =
        targetModel !== modelId && !available.some((model) => model?.modelId === targetModel) && available.some((model) => model?.modelId === modelId)
          ? modelId
          : targetModel;
      if (!allowUnlisted && !available.some((model) => model?.modelId === candidateModel)) {
        throw hostError("AcpModel", "The requested model is not available in this session.", "invalid_request");
      }
      if (session.modelState.currentModelId === candidateModel) return;
      const result = await withRuntimeRequest(session, () =>
        session.connection.request("session/set_model", { sessionId: session.engineSessionId, modelId: candidateModel }),
      );
      session.modelState = { ...session.modelState, currentModelId: candidateModel };
      if (Array.isArray(result?.configOptions)) refreshConfig(session, result.configOptions);
      else session.models = catalogFor(session, { configOptions: session.configOptions, models: session.modelState, modes: session.modes });
    } catch (cause) {
      await rollbackProvider();
      throw cause;
    }
  };

  const setEffort = async (session, effort) => {
    if (isKiro(session)) {
      // Kiro advertises effortLevel only once the written model runs. Levels the model does
      // not offer are not sent; a missing advert keeps Kiro's own level (T3's applyKiroEffort).
      const option = await waitForConfigOption(session, KIRO_EFFORT_CONFIG_ID, 2_000);
      if (option?.type !== "select" || !collectConfigOptionValues(option).includes(effort)) {
        ctx.log({ type: "kiroEffortSkipped", sessionId: session.id });
        return;
      }
      await setConfigOption(session, KIRO_EFFORT_CONFIG_ID, effort);
      return;
    }
    const option = findThoughtLevelConfigOption(session.configOptions, session.hooks);
    if (option === undefined) return;
    const resolved = resolveEffortValue(session, effort, collectConfigOptionValues(option));
    await setConfigOption(session, option.id, resolved);
  };

  const setMode = async (session, modeId) => {
    const logical = session.hooks.normalizeLogicalMode?.(modeId);
    if (logical !== undefined) session.logicalMode = logical;
    if (isKiro(session)) {
      const option = session.configOptions.find((candidate) => candidate.id === KIRO_AGENT_CONFIG_ID) ??
        session.configOptions.find((candidate) => candidate?.category === "mode" && candidate.type === "select");
      if (option?.type === "select") {
        const values = collectConfigOptionValues(option);
        const resolved = resolveModeId(session, modeId, values);
        if (option.currentValue === resolved) return;
        // An agent the session does not list is skipped: Kiro would accept it and not switch.
        if (values.length > 0 && !values.includes(resolved)) {
          ctx.log({ type: "kiroAgentSkipped", sessionId: session.id });
          return;
        }
        await setConfigOption(session, option.id, resolved);
        return;
      }
    }
    const option = Array.isArray(session.configOptions) ? session.configOptions.find((candidate) => candidate?.category === "mode" && candidate.type === "select") : undefined;
    if (option !== undefined) {
      const resolved = resolveModeId(session, modeId, collectConfigOptionValues(option));
      await setConfigOption(session, option.id, resolved);
      return;
    }
    if (session.modes === undefined) return;
    const availableModes = Array.isArray(session.modes.availableModes)
      ? session.modes.availableModes.map((mode) => mode?.id).filter((id) => typeof id === "string")
      : [];
    const resolved = resolveModeId(session, modeId, availableModes);
    await withRuntimeRequest(session, () =>
      session.connection.request("session/set_mode", { sessionId: session.engineSessionId, modeId: resolved }),
    );
    session.modes = { ...session.modes, currentModeId: resolved };
  };

  /**
   * Kiro starts sessions with autopilot "on" (tools run without asking). Policy stays in
   * Rust, so the host writes Kiro's supervised value whenever the option is offered and never
   * writes the other one. An option that is on and offers no supervised value cannot be made
   * safe, so opening the session fails instead of running auto-approved tools.
   */
  const enforceKiroAutopilot = async (session) => {
    if (!isKiro(session) || session.autopilotWrite === true) return;
    const option = session.configOptions.find((candidate) => candidate.id === KIRO_AUTOPILOT_CONFIG_ID);
    if (option?.type !== "select" || option.currentValue === KIRO_AUTOPILOT_OFF) return;
    const values = collectConfigOptionValues(option);
    if (!values.includes(KIRO_AUTOPILOT_OFF)) {
      if (option.currentValue === "on") {
        throw hostError("KiroAutopilot", "Kiro offers autopilot without its supervised value.", "unsupported");
      }
      return;
    }
    session.autopilotWrite = true;
    try {
      await setConfigOption(session, KIRO_AUTOPILOT_CONFIG_ID, KIRO_AUTOPILOT_OFF);
      // The result may not echo configOptions; remember the value the host just wrote so a
      // later advert does not send the same supervised write again.
      session.configOptions = session.configOptions.map((candidate) =>
        candidate.id === KIRO_AUTOPILOT_CONFIG_ID ? { ...candidate, currentValue: KIRO_AUTOPILOT_OFF } : candidate,
      );
    } finally {
      session.autopilotWrite = false;
    }
  };

  const applySelection = async (session, selection = {}, { applyDefaultEffort = false } = {}) => {
    if (isKiro(session)) {
      // Kiro's agent switch applies that agent's own model, so it runs before the model write;
      // effortLevel waits for the written model's advert (T3's applyKiroModelSelection).
      if (typeof selection.mode === "string" && selection.mode.trim() !== "") await setMode(session, selection.mode.trim());
      if (typeof selection.model === "string" && selection.model.trim() !== "") await setModel(session, selection.model.trim());
      if (typeof selection.effort === "string" && selection.effort.trim() !== "") await setEffort(session, selection.effort.trim());
      return;
    }
    if (typeof selection.model === "string" && selection.model.trim() !== "") await setModel(session, selection.model.trim());
    if (typeof selection.effort === "string" && selection.effort.trim() !== "") {
      await setEffort(session, selection.effort.trim());
    } else if (applyDefaultEffort && typeof session.hooks.defaultEffort === "string" && session.hooks.defaultEffort.trim() !== "") {
      const effortOption = findThoughtLevelConfigOption(session.configOptions, session.hooks);
      if (effortOption !== undefined) {
        const values = collectConfigOptionValues(effortOption);
        const fallback = typeof session.hooks.defaultEffortFallback === "string" ? session.hooks.defaultEffortFallback.trim() : "";
        const target =
          values.length === 0 || values.includes(session.hooks.defaultEffort)
            ? session.hooks.defaultEffort
            : fallback !== "" && values.includes(fallback)
              ? fallback
              : undefined;
        if (target !== undefined) await setEffort(session, target);
      }
    }
    if (typeof selection.mode === "string" && selection.mode.trim() !== "") await setMode(session, selection.mode.trim());
  };

  const validateAgent = (agent) => {
    if (!isRecord(agent) || typeof agent.command !== "string" || agent.command.trim() === "") {
      throw hostError("InvalidAgent", "open.options.agent must name a command.", "invalid_request");
    }
    if (agent.args !== undefined && (!Array.isArray(agent.args) || !agent.args.every((arg) => typeof arg === "string"))) {
      throw hostError("InvalidAgent", "open.options.agent.args must be a list of strings.", "invalid_request");
    }
    if (agent.env !== undefined && !isRecord(agent.env)) {
      throw hostError("InvalidAgent", "open.options.agent.env must be an object.", "invalid_request");
    }
    for (const value of Object.values(agent.env ?? {})) {
      if (typeof value !== "string") throw hostError("InvalidAgent", "open.options.agent.env values must be strings.", "invalid_request");
    }
    return agent;
  };

  const spawnSession = (request, agent) => {
    const { cwd: requestCwd, confinement } = request;
    const prefix = confinement?.argvPrefix;
    if (prefix !== undefined && !(Array.isArray(prefix) && prefix.length > 0 && prefix.every((part) => typeof part === "string" && part.length > 0))) {
      throw hostError("InvalidConfinement", "confinement.argvPrefix must be a list of non-empty strings.", "invalid_request");
    }
    const fromCore = confinement?.env !== undefined;
    const env = {};
    for (const [key, value] of Object.entries(fromCore ? confinement.env : process.env)) {
      if (typeof value === "string") env[key] = value;
    }
    const hooks = acpAgentHooks(agent.id);
    if (Array.isArray(hooks.stripAmbientEnv)) {
      const caseInsensitive = hooks.stripAmbientEnvCaseInsensitive === true || platform === "win32";
      for (const key of hooks.stripAmbientEnv) deleteEnvKey(env, key, { platform, caseInsensitive });
    }
    for (const [key, value] of Object.entries(hooks.defaultEnv ?? {})) env[key] = value;
    for (const [key, value] of Object.entries(agent.env ?? {})) env[key] = value;
    const cwd = confinement?.cwd ?? requestCwd ?? process.cwd();
    const launch = prefix === undefined ? resolveWindowsLaunch(agent.command, env) : { command: agent.command, args: [] };
    const [command, ...args] = [...(prefix ?? []), launch.command, ...launch.args, ...acpAgentArgs(agent)];
    return { command, args, cwd, env };
  };

  const startSession = async (request, session) => {
    const child = spawn({ command: session.spawn.command, args: session.spawn.args, cwd: session.spawn.cwd, env: session.spawn.env });
    session.child = child;
    session.connection = connect({
      child,
      ctx: { send: ctx.send, log: (event) => ctx.log({ ...event, sessionId: session.id }) },
      onRequest: (message) => onAgentRequest(session, message),
      onNotification: (method, params) => onAgentNotification(session, method, params),
      onCancel: (params) => {
        if (isRecord(params) && typeof params.sessionId === "string" && params.sessionId !== session.engineSessionId) return;
        if (session.run) finish(session, session.run, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
      },
      onExit: () => {
        session.processGone = true;
        resolveCommandsWaiters(session);
      },
    });
    child.onStderr((chunk) => {
      session.stderrTail = appendStderrTail(session.stderrTail, String(chunk));
    });
    void session.connection.closed.then((exit) => {
      if (session.closing) return;
      session.processGone = true;
      resolveCommandsWaiters(session);
      const message = `The agent process exited (${exit?.code ?? exit?.signal ?? "unknown"}).`;
      const excerpt = acpStderrExcerpt(session.stderrTail);
      const error = hostError("AcpExited", excerpt ? `${message} ${excerpt}` : message, "engine");
      ctx.log({ type: "agentExited", sessionId: session.id, code: exit?.code ?? null, signal: exit?.signal ?? null });
      if (session.run) failRun(session, session.run, error);
      else session.broken = true;
    });

    const clientMeta = mergeSessionMeta(undefined, session.hooks.clientCapabilitiesMeta);
    let initialize;
    const extraCaps = session.hooks.clientCapabilities ?? {};
    const initCapabilities = { ...buildInitializeCapabilities(session), ...extraCaps };
    try {
      initialize = await session.connection.request(
        "initialize",
        {
          protocolVersion: ACP_PROTOCOL_VERSION,
          info: { name: "Orbyn", version: "1" },
          capabilities: initCapabilities,
          clientCapabilities: initCapabilities,
          clientInfo: { name: "Orbyn", version: "1" },
        },
        { timeoutMs: startTimeoutMs },
      );
    } catch (cause) {
      if (typeof cause?.code !== "number") throw cause;
      const fallbackCaps = { ...(clientMeta === undefined ? {} : { _meta: clientMeta }), ...extraCaps };
      initialize = await session.connection.request(
        "initialize",
        {
          protocolVersion: 1,
          clientInfo: { name: "Orbyn", version: "1" },
          clientCapabilities: fallbackCaps,
        },
        { timeoutMs: startTimeoutMs },
      );
    }
    const normalized = normalizeInitialize(initialize);
    if (normalized.protocolVersion !== 1 && normalized.protocolVersion !== 2) {
      throw hostError("AcpProtocol", "The agent speaks a protocol this app does not know.", "unsupported");
    }
    session.generation = normalized.generation;
    session.caps = normalized.agentCapabilities ?? {};
    session.init = normalized;
  };

  const openSessionSetup = async (session, request, operand) => {
    const cwd = session.spawn.cwd;
    const profileDir = text(request.options?.profileDirectory) ?? spawnArgValue(session.spawn.args, "--gemini-dir") ?? text(session.spawn.env?.GEMINI_HOME);
    const logFile = text(request.options?.logFile) ?? spawnArgValue(session.spawn.args, "--log-file");
    const profileMcpNames = profileDir && typeof session.hooks.readProfileMcpNames === "function"
      ? new Set(await session.hooks.readProfileMcpNames(profileDir))
      : new Set(Array.isArray(request.options?.profileMcpNames) ? request.options.profileMcpNames : []);
    const allMcpServers = acpMcpServers(session, request.options?.mcpServers, (event) => ctx.log({ ...event, sessionId: session.id }));
    const mcpServers = profileMcpNames.size === 0 ? allMcpServers : allMcpServers.filter((s) => !profileMcpNames.has(s.name));
    const hookMeta = typeof session.hooks.sessionMetaFor === "function"
      ? session.hooks.sessionMetaFor(session.init, request.options, mcpServers)
      : session.hooks.sessionMeta;
    const sessionNewMeta = mergeSessionMeta(request.options?._meta, hookMeta);
    const sessionNewParams = {
      cwd,
      mcpServers,
      ...(sessionNewMeta === undefined ? {} : { _meta: sessionNewMeta }),
    };
    const setupCall = async () => {
      if (operand === "resume") {
        const method = session.caps?.loadSession === true ? "session/load" : "session/resume";
        try {
          return await session.connection.request(method, { sessionId: request.engineSessionId, cwd, mcpServers }, { timeoutMs: requestTimeoutMs });
        } catch (cause) {
          if (cause?.code === -32002) {
            throw hostError("AcpSessionLost", cause.message || "Session not found.", "session_lost");
          }
          throw cause;
        }
      }
      if (operand === "fork") {
        return session.connection.request("session/fork", { sessionId: request.engineSessionId, cwd, mcpServers }, { timeoutMs: requestTimeoutMs });
      }
      return session.connection.request("session/new", sessionNewParams, { timeoutMs: requestTimeoutMs });
    };
    const setupWithAuth = async (call) => {
      try {
        return await call();
      } catch (cause) {
        const error = acpError(cause);
        if (error.kind !== "auth") throw error;
        const methodId = text(request.options?.authMethodId);
        if (methodId === undefined) throw hostError("AcpAuthRequired", "Sign in to the agent before opening a session.", "auth");
        const advertised = Array.isArray(session.init?.authMethods) ? session.init.authMethods : [];
        if (advertised.length > 0 && !advertised.some((method) => method?.id === methodId)) {
          throw hostError("AcpAuthMethod", "The agent did not advertise that sign-in method.", "auth");
        }
        await withRuntimeRequest(session, () => session.connection.request("authenticate", { methodId }, { timeoutMs: requestTimeoutMs }));
        return await call();
      }
    };
    const adoptSetup = (result, engineSessionId) => {
      session.engineSessionId = engineSessionId;
      if (session.availableCommands === null && session.pendingCommands?.has(engineSessionId)) {
        session.availableCommands = session.pendingCommands.get(engineSessionId);
        resolveCommandsWaiters(session);
      }
      session.pendingCommands?.clear();
      session.modelState = isRecord(result?.models) ? result.models : null;
      session.configOptions = normalizeConfigOptions(result?.configOptions) ?? [];
      session.modes = modeStateOf(result);
      if (session.logicalMode === undefined && typeof session.hooks.normalizeLogicalMode === "function") {
        session.logicalMode = session.modes?.currentModeId === "auto" ? "auto" : "supervised";
      }
      session.models = catalogFor(session, { configOptions: session.configOptions, models: session.modelState, modes: session.modes });
      session.permissionModes = session.models.permissionModes;
    };
    let result;
    if (operand === "fork" && isKiro(session)) {
      // Kiro can only fork a session it has started in this process, and a turn fork names
      // the source prompt's `userMessageId`. T3 starts a session, configures it, and then
      // calls session/fork with `_meta.kiro.messageId` (packages/provider-kiro adapter.ts).
      const provisional = await setupWithAuth(() => session.connection.request("session/new", sessionNewParams, { timeoutMs: requestTimeoutMs }));
      const provisionalId = text(provisional?.sessionId);
      if (provisionalId === undefined) throw hostError("AcpSession", "The agent returned no session id.", "engine");
      adoptSetup(provisional, provisionalId);
      await applySelection(session, request.options ?? {});
      await enforceKiroAutopilot(session);
      const atTurn = text(request.options?.atTurn) ?? text(request.options?.forkAtTurn) ?? text(request.atTurn);
      result = await setupWithAuth(() =>
        session.connection.request(
          "session/fork",
          {
            sessionId: request.engineSessionId,
            cwd,
            mcpServers,
            ...(atTurn === undefined ? {} : { _meta: { kiro: { messageId: atTurn } } }),
          },
          { timeoutMs: requestTimeoutMs },
        ),
      );
    } else {
      result = await setupWithAuth(setupCall);
    }
    if (operand === "create" || operand === "fork") {
      const engineSessionId = text(result?.sessionId);
      if (engineSessionId === undefined) throw hostError("AcpSession", "The agent returned no session id.", "engine");
      adoptSetup(result, engineSessionId);
    } else {
      adoptSetup(result, text(result?.sessionId) ?? request.engineSessionId);
    }
    if (profileDir && logFile && typeof session.hooks.waitForProfileMcpServers === "function" && !session.closing) {
      await session.hooks.waitForProfileMcpServers(profileDir, logFile);
    }
  };

  return {
    catalogFor,
    refreshConfig,
    waitForConfigOption,
    setConfigOption,
    setModel,
    setEffort,
    setMode,
    enforceKiroAutopilot,
    applySelection,
    validateAgent,
    spawnSession,
    startSession,
    openSessionSetup,
  };
}
