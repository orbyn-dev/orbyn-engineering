// The Start a crew dialog (frames block-ask-crew and block-start-crew): one failed command block becomes the person's
// goal and brief. Nothing starts until Start crew is pressed, evidence is ids only, and the service reads and redacts
// the block itself. The success toast's link opens the new task on the Taskboard.
import { useEffect, useRef, useState } from "react";
import { X } from "lucide-react";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { Button, Field, IconButton, Pill } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { plain, profileLine, useProfiles, useProfilesOffered } from "../../profiles";
import { startCrewFromBrief } from "../writes/api";
import {
  BRIEF_MAX,
  GOAL_MAX,
  briefFor,
  evidenceLine,
  failureOf,
  goalFor,
  startBody,
  type CrewBriefBlock,
  type CrewBriefProject,
} from "./model";
import "./brief.css";

/** The one start dialog: fields prefilled from the block, removable evidence, an optional profile and the failure line. */
export function StartCrewDialog({ project, block, onClose }: {
  project: CrewBriefProject;
  block: CrewBriefBlock;
  onClose(): void;
}) {
  const pushToast = useUi((state) => state.pushToast);
  const offered = useProfilesOffered();
  const { list } = useProfiles();
  const [goal, setGoal] = useState(() => goalFor(block));
  const [brief, setBrief] = useState(() => briefFor(block, project.name));
  const [attach, setAttach] = useState(true);
  const [profile, setProfile] = useState("");
  const [busy, setBusy] = useState(false);
  const [tooSoon, setTooSoon] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const gap = useRef<ReturnType<typeof setTimeout> | null>(null);
  const running = useRef(false);
  const empty = goal.trim() === "" || brief.trim() === "";
  const chosen = list?.profiles.find((one) => one.id === profile) ?? null;

  useEffect(() => () => {
    if (gap.current !== null) clearTimeout(gap.current);
  }, []);

  const armGap = () => {
    if (gap.current !== null) clearTimeout(gap.current);
    setTooSoon(true);
    gap.current = setTimeout(() => {
      gap.current = null;
      setTooSoon(false);
    }, 5000);
  };

  const start = async () => {
    if (running.current || tooSoon || empty) return;
    running.current = true;
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const answer = await startCrewFromBrief(startBody({
        project: project.id,
        goal: goal.trim(),
        brief: brief.trim(),
        evidence: attach
          ? { kind: "terminal_block", thread: block.thread, terminal: block.terminal, block: block.block }
          : null,
        profile: profile === "" ? null : profile,
      }));
      onClose();
      pushToast(
        "Crew started.",
        "done",
        { label: "Open on the board", run: () => navigate({ name: "crew", tab: "flow", task: answer.task_id }) },
        { durationMs: 12_000 },
      );
    } catch (failure) {
      const mapped = failureOf(failure);
      if (mapped.tooSoon) armGap();
      setError(mapped.message);
      setNote(mapped.note);
    } finally {
      running.current = false;
      setBusy(false);
    }
  };

  return (
    <Dialog
      title="Start a crew"
      onClose={onClose}
      busy={busy}
      className="start-crew"
      footer={
        <>
          <Button onClick={onClose} disabled={busy}>Cancel</Button>
          <Button tone="primary" busy={busy} disabled={busy || tooSoon || empty} onClick={() => void start()}>
            Start crew
          </Button>
        </>
      }
    >
      <Field label="Goal">
        {(field) => (
          <input
            {...field}
            className="dialog-field"
            data-dialog-focus
            value={goal}
            maxLength={GOAL_MAX}
            disabled={busy}
            autoComplete="off"
            spellCheck={false}
            onChange={(event) => setGoal(event.target.value)}
          />
        )}
      </Field>
      <Field label="Brief">
        {(field) => (
          <textarea
            {...field}
            rows={6}
            value={brief}
            maxLength={BRIEF_MAX}
            disabled={busy}
            onChange={(event) => setBrief(event.target.value)}
          />
        )}
      </Field>
      {attach ? (
        <div className="start-crew-evidence">
          <Pill tone="neutral">{evidenceLine(block)}</Pill>
          <IconButton
            label="Remove terminal output"
            disabled={busy}
            onClick={() => setAttach(false)}
          >
            <X size={14} aria-hidden />
          </IconButton>
        </div>
      ) : null}
      <p className="field-hint">Secrets are hidden before this is sent.</p>
      {offered ? (
        <Field label="Profile">
          {(field) => (
            <select
              {...field}
              className="dialog-field"
              value={profile}
              disabled={busy}
              onChange={(event) => setProfile(event.target.value)}
            >
              <option value="">No profile</option>
              {(list?.profiles ?? []).map((one) => (
                <option key={one.id} value={one.id}>{plain(one.name, 60)}</option>
              ))}
            </select>
          )}
        </Field>
      ) : null}
      {chosen ? <p className="field-hint">{profileLine(chosen, chosen.engine ?? "No engine")}</p> : null}
      <p className="start-crew-note">
        <Pill tone="accent">Preview</Pill>
        Workers run as you, with your machine's permissions.
      </p>
      {note ? <p className="field-hint" role="status">{note}</p> : null}
      {error ? <p className="field-error" role="alert">{error}</p> : null}
    </Dialog>
  );
}
