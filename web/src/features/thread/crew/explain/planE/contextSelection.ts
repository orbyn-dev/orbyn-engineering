// K3-a: parses the per-choice selection basis recorded on a context.injection skills source
// (metadata only: name, origin, basis; no purpose or prompt text here).
import { asRecord, safeText } from "../evidenceFormat";
import { SELECTION_BASIS_LABELS } from "./selectionBasis";

export interface SelectedSkillRow {
  name: string;
  origin: string | null;
  basis: string | null;
  label: string | null;
}

export function selectedSkillsOf(body: unknown): { selected: SelectedSkillRow[]; omitted: number } {
  const record = asRecord(body);
  if (!record) return { selected: [], omitted: 0 };
  const raw = Array.isArray(record.selected) ? record.selected : [];
  const selected: SelectedSkillRow[] = [];
  for (const entry of raw) {
    if (selected.length >= 60) break;
    const row = asRecord(entry);
    if (!row) continue;
    const name = typeof row.name === "string" ? safeText(row.name, 100) : null;
    if (!name) continue;
    const origin = row.origin === "library" || row.origin === "device" ? row.origin : null;
    const basis = typeof row.selection_basis === "string" && row.selection_basis.trim() ? row.selection_basis.trim() : null;
    selected.push({ name, origin, basis, label: SELECTION_BASIS_LABELS[basis ?? ""] ?? null });
  }
  const extra = Math.max(0, raw.length - selected.length);
  const omittedRaw = typeof record.selected_omitted === "number" && Number.isFinite(record.selected_omitted) && record.selected_omitted > 0 ? Math.floor(record.selected_omitted) : 0;
  return { selected, omitted: omittedRaw + extra };
}
