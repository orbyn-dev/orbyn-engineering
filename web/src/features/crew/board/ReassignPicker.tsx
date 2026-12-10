import { Check } from "lucide-react";
import { useId, useMemo, useState, type KeyboardEvent } from "react";
import type { EngineStatus } from "../../../generated/EngineStatus";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { CREW_ROLE_TOOLTIP, displayText } from "../../cursorthread";

/** The group captions and the dialog's own words, from frames acp-status-crew-writer-picker and acp-status-crew-writer-picker-narrow. */
const CAN = "Can take this brief";
const NOT_OFFERED = "Not offered: a brief that writes needs an engine Orbyn can ask";

const sentence = (text: string) => (/[.!?]$/.test(text) ? text : `${text}.`);

type PillTone = "ok" | "warn" | "plain";

interface Row {
  id: string;
  name: string;
  offered: boolean;
  statusLabel: string | null;
  statusTone: PillTone;
  /** The service's reason (`crew_role_reason` or engine start/auth reason) for an engine not offered, else null. */
  why: string | null;
}

function statusInfo(status: EngineStatus | undefined): {
  offered: boolean;
  label: string | null;
  tone: PillTone;
  why: string | null;
} {
  if (!status) {
    return { offered: true, label: null, tone: "plain", why: null };
  }
  if (!status.installed) {
    return {
      offered: false,
      label: "Not found",
      tone: "plain",
      why: displayText(status.problem) ?? "Not installed on this computer.",
    };
  }
  if (status.start_issue?.kind === "failed") {
    return {
      offered: false,
      label: "Start failed",
      tone: "warn",
      why: displayText(status.start_issue.message) ?? "Last start failed.",
    };
  }
  if (status.auth === "logged_out" || status.start_issue?.kind === "signed_out") {
    const issue = status.start_issue?.kind === "signed_out" ? displayText(status.start_issue.message) : null;
    const command = status.sign_in_command ? displayText(status.sign_in_command) : null;
    return {
      offered: false,
      label: "Needs sign-in",
      tone: "warn",
      why: issue ?? (command ? `Not signed in. Run ${command}, then try again.` : "Not signed in. Sign in with its own app, then try again."),
    };
  }
  if (status.compatibility?.status === "broken") {
    return {
      offered: false,
      label: "Can’t start",
      tone: "warn",
      why: displayText(status.compatibility.message) ?? displayText(status.problem) ?? "This version cannot start.",
    };
  }
  if (status.crew_role === "reviewer_only") {
    return {
      offered: false,
      label: "Reviewer only",
      tone: "plain",
      why: `Reviewer only. ${sentence(displayText(status.crew_role_reason) ?? CREW_ROLE_TOOLTIP)}`,
    };
  }
  return { offered: true, label: "Ready", tone: "ok", why: null };
}

/**
 * The writer picker (frames acp-status-crew-writer-picker, acp-status-crew-writer-picker-narrow): every listed engine, each as one that
 * can take the brief or one that is not offered, with the service's reason. Choosing offers nothing to the service itself: Reassign hands
 * the engine to the caller, which opens the existing confirm. The service still decides (409 for an engine that cannot be gated).
 */
export function ReassignPicker({ name, current, engines, onPick, onClose }: { name: string; current: string | null; engines: string[]; onPick(engine: string): void; onClose(): void }) {
  const statuses = useWorkspace((state) => state.engines.data);
  const group = useId();
  const [query, setQuery] = useState("");
  const [chosen, setChosen] = useState<string | null>(current && engines.includes(current) ? current : null);
  const rows = useMemo<Row[]>(
    () =>
      engines.map((id) => {
        const status = statuses?.find((one) => one.id === id);
        const info = statusInfo(status);
        return {
          id,
          name: status?.name || id,
          offered: info.offered,
          statusLabel: info.label,
          statusTone: info.tone,
          why: info.why,
        };
      }),
    [engines, statuses],
  );
  const needle = query.trim().toLowerCase();
  const shown = rows.filter((row) => !needle || row.name.toLowerCase().includes(needle) || row.id.toLowerCase().includes(needle));
  const can = shown.filter((row) => row.offered);
  const not = shown.filter((row) => !row.offered);
  // Reassign stays off until another engine, one that is offered and in view, is picked.
  const target = chosen && chosen !== current ? shown.find((row) => row.id === chosen && row.offered) : undefined;
  const submit = () => {
    if (target) onPick(target.id);
  };
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== "Enter" || !(event.target instanceof HTMLInputElement)) return;
    event.preventDefault();
    submit();
  };
  const renderRow = (row: Row) => (
    <li key={row.id}>
      <label className="rp-row" data-off={row.offered ? undefined : true}>
        <input
          type="radio"
          name={group}
          value={row.id}
          checked={chosen === row.id}
          disabled={!row.offered}
          aria-describedby={row.why ? `${group}-${row.id}` : undefined}
          onChange={() => setChosen(row.id)}
        />
        <span className="rv-main">
          <span className="rp-n">
            <b>{row.name}</b>
            <small>{row.id}</small>
            {row.why ? (
              <small className="rp-why" id={`${group}-${row.id}`}>
                {row.why}
              </small>
            ) : null}
          </span>
          {row.statusLabel ? (
            <span className="rv-marks">
              <span className="rv-state" data-tone={row.statusTone}>
                {row.statusLabel}
              </span>
            </span>
          ) : null}
        </span>
        {chosen === row.id ? <Check size={14} aria-hidden /> : null}
      </label>
    </li>
  );
  return (
    <Dialog
      title="Reassign engine"
      className="rp-dialog"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button tone="primary" disabled={!target} onClick={submit}>
            Reassign
          </Button>
        </>
      }
    >
      <div onKeyDown={onKeyDown}>
        <p className="rp-sub">{name ? `${name} · ` : ""}Builder · writes files</p>
        <label className="rp-search">
          <span>Search engines</span>
          <input type="search" data-dialog-focus value={query} onChange={(event) => setQuery(event.target.value)} />
        </label>
        {can.length > 0 ? (
          <>
            <h3 className="rp-g">{CAN}</h3>
            <ul className="rp-list" aria-label={CAN}>{can.map(renderRow)}</ul>
          </>
        ) : null}
        {not.length > 0 ? (
          <>
            <h3 className="rp-g">{NOT_OFFERED}</h3>
            <ul className="rp-list" aria-label="Not offered">{not.map(renderRow)}</ul>
          </>
        ) : null}
        {shown.length === 0 ? <p className="rp-sub">No engine matches.</p> : null}
      </div>
    </Dialog>
  );
}
