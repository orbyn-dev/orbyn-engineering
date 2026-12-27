import { Activity, ChevronLeft, ChevronRight, Pause, Play } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import type { CounterexampleSample } from "../../../generated/CounterexampleSample";
import { useAsync } from "../../../lib/useAsync";
import type { CounterexampleFindingItem } from "../../../product/timeline/types";
import { Button } from "../../../ui/controls";
import { counterexamplesApi } from "./api";
import { VisibleFrameView, useReducedMotion } from "./ComparisonCard";
import {
  describeVisible,
  fixtureName,
  labelOf,
  labelsFor,
  shortRevision,
  surfaceFor,
  violationWords,
  type Labels,
  type SurfaceCopy,
} from "./comparisonText";
import "./counterexamples.css";

const PLAY_MS = 500;

function describeSteps(steps: readonly { kind: string; item?: string }[], labels: Labels, surface: SurfaceCopy): string {
  if (steps.length === 0) return "No reduced sequence is recorded.";
  return steps
    .map((step) => {
      if (step.kind === "open") return surface.open;
      const label = labelOf(step.item, labels) ?? step.item ?? "item";
      return step.kind === "waitFor" ? `Wait for ${label}` : `Select ${label}`;
    })
    .join(" → ");
}

function pillFor(finding: { state: string; confidence: string | null } | null, runStatus: string | null, fallback: { confidence: string | null }): { tone: string; label: string } {
  const state = finding?.state ?? (runStatus === "stale" ? "stale" : runStatus === "inconclusive" ? "inconclusive" : "open");
  const confidence = finding?.confidence ?? fallback.confidence;
  if (state === "verified") return { tone: "is-ok", label: "Verified" };
  if (state === "dismissed") return { tone: "is-idle", label: "Dismissed" };
  if (state === "escalated") return { tone: "is-warn", label: "Needs you" };
  if (state === "preExisting") return { tone: "is-warn", label: "Pre-existing" };
  if (state === "stale" || state === "inconclusive") return { tone: "is-warn", label: state === "stale" ? "Needs replay" : "Inconclusive" };
  if (confidence === "unstable") return { tone: "is-warn", label: "Unstable" };
  if (confidence === "repeatable") return { tone: "is-fail", label: "Fails" };
  return { tone: "is-idle", label: state === "open" ? "Open" : state };
}

const DISMISSABLE = new Set(["open", "assigned", "verifying", "escalated", "preExisting", "stale"]);

/**
 * The inline Counterexample finding in the Chief conversation. Persisted from
 * `crew.counterexample_finding`; replay, test/evidence and dismissal hydrate from the Local
 * finding and run reads so a reopened or compacted thread shows the same recorded states.
 */
