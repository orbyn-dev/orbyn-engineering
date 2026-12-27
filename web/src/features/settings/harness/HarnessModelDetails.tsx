import { useId, useState } from "react";
import type { HarnessModelDetails, HarnessModelSettings } from "../../../api/endpoints/harness";
import { DisclosureRow, NativeButton, NativeSelect } from "../../../ui/native";

const limits = { context_window: "Context window", max_input_tokens: "Max input", max_output_tokens: "Max response" } as const;
const lists = { input_modalities: "Input types", output_modalities: "Output types", effort_levels: "Effort levels" } as const;
type Field = keyof typeof limits | keyof typeof lists | "name" | "supports_tools" | "preferred_effort";
type Draft = Partial<Record<Field, string>>;
export type ModelEdits = Map<string, Draft>;
const tags = (value: string) => [...new Set(value.split(",").map((v) => v.trim()).filter(Boolean))];
const hint = (value: string[]) => value.join(", ") || "None";

function readDraft(settings?: HarnessModelSettings): Draft {
  const source = settings?.overrides;
  return {
    name: source?.name,
    input_modalities: source?.input_modalities?.join(", "),
    output_modalities: source?.output_modalities?.join(", "),
    effort_levels: source?.effort_levels?.join(", "),
    context_window: source?.context_window?.toString(),
    max_input_tokens: source?.max_input_tokens?.toString(),
    max_output_tokens: source?.max_output_tokens?.toString(),
    supports_tools: source?.supports_tools?.toString(),
    preferred_effort: settings?.preferred_effort ?? "",
  };
}

export function applyModelEdits(ids: string[], current: Record<string, HarnessModelSettings>, edits: ModelEdits) {
  const saved = new Map(Object.entries(current));
  for (const id of ids) {
    const previous = saved.get(id);
    const draft = edits.get(id);
    if (!draft) continue;
    const known = previous?.detected;
    const overrides: HarnessModelDetails = { ...previous?.overrides, id };
    const name = draft.name?.trim();
    if (name && (new TextEncoder().encode(name).length > 512 || /\p{Cc}/u.test(name))) {
      throw new Error(`${id} needs a shorter display name without control characters.`);
    }
    if (name) overrides.name = name;
    else delete overrides.name;
    for (const field of Object.keys(limits) as (keyof typeof limits)[]) {
      const text = draft[field]?.trim();
      if (!text) { delete overrides[field]; continue; }
      const max = known?.[field] ?? 4294967295;
      if (!/^\d+$/.test(text) || Number(text) < 1 || Number(text) > max) {
        throw new Error(`${id} · ${limits[field]} must be between 1 and ${max} tokens.`);
      }
      overrides[field] = Number(text);
    }
    for (const field of Object.keys(lists) as (keyof typeof lists)[]) {
      const text = draft[field]?.trim();
      if (!text) { delete overrides[field]; continue; }
      const values = tags(text);
      if (!values.length || values.length > 32 || values.some((v) => !/^[\w-]{1,64}$/.test(v) || (known?.[field] && !known[field].includes(v)))) {
        throw new Error(`${id} · Check the supported values for ${lists[field]}.`);
      }
      overrides[field] = values;
    }
    if (draft.supports_tools) overrides.supports_tools = draft.supports_tools === "true";
    else delete overrides.supports_tools;
    if (known?.supports_tools === false && overrides.supports_tools) throw new Error(`${id} does not support tools.`);
    const preferred = draft.preferred_effort || undefined;
    const levels = overrides.effort_levels ?? known?.effort_levels;
    if (preferred && !["default", "auto", "off"].includes(preferred)
      && (known?.supports_thinking === false || overrides.supports_thinking === false || (levels && !levels.includes(preferred)))) {
      throw new Error(`${id} · Choose a supported effort level.`);
    }
    const manual = Object.keys(overrides).length > 1 ? overrides : undefined;
    if (!known && !manual && !preferred) saved.delete(id);
    else saved.set(id, { ...previous, overrides: manual, preferred_effort: preferred });
  }
  return Object.fromEntries(saved);
}

