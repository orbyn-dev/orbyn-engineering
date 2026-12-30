import { TriangleAlert } from "lucide-react";
import { Fragment, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { useAsync } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { ConfirmDialog, Dialog } from "../../../ui/Dialog";
import { StatusPill, type StatusPillTone } from "../../../ui/native";
import { issuesApi, useTrackers } from "../api";
import { TRACKER_ADDRESS, TRACKER_NAMES, type TrackerKind, type TrackerRow, type TrackerStatus } from "../contract";
import { TRACKER_BADGES, hostFor, knownTrackers, reasonOf, trackerDetail, trackerLine, trackerStatus } from "../model/model";
import { RepositoryRow } from "./TrackerRepository";
import "./trackers.css";

/**
 * Issue trackers, in Settings. A token is typed into one password field and goes outward once, in the JSON body of the connect call.
 * It is never a field the screens read: the field is uncontrolled (React puts no value attribute in the page), is emptied the
 * moment it is read, is never kept in state, a log, a URL or an error, and vanishes with its dialog. After saving, nothing
 * shows any part of it; the rows carry only a state word and the host. The keychain behind the service is the only place a
 * token is kept. GitHub needs none: it uses the person's own `gh` sign-in.
 */

const ADDRESS = new Map(Object.entries(TRACKER_ADDRESS));
const CHIPS = new Map<TrackerStatus, { label: string; tone: StatusPillTone }>([
  ["signed_in", { label: "Signed in", tone: "done" }],
  ["saved", { label: "Saved", tone: "done" }],
  ["attention", { label: "Needs attention", tone: "failed" }],
  ["not_connected", { label: "Not connected", tone: "idle" }],
]);
const chipOf = (status: TrackerStatus) => CHIPS.get(status) ?? { label: "Unknown", tone: "idle" as const };

export function StatusChip({ status }: { status: TrackerStatus }) {
  const chip = chipOf(status);
  return <StatusPill tone={chip.tone} label={chip.label} />;
}

/** The one hidden field, the address where the tracker needs one, and two buttons. The token is read once, on Save, and emptied at that moment. */
const TEAM_KEY = /^[A-Za-z0-9]{1,12}$/;

function TokenDialog({ tracker, replacing, address: saved, scope: savedScope, busy, error, onCancel, onSave }: {
  tracker: TrackerKind; replacing: boolean; address: string | null; scope: string | null; busy: boolean; error: string | null; onCancel(): void; onSave(host: string | undefined, token: string, scope?: string): void;
}) {
  const where = ADDRESS.get(tracker);
  const field = useRef<HTMLInputElement>(null);
  const addressField = useRef<HTMLInputElement>(null);
  const [filled, setFilled] = useState(false);
  // Linear has no git remote to take a team from, so the person names it: the key before the dash in ORB-87.
  const teamField = useRef<HTMLInputElement>(null);
  const [teamOk, setTeamOk] = useState(true);
  const [addressed, setAddressed] = useState(where ? (saved ?? where.initial).trim() !== "" : true);
  const name = TRACKER_NAMES[tracker];
  const save = () => {
    const input = field.current;
    if (!input || input.value === "" || busy) return;
    const typed = where ? (addressField.current?.value ?? "").trim() : undefined;
    if (where && !typed) return;
    const rawKey = tracker === "linear" ? (teamField.current?.value ?? "").trim() : "";
    if (tracker === "linear" && rawKey !== "" && !TEAM_KEY.test(rawKey)) return;
    const host = typed === undefined ? undefined : hostFor(typed);
    const token = input.value;
    const key = rawKey.toUpperCase();
    // Emptied before the call: the page keeps no copy to resend, so a refused save asks for the token again.
    input.value = "";
    setFilled(false);
    onSave(host, token, key === "" ? undefined : key);
  };
  const submit = (event: FormEvent) => { event.preventDefault(); save(); };
  // Two fields have no implicit submit without a submit button, so Enter in either one saves, once.
  const enter = (event: KeyboardEvent<HTMLInputElement>) => { if (event.key === "Enter") { event.preventDefault(); save(); } };
  return (
    <Dialog title={where ? where.title : `${name} API token`} busy={busy} onClose={onCancel} className={where ? "trk-dialog-address" : undefined}
      footer={<>
        <Button disabled={busy} onClick={onCancel}>Cancel</Button>
        <Button tone="primary" busy={busy} disabled={!filled || !addressed || !teamOk} onClick={save}>Save token</Button>
      </>}>
      <form className="trk-token-form" onSubmit={submit} autoComplete="off" data-form-type="other">
        <p>{replacing ? "Paste the new token. The saved token stays until the new one is saved." : "Paste the token. Orbyn saves it in your keychain and does not show it again."}</p>
        {where ? (
          <label className="trk-field">
            <span>{where.label}</span>
            <input ref={addressField} type="text" name="orbyn-tracker-address" defaultValue={saved ?? where.initial} maxLength={200} autoCapitalize="off" autoCorrect="off" spellCheck={false}
              autoComplete="off" data-lpignore="true" data-1p-ignore="true" data-bwignore="true" aria-describedby="trk-address-hint" disabled={busy} onKeyDown={enter}
              onChange={(event) => setAddressed(event.target.value.trim() !== "")} />
          </label>
        ) : null}
        {where ? <p id="trk-address-hint" className="setting-line-desc">{where.hint}</p> : null}
        <label className="trk-field">
          <span>API token</span>
          <input ref={field} type="password" name="orbyn-tracker-token" data-dialog-focus autoComplete="new-password" autoCapitalize="off" autoCorrect="off" spellCheck={false}
            data-lpignore="true" data-1p-ignore="true" data-bwignore="true" data-form-type="other" aria-describedby="trk-token-hint" disabled={busy} onKeyDown={enter}
            onChange={(event) => setFilled(event.target.value !== "")} />
        </label>
        <p id="trk-token-hint" className="setting-line-desc">Hidden while you type. Never written to a file or a log.</p>
        {tracker === "linear" ? (
          <>
            <label className="trk-field">
              <span>Team key</span>
              <input ref={teamField} type="text" name="orbyn-tracker-team" placeholder="ORB" defaultValue={savedScope !== null && TEAM_KEY.test(savedScope) ? savedScope : ""} maxLength={12} autoCapitalize="characters" autoCorrect="off" spellCheck={false}
                autoComplete="off" data-lpignore="true" data-1p-ignore="true" data-bwignore="true" aria-describedby="trk-team-hint" disabled={busy} onKeyDown={enter}
                onChange={(event) => setTeamOk(event.target.value.trim() === "" || TEAM_KEY.test(event.target.value.trim()))} />
            </label>
            <p id="trk-team-hint" className="setting-line-desc">{teamOk ? "Linear team key (e.g. ORB)." : "Letters and digits only (e.g. ORB)."}</p>
          </>
        ) : null}
        {error ? <p className="field-error" role="alert">{error}</p> : null}
      </form>
    </Dialog>
  );
}

type Step = "enter" | "remove";

/** The service's words for a stored connection that no longer works, above the group as the frame draws it. */
function TrackerBanner({ row, refresh }: { row: TrackerRow; refresh(): void }) {
  const name = TRACKER_NAMES[row.tracker];
  const words = trackerDetail(row) || `${name} is not working. Replace the token or remove it.`;
  return (
    <div className="set-banner err" role="alert">
      <TriangleAlert size={14} aria-hidden />
      <div>{words}</div>
      <div className="set-banner-end"><Button small tone="quiet" onClick={refresh}>Try again</Button></div>
    </div>
  );
}

function TrackerRowView({ row, replace, refresh }: { row: TrackerRow; replace(next: TrackerRow): void; refresh(): void }) {
  const name = TRACKER_NAMES[row.tracker];
  const status = trackerStatus(row);
  const [step, setStep] = useState<Step | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // A second click while the first request is in flight is not a second write.
  const pending = useRef(false);
  const needsToken = row.tracker !== "github";
  const holds = status === "saved" || status === "attention";

  const guarded = async (write: () => Promise<TrackerRow | void>, secret?: string) => {
    if (pending.current) return;
    pending.current = true;
    setSaving(true);
    setError(null);
    try {
      const next = await write();
      if (next) replace(next);
      setStep(null);
    } catch (failure) {
      // The words are the service's own; one that carries the token, in any form, is replaced whole.
      setError(reasonOf(failure, secret));
    } finally {
      pending.current = false;
      setSaving(false);
    }
  };
  const save = (host: string | undefined, token: string, scope?: string) => guarded(() => issuesApi().connect(row.tracker, { ...(host === undefined ? {} : { host }), ...(scope === undefined ? {} : { scope }), token }), token);
  // The confirm dialog owns its own busy state and error line: a refused removal keeps it open and the token where it was.
  const remove = async () => {
    if (pending.current) return;
    pending.current = true;
    try { replace(await issuesApi().disconnect(row.tracker)); } finally { pending.current = false; }
  };
  const close = () => { if (!pending.current) { setStep(null); setError(null); } };

  const idle = !saving;
  return (
    <>
      <div role="row" className="set-tr trk-row" data-tracker={row.tracker}>
        <span role="cell"><span className="set-mark">{TRACKER_BADGES[row.tracker]}</span></span>
        <span role="cell"><span className="name">{name}</span><br /><span className="sub">{trackerLine(row)}</span></span>
        <span role="cell" className="trk-chip">{saving ? <StatusPill tone="working" label="Saving" /> : <StatusChip status={status} />}</span>
        <span role="cell" className="trk-acts">
          {idle && needsToken && status === "not_connected" ? <Button small aria-label={`Add token… for ${name}`} onClick={() => setStep("enter")}>Add token…</Button> : null}
          {idle && status === "attention" ? <Button small tone="quiet" aria-label={`Retry ${name}`} onClick={refresh}>Retry</Button> : null}
          {idle && holds ? <Button small tone="quiet" aria-label={`Replace… ${name} token`} onClick={() => setStep("enter")}>Replace…</Button> : null}
          {idle && (status === "saved" || status === "attention") ? <Button small tone="quiet" aria-label={`Remove… ${name} token`} onClick={() => setStep("remove")}>Remove…</Button> : null}
        </span>
      </div>
      {step === "enter" ? <TokenDialog tracker={row.tracker} replacing={holds} address={row.host ?? null} scope={row.scope ?? null} busy={saving} error={error} onCancel={close} onSave={save} /> : null}
      {step === "remove" ? (
        <ConfirmDialog title={`Remove ${name}’s token from the keychain?`} tone="danger" cancelFocus onClose={close} confirmLabel="Remove token" onConfirm={remove}>
          <p>Orbyn deletes the token it saved. {name} issues stop showing; linked threads stay.</p>
        </ConfirmDialog>
      ) : null}
    </>
  );
}

/** The Issue trackers group of Settings › Source control. Nothing is drawn until the service reports its trackers. */
export function IssueTrackersSettings({ projectId = null, projectName = null }: { projectId?: string | null; projectName?: string | null }) {
  const { rows, replace, refresh } = useTrackers();
  // The open project's one binding; a failed read draws no Repository row rather than a wrong one.
  const bound = useAsync(`issues:binding:${projectId ?? ""}`, (signal) => (projectId === null ? Promise.resolve(null) : issuesApi().binding(projectId, signal)));
  if (rows === null) return null;
  const trackers = knownTrackers(rows);
  const changed = () => { bound.reload(); refresh(); };
  return (
    <section id="source-control-issue-trackers" tabIndex={-1} aria-labelledby="trk-head">
      {trackers.filter((row) => trackerStatus(row) === "attention").map((row) => <TrackerBanner key={row.tracker} row={row} refresh={refresh} />)}
      <div className="set-grp" id="trk-head">Issue trackers <StatusPill tone="preview" label="Beta" /></div>
      <p className="setting-line-desc">GitHub uses gh; other tracker tokens are saved in your keychain and never shown again.</p>
      <div className="set-tbl trk-table" role="table" aria-label="Issue trackers">
        {trackers.map((row) => (
          <Fragment key={row.tracker}>
            <TrackerRowView row={row} replace={replace} refresh={refresh} />
            {projectId !== null && bound.status === "ready" && row.tracker !== "github" && trackerStatus(row) === "saved"
              ? <RepositoryRow tracker={row.tracker} projectId={projectId} projectName={projectName} binding={bound.data} onChanged={changed} /> : null}
          </Fragment>
        ))}
      </div>
    </section>
  );
}
