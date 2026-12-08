// The Start a crew dialog (frames block-ask-crew and block-start-crew): one failed command block becomes the person's
// goal and brief. Nothing starts until Start crew is pressed, evidence is ids only, and the service reads and redacts
// the block itself. The success toast's link opens the new task on the Taskboard.
import { useEffect, useRef, useState } from "react";
import { ChevronDown, X } from "lucide-react";
import { ApiFailure } from "../../../api/client";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { Button, Field, IconButton, Pill } from "../../../ui/controls";
import { ConfirmDialog, Dialog } from "../../../ui/Dialog";
import { Menu, type MenuItem } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import {
  availabilityText,
  grantsFromFailure,
  grantsOf,
  grantText,
  plain,
  profileLine,
  usable,
  useEngineOptions,
  useProfiles,
  useProfilesOffered,
  type Profile,
  type ProfileGrant,
} from "../../profiles";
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
  const { list, reload } = useProfiles();
  const { name: engineName } = useEngineOptions();
  const [goal, setGoal] = useState(() => goalFor(block));
  const [brief, setBrief] = useState(() => briefFor(block, project.name));
  const [attach, setAttach] = useState(true);
  const [selectedId, setSelectedId] = useState<string | null | undefined>(undefined);
  const [profileMenu, setProfileMenu] = useState<{ x: number; y: number; width: number } | null>(null);
  const [confirm, setConfirm] = useState<{ profile: Profile | null; grants: ProfileGrant[] } | null>(null);
  const [busy, setBusy] = useState(false);
  const [tooSoon, setTooSoon] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const gap = useRef<ReturnType<typeof setTimeout> | null>(null);
  const running = useRef(false);
  const empty = goal.trim() === "" || brief.trim() === "";
  const defaultProfile = list?.default_profile_id
    ? (list.profiles.find((one) => one.id === list.default_profile_id) ?? null)
    : null;
  const chosen = selectedId === null
    ? null
    : typeof selectedId === "string"
      ? (list?.profiles.find((one) => one.id === selectedId) ?? null)
      : (defaultProfile && usable(defaultProfile) ? defaultProfile : null);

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

  const submit = async (target: Profile | null, ack: ProfileGrant[]) => {
    if (running.current || tooSoon || empty) return;
    running.current = true;
    setBusy(true);
    setError(null);
    try {
      const answer = await startCrewFromBrief(startBody({
        project: project.id,
        goal: goal.trim(),
        brief: brief.trim(),
        evidence: attach
          ? { kind: "terminal_block", thread: block.thread, terminal: block.terminal, block: block.block }
          : null,
        profile: target ? target.id : null,
        seenRevision: target ? target.revision : null,
        ackGrants: ack,
      }));
      onClose();
      pushToast(
        "Crew started.",
        "done",
        { label: "Open on the board", run: () => navigate({ name: "crew", tab: "activity", task: answer.task_id }) },
        { durationMs: 12_000 },
      );
    } catch (failure) {
      if (failure instanceof ApiFailure && failure.code === "confirm_required" && ack.length === 0) {
        const named = grantsFromFailure(failure.detail);
        const needed = named.length > 0 ? named : (target ? grantsOf(target) : []);
        if (needed.length > 0) {
          setConfirm({ profile: target, grants: needed });
          return;
        }
      }
      const mapped = failureOf(failure);
      if (mapped.tooSoon) armGap();
      if (mapped.revisionConflict) {
        reload();
        setSelectedId(null);
      }
      setError(mapped.message);
    } finally {
      running.current = false;
      setBusy(false);
    }
  };

  const start = async () => {
    if (running.current || tooSoon || empty) return;
    const grants = chosen ? grantsOf(chosen) : [];
    if (grants.length > 0) {
      setConfirm({ profile: chosen, grants });
      return;
    }
    await submit(chosen, []);
  };

  const sortedProfiles = [...(list?.profiles ?? [])].sort((a, b) => Number(b.builtin) - Number(a.builtin));
  const profileItems: MenuItem[] = [
    {
      label: "No profile",
      leadCheck: true,
      selected: chosen === null,
      onSelect: () => {
        setSelectedId(null);
        setError(null);
      },
    },
    ...sortedProfiles.map((one, index) => {
      const engineLabel = engineName(one.engine);
      const state = availabilityText(one.availability, engineLabel);
      const ok = usable(one);
      return {
        label: plain(one.name, 40),
        leadCheck: true,
        selected: chosen?.id === one.id,
        disabled: !ok,
        separatorBefore: index === 0,
        title: ok ? undefined : `${state?.text ?? "This engine can’t run now."} Edit the profile to pick another engine.`,
        content: (
          <span className="start-crew-pick">
            <b>{plain(one.name, 40)}</b>
            <small>{ok ? profileLine(one, engineLabel) : (state?.text ?? "This engine can’t run now.")}</small>
          </span>
        ),
        onSelect: () => {
          setSelectedId(one.id);
          setError(null);
        },
      };
    }),
  ];

  return (
    <>
      <Dialog
        title="Start a crew"
        onClose={onClose}
        busy={busy}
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
          <Field label="Profile" hint={chosen ? profileLine(chosen, engineName(chosen.engine)) : undefined}>
            {(field) => (
              <button
                {...field}
                type="button"
                className="dialog-field start-crew-profile-trigger"
                aria-haspopup="menu"
                aria-expanded={profileMenu !== null}
                aria-label={`Profile: ${chosen ? plain(chosen.name, 40) : "No profile"}`}
                disabled={busy}
                onClick={(event) => {
                  if (profileMenu) {
                    setProfileMenu(null);
                    return;
                  }
                  const box = event.currentTarget.getBoundingClientRect();
                  setProfileMenu({ x: box.left, y: box.bottom + 4, width: box.width });
                }}
              >
                <span>{chosen ? plain(chosen.name, 40) : "No profile"}</span>
                <ChevronDown size={14} aria-hidden />
              </button>
            )}
          </Field>
        ) : null}
        <p className="start-crew-note">
          <Pill tone="accent">Preview</Pill>
          Workers run as you, with your machine's permissions.
        </p>
        {error ? <p className="field-error" role="alert">{error}</p> : null}
      </Dialog>
      <Presence>
        {profileMenu ? (
          <Menu
            x={profileMenu.x}
            y={profileMenu.y}
            minWidth={profileMenu.width}
            origin="top left"
            label="Profiles"
            items={profileItems}
            onClose={() => setProfileMenu(null)}
          />
        ) : null}
      </Presence>
      {confirm ? (
        <ConfirmDialog
          title={confirm.profile ? `Start with ${plain(confirm.profile.name, 40)}?` : "Start with this profile?"}
          confirmLabel="Start crew"
          tone="danger"
          cancelFocus
          onClose={() => setConfirm(null)}
          onConfirm={async () => {
            const held = confirm;
            setConfirm(null);
            await submit(held.profile, held.grants);
          }}
        >
          <p>This profile grants:</p>
          <ul className="start-crew-grants">
            {confirm.grants.map((code) => <li key={code}>{grantText(code)}</li>)}
          </ul>
          <p className="field-hint">You are asked again the next time you apply it.</p>
        </ConfirmDialog>
      ) : null}
    </>
  );
}
