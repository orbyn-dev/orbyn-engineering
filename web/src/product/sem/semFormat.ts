import type { SemCertifyResponse } from "../../generated/SemCertifyResponse";
import type { SemChangeKind } from "../../generated/SemChangeKind";
import type { SemDiffChange } from "../../generated/SemDiffChange";

export type SemKindBadge = {
  label: string;
  toneClass: "is-add" | "is-mod" | "is-ren" | "is-del";
};

const KIND_BADGE: Record<SemChangeKind, SemKindBadge> = {
  added: { label: "Added", toneClass: "is-add" },
  modified: { label: "Modified", toneClass: "is-mod" },
  renamed: { label: "Renamed", toneClass: "is-ren" },
  deleted: { label: "Deleted", toneClass: "is-del" },
  moved: { label: "Moved", toneClass: "is-ren" },
  reordered: { label: "Reordered", toneClass: "is-mod" },
  unknown: { label: "Changed", toneClass: "is-mod" },
};

const SHORT_ENTITY_TYPES: Record<string, string> = {
  function: "fn",
  method: "fn",
  struct: "struct",
  enum: "enum",
  interface: "iface",
  class: "class",
  type: "type",
  type_alias: "type",
  const: "const",
  constant: "const",
  test: "test",
};

export function semChangeKindBadge(kind: SemChangeKind): SemKindBadge {
  return KIND_BADGE[kind] ?? KIND_BADGE.unknown;
}

export function semShortEntityType(entityType: string): string {
  const normalized = entityType.trim().toLowerCase();
  if (!normalized) return "sym";
  const mapped = SHORT_ENTITY_TYPES[normalized];
  if (mapped) return mapped;
  return normalized.slice(0, 6);
}

export function semLineRangeLabel(
  start: number | null | undefined,
  end?: number | null,
): string | null {
  if (start === null || start === undefined) return null;
  if (end !== null && end !== undefined && end > start) {
    return `L${start}\u2013L${end}`;
  }
  return `L${start}`;
}

/** Deterministic 8-hex-char FNV-1a digest computed locally from certificate payload. */
export function semLocalDigest(cert: SemCertifyResponse): string {
  const payload = JSON.stringify([
    cert.range,
    cert.changed_entities.map((e) => [
      e.entity_id,
      e.change_type,
      e.entity_type,
      e.entity_name,
      e.file_path,
      e.start_line,
      e.end_line,
    ]),
    cert.untouched_callers.map((c) => [c.entity_id, c.name, c.file_path, c.start_line]),
    cert.affected_tests,
  ]);
  let hash = 0x811c9dc5;
  for (let i = 0; i < payload.length; i += 1) {
    hash ^= payload.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return (hash >>> 0).toString(16).padStart(8, "0");
}

export function groupSemChangesByFile(
  changes: ReadonlyArray<SemDiffChange>,
): Array<{ filePath: string; changes: SemDiffChange[] }> {
  const byFile = new Map<string, SemDiffChange[]>();
  for (const change of changes) {
    const existing = byFile.get(change.file_path);
    if (existing) existing.push(change);
    else byFile.set(change.file_path, [change]);
  }
  return Array.from(byFile.entries(), ([filePath, fileChanges]) => ({
    filePath,
    changes: fileChanges,
  }));
}
