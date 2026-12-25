import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import type { Tool } from "../session/codeSession";
import "./narrowToolSwitch.css";

const NARROW_TOOLS = [
  ["Explorer", "Files"],
  ["Search", "Search"],
  ["Source Control", "Changes"],
] as const;

export function NarrowToolSwitch({ tool, onPick }: { tool: Tool; onPick(tool: Tool): void }) {
  const handleKeyDown = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    let nextIdx = -1;
    if (event.key === "ArrowRight") nextIdx = (index + 1) % NARROW_TOOLS.length;
    else if (event.key === "ArrowLeft") nextIdx = (index + NARROW_TOOLS.length - 1) % NARROW_TOOLS.length;
    else if (event.key === "Home") nextIdx = 0;
    else if (event.key === "End") nextIdx = NARROW_TOOLS.length - 1;
    if (nextIdx < 0) return;
    const nextTool = NARROW_TOOLS[nextIdx]?.[0];
    if (!nextTool) return;
    event.preventDefault();
    onPick(nextTool);
    event.currentTarget.closest('[role="tablist"]')?.querySelectorAll<HTMLButtonElement>('[role="tab"]')[nextIdx]?.focus();
  };

  return (
    <div className="code-narrow-tool-switch" role="tablist" aria-label="Workspace tool">
      {NARROW_TOOLS.map(([value, label], index) => {
        const selected = tool === value;
        return (
          <button
            key={value}
            type="button"
            role="tab"
            className="code-narrow-tool-tab"
            aria-selected={selected}
            tabIndex={selected ? 0 : -1}
            onKeyDown={(event) => handleKeyDown(event, index)}
            onClick={() => onPick(value)}
          >
            {label}
          </button>
        );
      })}
    </div>
  );
}

/** Auto-collapses the secondary IDE tool pane on initial mount or when entering compact desktop (<1200px). */
export function useCompactDesktopCollapse(narrow: boolean, onCollapse: () => void) {
  const [compact, setCompact] = useState(() =>
    typeof window !== "undefined" && typeof window.matchMedia === "function"
      ? window.matchMedia("(max-width: 1199px)").matches
      : false,
  );
  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return;
    const mq = window.matchMedia("(max-width: 1199px)");
    setCompact(mq.matches);
    const onChange = (event: MediaQueryListEvent) => setCompact(event.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);
  const isCompactDesktop = !narrow && compact;
  const prevRef = useRef<boolean | null>(null);
  const collapseRef = useRef(onCollapse);
  collapseRef.current = onCollapse;
  useEffect(() => {
    const wasCompactDesktop = prevRef.current;
    prevRef.current = isCompactDesktop;
    if (isCompactDesktop && wasCompactDesktop !== true) collapseRef.current();
  }, [isCompactDesktop]);
}
