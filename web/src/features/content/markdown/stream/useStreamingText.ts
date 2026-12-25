import { useEffect, useRef, useState } from "react";

/** Limit repeated parsing of a growing final block. Never delay completion,
 * replacements, or small messages. The timer reads the newest committed text. */
export function useStreamingText(text: string, streaming: boolean) {
  const [shown, setShown] = useState(text);
  const latest = useRef(text);
  const waiting = streaming && text.length >= 2048 && text !== shown && text.startsWith(shown);
  useEffect(() => {
    latest.current = text;
    if (!waiting) setShown(text);
  }, [text, waiting]);
  useEffect(() => {
    if (!waiting) return;
    const timer = setTimeout(() => setShown(latest.current), 80);
    return () => clearTimeout(timer);
  }, [waiting, shown]);
  return waiting ? shown : text;
}
