import { Frame } from "../shared/Frame";
import { Btn, Ic, PageHead, Seg } from "../shared/parts";
import { ReviewQueueFilterBar, ReviewQueueTopCards } from "./over";

/** Crew Designs v21, frame `capacity-resumed`. */
export function CapacityResumed() {
  return (
    <Frame>
      <div className="cx-cwpg">
        <PageHead sub="Login redirect crew · Lead: Fix login redirect on Claude Code · 3 workers" acts />
        <div className="cx-cwtabs">
          <Seg kind="segx" on={1} items={["Flow", "Review · 6", "Map", "Board", "Lanes", "Inbox", "Report"]} />
          <span className="cx-end">Claude Code 412k of 1M tokens · Codex 62% of its weekly limit · 2h 14m</span>
        </div>
        <div className="cx-cwtool">
          <Seg kind="cwseg" on={0} items={["Review queue · 6", "Merge queue · 3", "Digest", "Trust", "Dashboard", "Background"]} />
          <span style={{ marginLeft: "auto" }}>Main is healthy · watched since 09:00</span>
        </div>
        <div className="cx-cwbn">
          <Ic n="info" sm />
          <span>
            <b>New low-priority starts have resumed.</b>
            {" 6 changes are waiting for your review, under your limit of 8. 2 paused tasks began at 16:48."}
          </span>
          <span className="cx-acts"><Btn className="cx-ghost">Open the Board</Btn></span>
        </div>
        <ReviewQueueFilterBar count={6} />
        <div style={{ padding: "4px 20px 12px", display: "flex", flexDirection: "column", gap: "8px", overflow: "hidden", minHeight: "0" }}>
          <ReviewQueueTopCards />
          <div className="cx-apq">
            <div className="cx-rt"><span className="cx-aprk cx-rmd">Medium</span></div>
            <div className="cx-tt"><b>2 more Medium changes</b><div className="cx-m">Merged by Crew between 09:40 and 11:20 · auth/, web/</div></div>
            <div className="cx-ac"><Btn className="cx-ghost">Show all 6</Btn></div>
            <div className="cx-rb">Review by Sun 8 Nov · between 09:40 and 11:20</div>
          </div>
        </div>
      </div>
    </Frame>
  );
}
