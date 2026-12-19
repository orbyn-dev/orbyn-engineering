import { useEffect, useLayoutEffect, useRef, useState, type JSX } from "react";
import type { CrewReviewConsentChoice } from "../../../../generated/CrewReviewConsentChoice";
import type { FlowReviewConsent } from "../../../../generated/FlowReviewConsent";
import { ApiFailure } from "../../../../api/client";
import { useConnection } from "../../../../product/state/connection";
import { Button } from "../../../../ui/controls";
import { flowApi } from "./api";
import { shortCommit } from "./model";
import "./flow-live.css";

type ConsentWrite =
  | { key: string; phase: "busy"; choice: CrewReviewConsentChoice }
  | { key: string; phase: "done"; choice: CrewReviewConsentChoice; started: boolean }
  | { key: string; phase: "failed"; message: string };

export const consentKey = (c: FlowReviewConsent): string =>
  [c.task, c.id, c.lane, c.round, c.commit].join("|");

function laneTitle(lane: string): string {
  const clean = lane.trim().replaceAll("_", " ");
  return clean ? clean.charAt(0).toUpperCase() + clean.slice(1) : "Review";
}

function errorMessageOf(error: unknown): string {
  if (error instanceof ApiFailure && error.message.trim()) return error.message;
  if (error instanceof Error && error.message.trim()) return error.message;
  return "Couldn’t send your choice. Try again.";
}

function doneStatus(choice: CrewReviewConsentChoice, started: boolean): string {
  if (choice === "wait") return "Waiting for another engine.";
  if (!started) return "Allowed once, but the review could not start. It needs you.";
  return "Allowed once. Starting review.";
}

/** Pending same-engine review consent prompt (`state === "waiting"`). */
export function ReviewConsent({ consent, onChanged }: { consent: FlowReviewConsent; onChanged(): void }): JSX.Element | null {
  const key = consentKey(consent);
  const remote = useConnection((state) => state.remote);
  const [write, setWrite] = useState<ConsentWrite | null>(null);
  const submittingKey = useRef<string | null>(null);
  const mounted = useRef(true);
  const liveKey = useRef(key);

  useLayoutEffect(() => {
    liveKey.current = key;
  }, [key]);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  if (consent.state !== "waiting") return null;

  const current = write?.key === key ? write : null;
  const busy = current?.phase === "busy";
  const done = current?.phase === "done";
  const canClick = !remote && consent.can_answer && !busy && !done;
  const remoteWhy = remote ? "Not available from another computer" : undefined;
  const engineLabel = consent.engine.trim() || "the author’s engine";
  const runtimeLabel = [consent.engine.trim(), consent.model.trim()].filter(Boolean).join(" · ");
  const commitShort = shortCommit(consent.commit.trim());
  const meta = [runtimeLabel, consent.round > 0 ? `Round ${consent.round}` : "", commitShort ? `Commit ${commitShort}` : ""]
    .filter(Boolean)
    .join(" · ");

  const submit = async (choice: CrewReviewConsentChoice) => {
    if (remote || !consent.can_answer || consent.state !== "waiting" || submittingKey.current === key || done) return;
    submittingKey.current = key;
    setWrite({ key, phase: "busy", choice });
    try {
      const receipt = await flowApi.consent(consent.task, { request: consent.id, choice });
      if ((receipt.subject && receipt.subject !== consent.task) || (receipt.request && receipt.request !== consent.id)) {
        throw new Error("The review answer belongs to another request.");
      }
      if (!mounted.current || liveKey.current !== key) return;
      setWrite({ key, phase: "done", choice, started: Boolean(receipt.started) });
      onChanged();
    } catch (error) {
      if (!mounted.current || liveKey.current !== key) return;
      setWrite({ key, phase: "failed", message: errorMessageOf(error) });
    } finally {
      if (submittingKey.current === key) submittingKey.current = null;
    }
  };

  return (
    <li className="fv-consent-card">
      <div className="fv-consent-head">
        <strong className="fv-consent-title">{laneTitle(consent.lane)} review</strong>
        <span className="fv-consent-pill">Waiting on you</span>
      </div>
      <p className="fv-consent-copy">
        No separate engine is available for this review. Allow {engineLabel} to run it once on the same engine as the author, or wait for another engine.
      </p>
      {meta ? <p className="fv-consent-meta">{meta}</p> : null}
      {remote ? (
        <p className="fv-consent-note">Not available from another computer.</p>
      ) : !consent.can_answer ? (
        <p className="fv-consent-note">Waiting for the task to be ready before answering.</p>
      ) : null}
      {current?.phase === "failed" ? (
        <p className="fv-consent-error" role="alert">
          {current.message}
        </p>
      ) : null}
      {current?.phase === "done" ? (
        <p className="fv-consent-status" role="status">
          {doneStatus(current.choice, current.started)}
        </p>
      ) : null}
      <div className="fv-consent-actions">
        <Button tone="primary" small busy={busy && current.choice === "once"} disabled={!canClick} title={remoteWhy} aria-description={remoteWhy} onClick={() => void submit("once")}>
          Allow once
        </Button>
        <Button tone="secondary" small busy={busy && current.choice === "wait"} disabled={!canClick} title={remoteWhy} aria-description={remoteWhy} onClick={() => void submit("wait")}>
          Wait
        </Button>
      </div>
    </li>
  );
}

/** Renders pending review consent prompts (`state === "waiting"`) for a Flow task detail view. */
export function ReviewConsents({ consents, onChanged }: { consents?: readonly FlowReviewConsent[] | null; onChanged(): void }): JSX.Element | null {
  const pending = (consents ?? []).filter((consent) => consent.state === "waiting");
  if (pending.length === 0) return null;

  return (
    <section className="ch-drawer-section" aria-label="Review consent">
      <h3 className="ch-drawer-label">Review approval</h3>
      <ul className="fv-consent-list">
        {pending.map((consent) => (
          <ReviewConsent key={consentKey(consent)} consent={consent} onChanged={onChanged} />
        ))}
      </ul>
    </section>
  );
}
