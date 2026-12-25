import { ChevronDown, ChevronUp, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { IconButton } from "../../../ui/controls";
import { captureFocusReturn } from "../../../ui/focusReturn";
import { findMatches, type FindMatch } from "./threadSearch";
import { transcriptFor } from "../timeline/transcriptRegistry";

const HIGHLIGHT = "thread-find";
const CURRENT = "thread-find-current";

interface Highlights {
  set(name: string, value: unknown): void;
  delete(name: string): void;
}

const registry = () => (globalThis.CSS as unknown as { highlights?: Highlights } | undefined)?.highlights;
const makeHighlight = (ranges: Range[]) => new (globalThis as unknown as { Highlight: new (...r: Range[]) => unknown }).Highlight(...ranges);

/** Chrome the count never includes: button labels, "No output.", "Exit code N", and anything hidden from assistive technology. */
const SKIPPED =
  "button, [aria-hidden='true'], .sr-only, script, style, .render-card, .workflow-card, .tool-exit, .tool-empty, [data-find-skip]";

/**
 * Every occurrence of `needle` in the text a row shows, in page order. Text inside buttons is
 * skipped, which is also left out of the counts in `threadSearch`, so the nth count is the nth
 * range here.
 */
export function rangesIn(root: Node, needle: string): Range[] {
  if (!needle) return [];
  const lower = needle.toLowerCase();
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
    acceptNode: (node) => (node.parentElement?.closest(SKIPPED) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT),
  });
  const ranges: Range[] = [];
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const text = (node.textContent ?? "").toLowerCase();
    for (let at = text.indexOf(lower); at >= 0; at = text.indexOf(lower, at + lower.length)) {
      const range = document.createRange();
      range.setStart(node, at);
      range.setEnd(node, at + lower.length);
      ranges.push(range);
    }
  }
  return ranges;
}

const frame = () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
const FIND_REVEAL_EVENT = "orbyn:find-reveal";

/**
 * The nth occurrence in a mounted row, opening only what hides it: the turn fold when the row has
 * not mounted its contents yet, any windowed trail/fold prefix, then each closed card around the match.
 */
export async function openAround(row: HTMLElement, needle: string, nth: number): Promise<Range | undefined> {
  for (let pass = 0; pass < 6; pass++) {
    const unmounted = row.querySelectorAll<HTMLElement>(
      'button.work-summary[aria-expanded="false"], [data-find-unmounted="true"], [data-find-expand="true"]',
    );
    if (unmounted.length > 0) {
      for (const target of unmounted) {
        if (target.matches('button.work-summary[aria-expanded="false"]')) {
          target.parentElement?.dispatchEvent(new Event("reveal-setting"));
        } else {
          target.dispatchEvent(new CustomEvent(FIND_REVEAL_EVENT, { bubbles: true }));
        }
      }
      await frame();
      await frame();
      continue;
    }
    const ranges = rangesIn(row, needle);
    if (ranges.length <= nth) return undefined;
    const range = ranges[nth]!;
    const parent = range.startContainer.parentElement;
    const closed = parent?.closest<HTMLElement>(".collapsible-panel[hidden]");
    if (closed) {
      closed.parentElement?.dispatchEvent(new Event("reveal-setting"));
    } else {
      // Capped previews keep the entire output mounted behind a fade. Use
      // the existing disclosure so the revealed block also stays expanded.
      const more = parent?.closest(".co.cap, .rs.cap6, .rs.cap7")?.nextElementSibling;
      if (!(more instanceof HTMLButtonElement) || more.getAttribute("aria-expanded") !== "false") return range;
      more.click();
    }
    await frame();
    await frame();
  }
  return rangesIn(row, needle)[nth];
}

/** A tool log or a code block can scroll independently on either axis. Work
 * from the inside out so each outer viewport receives the corrected range. */
function revealRange(range: Range, root: HTMLElement) {
  const parent = range.startContainer.parentElement;
  if (!parent || !root.contains(parent)) return;
  parent.scrollIntoView({ block: "center", inline: "nearest" });
  for (let box: HTMLElement | null = parent; box; box = box.parentElement) {
    const vertical = box.scrollHeight > box.clientHeight;
    const horizontal = box.scrollWidth > box.clientWidth;
    if (vertical || horizontal) {
      const hit = range.getBoundingClientRect?.();
      if (!hit?.height) return;
      const view = box.getBoundingClientRect();
      const top = view.top + box.clientTop;
      const left = view.left + box.clientLeft;
      if (vertical && (hit.top < top || hit.bottom > top + box.clientHeight)) {
        box.scrollTop += hit.top - top + (hit.height - box.clientHeight) / 2;
      }
      if (horizontal && (hit.left < left || hit.right > left + box.clientWidth)) {
        box.scrollLeft += hit.left - left + (hit.width - box.clientWidth) / 2;
      }
    }
    if (box === root) break;
  }
}

