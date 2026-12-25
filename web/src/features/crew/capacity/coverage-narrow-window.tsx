import { Frame } from "../shared/Frame";
import { Ic, PageHead, Seg } from "../shared/parts";
import { NarrowCoverageAreas } from "./coverage-narrow-panel";

/** Crew Designs v21, frame `capacity-coverage-narrow-window`. */
export function CapacityCoverageNarrowWindow() {
  return (
    <Frame width={640}>
      <div className="cx-cwpg">
        <PageHead sub="Login redirect crew" />
        <div className="cx-cwtabs" style={{ padding: "8px 14px", overflow: "hidden" }}>
          <Seg kind="segx" on={1} items={["Flow", "Review · 7", "Map", "Board", "Lanes", "Inbox", "Report"]} />
        </div>
        <div style={{ padding: "10px 14px", display: "flex", flexDirection: "column", gap: "10px", overflow: "hidden", minHeight: "0" }}>
          <div className="cx-t10hd"><b>Review coverage</b><span className="cx-rtag cx-lo">Sample data</span></div>
          <div style={{ display: "flex", gap: "6px", flexWrap: "wrap" }}>
            <span className="cx-t10sel"><Ic n="folder" sm />orbyn-engineering<Ic n="down" sm /></span>
          </div>
          <div className="cx-t14card">
            <b>3,660 agent-written lines · 62% not read</b>
            <small>2,280 lines no person has read. From 24 merges since Mon 12 Oct 2026; 14 earlier merges are Not measured.</small>
          </div>
          <NarrowCoverageAreas />
        </div>
      </div>
    </Frame>
  );
}
