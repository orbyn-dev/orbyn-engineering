/**
 * mock-fixture: prior-version snapshots for the provider config restore route (W10 `953de2e61`).
 * One in-memory snapshot per profile, kept over the last successful write/reset and consumed by restore.
 * Mirrors Core's metadata/restored-generation/prior_generation rules without touching the real data folder.
 */
import type { ConfigChange } from "../../src/generated/ConfigChange.ts";
import type { ConfigPreviousVersion } from "../../src/generated/ConfigPreviousVersion.ts";
import type { ProviderConfigApplyResult } from "../../src/generated/ProviderConfigApplyResult.ts";
import type { ProviderConfigView } from "../../src/generated/ProviderConfigView.ts";

export interface StoredSnapshot {
  /** The view of the prior profile bytes; restore writes these values back and reports their generation. */
  prior: ProviderConfigView;
  /** Generation the restored content has (the prior version's content hash). */
  restoredGeneration: string;
  /** Generation the snapshot was captured over; the snapshot is only offered while that equals the view generation. */
  generationAfter: string;
  writtenAt: string;
  sha256: string;
}

export type RestoreMode = "ok" | "conflict" | "missing" | "unreadable" | "locked" | "locks_unknown";

/** 64-hex placeholder whose first and last four characters read `7c1e…9a2d`, like the design frames. */
export const SNAPSHOT_SHA = "7c1e4b2a9f6d8e3c5a7b1d4f6e8a0c2b4d6f8e0a2c4e6f8a0b2d4c6e8f9a2d";

export function mockSha256(seed: string): string {
  let hash = 2166136261;
  let out = "";
  for (let index = 0; index < 64; index += 1) {
    hash ^= seed.charCodeAt(index % Math.max(seed.length, 1)) + index * 131;
    hash = Math.imul(hash, 16777619) >>> 0;
    out += ((hash >>> 8) & 15).toString(16);
  }
  return out;
}

export function previousFor(view: ProviderConfigView, snapshot: StoredSnapshot | undefined): ConfigPreviousVersion | undefined {
  if (!snapshot || !view.generation || snapshot.generationAfter !== view.generation) return undefined;
  return { generation: snapshot.generationAfter, written_at: snapshot.writtenAt, sha256: snapshot.sha256 };
}

/** The view with its restorable snapshot metadata, or without `previous` when none matches the current generation. */
export function withPrevious(view: ProviderConfigView, snapshot: StoredSnapshot | undefined): ProviderConfigView {
  const previous = previousFor(view, snapshot);
  if (previous) return { ...view, previous };
  if (view.previous === undefined) return view;
  const { previous: _dropped, ...rest } = view;
  return rest;
}

/** Capture the replaced bytes after a verified write/reset; the next view exposes the snapshot over its new generation. */
export function snapshotAfterWrite(replaced: ProviderConfigView, next: ProviderConfigView, writtenAt: string): { snapshot: StoredSnapshot; next: ProviderConfigView } {
  const { previous: _replacedPrevious, ...prior } = replaced;
  const restoredGeneration = replaced.generation ?? `sha256:${replaced.engine}-prior`;
  const snapshot: StoredSnapshot = {
    prior: { ...prior, generation: restoredGeneration },
    restoredGeneration,
    generationAfter: next.generation ?? restoredGeneration,
    writtenAt,
    sha256: mockSha256(`${replaced.engine}:${restoredGeneration}:${next.generation ?? ""}:${writtenAt}`),
  };
  const { previous: _nextPrevious, ...plainNext } = next;
  return { snapshot, next: withPrevious(plainNext, snapshot) };
}

/** A seeded snapshot over the current view. */
export function seedSnapshot(view: ProviderConfigView, prior: ProviderConfigView, restoredGeneration: string, writtenAt: string, sha256: string): { snapshot: StoredSnapshot; view: ProviderConfigView } {
  const snapshot: StoredSnapshot = { prior: { ...prior, generation: restoredGeneration }, restoredGeneration, generationAfter: view.generation ?? restoredGeneration, writtenAt, sha256 };
  return { snapshot, view: withPrevious(view, snapshot) };
}

/** The 200 restore result: the prior bytes become current; changes compare the replaced profile with the restored one. */
export function restoreResult(current: ProviderConfigView, snapshot: StoredSnapshot): ProviderConfigApplyResult {
  const { previous: _priorPrevious, ...priorWithoutPrevious } = snapshot.prior;
  const restored: ProviderConfigView = { ...priorWithoutPrevious, engine: current.engine, generation: snapshot.restoredGeneration };
  const changes: ConfigChange[] = [];
  for (const managed of current.managed_keys) {
    const before = current.values.find((value) => value.key === managed.key);
    const after = restored.values.find((value) => value.key === managed.key);
    const beforeValue = before?.profile ?? before?.profile_base ?? null;
    const afterValue = after?.profile ?? after?.profile_base ?? null;
    if (beforeValue === afterValue) continue;
    changes.push({ key: managed.key, before: beforeValue, after: afterValue, effective_before: before?.effective ?? null, effective_after: after?.effective ?? null });
  }
  return { config: restored, changes, unchanged: false, prior_generation: current.generation };
}
