import { useLayoutEffect, useRef, type ReactNode } from "react";

/** One live list owns the filters, later pages and scroll position across issue changes. */
export function IssueListRail({ list, children, selected }: { selected: string; list: ReactNode; children: ReactNode }) {
  const detail = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => { if (detail.current) detail.current.scrollTop = 0; }, [selected]);
  return (
    <div className="iss-page iss-workspace" data-layout="list-detail">
      <aside className="iss-rail" role="region" aria-label="Issues list">{list}</aside>
      <div ref={detail} className="iss-workspace-detail" role="region" aria-label="Issue details">{children}</div>
    </div>
  );
}
