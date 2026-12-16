// 3-second steer auto-backgrounding for Claude foreground tools (Bash, PowerShell, Task).
// When a steer arrives while a backgroundable foreground tool call is running, waits until
// `startedAt + graceMs`, then calls `session.query.backgroundTasks(toolUseId)` and retries
// every `retryIntervalMs` up to `retryWindowMs` while `moved === false`.

const BACKGROUNDABLE_TOOLS = new Set(["Bash", "PowerShell", "Task"]);
const DEFAULT_GRACE_MS = 3000;
const DEFAULT_RETRY_INTERVAL_MS = 1000;
const DEFAULT_RETRY_WINDOW_MS = 15000;

export function createSteerBackgrounder(ctx, { now = () => Date.now() } = {}) {
  const states = new Map(); // sessionId -> { foregroundTools: Map, timers: Map, pendingSteers: number }

  const getState = (sessionId) => {
    let state = states.get(sessionId);
    if (!state) {
      state = { foregroundTools: new Map(), timers: new Map(), pendingSteers: 0 };
      states.set(sessionId, state);
    }
    return state;
  };

  const clearToolTimer = (state, toolUseId) => {
    const timer = state.timers.get(toolUseId);
    if (timer !== undefined) {
      clearTimeout(timer);
      state.timers.delete(toolUseId);
    }
  };

  const scheduleTool = (session, state, toolUseId) => {
    const tool = state.foregroundTools.get(toolUseId);
    if (!tool || tool.backgrounded || state.timers.has(toolUseId)) return;

    const graceMs = session.options?.steerToolGraceMs ?? DEFAULT_GRACE_MS;
    const retryIntervalMs = session.options?.steerRetryIntervalMs ?? DEFAULT_RETRY_INTERVAL_MS;
    const retryWindowMs = session.options?.steerRetryWindowMs ?? DEFAULT_RETRY_WINDOW_MS;
    const initialDelay = Math.max(0, tool.startedAt + graceMs - now());
    const runRef = session.run;
    let retryDeadline;

    const canAttempt = () => {
      if (!runRef || runRef.done || session.run !== runRef) return false;
      if (!session.query || typeof session.query.backgroundTasks !== "function") return false;
      if (state.pendingSteers <= 0) return false;
      const current = state.foregroundTools.get(toolUseId);
      return current !== undefined && !current.backgrounded;
    };

    const attempt = async () => {
      state.timers.delete(toolUseId);
      if (!canAttempt()) return;
      if (retryDeadline === undefined) retryDeadline = now() + retryWindowMs;
      try {
        const moved = await session.query.backgroundTasks(toolUseId);
        const current = state.foregroundTools.get(toolUseId);
        if (moved && current) {
          current.backgrounded = true;
          return;
        }
        if (moved === false && canAttempt() && now() < retryDeadline) {
          state.timers.set(toolUseId, setTimeout(attempt, retryIntervalMs));
        }
      } catch (cause) {
        ctx.log({ type: "steerBackgroundError", toolUseId, message: cause?.message ?? String(cause) });
      }
    };

    state.timers.set(toolUseId, setTimeout(attempt, initialDelay));
  };

  const onMessage = (session, msg) => {
    const blocks = msg?.message?.content;
    if (!Array.isArray(blocks)) return;

    if (msg.type === "assistant") {
      const state = getState(session.id);
      for (const block of blocks) {
        if (
          block?.type === "tool_use" &&
          typeof block.id === "string" &&
          BACKGROUNDABLE_TOOLS.has(block.name) &&
          block.input?.run_in_background !== true
        ) {
          state.foregroundTools.set(block.id, { startedAt: now(), backgrounded: false });
          if (state.pendingSteers > 0) scheduleTool(session, state, block.id);
        }
      }
    } else if (msg.type === "user") {
      const state = states.get(session.id);
      if (!state) return;
      for (const block of blocks) {
        if (block?.type === "tool_result" && typeof block.tool_use_id === "string") {
          state.foregroundTools.delete(block.tool_use_id);
          clearToolTimer(state, block.tool_use_id);
        }
      }
    }
  };

  const onSteer = (session) => {
    const state = getState(session.id);
    state.pendingSteers += 1;
    for (const toolUseId of state.foregroundTools.keys()) {
      scheduleTool(session, state, toolUseId);
    }
  };

  const clearSession = (sessionId) => {
    const state = states.get(sessionId);
    if (!state) return;
    for (const timer of state.timers.values()) clearTimeout(timer);
    state.timers.clear();
    state.foregroundTools.clear();
    state.pendingSteers = 0;
    states.delete(sessionId);
  };

  const clearAll = () => {
    for (const sessionId of [...states.keys()]) clearSession(sessionId);
  };

  return { onMessage, onSteer, clearSession, clearAll };
}