interface Props {
  ids: string[];
  settings: Record<string, HarnessModelSettings>;
  edits: ModelEdits;
  onChange(next: ModelEdits): void;
  disabled: boolean;
  context: string;
}

export function ModelDetailsEditor({ ids, settings, edits, onChange, disabled, context }: Props) {
  const prefix = useId();
  const [selected, setSelected] = useState("");
  const id = ids.includes(selected) ? selected : ids[0];
  if (!id) return null;
  const saved = Object.hasOwn(settings, id) ? settings[id] : undefined;
  const known = saved?.detected;
  const draft = edits.get(id) ?? readDraft(saved);
  const update = (changes: Draft) => onChange(new Map(edits).set(id, { ...draft, ...changes }));
  const levels = known?.supports_thinking === false ? [] :
    draft.effort_levels?.trim() ? tags(draft.effort_levels) : known?.effort_levels ?? [];
  const field = (key: Exclude<Field, "preferred_effort" | "supports_tools">, label: string, placeholder: string) => (
    <div className="oh-field" key={key}>
      <label className="oh-field-label" htmlFor={prefix + key}>{label}</label>
      <input id={prefix + key} className="oh-input" value={draft[key] ?? ""} disabled={disabled}
        inputMode={key in limits ? "numeric" : "text"} placeholder={placeholder}
        onChange={(event) => update({ [key]: event.target.value })} />
      {known?.[key] != null && <span className="oh-field-hint">Detected · {placeholder}</span>}
    </div>
  );
  const select = (label: string, value: string, options: { label: string; value: string }[], change: (v: string) => void) => (
    <div className="oh-field">
      <label className="oh-field-label" htmlFor={prefix + valueKey(label)}>{label}</label>
      <NativeSelect id={prefix + valueKey(label)} ariaLabel={label} value={value} disabled={disabled} options={options} onChange={change} />
    </div>
  );
  const valueKey = (label: string) => label.replaceAll(" ", "");
  const option = (value: string) => ({ value, label: value });
  return (
    <DisclosureRow title="Model details" className="oh-advanced">
      <div className="oh-form-grid">
        {select("Model to edit", id, ids.map(option), setSelected)}
        {field("name", "Display name", known?.name ?? id)}
        <p className="oh-field-hint oh-field-full">Leave fields blank to inherit. Separate types and levels with commas. Declaring support does not enable attachments or grant tools.</p>
        {field("input_modalities", "Input types", known?.input_modalities ? hint(known.input_modalities) : "e.g. text, image")}
        {field("output_modalities", "Output types", known?.output_modalities ? hint(known.output_modalities) : "e.g. text")}
        {field("effort_levels", "Effort levels", known?.effort_levels ? hint(known.effort_levels) : "e.g. low, high")}
        {select("Preferred effort", draft.preferred_effort ?? "", [
          { label: known?.default_effort ? `Default (${known.default_effort})` : "Provider default", value: "" },
          ...[...new Set([...levels, ...(draft.preferred_effort ? [draft.preferred_effort] : [])])].map(option),
        ], (preferred_effort) => update({ preferred_effort }))}
        {field("context_window", "Context window", known?.context_window?.toString() ?? (context || "Profile default"))}
        {field("max_input_tokens", "Max input", known?.max_input_tokens?.toString() ?? "Provider default")}
        {field("max_output_tokens", "Max response", known?.max_output_tokens?.toString() ?? "Provider default")}
        {select("Tool support", draft.supports_tools ?? "", [
          { label: known?.supports_tools == null ? "Unknown" : known.supports_tools ? "Detected · Yes" : "Detected · No", value: "" },
          ...(known?.supports_tools === false ? [] : [{ label: "Yes", value: "true" }]),
          { label: "No", value: "false" },
        ], (supports_tools) => update({ supports_tools }))}
        <NativeButton size="sm" type="button" disabled={disabled} onClick={() => onChange(new Map(edits).set(id, {}))}>
          Reset to detected
        </NativeButton>
      </div>
    </DisclosureRow>
  );
}
