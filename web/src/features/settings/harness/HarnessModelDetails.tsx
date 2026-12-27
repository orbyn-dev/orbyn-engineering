import { useId } from "react";
import type { DiscoverHarnessModelsPayload, HarnessModelDetails, HarnessModelSettings } from "../../../api/endpoints/harness";
import { DisclosureRow, NativeButton, NativeSelect } from "../../../ui/native";

const limits = { context_window: "Context window", max_input_tokens: "Max input", max_output_tokens: "Max response" } as const;
const lists = { input_modalities: "Input types", output_modalities: "Output types", effort_levels: "Effort levels" } as const;
type Field = keyof typeof limits | keyof typeof lists | "name" | "supports_tools" | "preferred_effort";
type Draft = Partial<Record<Exclude<Field, keyof typeof lists>, string> & Record<keyof typeof lists, string[]>>;
export type ModelEdits = Map<string, Draft>;
function choiceLabel(value: string) {
  return value === "xhigh" ? "Extra high" : value.charAt(0).toUpperCase() + value.slice(1);
}

function directDeepSeek(route: DiscoverHarnessModelsPayload) {
  if (!URL.canParse(route.endpoint_url)) return false;
  const url = new URL(route.endpoint_url);
  return url.protocol === "https:" && url.origin === "https://api.deepseek.com" && !url.username && !url.password;
}

function effortChoices(route: DiscoverHarnessModelsPayload, id: string, draft: Draft, known?: HarnessModelDetails, manual?: HarnessModelDetails) {
  const url = URL.canParse(route.endpoint_url) ? new URL(route.endpoint_url) : undefined;
  const origin = url?.protocol === "https:" && !url.username && !url.password ? url.origin : undefined;
  const deepSeek = origin === "https://api.deepseek.com";
  const responses = deepSeek && route.protocol === "open_ai_responses";
  const messages = route.protocol === "anthropic_messages";
  const direct = messages && origin === "https://api.anthropic.com";
  const extra = direct && ["claude-opus-4-7", "claude-opus-4-8"].includes(id);
  const claude = extra || (direct && ["claude-opus-4-6", "claude-sonnet-4-6"].includes(id));
  const thinking = known?.supports_thinking !== false && manual?.supports_thinking !== false;
  const adaptive = messages && known?.supports_adaptive_thinking !== false && (manual?.supports_adaptive_thinking ?? known?.supports_adaptive_thinking ?? claude);
  const legacy = messages && (manual?.supports_manual_thinking ?? known?.supports_manual_thinking) === true;
  const disable = messages && known?.supports_disabled_thinking !== false && (manual?.supports_disabled_thinking ?? known?.supports_disabled_thinking ?? claude);
  const supported = deepSeek ? ["low", "high", "max"] : messages
    ? ["low", "medium", "high", ...(extra || (!claude && adaptive && known?.effort_levels?.includes("xhigh")) ? ["xhigh"] : []), "max"]
    : ["none", "minimal", "low", "medium", "high", "xhigh"];
  const offered = thinking ? (known?.effort_levels ?? supported).filter((level) => supported.includes(level)) : [];
  const inherited = deepSeek || claude || known?.effort_levels ? offered : [];
  const levels = draft.effort_levels?.filter((v) => offered.includes(v)) ?? inherited;
  const modes = thinking && responses ? ["none"] : thinking ? [...(deepSeek || disable ? ["off"] : []), ...(deepSeek || adaptive || legacy ? ["on"] : [])] : [];
  const preferred = [...new Set([...modes, ...levels])];
  return { inherited, offered, modes, preferred };
}

function readDraft(settings?: HarnessModelSettings): Draft {
  const source = settings?.overrides;
  return {
    name: source?.name,
    input_modalities: source?.input_modalities,
    output_modalities: source?.output_modalities,
    effort_levels: source?.effort_levels,
    context_window: source?.context_window?.toString(),
    max_input_tokens: source?.max_input_tokens?.toString(),
    max_output_tokens: source?.max_output_tokens?.toString(),
    supports_tools: source?.supports_tools?.toString(),
    preferred_effort: settings?.preferred_effort ?? "",
  };
}

