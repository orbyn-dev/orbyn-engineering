import { ChevronDown, ChevronRight } from "lucide-react";
import "../../styles/detailsCard.css";
import type { ReactNode } from "react";

/** The still grey bar a row shows in the value position while its data loads. */
export function ValueSkeleton({ width }: { width: number }) {
  return <span className="sk" style={{ width }} aria-hidden />;
}

/**
 * One row of the thread details card: icon, label and a right-aligned value with an optional
 * quiet line under it. A row with an action is a button in the tab order; `extra` sits beside it.
 */
export function DRow({
  icon,
  label,
  value,
  sub,
  subLines,
  subWrap,
  onClick,
  disabled,
  loading,
  reserveSub,
  waited,
  skeleton = 80,
  action,
  expanded,
  chevron,
  extra,
  title,
  ariaLabel,
  children,
}: {
  icon: ReactNode;
  label: string;
  value?: ReactNode;
  sub?: ReactNode;
  /** Several quiet lines under the value, such as one address each. */
  subLines?: ReactNode[];
  /** The quiet line is a sentence the person must read whole: it wraps (up to 3 lines) and carries the full text as its title. */
  subWrap?: boolean;
  onClick?(): void;
  disabled?: boolean;
  /** Still waiting for data; nothing shows for the first 400 ms, then a still bar. */
  loading?: boolean;
  /** Keep controls below this row in place as its value and optional caption arrive. */
  reserveSub?: boolean;
  waited?: boolean;
  skeleton?: number;
  /** The shortcut or hint on an action row, which reads in mono. */
  action?: boolean;
  expanded?: boolean;
  /** The row opens something elsewhere, such as a tab or a page: a right chevron, as an expandable row shows while closed. */
  chevron?: boolean;
  extra?: ReactNode;
  title?: string;
  /** The row's name when its pieces read run together. */
  ariaLabel?: string;
  children?: ReactNode;
}) {
  const head = (
    <>
      {icon}
      <span className="dl">{label}</span>
    </>
  );
  const valueBlock = (
    <span className="dv" style={reserveSub ? { minHeight: "2lh", justifyContent: "center" } : undefined}>
      {loading ? (waited ? <ValueSkeleton width={skeleton} /> : null) : <span className="row1">{typeof value === "string" ? <span title={value}>{value}</span> : value}</span>}
      {!loading && sub ? subWrap ? <small className="wrap" title={typeof sub === "string" ? sub : undefined}>{sub}</small> : <small>{sub}</small> : null}
      {!loading && subLines ? subLines.map((line, at) => <small key={at}>{line}</small>) : null}
    </span>
  );
  const chevronIcon =
    expanded === undefined ? (chevron ? <ChevronRight size={14} aria-hidden /> : null) : expanded ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />;
  return (
    <>
      <div className={`drow${action ? " act" : ""}`} aria-busy={loading || undefined}>
        {onClick ? (
          <button type="button" className="dmain" title={title} aria-label={ariaLabel} disabled={disabled} aria-expanded={expanded} onClick={onClick}>
            {head}
            {valueBlock}
            {chevronIcon}
          </button>
        ) : extra ? (
          <div className="dmain dmain-wrap" title={title}>
            <span className="dhead">{head}</span>
            <span className="dtail">
              {valueBlock}
              {extra}
              {chevronIcon}
            </span>
          </div>
        ) : (
          <div className="dmain" title={title}>
            {head}
            {valueBlock}
            {chevronIcon}
          </div>
        )}
        {onClick ? extra : null}
      </div>
      {children}
    </>
  );
}
