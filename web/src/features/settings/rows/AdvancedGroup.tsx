import { ChevronRight } from "lucide-react";
import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import "./advancedGroup.css";

/** Collapsible disclosure group that keeps children mounted in the DOM so settings search and deep-links can reveal them. */
export function AdvancedGroup({
  id,
  label = "Advanced",
  summary,
  defaultOpen = false,
  openSignal,
  children,
}: {
  id?: string;
  label?: string;
  summary?: string;
  defaultOpen?: boolean;
  /** Changing this value while `defaultOpen` is true re-expands the disclosure (e.g. deep-linking to another tab). */
  openSignal?: string | number | null;
  children: ReactNode;
}) {
  const bodyId = useId();
  const summaryId = useId();
  const [open, setOpen] = useState(defaultOpen);
  const rootRef = useRef<HTMLElement | null>(null);
  const lastSignal = useRef(openSignal);

  useEffect(() => {
    if (defaultOpen) setOpen(true);
  }, [defaultOpen]);

  useEffect(() => {
    if (openSignal !== lastSignal.current) {
      lastSignal.current = openSignal;
      if (defaultOpen) setOpen(true);
    }
  }, [openSignal, defaultOpen]);

  useEffect(() => {
    const node = rootRef.current;
    if (!node) return;
    const onReveal = () => setOpen(true);
    node.addEventListener("reveal-setting", onReveal);
    return () => node.removeEventListener("reveal-setting", onReveal);
  }, []);

  return (
    <section ref={rootRef} className="set-adv" id={id} tabIndex={-1}>
      <button
        type="button"
        className="set-adv-toggle"
        aria-label={label}
        aria-describedby={summary ? summaryId : undefined}
        aria-expanded={open}
        aria-controls={bodyId}
        onClick={() => setOpen((was) => !was)}
      >
        <ChevronRight size={14} aria-hidden className="set-adv-chevron" data-open={open || undefined} />
        <span className="set-adv-label">{label}</span>
        {summary ? <span id={summaryId} className="set-adv-summary">{summary}</span> : null}
      </button>
      <div id={bodyId} className="set-adv-body" hidden={!open}>
        {children}
      </div>
    </section>
  );
}