export function applyModelEdits(ids: string[], current: Record<string, HarnessModelSettings>, edits: ModelEdits, route: DiscoverHarnessModelsPayload) {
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
      const values = draft[field];
      if (!values) { delete overrides[field]; continue; }
      if (values.length > 32 || values.some((v) => !/^[\w-]{1,64}$/.test(v) || (known?.[field] && !known[field].includes(v)))) {
        throw new Error(`${id} · Check the supported values for ${lists[field]}.`);
      }
      overrides[field] = values;
    }
    if (draft.supports_tools) overrides.supports_tools = draft.supports_tools === "true";
    else delete overrides.supports_tools;
    if (known?.supports_tools === false && overrides.supports_tools) throw new Error(`${id} does not support tools.`);
    const preferred = draft.preferred_effort || undefined;
    if (preferred && !["default", "auto"].includes(preferred)
      && !effortChoices(route, id, draft, known, overrides).preferred.includes(preferred)) {
      throw new Error(`${id} · Choose a supported effort level.`);
    }
    const manual = Object.keys(overrides).length > 1 ? overrides : undefined;
    // The service keeps omitted siblings. An empty entry clears this model only.
    if (!known && !manual && !preferred) saved.set(id, {});
    else saved.set(id, { ...previous, overrides: manual, preferred_effort: preferred });
  }
  const first = ids[0];
  const primary = first ? saved.get(first) : undefined;
  for (const field of ["input_modalities", "output_modalities"] as const) {
    const types = primary?.overrides?.[field] ?? primary?.detected?.[field];
    if (types && !types.includes("text")) {
      throw new Error("Choose a default model that accepts and returns text.");
    }
  }
  return Object.fromEntries(saved);
}

interface Props {
  selected: string;
  setSelected(id: string): void;
  route: DiscoverHarnessModelsPayload;
  ids: string[];
  settings: Record<string, HarnessModelSettings>;
  edits: ModelEdits;
  onChange(next: ModelEdits): void;
  disabled: boolean;
  context: string;
}

