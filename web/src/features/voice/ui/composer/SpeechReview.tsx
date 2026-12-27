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
  useLayoutEffect(() => {
    const controls = section.current;
    const composer = field.current;
    return () => {
      if (controls?.contains(document.activeElement)) composer?.focus();
    };
  }, [field]);
  const [compare, setCompare] = useState(false);
  const [copyStatus, setCopyStatus] = useState("");
  const copy = async () => {
    try {
      if (!suggestion) return;
      await navigator.clipboard.writeText(suggestion);
      setCopyStatus("Copied");
    } catch {
      setCopyStatus("Select the suggestion to copy it.");
    }
  };
  return (
    <section ref={section} className="speech-review" aria-label="Smart Dictation">
      <div>
        <strong>Smart Dictation</strong>
        <button className="speech-review-link" type="button" onClick={() => navigate({ name: "plugins", plugin: "streaming_voice" })}>Settings</button>
      </div>
      {compare && <div className="speech-review-note"><small>Original</small><p>{original}</p></div>}
      {phase === "conflict" && <div className="speech-review-note"><small>{messages.conflict}</small><p>{suggestion}</p></div>}
      <div className="speech-review-status" aria-live="polite">
        {phase === "conflict" ? copyStatus : phase !== "review" && <span aria-hidden="true">{messages[phase]}</span>}
      </div>
      <div>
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
