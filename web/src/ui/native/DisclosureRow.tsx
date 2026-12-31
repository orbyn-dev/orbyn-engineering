import { ChevronRight } from "lucide-react";
import { useId, useLayoutEffect, useRef, useState, type JSX, type ReactNode } from "react";

export interface DisclosureRowProps {
  title: ReactNode;
  count?: number | string;
  meta?: ReactNode;
  action?: ReactNode;
  open?: boolean;
  defaultOpen?: boolean;
  onOpenChange?: (open: boolean) => void;
  children?: ReactNode;
  className?: string;
}

export function DisclosureRow({
  title,
  count,
  meta,
  action,
  open: controlledOpen,
  defaultOpen = false,
  onOpenChange,
  children,
  className,
}: DisclosureRowProps): JSX.Element {
  const [uncontrolledOpen, setUncontrolledOpen] = useState(defaultOpen);
  const isControlled = controlledOpen !== undefined;
  const isOpen = isControlled ? controlledOpen : uncontrolledOpen;

  const triggerId = useId();
  const panelId = useId();
  const triggerRef = useRef<HTMLButtonElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const panelEl = panelRef.current;
    if (!panelEl) return;
    if (!isOpen && panelEl.contains(document.activeElement)) {
      triggerRef.current?.focus();
    }
    panelEl.toggleAttribute("inert", !isOpen);
  }, [isOpen]);

  const toggle = () => {
    const next = !isOpen;
    if (!isControlled) setUncontrolledOpen(next);
    onOpenChange?.(next);
  };

  return (
    <div
      className={className ? `native-disclosure ${className}` : "native-disclosure"}
      data-open={isOpen ? "true" : "false"}
    >
      <div className="native-disclosure-head">
        <button
          ref={triggerRef}
          id={triggerId}
          type="button"
          className="native-disclosure-trigger"
          aria-expanded={isOpen}
          aria-controls={panelId}
          onClick={toggle}
        >
          <span
            className="native-disclosure-chevron"
            data-open={isOpen ? "true" : "false"}
            aria-hidden="true"
          >
            <ChevronRight size={14} />
          </span>
          <span className="native-disclosure-title">{title}</span>
          {count !== undefined && (
            <span className="native-disclosure-count">{count}</span>
          )}
          {meta !== undefined && (
            <span className="native-disclosure-meta">{meta}</span>
          )}
        </button>
        {action !== undefined && (
          <div className="native-disclosure-action">{action}</div>
        )}
      </div>
      <div
        ref={panelRef}
        id={panelId}
        role="region"
        aria-labelledby={triggerId}
        aria-hidden={!isOpen}
        data-open={isOpen ? "true" : "false"}
        className="native-disclosure-panel"
      >
        <div className="native-disclosure-inner">
          <div className="native-disclosure-body">{children}</div>
        </div>
      </div>
    </div>
  );
}