export function InlineFindingCard({ item }: { item: CounterexampleFindingItem }) {
  const api = useMemo(() => counterexamplesApi(item.projectId), [item.projectId]);
  const read = useAsync(`counterexample:finding:${item.projectId}:${item.findingId}`, async (signal) => {
    const [finding, run] = await Promise.all([api.finding(item.findingId, signal), api.run(item.counterexampleRunId, signal)]);
    return { finding, run };
  }, { keep: true });
  // Read the scenario version the finding recorded, not the latest: a later revision must not
  // relabel an old replay.
  const scenarioRead = useAsync(
    `counterexample:scenario:${item.projectId}:${item.scenarioId ?? ""}:${item.scenarioVersion ?? ""}`,
    (signal) =>
      item.scenarioId ? api.scenario(item.scenarioId, item.scenarioVersion ?? undefined, signal) : Promise.resolve(null),
    { keep: true, enabled: !!item.scenarioId },
  );
  const finding = read.data?.finding ?? null;
  const run = read.data?.run ?? null;
  const scenario = scenarioRead.data ?? null;
  const labels = useMemo(() => labelsFor(scenario?.spec.items), [scenario]);
  const surface = useMemo(() => surfaceFor(scenario?.spec.fixture), [scenario?.spec.fixture]);
  const reduced = finding?.reduced ?? run?.report?.reduced ?? null;
  const timeline = useMemo<CounterexampleSample[]>(() => reduced?.timeline ?? [], [reduced]);
  const title = finding?.title ?? item.title;
  const summary = finding?.summary ?? item.summary;
  const pill = pillFor(finding, run?.status ?? null, { confidence: item.confidence });
  const reducedCount = reduced ? `${reduced.failures} of ${reduced.repeats} repeats` : null;
  const confidenceText = reducedCount ?? (item.confidence === "repeatable" ? "Repeatable" : null);
  const assignment = finding?.assignment ?? (item.ownerBotId ? { ownerBotId: item.ownerBotId, verifierBotId: item.verifierBotId } : null);
  const canDismiss = !!finding && DISMISSABLE.has(finding.state);
  const [replayOpen, setReplayOpen] = useState(false);
  const [testOpen, setTestOpen] = useState(false);
  const [playing, setPlaying] = useState(false);
  const [frameIndex, setFrameIndex] = useState(0);
  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const actionsRef = useRef<HTMLDivElement>(null);
  const pendingDismissFocusRef = useRef(false);
  useLayoutEffect(() => {
    if (!pendingDismissFocusRef.current) return;
    if (read.status === "error") {
      pendingDismissFocusRef.current = false;
      return;
    }
    if (canDismiss) return;
    pendingDismissFocusRef.current = false;
    const active = document.activeElement;
    if (active !== null && active !== document.body) return;
    const buttons = actionsRef.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)");
    buttons?.[buttons.length - 1]?.focus({ preventScroll: true });
  }, [canDismiss, read.status]);
  const reducedMotion = useReducedMotion();
  const lastFrame = Math.max(0, timeline.length - 1);
  const defaultFrame = useMemo(() => {
    if (timeline.length === 0) return 0;
    const earliestSeq = finding?.earliest?.seq;
    const bySeq = earliestSeq !== undefined ? timeline.findIndex((frame) => frame.seq === earliestSeq) : -1;
    if (bySeq >= 0) return bySeq;
    const mismatch = timeline.findIndex((frame) => !!frame.detail && !!frame.body && frame.detail !== frame.body);
    return mismatch >= 0 ? mismatch : 0;
  }, [timeline, finding?.earliest?.seq]);
  useEffect(() => {
    setFrameIndex(defaultFrame);
    setPlaying(false);
  }, [defaultFrame]);
  useEffect(() => {
    if (!playing || reducedMotion || timeline.length === 0) return;
    if (frameIndex >= lastFrame) {
      setPlaying(false);
      return;
    }
    const timer = setTimeout(() => setFrameIndex((current) => Math.min(current + 1, lastFrame)), PLAY_MS);
    return () => clearTimeout(timer);
  }, [playing, frameIndex, lastFrame, reducedMotion, timeline.length]);
  const frame = timeline[Math.min(frameIndex, lastFrame)];
  const dismiss = async () => {
    if (!finding || busy) return;
    setBusy(true);
    setActionError(null);
    try {
      await api.dismissFinding(finding.id, { digest: finding.digest });
      pendingDismissFocusRef.current = true;
      read.reload();
    } catch (failure) {
      setActionError(failure instanceof ApiFailure ? failure.message : "Couldn’t dismiss this finding.");
    } finally {
      setBusy(false);
    }
  };
  const stepTo = (next: number) => {
    setPlaying(false);
    setFrameIndex(Math.max(0, Math.min(lastFrame, next)));
  };
  return (
    <article className="ce-card" aria-label={`Counterexample finding: ${title}`}>
      <header className="ce-head">
        <span className="ce-kind"><Activity size={15} aria-hidden="true" />Counterexample</span>
        <span className={`ce-pill ${pill.tone}`}>{pill.label}</span>
        {confidenceText ? <span className="ce-meta">{confidenceText}</span> : null}
        <span className="grow" />
        {finding ? <span className="ce-meta">{`v${finding.scenarioVersion} · ${violationWords(finding.violation)}`}</span> : null}
      </header>
      <h3 className="ce-title">{title}</h3>
      <p className="ce-lede">{summary}</p>
      {scenario && scenario.status !== "active" ? (
        <p className="ce-note is-warn">
          {scenario.status === "retired"
            ? "This scenario version is retired. The replay and evidence are kept for reference."
            : "A newer version of this scenario exists. This replay is from the recorded version."}
        </p>
      ) : null}
      {finding?.state === "escalated" ? (
        <p className="ce-note is-warn">Two repairs did not resolve this case, so automatic work stopped. Decide whether to try another owner, take over or stop checking it.</p>
      ) : null}
      {assignment ? (
        <p className="ce-note">
          {`Repair owner: @${assignment.ownerBotId}`}
          {assignment.verifierBotId ? ` · Assigned verifier: @${assignment.verifierBotId}` : " · Assigned verifier: not assigned"}
          {finding && finding.attempts > 0 ? ` · ${finding.attempts} failed ${finding.attempts === 1 ? "repair" : "repairs"}` : ""}
        </p>
      ) : null}
      {read.status === "loading" ? <p className="ce-note" role="status">Checking the recorded evidence…</p> : null}
      {read.status === "error" ? (
        <p className="ce-note" role="alert">Couldn’t refresh this finding. The card shows what was recorded when it arrived. <Button small tone="quiet" onClick={() => void read.reloadNow()}>Retry</Button></p>
      ) : null}
      {replayOpen ? (
        <section className="ce-replay" aria-label="Replay">
          {timeline.length === 0 || !frame ? (
            <p className="ce-note">No recorded frames are available here. Run the scenario again to replay it.</p>
          ) : (
            <>
              <div className="ce-stage" role="img" aria-label={describeVisible(frame, labels)}>
                <VisibleFrameView frame={frame} labels={labels} surface={surface} className="ce-frame" emptyText={surface.empty} />
              </div>
              <p className="ce-caption" role="status">{describeVisible(frame, labels)}</p>
              <div
                className="ce-transport"
                role="group"
                aria-label="Replay controls"
                onKeyDown={(event) => {
                  if (event.key === "ArrowLeft") {
                    event.preventDefault();
                    stepTo(frameIndex - 1);
                  } else if (event.key === "ArrowRight") {
                    event.preventDefault();
                    stepTo(frameIndex + 1);
                  }
                }}
              >
                {reducedMotion ? null : (
                  <Button
                    small
                    tone="secondary"
                    onClick={() => {
                      if (playing) {
                        setPlaying(false);
                        return;
                      }
                      // Play always starts the recorded timeline at 0.0 s and stops on the last frame.
                      setFrameIndex(0);
                      setPlaying(true);
                    }}
                  >
                    {playing ? <Pause size={13} aria-hidden="true" /> : <Play size={13} aria-hidden="true" />}
                    {playing ? "Pause" : "Play"}
                  </Button>
                )}
                <Button small tone="quiet" onClick={() => stepTo(frameIndex - 1)} disabled={frameIndex === 0}>
                  <ChevronLeft size={13} aria-hidden="true" />Previous frame
                </Button>
                <Button small tone="quiet" onClick={() => stepTo(frameIndex + 1)} disabled={frameIndex >= lastFrame}>
                  Next frame<ChevronRight size={13} aria-hidden="true" />
                </Button>
                <span className="ce-meta">{`${(Number(frame.tMs) / 1000).toFixed(1)} s · frame ${Math.min(frameIndex, lastFrame) + 1} of ${timeline.length}`}</span>
              </div>
              <details className="ce-text">
                <summary>The replay as text</summary>
                <ol>
                  {timeline.map((one, index) => (
                    <li key={`${one.seq}:${index}`} className={index === frameIndex ? "is-current" : undefined}>
                      <b>{(Number(one.tMs) / 1000).toFixed(1)} s</b> {describeVisible(one, labels)}
                    </li>
                  ))}
                </ol>
              </details>
            </>
          )}
        </section>
      ) : null}
      {testOpen ? (
        <section className="ce-test" aria-label="Test and evidence">
          <dl>
            <dt>Scenario</dt>
            <dd>{scenario ? `${scenario.title} · v${scenario.version} · ${fixtureName(scenario.spec.fixture)}` : item.scenarioId ?? "unknown"}</dd>
            <dt>Rule</dt>
            <dd>{scenario?.spec.rule ?? "identity"}</dd>
            <dt>Reduced sequence</dt>
            <dd>{reduced ? describeSteps(reduced.steps, labels, surface) : "No reduction recorded"}</dd>
            <dt>Reply order</dt>
            <dd>{reduced && reduced.replyOrder.length > 0 ? reduced.replyOrder.map((key) => labelOf(key, labels) ?? key).join(" → ") : "—"}</dd>
            <dt>Evidence</dt>
            <dd>{`${reduced ? `${reduced.failures} of ${reduced.repeats} repeats` : "no repeat count"} · ${run?.runner ? `${run.runner.name} ${run.runner.version}` : "runner unavailable"} · ${shortRevision(run?.revision)}`}</dd>
            <dt>Run</dt>
            <dd>{`${run?.status ?? "unknown"} · scenario digest ${(run?.digest ?? item.digest).slice(0, 10) || "—"}`}</dd>
          </dl>
        </section>
      ) : null}
      <div ref={actionsRef} className="ce-actions">
        <Button small tone="secondary" onClick={() => setReplayOpen((value) => !value)} aria-expanded={replayOpen}>{replayOpen ? "Hide replay" : "Play 3 s replay"}</Button>
        <Button small tone="quiet" onClick={() => setTestOpen((value) => !value)} aria-expanded={testOpen}>{testOpen ? "Hide test" : "Open test"}</Button>
        {canDismiss ? <Button small tone="quiet" onClick={() => void dismiss()} disabled={busy}>{busy ? "Dismissing…" : "Dismiss"}</Button> : null}
      </div>
      {actionError ? <p className="ce-note is-warn" role="alert">{actionError}</p> : null}
      <div className="ce-evidence">
        <span>{reduced ? `${reduced.failures} of ${reduced.repeats} repeats` : "recorded evidence"}</span>
        <span>{run?.runner ? `${run.runner.name} ${run.runner.version}` : "runner unavailable"}</span>
        <span>{finding ? finding.scenarioDigest.slice(0, 12) : item.digest.slice(0, 12)}</span>
        <span>{shortRevision(run?.revision)}</span>
      </div>
    </article>
  );
}
