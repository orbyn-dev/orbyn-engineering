import { navigate, routeHref } from "../../../../product/state/route";
import { useEffect, useState } from "react";
import type { Project } from "../../../../api/types";
import type { ReviewCoverage } from "../../../../generated/ReviewCoverage";
import { Loading } from "../../../../product/ui/states";
import { NETWORK_ERROR, type ApiFailure } from "../../../../api/client";
import { Menu, type MenuItem } from "../../../../ui/Menu";
import { Presence } from "../../../../ui/Presence";
import type { CrewOrigin } from "../../../../product/state/route";
import { Frame } from "../../shared/Frame";
import { useCrewHref } from "../../shared/nav";
import { Ic, Seg } from "../../shared/parts";
import { AreaCoverageView } from "./AreaCoverageView";
import { count, dateOf, engineLabel, merges, momentOf, NOT_MEASURED, share, split } from "./model";
import { useCoverage } from "./useCapacity";
import "./capacity-live.css";

const TABLE = "minmax(0,1.1fr) minmax(0,1.2fr) minmax(0,.9fr) minmax(0,.9fr) minmax(0,1fr) minmax(0,1.1fr)";
const ENGINE_TABLE = "minmax(0,1.3fr) minmax(0,1.2fr) minmax(0,1fr) minmax(0,1.1fr)";

/** The project chip. With several projects it opens a short menu: the one shown is checked, and choosing another reads that project. */
function ProjectChip({ name, projects, current, onPick }: { name: string; projects: readonly Project[]; current: string; onPick(id: string): void }) {
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  if (projects.length < 2) return <span className="cx-t10sel"><Ic n="folder" sm />{name}</span>;
  const items: MenuItem[] = projects.map((entry) => ({
    label: entry.name,
    icon: <Ic n="folder" sm />,
    selected: entry.id === current,
    leadCheck: true,
    onSelect: () => onPick(entry.id),
  }));
  return (
    <>
      <button
        type="button"
        className="cx-t10sel"
        aria-haspopup="menu"
        aria-expanded={at !== null}
        onClick={(event) => {
          const rect = event.currentTarget.getBoundingClientRect();
          setAt(at ? null : { x: rect.left, y: rect.bottom + 4 });
        }}
      >
        <Ic n="folder" sm />
        {name}
        <Ic n="down" sm />
      </button>
      <Presence>{at ? <Menu x={at.x} y={at.y} label="Project" items={items} minWidth={230} onClose={() => setAt(null)} /> : null}</Presence>
    </>
  );
}

/**
 * Crew Designs v77, `capacity-coverage` and its empty, not-begun, gaps, low, error, loading and picker states, on the real coverage read. Coverage is counted
 * at merge level: a line is reviewed when the merge that wrote it was marked Looks good or commented, never per line. Anything
 * the read could not measure says Not measured and adds no number. Nothing here sends a write.
 */
/**
 * The way back, drawn only when the address says where the map was opened from: the Review capacity sheet or the escape log. It
 * is one control at the top, on the left, and returns to that page for the project shown. With no origin (a typed address, a
 * bookmark) there is no control: where the person came from is never guessed from history.
 */
function Back({ project, from }: { project: string; from: CrewOrigin | undefined }) {
  const href = useCrewHref();
  if (!from) return null;
  return (
    <div style={{ display: "flex" }}>
      <a
        className="cx-t10r"
        href={href(from === "capacity" ? { page: "capacity", project } : { page: "escapes", project })}
        style={{ marginLeft: "0", whiteSpace: "nowrap", display: "inline-flex", alignItems: "center", gap: "2px", color: "inherit" }}
      >
        <Ic n="left" sm />
        <span style={{ textDecoration: "underline", textUnderlineOffset: "2px" }}>{from === "capacity" ? "Back to Review capacity" : "Back to escapes"}</span>
      </a>
    </div>
  );
}

