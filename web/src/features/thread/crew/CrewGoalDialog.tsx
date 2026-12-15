import { useState } from "react";
import { Dialog } from "../../../ui/Dialog";
import { Button, Field } from "../../../ui/controls";
import { NativeSelect } from "../../../ui/native";
import { hasBotMentionInText, type CrewMentionBot } from "./useComposerCrew";

export function CrewGoalDialog({ bots, busy, error, blocked, onStart, onClose }: {
  bots: CrewMentionBot[];
  busy: boolean;
  error: string | null;
  blocked: string | null;
  onStart(prompt: string): void;
  onClose(): void;
}) {
  const [objective, setObjective] = useState("");
  const [acceptance, setAcceptance] = useState("");
  const [delivery, setDelivery] = useState("patch");
  const mention = hasBotMentionInText(objective + " " + acceptance, bots);
  const invalid = !objective.trim() || !acceptance.trim() || mention || Boolean(blocked);
  const submit = () => {
    if (busy || invalid) return;
    onStart([
      "Run as a Crew goal",
      "Objective: " + objective.trim(),
      "Acceptance: " + acceptance.trim(),
      "Delivery: " + delivery,
    ].join("\n"));
  };
  return (
    <Dialog
      title="Run a Crew goal"
      onClose={onClose}
      busy={busy}
      footer={
        <>
          <Button disabled={busy} onClick={onClose}>Cancel</Button>
          <Button tone="primary" busy={busy} disabled={invalid} onClick={submit}>Start goal</Button>
        </>
      }
    >
      <p>Full Autopilot assigns work, checks results and requests an independent review. Project limits and approvals still apply.</p>
      <Field label="Objective">
        {(field) => <input {...field} className="dialog-field" data-dialog-focus maxLength={200} value={objective} disabled={busy} onChange={(e) => setObjective(e.target.value.replace(/\t/g, " "))} />}
      </Field>
      <Field label="Acceptance checks" hint="What must be true before the work is done?">
        {(field) => <textarea {...field} className="dialog-field" rows={3} maxLength={2000} value={acceptance} disabled={busy} onChange={(e) => setAcceptance(e.target.value.replace(/[\r\n\t]+/g, " "))} />}
      </Field>
      <Field label="Delivery">
        {(field) => (
          <NativeSelect
            {...field}
            className="dialog-field"
            value={delivery}
            disabled={busy}
            options={[
              { value: "patch", label: "Keep changes local" },
              { value: "pr", label: "Open a pull request" },
              { value: "merge", label: "Merge after required checks and approvals" },
            ]}
            onChange={setDelivery}
          />
        )}
      </Field>
      {mention && <p className="field-error" role="alert">Remove bot mentions so the lead can assign the work.</p>}
      {(blocked || error) && <p className="field-error" role="alert">{blocked || error}</p>}
    </Dialog>
  );
}
