import type { ManagedProviderProfile, EffectiveModelSelection } from "../../../api/endpoints/harness";
import type { VoiceRefineLevel } from "../../../generated/VoiceRefineLevel";
import { isRecord } from "../../../lib/storage";
import { splitHarnessModelRef } from "../../../product/engines/harnessModel";

const denied = new Set<string>();

interface Selection {
  profileId: string;
  modelId: string;
}

export interface SmartPrefs {
  enabled: boolean;
  level: VoiceRefineLevel;
  model: Selection | null;
  glossary: string[];
  consent: string | null;
}

type ChatSelection = Selection & { revision: number };

function key(projectId: string) {
  return `orbyn.voice.smart.v1.${projectId}`;
}

function defaults(): SmartPrefs {
  return { enabled: false, level: "balanced", model: null, glossary: [], consent: null };
}

function storedPrefs(projectId: string) {
  if (!projectId || denied.has(projectId)) return null;
  try {
    return localStorage.getItem(key(projectId));
  } catch {
    denied.add(projectId);
    return null;
  }
}

const saved = new EventTarget();

// Storage events can arrive after the response. Check the exact saved revision
// at each async boundary, including when settings have been switched off and back.
export function captureSmartPrefsRevision(projectId: string) {
  const initial = storedPrefs(projectId);
  return () => initial !== null && storedPrefs(projectId) === initial;
}

export function watchSmartPrefs(projectId: string, invalidate: () => void) {
  const current = captureSmartPrefsRevision(projectId);
  const check = () => { if (!current()) invalidate(); };
  const onStorage = (event: StorageEvent) => {
    if (event.key === null || event.key === key(projectId)) check();
  };
  saved.addEventListener(key(projectId), check);
  window.addEventListener("storage", onStorage);
  return {
    current,
    dispose() {
      saved.removeEventListener(key(projectId), check);
      window.removeEventListener("storage", onStorage);
    },
  };
}

export function readSmartPrefs(projectId: string): SmartPrefs {
  let value: unknown;
  try {
    value = JSON.parse(storedPrefs(projectId) ?? "null");
  } catch {
    denied.add(projectId);
    return defaults();
  }
  if (!isRecord(value)) return defaults();
  const { enabled, level, model, glossary, consent } = value;
  if (typeof enabled !== "boolean" ||
    (level !== "light" && level !== "balanced" && level !== "advanced") ||
    !Array.isArray(glossary) || !glossary.every(term => typeof term === "string") ||
    (consent !== null && typeof consent !== "string")) return defaults();
  if (model === null) return { enabled, level, model, glossary, consent };
  if (!isRecord(model) || typeof model.profileId !== "string" || typeof model.modelId !== "string") {
    return defaults();
  }
  return { enabled, level, model: { profileId: model.profileId, modelId: model.modelId }, glossary, consent };
}

export function saveSmartPrefs(projectId: string, prefs: SmartPrefs) {
  if (!projectId) return false;
  const { enabled, level, model, glossary, consent } = prefs;
  const storageKey = key(projectId);
  try {
    const encoded = JSON.stringify({
      revision: Array.from(crypto.getRandomValues(new Uint32Array(4))),
      enabled, level, glossary, consent: enabled ? consent : null,
      model: model && { profileId: model.profileId, modelId: model.modelId },
    });
    localStorage.setItem(storageKey, encoded);
    if (localStorage.getItem(storageKey) === encoded) {
      denied.delete(projectId);
      saved.dispatchEvent(new Event(storageKey));
      return true;
    }
  } catch {
    // A full or blocked storage area must not leave old permission active.
  }
  denied.add(projectId);
  try { localStorage.removeItem(storageKey); } catch { /* Session denial still applies. */ }
  saved.dispatchEvent(new Event(storageKey));
  return false;
}

export function resolveSmartChat(
  profiles: readonly ManagedProviderProfile[],
  chatModel: string | null | undefined,
  effective?: Pick<EffectiveModelSelection, "profile_id" | "model_id" | "revision"> | null,
): ChatSelection | null {
  const { profileId, modelId } = splitHarnessModelRef(chatModel, profiles.map(p => p.profile_id));
  if (profileId && modelId) {
    const profile = profiles.find(p => p.profile_id === profileId);
    return profile ? { profileId, modelId, revision: profile.revision } : null;
  }
  if (!effective) return null;
  return { profileId: effective.profile_id, modelId: modelId ?? effective.model_id, revision: effective.revision };
}

// A missing or changed inherited binding must not pick a different provider.
export function resolveSmartModel(
  profiles: readonly ManagedProviderProfile[],
  prefs: SmartPrefs,
  chat: ChatSelection | null,
) {
  const selection = prefs.model ?? chat;
  if (!selection) return null;
  const { profileId, modelId } = selection;
  const profile = profiles.find(p => p.profile_id === profileId);
  if (!profile || !profileId || !modelId || !profile.allowed_models.includes(modelId) ||
    !Number.isSafeInteger(profile.revision) || (!prefs.model && chat?.revision !== profile.revision) ||
    profile.credential_revoked || (profile.auth_mode !== "none_local_trusted" && !profile.has_credential) ||
    (profile.verification !== "text_verified" && profile.verification !== "tools_verified")) return null;
  const local = profile.is_local_loopback === true;
  if (!local && (profile.auth_mode === "none_local_trusted" || !profile.normalized_route)) return null;
  return {
    profileId, modelId, name: profile.name, revision: profile.revision, local,
    consentKey: JSON.stringify([profileId, profile.revision, modelId, profile.normalized_route]),
  };
}
