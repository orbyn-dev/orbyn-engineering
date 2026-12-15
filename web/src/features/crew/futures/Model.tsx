import type { FuturesModel } from "../../../generated/FuturesModel";
import { Field } from "../../../ui/controls";
import { NativeSelect, type NativeSelectOption } from "../../../ui/native";

const storageLabels: Record<FuturesModel["storage"], string> = {
  resolvedOnly: "Resolved value only",
  resolvedAndOverride: "Value and personal override",
  resolvedAndSource: "Value and explicit-choice flag",
  incomplete: "A source is unavailable",
};
const behaviorLabels: Record<FuturesModel["behavior"], string> = {
  keepSaved: "Keep the saved value",
  followDefault: "Follow the new default",
  useOverride: "Read the personal override",
};
const policyLabels: Record<NonNullable<FuturesModel["settledPolicy"]>, string> = {
  explicitWins: "Keep personal choices",
  currentDefaultWins: "Enforce the current default",
};
const storageOptions: readonly NativeSelectOption[] = Object.entries(storageLabels).map(([value, label]) => ({ value, label }));
const behaviorOptions: readonly NativeSelectOption[] = Object.entries(behaviorLabels).map(([value, label]) => ({ value, label }));
const policyOptions: readonly NativeSelectOption[] = [
  { value: "", label: "No rule yet" },
  ...Object.entries(policyLabels).map(([value, label]) => ({ value, label })),
];

export const blankModel: FuturesModel = {
  label: "", storage: "resolvedOnly", behavior: "keepSaved", hasLegacyRows: true,
};

export function ModelFields({ model, onChange, busy }: {
  model: FuturesModel; onChange(model: FuturesModel): void; busy: boolean;
}) {
  return (
    <fieldset className="futures-model" disabled={busy}>
      <legend>Setting assumptions</legend>
      <Field label="Setting name" hint="Use a short name without secrets. This description stays in local history.">
        {(props) => <input {...props} type="text" required maxLength={120} placeholder="Project appearance"
          value={model.label} onChange={(event) => onChange({...model, label: event.target.value})} />}
      </Field>
      <div className="futures-fields">
        <Field label="Saved state">{(props) =>
          <NativeSelect {...props} ariaLabel="Saved state" disabled={busy} options={storageOptions} value={model.storage} onChange={(value) =>
            onChange({...model, storage: value as FuturesModel["storage"]})} />}
        </Field>
        <Field label="After restart">{(props) =>
          <NativeSelect {...props} ariaLabel="After restart" disabled={busy} options={behaviorOptions} value={model.behavior} onChange={(value) =>
            onChange({...model, behavior: value as FuturesModel["behavior"]})} />}
        </Field>
      </div>
      <Field label="Agreed rule" hint="If a rule is settled, Crew checks for a regression.">{(props) =>
        <NativeSelect {...props} ariaLabel="Agreed rule" disabled={busy} options={policyOptions} value={model.settledPolicy ?? ""} onChange={(value) =>
          onChange({...model, settledPolicy: (value || undefined) as FuturesModel["settledPolicy"]})} />}
      </Field>
      <label><input type="checkbox" checked={model.hasLegacyRows}
        onChange={(event) => onChange({...model, hasLegacyRows: event.target.checked})} />
        Older records contain only the resolved value</label>
    </fieldset>
  );
}

export function ModelSummary({ model }: {model: FuturesModel}) {
  return <div className="futures-note">
    <strong>Assumptions for {model.label}</strong>
    <dl className="futures-properties">
      <dt>Saved state</dt><dd>{storageLabels[model.storage]}</dd>
      <dt>After restart</dt><dd>{behaviorLabels[model.behavior]}</dd>
      <dt>Agreed rule</dt><dd>{model.settledPolicy ? policyLabels[model.settledPolicy] : "No rule yet"}</dd>
      <dt>Older value-only rows</dt><dd>{model.hasLegacyRows ? "Included" : "None declared"}</dd>
    </dl>
  </div>;
}
