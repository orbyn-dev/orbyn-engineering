import { Check } from "lucide-react";
import { useId, useMemo, useState, type KeyboardEvent } from "react";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { CREW_ROLE_TOOLTIP } from "../../cursorthread/CrewRole";
import { displayText } from "../../cursorthread/refusal";

/** The group captions and the dialog's own words, from frames acp-status-crew-writer-picker and acp-status-crew-writer-picker-narrow. */
const CAN = "Can take this brief";
const NOT_OFFERED = "Not offered: a brief that writes needs an engine Orbyn can ask";

const sentence = (text: string) => (/[.!?]$/.test(text) ? text : `${text}.`);

interface Row {
  id: string;
  name: string;
  offered: boolean;
  /** The service's reason (`crew_role_reason`) for an engine limited to review, else Crew's own words. */
  why: string | null;
}

/**
 * The writer picker (frames acp-status-crew-writer-picker, acp-status-crew-writer-picker-narrow): every installed engine, each as one that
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
        const limited = status?.crew_role === "reviewer_only";
        return { id, name: status?.name || id, offered: !limited, why: limited ? displayText(status?.crew_role_reason) ?? CREW_ROLE_TOOLTIP : null };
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
        <span className="rp-n">
          <b>{row.name}</b>
          <small>{row.id}</small>
          {row.why ? (
            <small className="rp-why" id={`${group}-${row.id}`}>
              Reviewer only. {sentence(row.why)}
            </small>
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
