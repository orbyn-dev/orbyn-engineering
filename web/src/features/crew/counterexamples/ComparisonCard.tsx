import { ChevronLeft, ChevronRight, GitCompare, Pause, Play } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import type { ComparisonChoice } from "../../../generated/ComparisonChoice";
import type { ComparisonFrame } from "../../../generated/ComparisonFrame";
import { useAsync } from "../../../lib/useAsync";
import type { CounterexampleComparisonItem } from "../../../product/timeline/types";
import { Button } from "../../../ui/controls";
import { counterexamplesApi } from "./api";
import {
  answerCopy,
  choiceDescription,
  comparisonPill,
  describeStep,
  describeVisible,
  explainDifference,
  fixtureName,
  labelOf,
  labelsFor,
  recordedFailure,
  repeatsOf,
  shortRevision,
  surfaceFor,
  versionSummary,
  type Labels,
  type SurfaceCopy,
} from "./comparisonText";
import "./counterexamples.css";

const PLAY_MS = 500;

export function useReducedMotion(): boolean {
  const [reduced, setReduced] = useState(() => typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches);
  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return;
    const media = window.matchMedia("(prefers-reduced-motion: reduce)");
    const update = () => setReduced(media.matches);
    update();
    media.addEventListener?.("change", update);
    return () => media.removeEventListener?.("change", update);
  }, []);
  return reduced;
}

/** One recorded visible state: selected row, detail heading, body and enabled actions. */
export function VisibleFrameView({
  frame,
  labels,
  surface,
  className = "ce-frame ce-pair-frame",
  emptyText = "Nothing shown",
}: {
  frame: ComparisonFrame;
  labels: Labels;
  surface: SurfaceCopy;
  className?: string;
  emptyText?: string;
}) {
  const selected = labelOf(frame.selected, labels);
  const detail = labelOf(frame.detail, labels);
  const body = labelOf(frame.body, labels);
  const mismatchedBody = !!detail && !!body && detail !== body;
  return (
    <div className={className}>
      <div className="ce-frame-row">
        <span className="ce-frame-label">Selected row</span>
        <b>{selected ?? "None"}</b>
      </div>
      <div className="ce-frame-detail">
        <div className="ce-frame-head">{detail ?? (frame.loading ? "Loading…" : emptyText)}</div>
        {body ? (
          <p className={`ce-frame-body${mismatchedBody ? " is-mismatch" : ""}`}>{`${surface.body} ${body}`}</p>
        ) : frame.loading ? (
          <span className="ce-skel" aria-hidden="true" />
        ) : null}
        <div className="ce-frame-actions">
          {frame.actions.length === 0 ? (
            <span className="ce-muted">No enabled actions</span>
          ) : (
            frame.actions.map((key) => {
              const label = labelOf(key, labels) ?? key;
              const wrong = !!detail && key !== frame.detail;
              return <span key={key} className={`ce-mock-action${wrong ? " is-mismatch" : ""}`}>{`Action · ${label}`}</span>;
            })
          )}
        </div>
      </div>
    </div>
  );
}

/**
 * One paired comparison card in the Chief conversation: the question, a synchronized replay of
 * the two recorded fix traces, the still-frame explanation and the person-only answers. Frames
 * come from the comparison record; no state is invented in the browser.
 */
