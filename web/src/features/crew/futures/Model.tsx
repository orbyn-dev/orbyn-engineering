import type { FuturesModel } from "../../../generated/FuturesModel";
import { Field } from "../../../ui/controls";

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
          <select {...props} value={model.storage} onChange={(event) =>
            onChange({...model, storage: event.target.value as FuturesModel["storage"]})}>
            {Object.entries(storageLabels).map(([id, label]) => <option key={id} value={id}>{label}</option>)}
          </select>}
        </Field>
        <Field label="After restart">{(props) =>
          <select {...props} value={model.behavior} onChange={(event) =>
            onChange({...model, behavior: event.target.value as FuturesModel["behavior"]})}>
            {Object.entries(behaviorLabels).map(([id, label]) => <option key={id} value={id}>{label}</option>)}
          </select>}
        </Field>
      </div>
      <Field label="Agreed rule" hint="If a rule is settled, Crew checks for a regression.">{(props) =>
        <select {...props} value={model.settledPolicy ?? ""} onChange={(event) =>
          onChange({...model, settledPolicy: (event.target.value || undefined) as FuturesModel["settledPolicy"]})}>
          <option value="">No rule yet</option>
          {Object.entries(policyLabels).map(([id, label]) => <option key={id} value={id}>{label}</option>)}
        </select>}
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