export function LiveCoverage({
  project,
  name,
  projects,
  onPick,
  from,
  area,
}: {
  project: string;
  name: string;
  projects: readonly Project[];
  onPick(id: string): void;
  from?: CrewOrigin;
  area?: string;
}) {
  const [selectedArea, setSelectedArea] = useState<string | undefined>(area);
  useEffect(() => {
    setSelectedArea(area);
  }, [area]);
  const read = useCoverage(project);
  const openArea = (target: string) => {
    setSelectedArea(target);
    navigate({ name: "settings", section: "crew", crewPage: "coverage", repo: project, area: target, ...(from ? { from } : {}) });
  };
  const closeArea = () => {
    setSelectedArea(undefined);
    navigate({ name: "settings", section: "crew", crewPage: "coverage", repo: project, ...(from ? { from } : {}) });
  };
  return (
    <Frame live>
      <div className="cx-cwpg">
        <div className="cx-t14pg">
          {selectedArea ? (
            <AreaCoverageView project={project} projectName={name} area={selectedArea} from={from} onBack={closeArea} />
          ) : (
            <>
              <Back project={project} from={from} />
              <div className="cx-t10hd">
                <b>Review coverage</b>
                <span className="cx-rtag cx-lo">This device only</span>
                <span className="cx-t10sp">
                  <ProjectChip name={name} projects={projects} current={project} onPick={onPick} />
                  <Seg kind="cwseg" on={0} items={["Since provenance began"]} />
                </span>
              </div>
              {read.status === "loading" ? <Loading label="Reading review coverage" rows={3} /> : null}
              {read.status === "error" ? <CoverageError failure={read.error} onRetry={() => void read.reload()} /> : null}
              {read.status === "ready" ? <CoverageMap coverage={read.data} name={name} project={project} from={from} onOpenArea={openArea} /> : null}
            </>
          )}
        </div>
      </div>
    </Frame>
  );
}

function CoverageError({ failure, onRetry }: { failure: ApiFailure; onRetry: () => void }) {
  const detail = failure.code === NETWORK_ERROR ? failure.message : `${failure.code}: ${failure.message}`;
  const copy = () => {
    try {
      void navigator.clipboard?.writeText(detail).catch(() => undefined);
    } catch {
      /* no clipboard here: the text stays visible below */
    }
  };
  return (
    <>
      <div className="cx-cwbn cx-red" style={{ margin: "0" }} role="alert">
        <Ic n="alert" sm />
        <span>Couldn’t read the provenance notes on this device. Nothing was changed, and no line was counted or removed.</span>
        <span className="cx-acts">
          <button type="button" className="cx-ghost" onClick={copy}>Copy the error</button>
          <button type="button" className="cx-btn" onClick={onRetry}>Try again</button>
        </span>
      </div>
      <small style={{ color: "var(--color-muted)" }}>{detail}</small>
      <div className="cx-t15tile"><b className="cx-n">—</b><small>Not shown while the notes can’t be read</small></div>
    </>
  );
}