export function ComparisonCard({ item }: { item: CounterexampleComparisonItem }) {
  const api = useMemo(() => counterexamplesApi(item.projectId), [item.projectId]);
  const read = useAsync(`counterexample:comparison:${item.projectId}:${item.comparisonId}`, (signal) => api.comparison(item.comparisonId, signal), { keep: true });
  const view = read.data;
  const comparison = view?.comparison ?? null;
  const labels = useMemo(() => labelsFor(comparison?.items), [comparison]);
  const surface = useMemo(() => surfaceFor(comparison?.fixture), [comparison?.fixture]);
  const question = comparison?.decision?.question ?? null;
  const hasQuestion = !!comparison && !!comparison.question && !!question && comparison.decision?.outcome === "needed";
  const steps = question ? Math.max(question.first.frames.length, question.second.frames.length) : 0;
  const lastFrame = Math.max(0, steps - 1);
  const defaultFrame = question ? Math.min(Math.max(0, question.difference.index), lastFrame) : 0;
  const reducedMotion = useReducedMotion();
  const [frameIndex, setFrameIndex] = useState(defaultFrame);
  const [touched, setTouched] = useState(false);
  const [playing, setPlaying] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const savedRef = useRef<HTMLDivElement>(null);
  const pendingSavedFocusRef = useRef(false);
  useEffect(() => {
    setFrameIndex(defaultFrame);
    setTouched(false);
    setPlaying(false);
  }, [defaultFrame]);
  useEffect(() => {
    if (!playing || reducedMotion || steps === 0) return;
    if (frameIndex >= lastFrame) {
      setPlaying(false);
      return;
    }
    const timer = setTimeout(() => setFrameIndex((current) => Math.min(current + 1, lastFrame)), PLAY_MS);
    return () => clearTimeout(timer);
  }, [playing, frameIndex, lastFrame, reducedMotion, steps]);
  const stepTo = (next: number) => {
    setTouched(true);
    setPlaying(false);
    setFrameIndex(Math.max(0, Math.min(lastFrame, next)));
  };
  // Before the person moves the timeline, show the first recorded difference immediately.
  const activeFrame = touched ? Math.min(frameIndex, lastFrame) : defaultFrame;
  const decide = async (choice: ComparisonChoice) => {
    if (!view || busy) return;
    setBusy(choice);
    setActionError(null);
    try {
      const next = await api.decideComparison(view.comparison.id, { digest: view.comparison.digest, choice });
      if (next.comparison.state !== "awaitingDecision" && next.comparison.state !== "deferred" && answerCopy(next) !== null) {
        pendingSavedFocusRef.current = true;
      }
      read.setData(next);
    } catch (failure) {
      setActionError(failure instanceof ApiFailure ? failure.message : "Couldn’t save that answer.");
    } finally {
      setBusy(null);
    }
  };
  const title = comparison?.question ?? item.question ?? "Which behavior should apply?";
  const scenarioTitle = comparison?.title ?? item.title ?? "Counterexample comparison";
  const pill = view ? comparisonPill(view) : { tone: "is-idle", label: "Comparing…" };
  const open = comparison ? comparison.state === "awaitingDecision" || comparison.state === "deferred" : false;
  const saved = view ? answerCopy(view) : null;
  useLayoutEffect(() => {
    if (!pendingSavedFocusRef.current || open) return;
    pendingSavedFocusRef.current = false;
    if (!saved) return;
    const active = document.activeElement;
    if (active === null || active === document.body) {
      savedRef.current?.focus({ preventScroll: true });
    }
  }, [open, saved]);
  const caption = question ? describeStep(question, activeFrame, labels) : "";
  const explanation = question ? explainDifference(question, labels) : [];
  const failure = view ? recordedFailure(view, labels) : null;
  return (
    <article className="ce-card ce-compare" aria-label={`Counterexample comparison: ${title}`}>
      <header className="ce-head">
        <span className="ce-kind"><GitCompare size={15} aria-hidden="true" />{hasQuestion ? "Question" : "Comparison"}</span>
        <span className={`ce-pill ${pill.tone}`}>{pill.label}</span>
        {view && view.stale && !open ? <span className="ce-pill is-warn">Needs replay</span> : null}
        {hasQuestion ? <span className="ce-meta">Both fixes pass</span> : null}
        <span className="grow" />
        {comparison ? (
          <span className="ce-meta">{`${scenarioTitle} · ${shortRevision(comparison.revision)}`}</span>
        ) : item.title ? (
          <span className="ce-meta">{item.title}</span>
        ) : null}
      </header>
      <h3 className="ce-title">{title}</h3>
      {hasQuestion && question && comparison ? (
        <p className="ce-lede">{`${comparison.decision?.reason ?? "Both fixes satisfy the rule."} Play both on one timeline.`}</p>
      ) : null}
      {read.status === "loading" && !comparison ? <p className="ce-note" role="status">Checking the recorded comparison…</p> : null}
      {read.status === "error" ? (
        <p className="ce-note" role="alert">Couldn’t refresh this comparison. The card shows what was recorded when it arrived. <Button small tone="quiet" onClick={() => void read.reloadNow()}>Retry</Button></p>
      ) : null}
      {comparison?.state === "running" ? <p className="ce-note" role="status">Comparing the shared base, A, B and A + B through the approved runner…</p> : null}
      {view && view.stale ? (
        <p className="ce-note is-warn">
          {view.staleReason ?? "The evidence changed."}{" "}
          {open
            ? "The old replay stays readable; choosing or accepting both needs a current replay. Decide later and dismiss still record no rule."
            : "The old replay stays readable and is labelled as needing replay."}
        </p>
      ) : null}
      {hasQuestion && question && view ? (
        <>
          <section className="ce-replay ce-pair-replay" aria-label="Paired replay">
            <div className="ce-panes">
              {(["first", "second"] as const).map((side, index) => {
                const trace = side === "first" ? question.first : question.second;
                const frame = trace.frames[activeFrame];
                return (
                  <section key={side} className="ce-pane" aria-label={`Fix ${index + 1}, ${trace.label}`}>
                    <div className="ce-pane-head">
                      <span className="ce-pane-letter">{index + 1}</span>
                      <div><b>{trace.label}</b><small>{`Fix ${index + 1}`}</small></div>
                      <span className="ce-pill is-ok">Valid</span>
                    </div>
                    {frame ? (
                      <div className="ce-stage" role="img" aria-label={describeVisible(frame, labels)}>
                        <VisibleFrameView frame={frame} labels={labels} surface={surface} />
                      </div>
                    ) : (
                      <p className="ce-note">The recorded states end here.</p>
                    )}
                  </section>
                );
              })}
            </div>
            <div
              className="ce-transport"
              role="group"
              aria-label="Replay controls"
              onKeyDown={(event) => {
                if (event.key === "ArrowLeft") {
                  event.preventDefault();
                  stepTo(activeFrame - 1);
                } else if (event.key === "ArrowRight") {
                  event.preventDefault();
                  stepTo(activeFrame + 1);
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
                    setTouched(true);
                    setFrameIndex(0);
                    setPlaying(true);
                  }}
                >
                  {playing ? <Pause size={13} aria-hidden="true" /> : <Play size={13} aria-hidden="true" />}
                  {playing ? "Pause" : "Play both"}
                </Button>
              )}
              <Button small tone="quiet" onClick={() => stepTo(activeFrame - 1)} disabled={activeFrame === 0}>
                <ChevronLeft size={13} aria-hidden="true" />Previous frame
              </Button>
              <Button small tone="quiet" onClick={() => stepTo(activeFrame + 1)} disabled={activeFrame >= lastFrame}>
                Next frame<ChevronRight size={13} aria-hidden="true" />
              </Button>
              <input
                className="ce-range"
                type="range"
                min={0}
                max={lastFrame}
                step={1}
                value={activeFrame}
                aria-label="Replay both fixes"
                aria-valuetext={caption}
                onChange={(event) => stepTo(Number(event.target.value))}
              />
              <span className="ce-meta">{`frame ${activeFrame + 1} of ${steps}`}</span>
            </div>
            <p className="ce-caption" role="status">{caption}</p>
            <details className="ce-text">
              <summary>The replay as text</summary>
              <ol>
                {Array.from({ length: steps }, (_, index) => (
                  <li key={index} className={index === activeFrame ? "is-current" : undefined}>
                    <b>{`Step ${index + 1}`}</b> {describeStep(question, index, labels)}
                  </li>
                ))}
              </ol>
            </details>
          </section>
          <section className="ce-explain" aria-label="The difference in words">
            <h4>The difference in words</h4>
            <p className="ce-meta">A still-frame reading of the replay. Playing the timeline is not required.</p>
            <dl>
              {explanation.map((row) => (
                <div key={row.term}><dt>{row.term}</dt><dd>{row.detail}</dd></div>
              ))}
            </dl>
          </section>
          {open ? (
            <>
              <div className="ce-choices">
                {(["first", "second"] as const).map((side, index) => {
                  const trace = side === "first" ? question.first : question.second;
                  const choice: ComparisonChoice = index === 0 ? "chooseFix1" : "chooseFix2";
                  return (
                    <section key={side} className="ce-choice" aria-label={`Fix ${index + 1}, ${trace.label}`}>
                      <div className="ce-choice-head">
                        <span className="ce-pane-letter">{index + 1}</span>
                        <b>{trace.label}</b>
                        <span className="ce-pill is-ok">Valid</span>
                      </div>
                      <p>{choiceDescription(question, side, labels)}</p>
                      <Button
                        small
                        tone="secondary"
                        aria-label={`Choose ${trace.label} (Fix ${index + 1})`}
                        onClick={() => void decide(choice)}
                        disabled={!view.canChoose || busy !== null}
                      >
                        {busy === choice ? "Saving…" : `Choose ${trace.label}`}
                      </Button>
                    </section>
                  );
                })}
              </div>
              <div className="ce-decisions">
                <Button small tone="secondary" onClick={() => void decide("acceptBoth")} disabled={!view.canAcceptBoth || busy !== null} aria-pressed={comparison?.answer?.choice === "acceptBoth"}>Accept both</Button>
                <Button small tone="quiet" onClick={() => void decide("decideLater")} disabled={!view.canDefer || busy !== null} aria-pressed={comparison?.answer?.choice === "decideLater"}>Decide later</Button>
                <Button small tone="quiet" onClick={() => void decide("dismiss")} disabled={!view.canDismiss || busy !== null}>Dismiss</Button>
                <p className="ce-fine">Choose one to save a rule bots run on later changes. Accept both accepts both fixes on this comparison and saves no rule. Decide later leaves the question open. Dismiss records no rule.</p>
              </div>
            </>
          ) : null}
        </>
      ) : null}
      {comparison && !hasQuestion && comparison.state !== "running" ? (
        <section className="ce-versions" aria-label="Four-version comparison">
          <h4>Four versions on one schedule</h4>
          <ol className="ce-version-list">
            {comparison.versions.map((version) => {
              const summary = versionSummary(version);
              return (
                <li key={version.variant} className="ce-version-row">
                  <span className="ce-version-label">{version.label}</span>
                  <span className={`ce-pill ${summary.tone}`}>{summary.label}</span>
                  <span className="ce-meta">{summary.detail}</span>
                </li>
              );
            })}
          </ol>
          {comparison.classificationReason ? <p className="ce-note">{comparison.classificationReason}</p> : null}
          {failure ? <p className="ce-caption">{failure}</p> : null}
          {comparison.state === "noQuestion" ? <p className="ce-note">No question for you on this comparison. Nothing was saved as a rule.</p> : null}
          {comparison.state === "inconclusive" ? <p className="ce-note is-warn" role="alert">{comparison.error ?? "The four versions could not all be observed; no result was recorded."}</p> : null}
        </section>
      ) : null}
      {saved ? (
        <div ref={savedRef} tabIndex={-1} className="ce-saved" role="status" aria-live="polite">
          <span className={`ce-pill ${saved.tone}`}>{saved.label}</span>
          <p>{saved.text}</p>
        </div>
      ) : null}
      {actionError ? <p className="ce-note is-warn" role="alert">{actionError}</p> : null}
      {comparison ? (
        <div className="ce-evidence">
          <span>{`${scenarioTitle} · ${shortRevision(comparison.revision)}`}</span>
          <span>{hasQuestion ? "both fixes passed" : "four versions recorded"}</span>
          <span>{view ? repeatsOf(view) : "no repeats recorded"}</span>
          <span>{fixtureName(comparison.fixture)}</span>
          <span>{comparison.runner ? `${comparison.runner.name} ${comparison.runner.version}` : "runner unavailable"}</span>
        </div>
      ) : null}
    </article>
  );
}
