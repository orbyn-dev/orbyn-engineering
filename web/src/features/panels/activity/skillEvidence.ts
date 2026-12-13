export interface SkillEvidence {
  id: string;
  source: "Library" | "Device";
  digest: string;
  revision: string | null;
}

/** Only the service's explicit load receipt establishes provenance. Never display file bodies or local paths. */
export function skillEvidence(value: unknown): SkillEvidence | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  const { skill_id: id, source, digest, library_revision: revision } = value as Record<string, unknown>;
  if (typeof id !== "string" || !id.trim() || /[\\/\r\n]/.test(id) ||
    (source !== "library" && source !== "device") || typeof digest !== "string" || !/^[a-f0-9]{64}$/i.test(digest)) return null;
  if (revision !== null && (source !== "library" || typeof revision !== "string" || !/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/i.test(revision))) return null;
  return { id, source: source === "library" ? "Library" : "Device", digest, revision };
}
