import { useState } from "react";
import { navigate } from "../../../../product/state/route";
import "./speechReview.css";

export type ReviewPhase = "pending" | "original" | "review" | "conflict" | "timeout" | "unavailable";

interface Props {
  phase: ReviewPhase;
  original: string;
  suggestion?: string;
  act: (action: "undo" | "discard" | "stop" | "dismiss" | "retry") => void;
}

export function SpeechReview({ phase, original, suggestion, act }: Props) {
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
    <section className="speech-review" aria-label="Smart Dictation">
      <div>
        <strong>Smart Dictation</strong>
        <button className="speech-review-link" type="button" onClick={() => navigate({ name: "plugins", plugin: "streaming_voice" })}>Settings</button>
      </div>
      {compare && <div className="speech-review-note"><small>Original</small><p>{original}</p></div>}
      {phase === "conflict" && <div className="speech-review-note"><small>Draft changed · Suggestion</small><p>{suggestion}</p></div>}
      <div role="status">
        {phase === "pending" && "Correcting draft…"}
        {phase === "original" && "Original restored."}
        {phase === "timeout" && "Correction timed out. Your original text is here."}
        {phase === "unavailable" && "Correction unavailable. Your original text is here."}
        {copyStatus}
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
