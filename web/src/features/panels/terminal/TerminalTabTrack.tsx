import { Check, SquareTerminal, X } from "lucide-react";
import { useLayoutEffect, useRef, useState, type KeyboardEvent, type MouseEvent } from "react";
import type { TerminalInfo } from "../../../api/types";

const MAIN = "main";

/** What a terminal's tab marks: a spinner while a script runs, a check or a red cross once it has ended. */
function Marker({ terminal }: { terminal: TerminalInfo }) {
  if (terminal.id === MAIN) return null;
  if (terminal.alive) return terminal.script ? <i className="spin" aria-label="Working" /> : null;
  if (terminal.exit_code === 0) return <Check size={12} aria-label="Finished" />;
  return <X size={12} className="term-failed" aria-label="Failed" />;
}

function TerminalTabIcon({ waiting }: { waiting: boolean }) {
  return (
    <span className="terminal-tab-icon" aria-hidden>
      <SquareTerminal size={14} />
      {waiting ? <span className="status-dot tone-warn ptab-attn" /> : null}
    </span>
  );
}

/** The track clips offscreen icons. Point toward each hidden alert in the
 * existing strip padding, without placing a control over a terminal. */
function markWaitingEdges(track: HTMLElement) {
  const frame = track.parentElement;
  const bounds = track.getBoundingClientRect();
  let left = false;
  let right = false;
  for (const dot of track.querySelectorAll(".ptab-attn")) {
    const rect = dot.getBoundingClientRect();
    left ||= rect.left < bounds.left;
    right ||= rect.right > bounds.right;
  }
  frame?.toggleAttribute("data-waiting-left", left);
  frame?.toggleAttribute("data-waiting-right", right);
}

/** The tab track scrolls independently of the fixed drawer controls. */
export function TerminalTabTrack({
  groups, showMain, mainGroup, current, waiting, select, hideMain, endTab, onTabMenu, onTabKey,
}: {
  groups: TerminalInfo[][];
  showMain: boolean;
  mainGroup: TerminalInfo[];
  current: string | null;
  waiting: ReadonlySet<string>;
  select(group: string): void;
  hideMain(): void;
  endTab(group: TerminalInfo[]): void;
  onTabMenu(event: MouseEvent, group: TerminalInfo[]): void;
  onTabKey(event: KeyboardEvent, group: TerminalInfo[]): void;
}) {
  const [tip, setTip] = useState<string | null>(null);
  const tabTrack = useRef<HTMLDivElement>(null);
  // Only move the tab strip. Scrolling an ancestor here can move the conversation.
  useLayoutEffect(() => {
    const track = tabTrack.current;
    const selected = track?.querySelector<HTMLElement>(".ptab[data-selected]");
    if (!track || !selected) return;
    const revealTab = () => {
      const bounds = track.getBoundingClientRect();
      // Closing a tab restores focus to its neighbour, which may be inactive.
      const target = track.querySelector<HTMLElement>(".ptab:focus-within") ?? selected;
      const tab = target.getBoundingClientRect();
      if (tab.left < bounds.left) track.scrollLeft += tab.left - bounds.left;
      else if (tab.right > bounds.right) track.scrollLeft += tab.right - bounds.right;
    };
    revealTab();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(revealTab);
    observer.observe(track);
    observer.observe(selected);
    return () => observer.disconnect();
  }, [current, groups.length, showMain]);
  useLayoutEffect(() => {
    const track = tabTrack.current;
    if (!track) return;
    const update = () => markWaitingEdges(track);
    update();
    if (waiting.size === 0 || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(update);
    observer.observe(track);
    return () => observer.disconnect();
  }, [waiting, current, groups.length, showMain]);
  const handleKey = (event: KeyboardEvent, group: TerminalInfo[]) => {
    if (event.key === "Escape" && tip !== null) {
      event.preventDefault();
      event.stopPropagation();
      setTip(null);
      return;
    }
    if (event.target instanceof Element && event.target.matches('[role="tab"]') &&
        !event.altKey && !event.metaKey && !event.ctrlKey && !event.shiftKey &&
        ["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) {
      const buttons = [...(tabTrack.current?.querySelectorAll<HTMLButtonElement>('[role="tab"]') ?? [])];
      const index = buttons.findIndex((button) => button === event.target);
      if (index === -1) return;
      event.preventDefault();
      const next = event.key === "Home" ? 0 : event.key === "End" ? buttons.length - 1
        : (index + (event.key === "ArrowRight" ? 1 : -1) + buttons.length) % buttons.length;
      buttons[next]?.focus({ preventScroll: true });
      buttons[next]?.click();
      return;
    }
    onTabKey(event, group);
  };
  const tabs = showMain ? [mainGroup, ...groups] : groups;
  return (
    <>
      <div className="terminal-tab-frame">
        <div
          className="terminal-tab-track"
          ref={tabTrack}
          onScroll={waiting.size ? (event) => markWaitingEdges(event.currentTarget) : undefined}
        >
          {tabs.map((group) => {
            const first = group[0];
            const id = first?.group ?? MAIN;
            const main = id === MAIN;
            const selected = id === current;
            const name = main || !first ? "Terminal" : first.title;
            const title = !main && group.length > 1 ? `${name} (${group.length})` : name;
            const asking = (main && waiting.has(MAIN)) || group.some((terminal) => waiting.has(terminal.id));
            const label = asking ? `${title}, waiting for you` : title;
            return (
              <div key={id} className="ptab" data-group={id} data-selected={selected || undefined} onContextMenu={(event) => onTabMenu(event, group)} onKeyDown={(event) => handleKey(event, group)}>
                <button
                  type="button"
                  role="tab"
                  title={label}
                  aria-label={label}
                  aria-selected={selected}
                  onClick={() => select(id)}
                  onFocus={(event) => { if (event.currentTarget.matches(":focus-visible")) setTip(label); }}
                  onBlur={() => setTip(null)}
                >
                  <TerminalTabIcon waiting={asking} />
                  <span className="ptl">
                    {!main && first ? <Marker terminal={first} /> : null}
                    <span className="terminal-tab-title">{title}</span>
                  </span>
                </button>
                <button type="button" className="ptx" aria-label={`Close ${name}`} onClick={main ? hideMain : () => endTab(group)}>
                  <X size={11} aria-hidden />
                </button>
              </div>
            );
          })}
        </div>
      </div>
      {tip !== null ? <span role="tooltip" className="hover-card terminal-tab-tip">{tip}</span> : null}
    </>
  );
}
