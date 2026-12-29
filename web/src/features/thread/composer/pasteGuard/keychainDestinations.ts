import { ApiFailure } from "../../../../api/client";
import {
  engineHostApi,
  KEYCHAIN_ACCESS_DENIED,
  KEYCHAIN_DENIED,
  KEYCHAIN_LOCKED,
  type KeyStorage,
  type StorageChoice,
} from "../../../enginehost";
import { scrubSecretFromText, type ProviderHint } from "./detectApiKeys";

/**
 * Connection-bound keychain destination backed by Orbyn's existing `/api/settings/engine-credentials/{engine}`
 * API (`docs/architecture.md` rule 1). Never introduces a second credential store.
 */
export interface KeychainDestination {
  id: string;
  label: string;
  hasExistingKey: boolean;
  choice: StorageChoice;
}

export interface LoadDestinationsResult {
  destinations: KeychainDestination[];
  error: string | null;
}

export type StoreKeyOutcome =
  | { ok: true; updated: KeychainDestination }
  | { ok: false; reason: string };

const EXISTING_KEY_CHOICES = new Set<StorageChoice>(["saved", "rejected", "remove_failed"]);

function toDestination(row: KeyStorage): KeychainDestination {
  return {
    id: row.engine_id,
    label: row.name,
    hasExistingKey: EXISTING_KEY_CHOICES.has(row.choice),
    choice: row.choice,
  };
}

/** Loads available connection-bound keychain destinations from the existing engine-credentials API. */
export async function loadKeychainDestinations(signal?: AbortSignal): Promise<LoadDestinationsResult> {
  try {
    const rows = await engineHostApi().storage(signal);
    if (!rows || rows.length === 0) return { destinations: [], error: null };
    return { destinations: rows.map(toDestination), error: null };
  } catch (failure) {
    const message =
      failure instanceof Error && failure.message.trim()
        ? failure.message.trim()
        : "Couldn’t load keychain connections from the host.";
    return { destinations: [], error: message };
  }
}

/**
 * Picks a matching destination for a detected provider hint, or `""` when none matches.
 * Never falls back to an unrelated connection so a person must explicitly choose a destination.
 */
export function pickDefaultDestination(
  destinations: readonly KeychainDestination[],
  providerHint: ProviderHint,
): string {
  if (destinations.length === 0) return "";
  const hint = providerHint.toLowerCase();
  const match = destinations.find(
    (dest) => dest.id.toLowerCase().includes(hint) || dest.label.toLowerCase().includes(hint),
  );
  return match?.id ?? "";
}

function encodeBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]!);
  return btoa(binary);
}

function scrubSecretForms(message: string, rawKey: string): string {
  const forms = new Set<string>([rawKey, encodeURIComponent(rawKey), JSON.stringify(rawKey).slice(1, -1)]);
  const addB64 = (b64: string) => { forms.add(b64); forms.add(b64.replace(/=+$/, "")); };
  try { addB64(btoa(rawKey)); } catch { /* non-Latin-1 */ }
  try { addB64(encodeBase64(new TextEncoder().encode(rawKey))); } catch { /* unavailable */ }
  let clean = message;
  for (const form of [...forms].filter((f) => f !== "").sort((a, b) => b.length - a.length)) {
    clean = clean.split(form).join("[removed]");
  }
  return scrubSecretFromText(clean, rawKey).trim();
}

function formatKeychainFailure(failure: unknown, rawKey: string): string {
  if (failure instanceof ApiFailure) {
    if (failure.code === KEYCHAIN_LOCKED) {
      return "the OS keychain is locked";
    }
    if (failure.code === KEYCHAIN_DENIED) {
      return "keychain access was denied";
    }
    if (failure.code === KEYCHAIN_ACCESS_DENIED) {
      return "macOS refused this build access to the saved keychain item (allow Orbyn in Keychain Access or re-save the key)";
    }
    const clean = scrubSecretForms(failure.message, rawKey);
    return clean || "the keychain request failed";
  }
  if (failure instanceof Error) {
    const clean = scrubSecretForms(failure.message, rawKey);
    return clean || "the keychain request failed";
  }
  return "the keychain request failed";
}

/**
 * Writes one candidate key to the chosen connection-bound keychain destination via `engineHostApi().saveKey`.
 * The raw key travels only in the PUT body and is scrubbed from any returned error text.
 */
export async function storeCandidateInKeychain(
  destinationId: string,
  rawKey: string,
): Promise<StoreKeyOutcome> {
  try {
    const updated = await engineHostApi().saveKey(destinationId, rawKey);
    return { ok: true, updated: toDestination(updated) };
  } catch (failure) {
    return { ok: false, reason: formatKeychainFailure(failure, rawKey) };
  }
}
