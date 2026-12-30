import { useEffect, useId, useLayoutEffect, useRef, type ButtonHTMLAttributes, type ReactNode } from "react";
import { useOpenState } from "./openState";

const DURATION_MS = 200;

/**
 * A 200 ms grid-row disclosure (`grid-template-rows: 0fr -> 1fr`). Native
 * <details> can't animate on WebKit, which the desktop shell uses. The content
 * stays mounted while closed, so its state and scroll survive.
 */
export function Collapsible({
  summary,
  children,
  className,
  summaryClassName,
  panelClassName,
  defaultOpen = false,
  persistId,
  open: controlled,
  onOpenChange,
  summaryProps,
  ...rest
}: {
  summary: ReactNode;
  children: ReactNode;
  className?: string;
  summaryClassName?: string;
  panelClassName?: string;
  defaultOpen?: boolean;
  /** Remembers the open state under this id, per row and thread, while its row is out of the page. */
  persistId?: string;
  open?: boolean;
  onOpenChange?(open: boolean): void;
  /** Extra handlers or attributes for the summary button. */
  summaryProps?: Omit<ButtonHTMLAttributes<HTMLButtonElement>, "className" | "type" | "onClick" | "aria-expanded" | "aria-controls">;
  "data-live"?: boolean;
}) {
  const [internal, setInternal] = useOpenState(persistId ?? null, defaultOpen);
  const open = controlled ?? internal;
  const panelId = useId();
  const panel = useRef<HTMLDivElement>(null);
  const summaryRef = useRef<HTMLButtonElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const first = useRef(true);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const frame = useRef<number | undefined>(undefined);
  const onOpenChangeRef = useRef(onOpenChange);
  onOpenChangeRef.current = onOpenChange;

  useLayoutEffect(() => {
    const element = panel.current;
    if (!element) return;
    if (first.current) {
      first.current = false;
      element.hidden = !open;
      element.toggleAttribute("inert", !open);
      return;
    }
    clearTimeout(timer.current);
    if (frame.current !== undefined) cancelAnimationFrame(frame.current);
    if (open) {
      element.toggleAttribute("inert", false);
      element.hidden = false;
      element.setAttribute("data-collapsed", "");
      void getComputedStyle(element).gridTemplateRows;
      frame.current = requestAnimationFrame(() => {
        frame.current = undefined;
        element.removeAttribute("data-collapsed");
      });
      return;
    }
    // Move focus out of the body before marking it inert so collapse never drops focus to document.body.
    if (element.contains(document.activeElement)) {
      summaryRef.current?.focus();
    }
    element.toggleAttribute("inert", true);
    element.setAttribute("data-collapsed", "");
    const raw = getComputedStyle(element).transitionDuration;
    const parsed = Number.parseFloat(raw);
    const reduced = typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (reduced && (!Number.isFinite(parsed) || parsed === 0)) {
      element.removeAttribute("data-collapsed");
      element.hidden = true;
      return;
    }
    const ms = Number.isFinite(parsed) && parsed > 0 ? parsed * 1000 : DURATION_MS;
    timer.current = setTimeout(() => {
      element.removeAttribute("data-collapsed");
      element.hidden = true;
    }, ms);
  }, [open]);

  useEffect(() => () => {
    clearTimeout(timer.current);
    if (frame.current !== undefined) cancelAnimationFrame(frame.current);
  }, []);

  useEffect(() => {
    const element = root.current;
    const reveal = () => { setInternal(true); onOpenChangeRef.current?.(true); };
    element?.addEventListener("reveal-setting", reveal);
    return () => element?.removeEventListener("reveal-setting", reveal);
  }, [setInternal]);

  return (
    <div ref={root} className={className} {...rest}>
      <button
        {...summaryProps}
        ref={summaryRef}
        type="button"
        className={summaryClassName}
        aria-expanded={open}
        aria-controls={panelId}
        onClick={() => {
          setInternal(!open);
          onOpenChange?.(!open);
        }}
      >
        {summary}
      </button>
      <div ref={panel} id={panelId} className={`collapsible-panel ${panelClassName ?? ""}`}>
        <div className="collapsible-panel-inner">{children}</div>
      </div>
    </div>
  );
}
