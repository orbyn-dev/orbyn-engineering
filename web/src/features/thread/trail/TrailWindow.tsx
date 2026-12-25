import { createContext, useContext, useLayoutEffect, useRef, useState, type ReactNode } from "react";

// Find resolves a log hit to a DOM range, including text behind disclosures.
export const SearchingTranscript = createContext(false);
const PAGE = 24;

function Page({ estimate, first, children }: { estimate: number; first: boolean; children(): ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const height = useRef(0);
  const [visible, setVisible] = useState(first);
  const [focused, setFocused] = useState(false);
  const mounted = visible || focused;
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    const observer = new IntersectionObserver(([entry]) => {
      if (!entry) return;
      if (!entry.isIntersecting && element.childElementCount && element.offsetHeight) height.current = element.offsetHeight;
      setVisible(entry.isIntersecting);
    }, { rootMargin: "800px 0px" });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  return (
    <div ref={ref} style={mounted ? undefined : { height: height.current || estimate }}
      onFocusCapture={() => setFocused(true)}
      onBlurCapture={(event) => { if (!event.currentTarget.contains(event.relatedTarget)) setFocused(false); }}>
      {mounted ? children() : null}
    </div>
  );
}

export function TrailWindow<T extends { key: string }>({ items, open, rowHeight, render }: {
  items: readonly T[];
  open: boolean;
  rowHeight: number;
  render(item: T): ReactNode;
}) {
  const searching = useContext(SearchingTranscript);
  if (!open && !searching) return null;
  if (searching || items.length <= 100 || typeof IntersectionObserver === "undefined") return items.map(render);
  const pages = [];
  for (let i = 0; i < items.length; i += PAGE) {
    pages.push(
      <Page key={items[i]!.key} first={i === 0} estimate={Math.min(PAGE, items.length - i) * rowHeight}>
        {() => items.slice(i, i + PAGE).map(render)}
      </Page>,
    );
  }
  return pages;
}