export function ModelDetailsEditor({ ids, settings, edits, onChange, disabled, context, selected, setSelected, route }: Props) {
  const prefix = useId();
  const id = ids.includes(selected) ? selected : ids[0];
  if (!id) return null;
  const saved = Object.hasOwn(settings, id) ? settings[id] : undefined;
  const known = saved?.detected;
  const draft = edits.get(id) ?? readDraft(saved);
  const update = (changes: Draft) => onChange(new Map(edits).set(id, { ...draft, ...changes }));
  const { inherited, offered, modes, preferred } = effortChoices(route, id, draft, known, saved?.overrides);
  const direct = directDeepSeek(route);
  const flash = direct && ["deepseek-flash", "deepseek-v4-flash", "deepseek-v4-flash-vision-exp"].includes(id);
  const inputs = direct && !flash ? ["text"] : ["text", "image"];
  const choices = (key: keyof typeof lists, defaults: string[]) => {
    const raw = known?.[key];
    const detected = raw == null || Array.isArray(raw) ? raw : [];
    const manual = draft[key];
    const available = key === "effort_levels" ? offered : defaults.filter((v) => !detected || detected.includes(v));
    const extra = key === "effort_levels" ? [] : [...new Set([...(detected ?? []), ...(manual ?? [])])]
      .filter((v) => typeof v === "string" && /^[\w-]{1,64}$/.test(v) && !available.includes(v));
    const selectedValues = manual ?? detected ?? (key === "effort_levels" ? inherited
      : key === "input_modalities" && flash ? inputs : ["text"]);
    const change = (next?: string[]) => {
      const keep = next ?? inherited;
      const reset = key === "effort_levels" && draft.preferred_effort &&
        ![...modes, ...keep].includes(draft.preferred_effort);
      if (next && key !== "effort_levels") {
        next = next.filter((value) => available.includes(value) || manual?.includes(value));
      }
      update({ [key]: next, ...(reset ? { preferred_effort: "" } : {}) });
    };
    return (
      <div className="oh-field" role="group" aria-label={lists[key]}>
        <div className="oh-headers-head oh-model-choice-head">
          <span className="oh-field-label">{lists[key]}</span>
          {manual ? <button type="button" className="oh-set-default-btn" disabled={disabled} onClick={() => change()}>Inherit</button>
          : <span className="oh-field-hint">{detected ? "Detected" : "Inherited"}</span>}
        </div>
        <div className="oh-model-choices">
          {available.map((value) => {
            const checked = selectedValues.includes(value);
            return (
              <label key={value} className="oh-field-label oh-checklist-label">
                <input type="checkbox" checked={checked}
                  disabled={disabled || (value === "text" && checked && key !== "effort_levels") || (key === "effort_levels" ? !offered.includes(value) : !checked && !!detected && !detected.includes(value))}
                  onChange={() => change(checked ? selectedValues.filter((v) => v !== value) : [...selectedValues, value])} />
                <span>{choiceLabel(value)}</span>
              </label>
            );
          })}
        </div>
        {extra.length > 0 && <span className="oh-field-hint">Unavailable in Orbyn · {extra.join(", ")}</span>}
      </div>
    );
  };
  const field = (key: Exclude<Field, "preferred_effort" | "supports_tools" | keyof typeof lists>, label: string, placeholder: string) => (
    <div className="oh-field" key={key}>
      <label className="oh-field-label" htmlFor={prefix + key}>{label}</label>
      <input id={prefix + key} className="oh-input" value={draft[key] ?? ""} disabled={disabled}
        inputMode={key in limits ? "numeric" : "text"} placeholder={placeholder}
        onChange={(event) => update({ [key]: event.target.value })} />
      {known?.[key] != null && <span className="oh-field-hint">Detected · {placeholder}</span>}
    </div>
  );
  const select = (label: string, value: string, options: { label: string; value: string; disabled?: boolean }[], change: (v: string) => void) => (
    <div className="oh-field">
      <label className="oh-field-label" htmlFor={prefix + valueKey(label)}>{label}</label>
      <NativeSelect id={prefix + valueKey(label)} ariaLabel={label} value={value} disabled={disabled} options={options} onChange={change} />
    </div>
  );
  const profileLimit = Number(context);
  const modelLimit = Number(draft.context_window || known?.context_window);
  const capped = Number.isSafeInteger(profileLimit) && profileLimit > 0 && profileLimit < modelLimit;
  const valueKey = (label: string) => label.replaceAll(" ", "");
  const option = (value: string) => ({ value, label: value });
  return (
    <DisclosureRow title="Model details" className="oh-advanced">
      <div className="oh-form-grid">
        {select("Model to edit", id, ids.map(option), setSelected)}
        {field("name", "Display name", known?.name ?? id)}
        <p className="oh-field-hint oh-field-full">These settings don’t grant tool or attachment access.</p>
        {choices("input_modalities", inputs)}
        {choices("output_modalities", ["text"])}
        {choices("effort_levels", offered)}
        {select("Preferred effort", draft.preferred_effort ?? "", [
          { label: known?.default_effort ? `Default (${known.default_effort})` : "Provider default", value: "" },
          ...preferred.map((value) => ({ value, label: value === "none" && direct ? "Off" : choiceLabel(value) })),
          ...(draft.preferred_effort && !preferred.includes(draft.preferred_effort)
            ? [{ label: `${draft.preferred_effort} (unavailable)`, value: draft.preferred_effort, disabled: true }] : []),
        ], (preferred_effort) => update({ preferred_effort }))}
        {field("context_window", "Context window", known?.context_window?.toString() ?? (context || "Profile default"))}
        {capped && <p className="oh-field-hint oh-field-full">Profile limits context to {profileLimit} tokens.</p>}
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
