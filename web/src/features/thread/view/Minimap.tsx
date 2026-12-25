import { memo, useEffect, useMemo, useState, type RefObject } from "react";

export interface MinimapItem {
  key: string;
  text: string;
  /** Your message (ink), a failure (red) or a decision waiting on you (amber). */
  kind?: "you" | "failed" | "ask";
}

const SPACING = 8;
const MIN_ITEMS = 2;
const MAX_TICKS = 80;

// When ticks would overlap, keep one native range control for every prompt and
// bound the marker elements by vertical resolution, even during a long stream.
function denseMarks(items: readonly MinimapItem[]) {
  const slots = new Map<number, MinimapItem>();
  let index = 0;
  const prompts = items.filter((item) => item.kind !== "failed" && item.kind !== "ask");
  for (const item of items) {
    if (item.kind !== "failed" && item.kind !== "ask") { index++; continue; }
    const slot = Math.round((Math.max(0, index - 1) / Math.max(1, prompts.length - 1)) * MAX_TICKS);
    if (slots.get(slot)?.kind !== "ask") slots.set(slot, item);
  }
  return { prompts, marks: [...slots] };
}

/** One tick per prompt beside the conversation. Hover previews; a click goes there. */
export const Minimap = memo(function Minimap({
  items,
  scroller,
  locate,
  goTo,
  revision,
}: {
  items: readonly MinimapItem[];
  scroller: RefObject<HTMLDivElement | null>;
  /** Where an item's row starts in the scrolled content, whether or not it is mounted. */
  locate(key: string): number | null;
  /** Scrolls to an item's row, mounting it first when it is out of view. */
  goTo(key: string): void;
  /** Changes when row heights are corrected, so the current tick is read again. */
  revision: number;
}) {
  const [active, setActive] = useState(-1);
  const [hover, setHover] = useState<MinimapItem | null>(null);
  const { prompts, marks } = useMemo(() => denseMarks(items), [items]);
  const shown = prompts.length >= MIN_ITEMS;
  const dense = items.length > MAX_TICKS;
  useEffect(() => {
    if (!shown) return;
    const element = scroller.current;
    if (!element) return;
    const update = () => {
      const top = element.scrollTop + element.clientHeight / 3;
      // Prompt rows follow transcript order. Locate the final prompt above the reading line.
      let low = 0, high = prompts.length;
      while (low < high) {
        const mid = Math.floor((low + high) / 2);
        const at = locate(prompts[mid]!.key);
        if (at !== null && at <= top) low = mid + 1;
        else high = mid;
      }
      setActive(low - 1);
    };
    update();
    element.addEventListener("scroll", update, { passive: true });
    return () => element.removeEventListener("scroll", update);
  }, [shown, prompts, scroller, locate, revision]);
  if (!shown) return null;
  const selected = Math.min(prompts.length - 1, Math.max(0, active));
  // Hidden until the pointer reaches the edge, so a short thread shows no stray ticks.
  return (
    <div className="minimap-zone" onWheel={(event) => scroller.current?.scrollBy(0, event.deltaY)}>
      <nav
        className="minimap"
        aria-label="Prompts in this thread"
        style={{ height: `min(${(items.length - 1) * SPACING}px, calc(100vh - 18rem))` }}
      >
        {dense ? <>
          <div className="minimap-track" aria-hidden>
            <span style={{ top: `${100 * selected / (prompts.length - 1)}%` }} />
            {marks.map(([slot, item]) => <i key={slot} className="minimap-mark" data-kind={item.kind}
              style={{ top: `${100 * slot / MAX_TICKS}%` }} />)}
          </div>
          <input type="range" min={0} max={prompts.length - 1} value={selected}
            aria-label="Go to prompt" aria-orientation="vertical"
            aria-valuetext={`${selected + 1} of ${prompts.length}: ${prompts[selected]!.text.slice(0, 80)}`}
            onChange={(event) => {
              const next = event.currentTarget.valueAsNumber;
              setActive(next);
              if (document.activeElement === event.currentTarget) setHover(prompts[next]!);
              goTo(prompts[next]!.key);
            }}
            onPointerMove={(event) => {
              const rect = event.currentTarget.getBoundingClientRect();
              const ratio = Math.min(1, Math.max(0, (event.clientY - rect.top) / (rect.height || 1)));
              setHover(prompts[Math.round(ratio * (prompts.length - 1))]!);
            }}
            onPointerLeave={() => setHover(null)}
            onFocus={() => setHover(prompts[selected]!)}
            onBlur={() => setHover(null)} />
        </> : items.map((item, at) =>
          item.kind === "failed" || item.kind === "ask" ? (
            <span
              key={item.key}
              className="minimap-mark"
              data-kind={item.kind}
              style={{ top: `${items.length > 1 ? (at / (items.length - 1)) * 100 : 0}%` }}
              aria-hidden
            />
          ) : (
          <button
            key={item.key}
            type="button"
            aria-label={`Go to prompt: ${item.text.slice(0, 80)}`}
            aria-current={item.key === prompts[active]?.key || undefined}
            style={{ top: `${items.length > 1 ? (at / (items.length - 1)) * 100 : 0}%` }}
            onPointerEnter={() => setHover(item)}
            onPointerLeave={() => setHover(null)}
            onFocus={() => setHover(item)}
            onBlur={() => setHover(null)}
            onClick={() => goTo(item.key)}
          />
          ),
        )}
        {hover ? <p className="minimap-preview">{hover.text.slice(0, 160)}</p> : null}
      </nav>
    </div>
  );
});
