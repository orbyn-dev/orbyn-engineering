// K3-a: plain wording for W4's metadata-only selection basis and bounded purpose display.
// The purpose is the tool argument only, bounded and redacted by the service; never a prompt.
export const SELECTION_BASIS_LABELS: Record<string, string> = {
  explicit_profile: "explicit profile",
  default_allowed: "allowed default",
  device_approved: "approved device",
  optional_discovery: "optional discovery",
};

export function selectionBasisRaw(value: unknown): string | null {
  return typeof value === "string" && value.trim() ? value.trim().toLowerCase().replace(/[^a-z_]/g, "_") : null;
}

export function selectionBasisLabel(value: unknown): string | null {
  const raw = selectionBasisRaw(value);
  if (!raw) return null;
  return SELECTION_BASIS_LABELS[raw] ?? null;
}

/** One bounded, one-line, redacted purpose string; markers like [redacted] stay visible. */
export function selectionPurpose(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const cleaned = [...value].map((character) => {
    const code = character.codePointAt(0) ?? 0;
    return code <= 0x1f || code === 0x7f ? " " : character;
  }).join("");
  const line = cleaned.replace(/\s+/g, " ").trim();
  return line ? (line.length > 160 ? line.slice(0, 159) + "…" : line) : null;
}


export interface ReceiptBasis {
  basis: string | null;
  purpose: string | null;
}

/**
 * Fallback map for K3-a receipts read straight from the raw skill.loaded/skill.partial events
 * (skill id -> latest recorded basis/purpose). W4's shared parser exposes the same fields;
 * the view prefers the parsed receipt and uses this only until that parser lands.
 */
export function receiptBasisOfEvents(events: readonly { thread_id?: string; event: { type: string; name?: string; value?: unknown } }[], threadId?: string | null): Map<string, ReceiptBasis> {
  const out = new Map<string, ReceiptBasis>();
  for (const wire of events) {
    if (threadId && wire.thread_id !== threadId) continue;
    if (wire.event.type !== "CUSTOM" || (wire.event.name !== "skill.loaded" && wire.event.name !== "skill.partial")) continue;
    const value = wire.event.value;
    if (!value || typeof value !== "object" || Array.isArray(value)) continue;
    const body = value as Record<string, unknown>;
    const skillId = typeof body.skill_id === "string" && body.skill_id.trim() ? body.skill_id.trim() : null;
    if (!skillId) continue;
    const basis = selectionBasisRaw(body.selection_basis);
    const purpose = selectionPurpose(body.purpose);
    if (!basis && !purpose) continue;
    out.set(skillId, { basis, purpose });
  }
  return out;
}
