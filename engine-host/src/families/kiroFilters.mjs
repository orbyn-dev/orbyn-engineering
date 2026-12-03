// Kiro's two noise sources, filtered before a session update reaches the run. Both adapt T3 Code's
// provider-kiro adapter (makeKiroCloudConfigFilter and makeKiroSteeringNoteFilter; MIT, Copyright
// (c) 2026 T3 Tools Inc., commit 9168ca73d02003557725430b515b44e1551544af).

/** Kiro 2.31 fetches an Identity Center account's cloud config as a tool call of its own. */
export const KIRO_CLOUD_CONFIG_TOOL_ID = "fetch_cloud_config";
const TOOL_UPDATES = new Set(["tool_call", "tool_call_update", "tool_call_content_chunk"]);
const KIRO_STEERING_NOTE = "[STEERING steer-";

const isRecord = (value) => typeof value === "object" && value !== null && !Array.isArray(value);
const kiroMeta = (update) => (isRecord(update._meta) && isRecord(update._meta.kiro) ? update._meta.kiro : undefined);

/**
 * True for Kiro's cloud-config tool call and every later update that names it. Only the call carries
 * the tool id; its updates are known by their call id until one completes or fails.
 */
export function makeCloudConfigFilter() {
  const running = new Set();
  return (sessionId, update) => {
    if (!TOOL_UPDATES.has(update.sessionUpdate)) return false;
    const key = `${sessionId}\n${update.toolCallId}`;
    if (kiroMeta(update)?.toolId === KIRO_CLOUD_CONFIG_TOOL_ID) running.add(key);
    else if (!running.has(key)) return false;
    if (update.status === "completed" || update.status === "failed") running.delete(key);
    return true;
  };
}

/** Length of the longest end of `text` that could still grow into the steering note. */
function steeringNotePrefixLength(text) {
  for (let length = Math.min(text.length, KIRO_STEERING_NOTE.length - 1); length > 0; length -= 1) {
    if (KIRO_STEERING_NOTE.startsWith(text.slice(-length))) return length;
  }
  return 0;
}

/**
 * After an injected steer Kiro's model ends its reply with a `[STEERING steer-...: ...]` note meant
 * for Kiro's own screen. `apply` returns the updates to emit: the note is cut out of the reply text,
 * a chunk end that may be the start of the note, with the blank space before it, is held until the next chunk shows otherwise, and a
 * held end that never became the note is sent as text when the steering clears. A chunk left empty
 * is dropped.
 */
export function makeSteeringNoteFilter() {
  const sessions = new Map();
  return {
    apply(sessionId, update) {
      if (update.sessionUpdate === "session_info_update") {
        const kind = kiroMeta(update)?.kind;
        if (kind === "steering_injected") {
          sessions.set(sessionId, { held: "", inNote: false, last: undefined });
        } else if (kind === "steering_cleared") {
          const state = sessions.get(sessionId);
          sessions.delete(sessionId);
          if (state && !state.inNote && state.held.length > 0) {
            return [{ ...state.last, content: { ...state.last.content, text: state.held } }, update];
          }
        }
        return [update];
      }
      const state = sessions.get(sessionId);
      if (state === undefined || update.sessionUpdate !== "agent_message_chunk" || update.content?.type !== "text") {
        return [update];
      }
      state.last = update;
      let pending = state.held + String(update.content.text ?? "");
      let visible = "";
      state.held = "";
      while (pending.length > 0) {
        if (state.inNote) {
          const end = pending.indexOf("]");
          if (end < 0) break;
          pending = pending.slice(end + 1);
          state.inNote = false;
          continue;
        }
        const start = pending.indexOf(KIRO_STEERING_NOTE);
        if (start >= 0) {
          visible += pending.slice(0, start).trimEnd();
          pending = pending.slice(start + KIRO_STEERING_NOTE.length);
          state.inNote = true;
          continue;
        }
        let held = steeringNotePrefixLength(pending);
        // The blank lines before a note belong to the note: hold them with its possible start.
        if (held > 0) while (held < pending.length && /\s/.test(pending[pending.length - held - 1])) held += 1;
        visible += pending.slice(0, pending.length - held);
        state.held = pending.slice(pending.length - held);
        break;
      }
      return visible.length === 0 ? [] : [{ ...update, content: { ...update.content, text: visible } }];
    },
  };
}
