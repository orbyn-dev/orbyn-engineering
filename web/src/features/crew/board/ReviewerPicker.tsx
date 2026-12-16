import { Check } from "lucide-react";
import { useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import type { EngineStatus } from "../../../generated/EngineStatus";
import { toFailure } from "../../../lib/useAsync";
import { NotVerifiedLabel, useNotVerified } from "../../../product/engines/notVerified";
import { UnmanagedLabel } from "../../../product/engines/UnmanagedLabel";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { NativeSelect, type NativeSelectOption } from "../../../ui/native";
import { CrewRoleNote, displayText } from "../../cursorthread";
import {
  LANE_INSTRUCTIONS_MAX,
  REVIEW_LANE_PRESETS,
  validateLaneInstructions,
  validLaneToken,
  type AddReviewLaneBody,
  type ReviewLanePreset,
  type ReviewLaneTier,
  type ReviewLaneWhen,
} from "../writes/api";
import "./board.css";

const NOTE = "Reviewer only engines may review. They are never offered for a brief that writes.";
const LANE_TOKEN_ERROR = "Lane name must be 1 to 64 lowercase letters, digits, '.', '_' or '-', starting with a letter or digit.";
const LANE_OPTIONS: readonly NativeSelectOption[] = [
  ...REVIEW_LANE_PRESETS.map((preset) => ({ value: preset, label: preset })),
  { value: "custom", label: "Custom…" },
];
const WHEN_OPTIONS: readonly NativeSelectOption[] = [
  { value: "now", label: "Run now (reopens review)" },
  { value: "next_round", label: "Queue for next round" },
];

type LaneChoice = ReviewLanePreset | "custom";
type TierChoice = "" | ReviewLaneTier;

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

export interface ReviewerPickerProps {
  name?: string;
  engines?: string[];
  statuses?: readonly EngineStatus[];
  notVerified?: ReadonlySet<string>;
  narrow?: boolean;
  onPick?(engine: string): void;
  taskState?: string;
  onSubmit?(body: AddReviewLaneBody): Promise<void>;
  onClose(): void;
}

/**
 * The reviewer picker (frames acp-status-crew-reviewer-picker, acp-status-crew-reviewer-picker-narrow):
 * every listed engine with its registry status pill, Unmanaged / Not verified / Reviewer only chips,
 * and clear reasons on non-startable rows. Unlike the writer picker, startable reviewer_only and
 * unmanaged engines can be selected for a reviewer lane.
 *
 * When `onSubmit` is passed, renders the full Add reviewer lane form (lane preset/custom token,
 * optional tier, when-mode for passed vs active tasks, and optional instructions) and submits cleanly.
 */
export function ReviewerPicker({
  name,
  engines,
  statuses: statusProp,
  notVerified: notVerifiedProp,
  narrow = false,
  onPick,
  taskState,
  onSubmit,
  onClose,
}: ReviewerPickerProps) {
  const writeMode = typeof onSubmit === "function";
  const isPassed = taskState === "passed";
  const workspaceStatuses = useWorkspace((state) => state.engines.data);
  const statuses = statusProp ?? workspaceStatuses;
  const fetchedNotVerified = useNotVerified(notVerifiedProp ? [] : (statuses ?? []));
  const notVerified = notVerifiedProp ?? fetchedNotVerified;
  const group = useId();
  const [query, setQuery] = useState("");
  const [chosen, setChosen] = useState<string | null>(null);

  const [laneChoice, setLaneChoice] = useState<LaneChoice>("correctness");
  const [customLane, setCustomLane] = useState("");
  const [tier, setTier] = useState<TierChoice>("");
  const [whenChoice, setWhenChoice] = useState<ReviewLaneWhen>(() => (taskState === "passed" ? "now" : "next_round"));
  const [instructions, setInstructions] = useState("");
  const [triedSubmit, setTriedSubmit] = useState(false);
  const [busy, setBusy] = useState(false);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const submitting = useRef(false);
  const customLaneRef = useRef<HTMLInputElement>(null);
  const instructionsRef = useRef<HTMLTextAreaElement>(null);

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

  const effectiveLane = laneChoice === "custom" ? customLane.trim() : laneChoice;
  const isSecurityLane = effectiveLane === "security";
  const effectiveTier: TierChoice = isSecurityLane && tier === "standard" ? "" : tier;
  const laneInvalid = writeMode && !validLaneToken(effectiveLane);
  const showLaneError = writeMode && laneChoice === "custom" && laneInvalid && (triedSubmit || customLane.trim() !== "");
  const instructionsError = writeMode ? validateLaneInstructions(instructions) : null;

  const handleClose = () => {
    if (busy || submitting.current) return;
    onClose();
  };

  const handleLaneChoiceChange = (next: LaneChoice) => {
    setLaneChoice(next);
    setSubmitError(null);
    if (next === "security" && tier === "standard") setTier("");
  };

  const handleCustomLaneChange = (next: string) => {
    setCustomLane(next);
    setSubmitError(null);
    if (next.trim() === "security" && tier === "standard") setTier("");
  };

  const submit = async () => {
    if (!target) return;
    if (!writeMode) {
      onPick?.(target.id);
      return;
    }
    if (submitting.current || busy) return;
    if (laneInvalid || instructionsError) {
      setTriedSubmit(true);
      setSubmitError(null);
      if (laneInvalid) customLaneRef.current?.focus();
      else if (instructionsError) instructionsRef.current?.focus();
      return;
    }
    submitting.current = true;
    setBusy(true);
    setSubmitError(null);
    try {
      const trimmedInstructions = instructions.trim();
      const body: AddReviewLaneBody = {
        lane: effectiveLane,
        engine: target.id,
        when: isPassed ? whenChoice : "next_round",
        ...(effectiveTier ? { tier: effectiveTier } : {}),
        ...(trimmedInstructions ? { instructions: trimmedInstructions } : {}),
      };
      await onSubmit(body);
    } catch (failure) {
      setSubmitError(toFailure(failure).message);
    } finally {
      submitting.current = false;
      setBusy(false);
    }
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== "Enter" || !(event.target instanceof HTMLInputElement)) return;
    event.preventDefault();
    void submit();
  };

  const dialogClass = narrow ? "rp-dialog rv-dialog rv-narrow" : "rp-dialog rv-dialog";
  const laneSelectId = `${group}-lane`;
  const customLaneId = `${group}-custom-lane`;
  const laneErrorId = `${group}-lane-error`;
  const tierSelectId = `${group}-tier`;
  const tierHintId = `${group}-tier-hint`;
  const whenSelectId = `${group}-when`;
  const instructionsId = `${group}-instructions`;
  const instructionsErrorId = `${group}-instructions-error`;

  return (
    <Dialog
      title="Add reviewer lane"
      className={dialogClass}
      busy={busy}
      onClose={handleClose}
      footer={
        <>
          <Button onClick={handleClose} disabled={busy}>
            Cancel
          </Button>
          <Button tone="primary" busy={busy} disabled={!target} onClick={() => void submit()}>
            Add lane
          </Button>
        </>
      }
    >
      <div onKeyDown={onKeyDown}>
        <p className="rp-sub">{name ? `${name} · ` : ""}Reviewer</p>
        <p className="rv-note">{NOTE}</p>
        {writeMode ? (
          <div className="rv-fields">
            <div className="rv-row-fields">
              <div className="rv-field">
                <label htmlFor={laneSelectId}>Lane</label>
                <NativeSelect
                  id={laneSelectId}
                  ariaLabel="Lane"
                  options={LANE_OPTIONS}
                  value={laneChoice}
                  disabled={busy}
                  onChange={(value) => handleLaneChoiceChange(value as LaneChoice)}
                />
              </div>
              <div className="rv-field">
                <label htmlFor={tierSelectId}>Tier</label>
                <NativeSelect
                  id={tierSelectId}
                  ariaLabel="Tier"
                  options={[
                    { value: "", label: "Default (router)" },
                    { value: "lead", label: "Lead" },
                    { value: "standard", label: "Standard", disabled: isSecurityLane },
                  ]}
                  value={effectiveTier}
                  disabled={busy}
                  aria-describedby={isSecurityLane ? tierHintId : undefined}
                  onChange={(value) => {
                    setTier(value as TierChoice);
                    setSubmitError(null);
                  }}
                />
              </div>
            </div>
            {isSecurityLane ? (
              <p id={tierHintId} className="rv-hint">
                Security and locked lanes require the lead tier.
              </p>
            ) : null}
            {laneChoice === "custom" ? (
              <div className="rv-field">
                <label htmlFor={customLaneId}>Custom lane name</label>
                <input
                  ref={customLaneRef}
                  id={customLaneId}
                  type="text"
                  value={customLane}
                  placeholder="e.g. api-contracts"
                  disabled={busy}
                  aria-invalid={showLaneError ? true : undefined}
                  aria-describedby={showLaneError ? laneErrorId : undefined}
                  onChange={(event) => handleCustomLaneChange(event.target.value)}
                />
                {showLaneError ? (
                  <p id={laneErrorId} className="field-error" role="alert">
                    {LANE_TOKEN_ERROR}
                  </p>
                ) : null}
              </div>
            ) : null}
            {isPassed ? (
              <div className="rv-field">
                <label htmlFor={whenSelectId}>When</label>
                <NativeSelect
                  id={whenSelectId}
                  ariaLabel="When"
                  options={WHEN_OPTIONS}
                  value={whenChoice}
                  disabled={busy}
                  onChange={(value) => {
                    setWhenChoice(value as ReviewLaneWhen);
                    setSubmitError(null);
                  }}
                />
              </div>
            ) : (
              <p className="rv-hint">Queues for the next review round.</p>
            )}
            <div className="rv-field">
              <label htmlFor={instructionsId}>Instructions (optional)</label>
              <textarea
                ref={instructionsRef}
                id={instructionsId}
                rows={2}
                maxLength={LANE_INSTRUCTIONS_MAX}
                value={instructions}
                disabled={busy}
                aria-invalid={instructionsError ? true : undefined}
                aria-describedby={instructionsError ? instructionsErrorId : undefined}
                onChange={(event) => {
                  setInstructions(event.target.value);
                  setSubmitError(null);
                }}
              />
              {instructionsError ? (
                <p id={instructionsErrorId} className="field-error" role="alert">
                  {instructionsError}
                </p>
              ) : null}
            </div>
          </div>
        ) : null}
        <label className="rp-search">
          <span>Search engines</span>
          <input type="search" data-dialog-focus value={query} disabled={busy} onChange={(event) => setQuery(event.target.value)} />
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
                        disabled={busy || !row.startable}
                        aria-describedby={describedBy}
                        onChange={() => {
                          setChosen(row.id);
                          setSubmitError(null);
                        }}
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
        {submitError ? (
          <p className="field-error" role="alert">
            {submitError}
          </p>
        ) : null}
      </div>
    </Dialog>
  );
}
