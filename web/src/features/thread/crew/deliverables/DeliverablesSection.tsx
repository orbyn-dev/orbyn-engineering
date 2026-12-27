import { useEffect, useMemo, useRef } from "react";
import type { SessionDeliverable } from "../../../../generated/SessionDeliverable";
import { BotFace } from "../../../crew";
import { botFaceRoleOf } from "../botMapping";
import { deliverableOutlineOf } from "./deliverablesModel";
import { useDeliverableActions } from "./useDeliverableActions";
import { useListRemovalFocus } from "../../focus/focusRestore";
import "./deliverables.css";

/**
 * Session panel Deliverables section (design frame crew-deliverables): selected final files only,
 * with the producing bot, revision, state pill, evidence label and the guarantee that a
 * deliverable never implies every intermediate log or attempt is complete.
 */
export function DeliverablesSection({
  deliverables,
  threadId,
  onRefresh,
}: {
  deliverables: readonly SessionDeliverable[] | null | undefined;
  threadId: string;
  onRefresh: () => void;
}) {
  const outline = useMemo(() => deliverableOutlineOf(deliverables), [deliverables]);
  const actions = useDeliverableActions(threadId, onRefresh);
  const listRef = useRef<HTMLUListElement>(null);
  const rowPaths = useMemo(() => outline.rows.map((row) => row.path), [outline.rows]);
  const removeFocus = useListRemovalFocus(rowPaths, threadId);
  useEffect(() => { const id = removeFocus.pendingId(); if (id && actions.errors["remove:" + id]) removeFocus.clear(); }, [actions.errors, removeFocus]);
  if (!outline.known) {
    return (
      <p className="crew-dl-note">
        <b>Unavailable.</b> Deliverables were not reported by this service version.
      </p>
    );
  }
  return (
    <>
      {outline.rows.length === 0 ? (
        <p className="crew-dl-note">
          <b>Selected output files</b> — none yet. Present a changed file from a task to list it here.
        </p>
      ) : (
        <ul ref={listRef} className="crew-dl-list" aria-label="Deliverables">
            {outline.rows.map((row, index) => {
              const busyKey = "remove:" + row.path;
              const busy = Boolean(actions.busy[busyKey]);
              const error = actions.errors[busyKey];
              return (
                <li key={row.key} className="crew-dl-row" data-state={row.state}>
                  <span className="crew-dl-face" aria-hidden="true">
                    <BotFace role={botFaceRoleOf(row.botRole, row.botId)} state="idle" size={24} animated={false} phaseSeed={row.botId} />
                  </span>
                  <div className="crew-dl-main">
                    <div className="crew-dl-head">
                      <code className="crew-dl-path">{row.path}</code>
                      <span className={"crew-sp-pill " + row.tone}>{row.stateLabel}</span>
                    </div>
                    <div className="crew-dl-meta">
                      <span className="crew-dl-bot">{row.botName}</span>
                      <span>{row.revisionShort ? "revision " + row.revisionShort : "revision Unknown"}</span>
                      <span>{row.selectedByLabel}{row.selectedAtClock ? " · " + row.selectedAtClock : ""}</span>
                    </div>
                    <small className="crew-dl-detail">{row.detail}</small>
                    <small className="crew-dl-digest">
                      {row.digestShort}
                      {row.size !== null ? " · " + row.size.toLocaleString("en-US") + " bytes" : ""}
                      {row.movedTo ? " · now at " + row.movedTo : ""}
                    </small>
                    {error ? <p className="crew-dl-error" role="alert">Couldn't remove {row.path} · {error}</p> : null}
                  </div>
                  <button
                    ref={removeFocus.bind(row.path)}
                    type="button"
                    className="btn btn-secondary btn-small crew-dl-remove"
                    aria-label={"Remove deliverable " + row.path}
                    disabled={busy}
                    onClick={() => { removeFocus.arm(row.path, index, listRef.current); actions.remove(row.path); }}
                  >
                    {busy ? "Removing…" : "Remove"}
                  </button>
                </li>
              );
            })}
        </ul>
      )}
    </>
  );
}
