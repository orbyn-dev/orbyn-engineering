import { useLayoutEffect, useRef, useState, type RefObject } from "react";
import { navigate } from "../../../../product/state/route";
import "./speechReview.css";

export type ReviewPhase = "pending" | "original" | "review" | "conflict" | "timeout" | "unavailable";

const messages: Record<ReviewPhase, string> = {
  pending: "Correcting draft…",
  original: "Original restored.",
  timeout: "Correction timed out. Your original text is here.",
  unavailable: "Correction unavailable. Your original text is here.",
  review: "Smart Dictation · Undo correction",
  conflict: "Draft changed · Suggestion",
};

export function SpeechStatus({ phase }: { phase?: ReviewPhase }) {
  return <span role="status" aria-live="polite" aria-atomic="true" className="sr-only">
    {phase && messages[phase]}
  </span>;
}

interface Props {
  field: RefObject<HTMLTextAreaElement | null>;
  phase: ReviewPhase;
  original: string;
  suggestion?: string;
  act: (action: "undo" | "discard" | "stop" | "dismiss" | "retry") => void;
}

export function SpeechReview({ phase, original, suggestion, act, field }: Props) {
  const section = useRef<HTMLElement>(null);
  const actions = useRef<HTMLDivElement>(null);
  const previousPhase = useRef(phase);
  const hadFocusRef = useRef(false);
  const copyTokenRef = useRef(0);
  const [tracked, setTracked] = useState({ phase, suggestion });
  const [compare, setCompare] = useState(false);
  const [copyStatus, setCopyStatus] = useState("");
  if (tracked.phase !== phase || tracked.suggestion !== suggestion) {
    setTracked({ phase, suggestion });
    if (tracked.phase !== phase) setCompare(false);
    setCopyStatus("");
  }
  useLayoutEffect(() => {
    const controls = section.current;
    const composer = field.current;
    return () => {
      if (controls?.contains(document.activeElement)) composer?.focus();
    };
  }, [field]);
  useLayoutEffect(() => {
    copyTokenRef.current += 1;
    return () => {
      copyTokenRef.current += 1;
    };
  }, [phase, suggestion]);
  useLayoutEffect(() => {
    if (previousPhase.current === phase) return;
    previousPhase.current = phase;
    const controls = section.current;
    const active = document.activeElement;
    if (
      active instanceof HTMLElement &&
      active.isConnected &&
      controls?.contains(active) &&
      !(active as HTMLButtonElement).disabled
    ) {
      return;
    }
    if (!hadFocusRef.current) return;
    if (active !== null && active !== document.body && active !== document.documentElement) {
      hadFocusRef.current = false;
      return;
    }
    const target =
      actions.current?.querySelector<HTMLButtonElement>("button:not(:disabled)") ??
      controls?.querySelector<HTMLButtonElement>("button:not(:disabled)");
    if (target) target.focus();
    else hadFocusRef.current = false;
  }, [phase]);
  const copy = async () => {
    const token = ++copyTokenRef.current;
    try {
      if (!suggestion) return;
      await navigator.clipboard.writeText(suggestion);
      if (copyTokenRef.current === token) setCopyStatus("Copied");
    } catch {
      if (copyTokenRef.current === token) setCopyStatus("Select the suggestion to copy it.");
    }
  };
  return (
    <section
      ref={section}
      className="speech-review"
      aria-label="Smart Dictation"
      onFocus={() => { hadFocusRef.current = true; }}
      onBlur={event => {
        if (!section.current?.contains(event.relatedTarget as Node | null)) {
          hadFocusRef.current = false;
        }
      }}
    >
      <div>
        <strong>Smart Dictation</strong>
        <button className="speech-review-link" type="button" onClick={() => navigate({ name: "plugins", plugin: "streaming_voice" })}>Settings</button>
      </div>
      {phase === "review" && compare && <div className="speech-review-note"><small>Original</small><p>{original}</p></div>}
      {phase === "conflict" && <div className="speech-review-note"><small>{messages.conflict}</small><p>{suggestion}</p></div>}
      <div className="speech-review-status" aria-live="polite">
        {phase === "conflict" ? copyStatus : phase !== "review" && <span aria-hidden="true">{messages[phase]}</span>}
      </div>
      <div ref={actions}>
        {phase === "pending" && <button type="button" onClick={() => act("stop")}>Stop correction</button>}
        {phase === "review" && <>
          <button type="button" aria-expanded={compare} onClick={() => setCompare(!compare)}>{compare ? "Hide original" : "Compare"}</button>
          <button type="button" onClick={() => act("undo")}>Undo correction</button>
        </>}
        {(phase === "timeout" || phase === "unavailable") && <button type="button" onClick={() => act("retry")}>Try again</button>}
        {phase === "conflict" ? <>
          <button type="button" onClick={() => void copy()}>Copy suggestion</button>
          <button className="speech-review-link" type="button" onClick={() => act("dismiss")}>Dismiss</button>
        </> : <button className="speech-review-link" type="button" onClick={() => act("discard")}>Discard</button>}
      </div>
    </section>
  );
}
