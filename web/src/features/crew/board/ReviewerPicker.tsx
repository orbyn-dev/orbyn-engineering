import { Check } from "lucide-react";
import { useId, useMemo, useState, type KeyboardEvent } from "react";
import type { EngineStatus } from "../../../generated/EngineStatus";
import { NotVerifiedLabel, useNotVerified } from "../../../product/engines/notVerified";
import { UnmanagedLabel } from "../../../product/engines/UnmanagedLabel";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { CrewRoleNote, displayText } from "../../cursorthread";
import "./board.css";

const NOTE = "Reviewer only engines may review. They are never offered for a brief that writes.";

type PillTone = "ok" | "warn" | "plain";

interface Row {
  id: string;
  name: string;
  status: EngineStatus | undefined;
  statusLabel: string;
  statusTone: PillTone;
  startable: boolean;
  why: string | null;
  notVerified: boolean;
}

function statusInfo(status: EngineStatus | undefined): { label: string; tone: PillTone; startable: boolean; why: string | null } {
  if (!status || !status.installed) {
    return {
      label: "Not found",
      tone: "plain",
      startable: false,
      why: displayText(status?.problem) ?? "Not installed on this computer.",
    };
  }
  if (status.start_issue?.kind === "failed") {
    return {
      label: "Start failed",
      tone: "warn",
      startable: false,
      why: displayText(status.start_issue.message) ?? "Last start failed.",
    };
  }
  if (status.auth === "logged_out" || status.start_issue?.kind === "signed_out") {
    const issue = status.start_issue?.kind === "signed_out" ? displayText(status.start_issue.message) : null;
    const command = status.sign_in_command ? displayText(status.sign_in_command) : null;
    return {
      label: "Needs sign-in",
      tone: "warn",
      startable: false,
      why: issue ?? (command ? `Not signed in. Run ${command}, then try again.` : "Not signed in. Sign in with its own app, then try again."),
    };
  }
  if (status.compatibility?.status === "broken") {
    return {
      label: "Can’t start",
      tone: "warn",
      startable: false,
      why: displayText(status.compatibility.message) ?? displayText(status.problem) ?? "This version cannot start.",
    };
  }
  return { label: "Ready", tone: "ok", startable: true, why: null };
}

/**
 * The reviewer picker (frames acp-status-crew-reviewer-picker, acp-status-crew-reviewer-picker-narrow):
 * every listed engine with its registry status pill, Unmanaged / Not verified / Reviewer only chips,
 * and clear reasons on non-startable rows. Unlike the writer picker, startable reviewer_only and
 * unmanaged engines can be selected for a reviewer lane.
 */
export function ReviewerPicker({
  name,
  engines,
  statuses: statusProp,
  notVerified: notVerifiedProp,
  narrow = false,
  onPick,
  onClose,
}: {
  name?: string;
  engines?: string[];
  statuses?: readonly EngineStatus[];
  notVerified?: ReadonlySet<string>;
  narrow?: boolean;
  onPick(engine: string): void;
  onClose(): void;
}) {
  const workspaceStatuses = useWorkspace((state) => state.engines.data);
  const statuses = statusProp ?? workspaceStatuses;
  const fetchedNotVerified = useNotVerified(notVerifiedProp ? [] : (statuses ?? []));
  const notVerified = notVerifiedProp ?? fetchedNotVerified;
  const group = useId();
  const [query, setQuery] = useState("");
  const [chosen, setChosen] = useState<string | null>(null);

  const ids = useMemo(() => {
    const list = engines ?? (statuses ?? []).map((one) => one.id);
    return [...new Set(list)];
  }, [engines, statuses]);

  const rows = useMemo<Row[]>(
    () =>
      ids.map((id) => {
        const status = statuses?.find((one) => one.id === id);
        const info = statusInfo(status);
        return {
          id,
          name: status?.name || id,
          status,
          statusLabel: info.label,
          statusTone: info.tone,
          startable: info.startable,
          why: info.why,
          notVerified: Boolean(status?.installed) && notVerified.has(id),
        };
      }),
    [ids, statuses, notVerified],
  );

  const needle = query.trim().toLowerCase();
  const shown = rows.filter((row) => !needle || row.name.toLowerCase().includes(needle) || row.id.toLowerCase().includes(needle));
  const target = chosen ? shown.find((row) => row.id === chosen && row.startable) : undefined;

  const submit = () => {
    if (target) onPick(target.id);
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== "Enter" || !(event.target instanceof HTMLInputElement)) return;
    event.preventDefault();
    submit();
  };

  const dialogClass = narrow ? "rp-dialog rv-dialog rv-narrow" : "rp-dialog rv-dialog";

  return (
    <Dialog
      title="Add reviewer lane"
      className={dialogClass}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button tone="primary" disabled={!target} onClick={submit}>
            Add lane
          </Button>
        </>
      }
    >
      <div onKeyDown={onKeyDown}>
        <p className="rp-sub">{name ? `${name} · ` : ""}Reviewer</p>
        <p className="rv-note">{NOTE}</p>
        <label className="rp-search">
          <span>Search engines</span>
          <input type="search" data-dialog-focus value={query} onChange={(event) => setQuery(event.target.value)} />
        </label>
        {shown.length > 0 ? (
          <>
            <h3 className="rp-g">Engines</h3>
            <ul className="rp-list" aria-label="Engines">
              {shown.map((row) => {
                const whyId = row.why ? `${group}-${row.id}` : null;
                const nvId = row.notVerified ? `${group}-${row.id}-nv` : null;
                const describedBy = [whyId, nvId].filter(Boolean).join(" ") || undefined;
                return (
                  <li key={row.id}>
                    <label className="rp-row" data-off={row.startable ? undefined : true}>
                      <input
                        type="radio"
                        name={group}
                        value={row.id}
                        checked={chosen === row.id}
                        disabled={!row.startable}
                        aria-describedby={describedBy}
                        onChange={() => setChosen(row.id)}
                      />
                      <span className="rv-main">
                        <span className="rp-n">
                          <b>{row.name}</b>
                          <small>{row.id}</small>
                          {whyId ? (
                            <small className="rp-why" id={whyId}>
                              {row.why}
                            </small>
                          ) : null}
                        </span>
                        <span className="rv-marks">
                          <span className="rv-state" data-tone={row.statusTone}>
                            {row.statusLabel}
                          </span>
                          {row.status?.installed ? (
                            <>
                              <UnmanagedLabel engine={row.status} />
                              <NotVerifiedLabel show={row.notVerified} id={nvId ?? undefined} />
                              <CrewRoleNote engine={row.status} />
                            </>
                          ) : null}
                        </span>
                      </span>
                      {chosen === row.id ? <Check size={14} aria-hidden /> : null}
                    </label>
                  </li>
                );
              })}
            </ul>
          </>
        ) : (
          <p className="rp-sub">{rows.length === 0 ? "No engines listed." : "No engine matches."}</p>
        )}
      </div>
    </Dialog>
  );
}
