import { useState, type FocusEvent, type KeyboardEvent } from "react";
import type { Project } from "../../../../api/types";
import type { EscapeLog } from "../../../../generated/EscapeLog";
import type { AsyncState } from "../../../../lib/useAsync";
import { useRoute } from "../../../../product/state/route";
import { tabKeys } from "../../../../ui/tabKeys";
import { CoverageLink } from "../../capacity/live/CoverageLink";
import { useCrewHref } from "../../shared/nav";
import { Ic } from "../../shared/parts";
import { count } from "./model";
import { ProjectChip } from "./parts";

type Read = AsyncState<EscapeLog>;

/** The log's own width: the page alone (`full`), the same page in a 640 px window, or the 320 px side panel. */
export type LogVariant = "full" | "window" | "panel";

/** The tab selected in the strip: the log, the possible list or the report page. */
export type LogTab = "all" | "possible" | "report";

/**
 * The way back above the title where the page has no breadcrumb (the 640 px window and the 320 px panel; Crew Designs v371).
 * It returns to Settings › Crew, whose rows open the Crew pages. It only navigates.
 */
function BackToReview() {
  const href = useCrewHref();
  return (
    <div style={{ display: "flex" }}>
      <a
        className="cx-t10r"
        href={href({ page: "crew" })}
        style={{ marginLeft: "0", whiteSpace: "nowrap", display: "inline-flex", alignItems: "center", gap: "2px", color: "inherit" }}
      >
        <Ic n="left" sm />
        <span style={{ textDecoration: "underline", textUnderlineOffset: "2px" }}>Back to Review</span>
      </a>
    </div>
  );
}

/**
 * The count on the Possible tab, from the same read as the log's Possible tile: the number in full with its thousands separator,
 * an ellipsis read out as a status while the log is read, and a dash read out as "can’t read" when it can’t be. A count that was
 * never measured is never drawn as 0, and it is never added to the confirmed count.
 */
function PossibleCount({ read }: { read: Read }) {
  const mark = { marginLeft: "3px", fontWeight: 400, fontVariantNumeric: "tabular-nums" } as const;
  if (read.status === "loading")
    return (
      <b role="status" style={mark}>
        <b aria-hidden="true" style={{ fontWeight: 400 }}>…</b>
        <b className="sr-only">reading</b>
      </b>
    );
  if (read.status === "error")
    return (
      <b style={mark}>
        <b aria-hidden="true" style={{ fontWeight: 400 }}>–</b>
        <b className="sr-only">can’t read</b>
      </b>
    );
  return <b style={mark}>{count(read.data.possible)}</b>;
}

const LOG_TAB_ORDER: readonly LogTab[] = ["all", "possible", "report"];

/** The three views under the header of the escape pages: every escape, the possible ones waiting for a decision, and the report. Each opens its page for the project shown. */
export function LogTabs({ project, tab, read }: { project: string; tab: LogTab; read?: Read }) {
  const href = useCrewHref();
  const [focusState, setFocusState] = useState<{ forTab: LogTab; focused: LogTab } | null>(null);
  const focused = focusState && focusState.forTab === tab ? focusState.focused : tab;

  const handleKeyDown = (event: KeyboardEvent<HTMLSpanElement>) => {
    if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    tabKeys(event, (index) => {
      const next = LOG_TAB_ORDER[index];
      if (next) setFocusState({ forTab: tab, focused: next });
    });
  };

  const handleFocus = (event: FocusEvent<HTMLSpanElement>) => {
    const tabs = [...event.currentTarget.querySelectorAll<HTMLElement>('[role="tab"]')];
    const target = event.target instanceof Element ? event.target.closest<HTMLElement>('[role="tab"]') : null;
    const next = target ? LOG_TAB_ORDER[tabs.indexOf(target)] : undefined;
    if (next) setFocusState({ forTab: tab, focused: next });
  };

  const handleBlur = (event: FocusEvent<HTMLSpanElement>) => {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
      setFocusState(null);
    }
  };

  return (
    <div style={{ display: "flex" }}>
      <span className="cx-cwseg" role="tablist" aria-label="Escape log views" onKeyDown={handleKeyDown} onFocus={handleFocus} onBlur={handleBlur}>
        <a role="tab" aria-selected={tab === "all"} tabIndex={focused === "all" ? 0 : -1} className={tab === "all" ? "cx-on" : ""} href={href({ page: "escapes", project })}>
          All escapes
        </a>
        <a role="tab" aria-selected={tab === "possible"} tabIndex={focused === "possible" ? 0 : -1} className={tab === "possible" ? "cx-on" : ""} href={href({ page: "possible", project })}>
          Possible
          {read ? (
            <>
              {" "}
              <PossibleCount read={read} />
            </>
          ) : null}
        </a>
        <a role="tab" aria-selected={tab === "report"} tabIndex={focused === "report" ? 0 : -1} className={tab === "report" ? "cx-on" : ""} href={href({ page: "escape-dashboard", project })}>
          Report
        </a>
      </span>
    </div>
  );
}

/** The 320 px side panel's own title row. Open in Crew only navigates. */
export function PanelHead({ onOpen }: { onOpen(): void }) {
  return (
    <div className="cx-phd2">
      <b>Crew</b>
      <span className="cx-cwpv">Preview</span>
      <span className="cx-pha">
        <button type="button" className="cx-ghost" style={{ height: "24px", fontSize: "12px", padding: "0 9px" }} onClick={onOpen}>Open in Crew</button>
      </span>
    </div>
  );
}

/**
 * The header both escape pages share (Crew Designs v87, the Settings link and the tab strip): the title, the links (Coverage
 * where the page has one, then Settings), the project, the window and, under them, the tab strip. `log` is the log read: its window
 * names the stored window, and its Possible count is the tab's. The window is the stored one, so the header names it and offers no
 * window of its own. Every link and tab opens a page and sends nothing.
 */
export function LogHead({
  variant,
  project,
  name,
  projects,
  onPick,
  read,
  tab,
  coverage,
}: {
  variant: LogVariant;
  project: string;
  name: string;
  projects: readonly Project[];
  onPick(id: string): void;
  read: Read;
  tab: LogTab;
  /** The Coverage link sits on the log only. */
  coverage: boolean;
}) {
  const route = useRoute();
  const log = read.status === "ready" ? read.data : null;
  // The links sit before the project chip, so neither moves when the window picker changes.
  const links = coverage ? <CoverageLink project={project} from="escapes" /> : null;
  const chip = <ProjectChip name={name} projects={projects} current={project} onPick={onPick} />;
  const windowSeg = log ? <span className="cx-cwseg"><span className="cx-on">Last {log.window_days} days</span></span> : null;
  return (
    <>
      {variant === "full" || route.name === "settings" ? null : <BackToReview />}
      <div className="cx-t10hd">
        <b data-escape-heading="head" tabIndex={-1} style={variant === "panel" ? { fontSize: "13px" } : undefined}>Escape log</b>
        <span className="cx-rtag cx-lo">This device only</span>
        {variant === "full" ? (
          <span className="cx-t10sp">
            {links}
            {chip}
            {windowSeg}
          </span>
        ) : null}
      </div>
      {variant === "panel" && links ? <div style={{ display: "flex", gap: "12px", flexWrap: "wrap" }}>{links}</div> : null}
      {variant === "window" ? (
        <div style={{ display: "flex", gap: "6px", flexWrap: "wrap", alignItems: "center" }}>
          {links}
          {chip}
          {windowSeg}
        </div>
      ) : null}
      <LogTabs project={project} tab={tab} read={read} />
    </>
  );
}