/**
 * Find in thread: searches every row of the log, mounted or not, highlights the matches that
 * are on screen and steps through all of them, bringing far-off rows in as it goes.
 */
export function ThreadFind({ threadId, onClose }: { threadId: string; onClose(): void }) {
  const [text, setText] = useState("");
  const [at, setAt] = useState(0);
  const matches = useRef<FindMatch[]>([]);
  const [count, setCount] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const ticket = useRef<symbol | null>(null);
  const [focusReturn] = useState(() => captureFocusReturn());

  const paint = useCallback((needle: string) => {
    const css = registry();
    const root = transcriptFor(threadId)?.root();
    // Only the transcript's own rows: the header, the footer and the "new since" line are not counted.
    const rows = root ? [...root.querySelectorAll<HTMLElement>(".transcript-inner > .item")] : [];
    if (css && root) css.set(HIGHLIGHT, makeHighlight(rows.flatMap((row) => rangesIn(row, needle))));
  }, [threadId]);

  const show = useCallback(
    async (index: number, needle: string) => {
      const handle = transcriptFor(threadId);
      const match = matches.current[index];
      const css = registry();
      if (!handle || !match) return;
      const turn = Symbol();
      ticket.current = turn;
      const row = await handle.reveal(match.index, "center");
      if (!row || turn !== ticket.current) return;
      const range = await openAround(row, needle, match.nth);
      if (turn !== ticket.current) return;
      paint(needle);
      if (!range) return;
      css?.set(CURRENT, makeHighlight([range]));
      const root = handle.root();
      if (root) revealRange(range, root);
    },
    [threadId, paint],
  );

  useEffect(() => {
    input.current?.focus();
    return () => {
      ticket.current = null;
      registry()?.delete(HIGHLIGHT);
      registry()?.delete(CURRENT);
    };
  }, []);

  useEffect(() => {
    const handle = transcriptFor(threadId);
    ticket.current = null;
    matches.current = handle ? findMatches(handle.entries(), text) : [];
    setCount(matches.current.length);
    setAt(0);
    registry()?.delete(CURRENT);
    paint(text);
    if (matches.current.length > 0) void show(0, text);
  }, [text, threadId, show, paint]);

  // Rows come and go as the view moves or the thread streams, so the highlights follow what mounts.
  useEffect(() => {
    const root = transcriptFor(threadId)?.root();
    if (!root || !text) return;
    let queued = 0;
    const repaint = () => {
      cancelAnimationFrame(queued);
      queued = requestAnimationFrame(() => paint(text));
    };
    const watch = new MutationObserver(repaint);
    watch.observe(root, { childList: true, subtree: true });
    return () => {
      cancelAnimationFrame(queued);
      watch.disconnect();
    };
  }, [threadId, text, paint]);

  const step = (by: number) => {
    // The log may have grown since the last step, so count again.
    const handle = transcriptFor(threadId);
    if (handle) {
      matches.current = findMatches(handle.entries(), text);
      setCount(matches.current.length);
    }
    const total = matches.current.length;
    if (total === 0) return;
    const next = (at + by + total) % total;
    setAt(next);
    void show(next, text);
  };

  const close = () => {
    if (!focusReturn.toTrigger()) transcriptFor(threadId)?.root()?.focus({ preventScroll: true });
    onClose();
  };

  return (
    <div
      className="thread-find"
      role="search"
      onKeyDown={(event) => {
        if (event.key === "Escape" && !event.nativeEvent.isComposing) {
          event.stopPropagation();
          close();
        }
      }}
    >
      <input
        ref={input}
        aria-label="Find in thread"
        placeholder="Find in thread"
        value={text}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            step(event.shiftKey ? -1 : 1);
          }
        }}
      />
      <span className="thread-find-count" aria-live="polite">
        {text ? (count === 0 ? "0/0" : `${at + 1}/${count}`) : ""}
      </span>
      <IconButton label="Previous match" disabled={count === 0} onClick={() => step(-1)}>
        <ChevronUp size={14} aria-hidden />
      </IconButton>
      <IconButton label="Next match" disabled={count === 0} onClick={() => step(1)}>
        <ChevronDown size={14} aria-hidden />
      </IconButton>
      <IconButton label="Close find" onClick={close}>
        <X size={14} aria-hidden />
      </IconButton>
    </div>
  );
}
