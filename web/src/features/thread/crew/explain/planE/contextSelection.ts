// K3-a: parses the per-choice selection basis recorded on a context.injection skills source
// (metadata only: name, origin, basis; no purpose or prompt text here).
import { safeText } from "../evidenceFormat";
import { SELECTION_BASIS_LABELS } from "./selectionBasis";

export interface SelectedSkillRow {
  name: string;
  origin: string | null;
  basis: string | null;
  label: string | null;
}

export function selectedSkillsOf(body: Record<string, unknown>): { selected: SelectedSkillRow[]; omitted: number } {
  const raw = Array.isArray(body.selected) ? body.selected : [];
  const selected: SelectedSkillRow[] = [];
  for (const entry of raw) {
    if (selected.length >= 60) break;
    if (typeof entry !== "object" || entry === null || Array.isArray(entry)) continue;
    const row = entry as Record<string, unknown>;
    const name = typeof row.name === "string" ? safeText(row.name, 100) : null;
    if (!name) continue;
    const origin = row.origin === "library" || row.origin === "device" ? row.origin : null;
    const basis = typeof row.selection_basis === "string" && row.selection_basis.trim() ? row.selection_basis.trim() : null;
    selected.push({ name, origin, basis, label: SELECTION_BASIS_LABELS[basis ?? ""] ?? null });
  }
  const extra = Math.max(0, raw.length - selected.length);
  const omittedRaw = typeof body.selected_omitted === "number" && Number.isFinite(body.selected_omitted) && body.selected_omitted > 0 ? Math.floor(body.selected_omitted) : 0;
  return { selected, omitted: omittedRaw + extra };
}
