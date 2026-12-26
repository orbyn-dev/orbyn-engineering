import { api } from "../../../api/client";
import { isRecord, readJson, writeJson } from "../../../lib/storage";
import { isOrbynHarnessEngine } from "../../../product/engines/harnessModel";

const key = "orbyn.voice.requireChiefChat";
let required = readJson<boolean>(key) === true;

// A legacy service may ignore a new enum. Only an explicit routing choice
// can clear the local requirement, never a missing field on a later read.
export function requireChiefChat(enabled: boolean) {
  required = enabled;
  writeJson(key, enabled);
}

export function expectsChiefChat() {
  return required || readJson<boolean>(key) === true;
}

const modelWrites = new Map<string, "saving" | "failed">();

export function beginModelWrite(threadId: string) {
  if (modelWrites.get(threadId) === "saving") throw new Error("Wait for the previous model change.");
  modelWrites.set(threadId, "saving");
  return (saved: boolean) => {
    if (saved) modelWrites.delete(threadId);
    else modelWrites.set(threadId, "failed");
  };
}

export class MissingChiefChat extends Error {}

export async function readChiefBinding(config: Awaited<ReturnType<typeof api.voiceConfig>>, threadId?: string) {
  if (!threadId) throw new Error("Choose a Chief of Staff chat.");
  if (modelWrites.has(threadId)) throw new Error("Save the model in chat before resuming the call.");
  if (!config.enabled || config.routing_mode !== "chief_chat" || config.live_provider !== "local_hybrid") {
    throw new Error("Voice Agent is unavailable. Check Streaming Voice settings.");
  }
  const thread = await api.thread(threadId);
  if (thread.id !== threadId) throw new Error("The voice service returned a different chat.");
  const modes = await api.projectThreadModes(thread.project_id, [threadId]);
  if (modes[threadId] !== "team") throw new MissingChiefChat("Choose a Chief of Staff chat.");
  if (!isOrbynHarnessEngine(thread.engine)) {
    throw new Error("Choose a supported model in a Chief of Staff chat.");
  }
  if (modelWrites.has(threadId)) throw new Error("Save the model in chat before resuming the call.");
  const resolved = await api.voiceChiefModel(threadId).catch(() => null);
  if (!isRecord(resolved) || resolved.thread_id !== threadId ||
    typeof resolved.profile_id !== "string" || !resolved.profile_id.trim() ||
    typeof resolved.model_id !== "string" || !resolved.model_id.trim() ||
    typeof resolved.tools_available !== "boolean") {
    throw new Error("Can’t verify the Chief chat model. You can still dictate a draft.");
  }
  if (modelWrites.has(threadId)) throw new Error("Save the model in chat before resuming the call.");
  return { chiefModel: resolved.profile_id + ":" + resolved.model_id, chiefTools: resolved.tools_available };
}
