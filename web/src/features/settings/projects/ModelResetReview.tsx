import type { JsonValue } from "../../../api/types";
import type { ScopedPreferencesResult } from "../../../generated/ScopedPreferencesResult";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { MODEL_DEFAULT_KEYS } from "./modelDefaultChange";

const labels = ["Provider", "Model", "Effort", "Model options"];

function describe(value: JsonValue) {
  if (value === null || value === "") return "Automatic";
  if (typeof value !== "object") return String(value);
  return Object.keys(value).length ? JSON.stringify(value) : "Model defaults";
}

export function ModelResetReview({ result, ids, disabled, onCancel, onConfirm }: {
  result: ScopedPreferencesResult; ids: string[]; disabled: boolean; onCancel(): void; onConfirm(): void;
}) {
  const checkouts = result.catalog.groups.flatMap((group) => group.members);
  return <Dialog title="Reset model defaults?" onClose={onCancel} footer={<>
    <Button data-dialog-focus onClick={onCancel}>Cancel</Button>
    <Button tone="danger" disabled={disabled} onClick={onConfirm}>Reset model defaults</Button>
  </>}>
    <p>Remove overrides for {ids.length} {ids.length === 1 ? "checkout" : "checkouts"}. New threads inherit these settings together. Existing threads stay unchanged.</p>
    {ids.map((id) => {
      const checkout = checkouts.find((item) => item.project_id === id);
      return <section key={id} style={{ overflowWrap: "anywhere" }}>
        <strong>{checkout?.name ?? id}</strong>
        {checkout?.path && <p className="field-hint">{checkout.path}</p>}
        <ul>{MODEL_DEFAULT_KEYS.map((key, index) => {
          const row = result.rows.find((entry) => entry.key === key)!;
          const member = row.members.find((entry) => entry.project_id === id);
          const file = member?.view.project_file;
          const next = row.environment.source === "global" ? `This device · ${describe(row.environment.value)}`
            : file ? `${file.path} · ${describe(file.value)}`
            : member ? `Default · ${describe(member.view.default)}` : "Project file or default";
          return <li key={key}>{labels[index]} · {next}</li>;
        })}</ul>
      </section>;
    })}
  </Dialog>;
}
