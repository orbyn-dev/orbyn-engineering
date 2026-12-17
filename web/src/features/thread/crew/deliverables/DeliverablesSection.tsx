import { useMemo } from "react";
import type { SessionDeliverable } from "../../../../generated/SessionDeliverable";
import { BotFace } from "../../../crew";
import { botFaceRoleOf } from "../botMapping";
import { DELIVERABLE_GUARANTEE, deliverableOutlineOf } from "./deliverablesModel";
import { useDeliverableActions } from "./useDeliverableActions";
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
  if (!outline.known) {
    return (
      <p className="crew-dl-note">
        <b>Unavailable ·</b> this session view did not report deliverables (older service payload). No selected final files are claimed. Presenting and removal become available when the service reports the deliverables field.
      </p>
    );
  }
  return (
    <>
      {outline.rows.length === 0 ? (
        <p className="crew-dl-note">
          <b>No selected final files yet.</b> Present a changed file from a task's detail to list it here; only selected final files appear, never every touched file.
        </p>
      ) : (
        <ul className="crew-dl-list" aria-label="Deliverables">
            {outline.rows.map((row) => {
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
                    type="button"
                    className="btn btn-secondary btn-small crew-dl-remove"
                    aria-label={"Remove deliverable " + row.path}
                    disabled={busy}
                    onClick={() => actions.remove(row.path)}
                  >
                    {busy ? "Removing…" : "Remove"}
                  </button>
                </li>
              );
            })}
        </ul>
      )}
      <div className="crew-dl-guarantee">
        <b>What a deliverable guarantees</b>
        <p>{DELIVERABLE_GUARANTEE}</p>
      </div>
      <p className="crew-dl-note">Only selected final files are listed; the Chief does not present every touched file.</p>
    </>
  );
}