function CoverageMap({
  coverage,
  name,
  project,
  from,
  onOpenArea,
}: {
  coverage: ReviewCoverage;
  name: string;
  project: string;
  from?: CrewOrigin;
  onOpenArea: (area: string) => void;
}) {
  const href = useCrewHref();
  const since = coverage.began_unix;
  // Recording never began, or no merge has lines: there is no map, and nothing is counted as zero.
  if (since == null || coverage.agent_lines === 0) {
    return (
      <div className="cx-cwstate" style={{ margin: "48px auto 0" }}>
        <b>No agent-written lines are recorded yet</b>
        <p>
          {since == null
            ? `Crew records which lines an agent wrote when it merges. Recording has not begun for ${name} on this device, so every merge is ${NOT_MEASURED}.`
            : `Crew records which lines an agent wrote when it merges. No merge in ${name} since recording began has lines to count, so there is nothing to show.`}
        </p>
        {coverage.not_measured_merges > 0 ? <p>{`${merges(coverage.not_measured_merges)} ${coverage.not_measured_merges === 1 ? "is" : "are"} ${NOT_MEASURED}.`}</p> : null}
        {since != null ? (
          <a className="cx-ghost" style={{ height: "28px" }} href={routeHref({ name: "crew", tab: "review" })}>Open the Review queue</a>
        ) : null}
      </div>
    );
  }
  const unread = Math.max(0, coverage.agent_lines - coverage.reviewed_lines);
  const total = coverage.merges + coverage.not_measured_merges;
  return (
    <>
      <span className="cx-t10f" style={{ margin: "0", color: "var(--color-muted)", fontSize: "11.5px" }}>
        {`As of ${momentOf(coverage.as_of_unix)} · ${count(coverage.agent_lines)} agent or unconfirmed lines from ${merges(coverage.merges)} since ${dateOf(since)}`}
      </span>
      {coverage.not_measured_merges > 0 ? (
        <div className="cx-cwbn" style={{ margin: "0", flexWrap: "wrap" }}>
          <Ic n="info" sm />
          <span style={{ flex: 1, minWidth: "200px" }}>
            <b>{`${coverage.not_measured_merges} of ${total} merges aren’t in the map.`}</b>
            {` They are from before ${dateOf(since)}, had no stored hunks or had no note written. Their lines are ${NOT_MEASURED}, not counted as read or unread.`}
          </span>
        </div>
      ) : null}
      <div className="cx-t15map">
        {coverage.areas.map((area) => {
          const { unread: left, notInQueue } = split(area);
          const pct = share(left, area.agent_lines);
          const none = area.agent_lines === 0;
          const areaHref = href({ page: "coverage", project, area: area.area, ...(from ? { from } : {}) });
          return (
            <div className="cx-t15tile" key={area.area}>
              <a
                href={areaHref}
                className="cx-linkname"
                onClick={(event) => {
                  event.preventDefault();
                  onOpenArea(area.area);
                }}
              >
                <b className="cx-a">{area.area}</b>
              </a>
              <b className="cx-n">{pct ? `${count(left)} of ${count(area.agent_lines)}` : NOT_MEASURED}</b>
              <small>{pct ? `lines no person has reviewed · ${pct}` : `No lines are recorded for this area · ${merges(area.not_measured_merges)} ${NOT_MEASURED}`}</small>
              <div className="cx-sp3">
                <span><i>Reviewed</i>{none ? NOT_MEASURED : count(area.reviewed_lines)}</span>
                <span><i>In your queue</i>{none ? NOT_MEASURED : count(area.in_queue_lines)}</span>
                <span><i>Not in a queue</i>{none ? NOT_MEASURED : count(notInQueue)}</span>
              </div>
              <small>{none ? `0 merges with lines` : `${merges(area.merges)}${area.not_measured_merges > 0 ? ` · ${merges(area.not_measured_merges)} ${NOT_MEASURED}` : ""}`}</small>
            </div>
          );
        })}
      </div>
      <h5 className="cx-t10h5">
        By area
        <span className="cx-t10r">Open an area for its files</span>
      </h5>
      <div className="cx-aptb cx-cov-table" style={{ gridTemplateColumns: TABLE }}>
        <div className="cx-h">Area</div>
        <div className="cx-h">Agent or unconfirmed lines</div>
        <div className="cx-h">Reviewed</div>
        <div className="cx-h">In your queue</div>
        <div className="cx-h">Not in a queue</div>
        <div className="cx-h">No person has read</div>
        {coverage.areas.flatMap((area) => {
          const { unread: left, notInQueue } = split(area);
          const none = area.agent_lines === 0;
          const cell = (n: number) => (none ? NOT_MEASURED : count(n));
          const areaHref = href({ page: "coverage", project, area: area.area, ...(from ? { from } : {}) });
          return [
            <div key={`${area.area}-0`}>
              <a
                href={areaHref}
                className="cx-linkname"
                onClick={(event) => {
                  event.preventDefault();
                  onOpenArea(area.area);
                }}
              >
                <b>{area.area}</b>
              </a>
              <small>{none ? `${merges(area.not_measured_merges)} ${NOT_MEASURED}` : `${merges(area.merges)}${area.not_measured_merges > 0 ? ` · ${merges(area.not_measured_merges)} ${NOT_MEASURED}` : ""}`}</small>
            </div>,
            <div key={`${area.area}-1`}><span className="cx-cov-narrow">Agent or unconfirmed lines</span><b>{cell(area.agent_lines)}</b></div>,
            <div key={`${area.area}-2`}><span className="cx-cov-narrow">Reviewed</span><b>{cell(area.reviewed_lines)}</b></div>,
            <div key={`${area.area}-3`}><span className="cx-cov-narrow">In your queue</span><b>{cell(area.in_queue_lines)}</b></div>,
            <div key={`${area.area}-4`}><span className="cx-cov-narrow">Not in a queue</span><b>{cell(notInQueue)}</b></div>,
            <div key={`${area.area}-5`}><span className="cx-cov-narrow">No person has read</span><b>{cell(left)}</b>{none ? null : <small>{share(left, area.agent_lines)}</small>}</div>,
          ];
        })}
        <div><b>All areas</b><small>{merges(coverage.merges)}</small></div>
        <div><span className="cx-cov-narrow">Agent or unconfirmed lines</span><b>{count(coverage.agent_lines)}</b></div>
        <div><span className="cx-cov-narrow">Reviewed</span><b>{count(coverage.reviewed_lines)}</b></div>
        <div><span className="cx-cov-narrow">In your queue</span><b>{count(coverage.in_queue_lines)}</b></div>
        <div><span className="cx-cov-narrow">Not in a queue</span><b>{count(split(coverage).notInQueue)}</b></div>
        <div><span className="cx-cov-narrow">No person has read</span><b>{count(unread)}</b><small>{share(unread, coverage.agent_lines)}</small></div>
      </div>
      <h5 className="cx-t10h5">By engine</h5>
      <div className="cx-aptb" style={{ gridTemplateColumns: ENGINE_TABLE }}>
        <div className="cx-h">Engine</div>
        <div className="cx-h">Agent or unconfirmed lines</div>
        <div className="cx-h">Reviewed</div>
        <div className="cx-h">No person has read</div>
        {coverage.engines.flatMap((engine) => {
          const left = Math.max(0, engine.agent_lines - engine.reviewed_lines);
          return [
            <div key={`${engine.engine}-${engine.model ?? ""}-0`}><b>{engineLabel(engine)}</b></div>,
            <div key={`${engine.engine}-${engine.model ?? ""}-1`}><b>{count(engine.agent_lines)}</b></div>,
            <div key={`${engine.engine}-${engine.model ?? ""}-2`}><b>{count(engine.reviewed_lines)}</b></div>,
            <div key={`${engine.engine}-${engine.model ?? ""}-3`}><b>{count(left)}</b><small>{share(left, engine.agent_lines) ?? NOT_MEASURED}</small></div>,
          ];
        })}
      </div>
      <div className="cx-fbx">
        <h6>How to read this</h6>
        <div className="cx-fkv">
          <span>Agent or unconfirmed</span>
          <b>Lines the merges wrote that no person is recorded as writing, counted per merge from the note Crew records at merge. Not the lines still on main today</b>
          <span>Reviewed</span>
          <b>The merge that wrote the lines was marked Looks good or commented. Review is counted per merge, never per line</b>
          <span>In your queue</span>
          <b>The change that wrote it is waiting for your review</b>
          <span>Not in a queue</span>
          <b>Lines of a change that is neither reviewed nor waiting in your queue</b>
          <span>Shares</span>
          <b>{`Exact counts of lines. They cover only merges since ${dateOf(since)}${coverage.not_measured_merges > 0 ? `: ${merges(coverage.not_measured_merges)} ${coverage.not_measured_merges === 1 ? "is" : "are"} ${NOT_MEASURED}` : ""}`}</b>
        </div>
      </div>
    </>
  );
}
