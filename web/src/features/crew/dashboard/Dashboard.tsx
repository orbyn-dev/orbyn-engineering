import { useEffect, useRef, useState } from "react";
import { useWaited } from "../../../lib/motion";
import { routeHref } from "../../../product/state/route";
import { AllRepos } from "./AllRepos";
import { AreaModes } from "./AreaModes";
import { PeriodChoice, ProjectMenu, type Choosable } from "./Controls";
import { Ic } from "../shared/parts";
import { OutcomeDigestCard } from "../brief/OutcomeDigestCard";
import { Failure } from "./Failure";
import { Bars, Tile } from "./parts";
import { AreaTable, EngineTable } from "./Tables";
import { Tiles, type Metric } from "./Tiles";
import { PERIODS, dashboardClient, type DashboardClient, type Period } from "./contract";
import { CHECKS_TEXT, NEEDED_TEXT, dayLong, mergesOf, text, waitingKindLabel, workingWhyLabel, type DashLive, type DashModel } from "./model";
import { ALL, readChoice, writeChoice } from "./prefs";
import { useModel } from "./useDashboard";
import "./dashboard.css";

export interface DashboardProps {
  /** The repositories Crew can be asked about. */
  projects: readonly Choosable[];
  /** The reads. The app's own client when absent; the Preview frames hand in the mock. */
  client?: DashboardClient;
  /** The Preview frames: the figures are samples, and nothing is remembered. */
  sample?: boolean;
  /** The 320 px panel: one column, tiles only. */
  compact?: boolean;
  /** Hide the inner ProjectMenu when embedded inside a host that already owns the project selector. */
  hideProjectMenu?: boolean;
  /** Show the active project name beside or below the Dashboard heading when the host header picker is hidden. */
  showProjectName?: boolean;
  /** Hide the repo-local Needs you tile when the app shell's sidebar Inbox badge owns that count. */
  hideNeedsYou?: boolean;
  /** A project the address named. */
  wanted?: string;
  /** A period the address named. */
  wantedDays?: Period;
  /** Called when the person picks a project or period (not in sample mode). */
  onChoice?: (project: string, days: Period) => void;
  /** Called when the resolved single-project selection and period change (without writing prefs or redirecting). */
  onResolved?: (project: string, days: Period) => void;
  /** Where the page starts, for the Preview frames. */
  initial?: { project?: string; metric?: Metric; menu?: boolean };
}

const known = (id: string | null | undefined, projects: readonly Choosable[]): id is string => typeof id === "string" && (id === ALL || projects.some((entry) => entry.id === id));

function Skeleton() {
  return (
    <div className="cx-t10g" aria-hidden>
      {["Autonomy", "Cycle time", "Cost", "Revert rate"].map((label) => (
        <div className="cx-t10c" key={label}>
          <span className="cx-t10l">{label}</span>
          <span className="cx-t10sk" /><span className="cx-t10sk" /><span className="cx-t10sk" />
        </div>
      ))}
    </div>
  );
}

function Unread() {
  return (
    <div className="cx-t10g" data-testid="dashboard-tiles">
      {["Autonomy", "Cycle time", "Cost", "Revert rate"].map((label) => (
        <div className="cx-t10c" key={label}>
          <span className="cx-t10l">{label}</span>
          <span className="cx-t10b">—</span>
          <span className="cx-t10f">Not shown while the history can’t be read</span>
        </div>
      ))}
    </div>
  );
}

const totalOf = (rows: readonly { count: number }[]) => rows.reduce((total, row) => total + row.count, 0);

/** KC3's live tiles: what waits for the person now, and which workers own live work. Neither reads the window. */
function RightNow({ live, hideNeedsYou = false }: { live: DashLive; hideNeedsYou?: boolean }) {
  const waiting = totalOf(live.needsYou);
  const working = totalOf(live.working);
  const cut = live.truncated ? ". Showing the newest workers only." : "";
  return (
    <div className="cx-t10g" role="group" aria-label="Right now" data-testid="dashboard-right-now">
      <div style={{ gridColumn: "1 / -1", display: "flex", flexDirection: "column", gap: "2px", minWidth: 0 }}>
        <small style={{ color: "var(--color-text)", fontSize: "12px", fontWeight: 500 }}>Right now{live.idle ? <span style={{ color: "var(--color-muted)", fontSize: "12px", fontWeight: 400 }}> · Idle</span> : null}</small>
        <span style={{ color: "var(--color-muted)", fontSize: "11.5px" }}>Live count. Ignores the 30, 60 and 90 day range.</span>
      </div>
      <div className={hideNeedsYou ? "cx-t10g cx-t10two cx-t10one" : "cx-t10g cx-t10two"} style={{ gridColumn: "1 / -1" }}>
        {!hideNeedsYou ? (
          <Tile
            label="Needs you"
            value={waiting}
            sub="waiting for you now"
            sample={waiting === 0 ? "Nothing waits for you." : "This repository only. The Inbox may list more."}
          >
            {live.needsYou.length > 0 ? (
              <div className="cx-t10e">
                {live.needsYou.map((row, at) => <span key={`${row.kind}-${at}`}><i>{waitingKindLabel(row.kind)}</i><b>{row.count}</b></span>)}
              </div>
            ) : null}
          </Tile>
        ) : null}
        <Tile
          label="Working"
          value={working}
          sub={working === 0 ? "no worker owns live work" : working === 1 ? "worker owns live work" : "workers own live work"}
          sample={`${working === 0 ? "Nothing is running." : "None of them waits for you"}${cut}`}
        >
          {live.working.length > 0 ? (
            <div className="cx-t10e">
              {live.working.map((row, at) => <span key={`${row.why}-${at}`}><i>{workingWhyLabel(row.why)}</i><b>{row.count}</b></span>)}
            </div>
          ) : null}
        </Tile>
      </div>
    </div>
  );
}

function Empty({ project }: { project?: string }) {
  return (
    <div className="cx-cwstate">
      <b>No merges yet</b>
      <a className="cx-ghost" href={routeHref({ name: "crew", tab: "activity", filter: "reviewer", ...(project ? { repo: project } : {}) })}>Open Reviewer activity</a>
    </div>
  );
}

function RecentMerges({ model }: { model: DashModel }) {
  if (!model.recent || model.recent.length === 0) return null;
  return (
    <>
      <h5 className="cx-t10h5" aria-level={3}>The {model.recent.length} {model.recent.length === 1 ? "merge" : "merges"}</h5>
      <div className="cx-t10list" data-testid="recent-merges">
        {model.recent.map((merge, at) => (
          <div key={`${merge.title}-${at}`}>
            <span>{merge.title}<small>{merge.engine} · {NEEDED_TEXT.get(merge.needed) ?? "you took part"}</small></span>
            <span>{CHECKS_TEXT.get(merge.checks) ?? "No checks"}</span>
            <span className="cx-t10t">{dayLong(merge.at)}</span>
          </div>
        ))}
      </div>
    </>
  );
}

function HowToRead({ model }: { model: DashModel }) {
  return (
    <div className="cx-fbx">
      <h6 aria-level={4}>How to read this</h6>
      <p>
        {model.source === "trust"
          ? `A rate shows from ${model.minRate} merges on this device.`
          : `A rate shows from ${model.minRate} merges on this device; medians need ${model.minMedian}. Autonomy counts unaided merges. Costs stay per engine and are never added into one figure.`}
      </p>
    </div>
  );
}

/** One metric by week, with the sample under every bar. No week is turned into a percentage: none has enough merges for one. */
function MetricView({ model, metric, onBack }: { model: DashModel; metric: Metric; onBack(): void }) {
  const weeks = model.weeks ?? [];
  const reverts = model.reverts ?? [];
  const title = metric === "revert" ? "Revert rate" : "Autonomy";
  return (
    <>
      <div className="cx-frh">
        <b>{title}</b>
        <span className="cx-rtag">{mergesOf(model.merges)} · {model.days} days</span>
        <button type="button" className="cx-t10r" style={{ marginLeft: "auto", textDecoration: "underline", textUnderlineOffset: "2px", color: "var(--color-textSoft)" }} onClick={onBack}>All metrics</button>
      </div>
      <div className={metric === "revert" ? "cx-t10g cx-t10two" : "cx-t10g cx-t10two cx-t10one"}>
        <div className="cx-t10c">
          <span className="cx-t10l">{metric === "revert" ? "Reverted merges by week" : "Merges by week that needed nothing from you"}</span>
          <Bars weeks={weeks} mode={metric === "revert" ? "reverted" : "unaided"} big />
          <span className="cx-t10f">
            Each bar is a week: its height and the figure under it are the merges that week; the filled part is the merges that {metric === "revert" ? "were reverted" : "needed nothing from you"}. Weeks with fewer than {model.minRate} merges are not turned into percentages.
          </span>
        </div>
        {metric === "revert" ? (
          <div className="cx-t10c">
            <span className="cx-t10l">{reverts.length === 1 ? "The revert" : `The ${reverts.length} reverts`}</span>
            {reverts.length === 0 ? (
              <span className="cx-t10s">No merge was reverted in the last {model.days} days.</span>
            ) : (
              <div className="cx-t10list">
                {reverts.map((revert, at) => (
                  <div key={`${revert.title}-${at}`}>
                    <span>{revert.title}<small>{revert.by === "person" ? "Reverted by you" : revert.by === "auto" ? `Reverted automatically${revert.certain === true ? " · cause certain" : ""}` : "Reverted"}</small></span>
                    <span className="cx-t10t">{dayLong(revert.at)}</span>
                  </div>
                ))}
              </div>
            )}
          </div>
        ) : null}
      </div>
      <HowToRead model={model} />
    </>
  );
}

function ProjectView({ client, id, days, compact, hideNeedsYou, metric, onMetric, onWindow }: { client: DashboardClient; id: string; days: Period; compact: boolean; hideNeedsYou: boolean; metric: Metric | null; onMetric(next: Metric | null): void; onWindow(days: number | null): void }) {
  const read = useModel(client, id, days);
  const slow = useWaited(read.status === "loading");
  // Only the trust record reads one window of its own; the history read honours the period chosen.
  const fixedWindow = read.status === "ready" && read.data.source === "trust" ? read.data.days : null;
  const readFinished = read.status === "ready";
  useEffect(() => {
    if (readFinished) onWindow(fixedWindow !== null && fixedWindow > 0 ? fixedWindow : null);
  }, [readFinished, fixedWindow, onWindow]);
  if (read.status === "loading") return slow ? <Skeleton /> : <span className="sr-only" role="status">Reading the history</span>;
  if (read.status === "error") return <><Failure failure={read.error} onRetry={() => void read.reload()} /><Unread /></>;
  const model = read.data;
  // Right now ignores the window: a repository with no merges still shows what waits for the person and what works.
  if (model.merges === 0) return <>{!compact && model.live ? <RightNow live={model.live} hideNeedsYou={hideNeedsYou} /> : null}<Empty project={id} /></>;
  if (metric && model.weeks && model.weeks.length > 0 && !compact) return <MetricView model={model} metric={metric} onBack={() => onMetric(null)} />;
  const few = model.merges < model.minRate;
  return (
    <>
      {few ? (
        <div className="cx-cwbn" style={{ margin: 0 }} role="note">
          <span>This repo has {mergesOf(model.merges)} in the last {model.days} days. A rate shows from {model.minRate} merges, so each tile says what it rests on{model.recent && model.recent.length > 0 ? " and Crew lists the merges themselves" : ""}.</span>
        </div>
      ) : null}
      {!compact && model.live ? <RightNow live={model.live} hideNeedsYou={hideNeedsYou} /> : null}
      <Tiles model={model} onOpen={onMetric} compact={compact} />
      {compact ? (
        <a className="cx-ghost" style={{ alignSelf: "flex-start" }} href={routeHref({ name: "crew", tab: "review", view: "dashboard", repo: id })}>Open in Crew</a>
      ) : (
        <>
          {few ? <RecentMerges model={model} /> : null}
          <EngineTable model={model} />
          <AreaTable model={model} />
          <AreaModes client={client} project={id} days={model.days || days} />
          <HowToRead model={model} />
        </>
      )}
    </>
  );
}

/**
 * The Crew dashboard (parity W12, Crew Designs "23. Dashboard"): whether Crew is paying off, per repository, over a period. It draws what the reads
 * hold and omits unavailable metrics cleanly rather than fabricating zeros. Every tile says the number of merges it rests
 * on, a rate shows only from the minimum sample, and cost stays per engine in its own unit.
 */
export function Dashboard({ projects, client: given, sample, compact, hideProjectMenu = false, showProjectName = false, hideNeedsYou = false, wanted, wantedDays, onChoice, onResolved, initial }: DashboardProps) {
  const client = given ?? dashboardClient();
  const [kept] = useState(() => (sample ? { project: null, days: null } : readChoice()));
  const valid = (id: string | null | undefined): id is string =>
    compact ? typeof id === "string" && projects.some((entry) => entry.id === id) : known(id, projects);
  const [project, setProject] = useState<string>(() => [wanted, initial?.project, kept.project].find(valid) ?? projects[0]?.id ?? "");
  const [days, setDays] = useState<Period>(wantedDays ?? kept.days ?? 60);
  const [metric, setMetric] = useState<Metric | null>(initial?.metric ?? null);
  const [window_, setWindow] = useState<number | null>(null);
  const resolvedRef = useRef(onResolved);
  resolvedRef.current = onResolved;
  useEffect(() => {
    if (project !== "" && project !== ALL) resolvedRef.current?.(project, days);
  }, [project, days]);
  useEffect(() => {
    const isWantedValid = compact
      ? typeof wanted === "string" && projects.some((entry) => entry.id === wanted)
      : known(wanted, projects);
    if (isWantedValid && wanted !== undefined) {
      setProject((prev) => {
        if (prev === wanted) return prev;
        setMetric(null);
        return wanted;
      });
    }
  }, [wanted, projects, compact]);
  useEffect(() => {
    if (wantedDays !== undefined) setDays(wantedDays);
  }, [wantedDays]);
  const fixed = client.history === null || window_ !== null;
  const shown = fixed ? (window_ ?? 60) : days;
  // The counts read only serves the three periods: a window the service reports itself (a trust record's 45 days, say) gets no counts.
  const menuDays = PERIODS.find((period) => period === shown) ?? null;
  const choose = (next: string, period: Period) => {
    setProject(next);
    setDays(period);
    setMetric(null);
    if (!sample && next !== "") {
      writeChoice({ project: next, days: period });
      onChoice?.(next, period);
    }
  };
  const activeProjectLabel = project === ALL
    ? "All projects"
    : text(projects.find((entry) => entry.id === project)?.name, Number.POSITIVE_INFINITY) || (project ? "Unnamed project" : "");
  const showActiveProject = hideProjectMenu && showProjectName && activeProjectLabel !== "";
  return (
    <section className="cx-dash" aria-label="Crew dashboard" data-compact={compact ? "" : undefined}>
      <div className="cx-t10hd">
        <h2>Dashboard</h2>
        {showActiveProject ? (
          <span
            className="cx-dash-project"
            role="note"
            aria-label={`Project: ${activeProjectLabel}`}
          >
            <Ic n="folder" sm />
            <span className="cx-dash-project-name">{activeProjectLabel}</span>
          </span>
        ) : null}
        {sample ? <span className="cx-rtag cx-lo">Sample data</span> : null}
        <span className="cx-rtag cx-lo">This device only</span>
        <span className="cx-t10sp">
          {!hideProjectMenu ? (
            <ProjectMenu projects={projects} current={project} days={menuDays} client={client} onPick={(id) => choose(id, days)} open={initial?.menu} allowAll={!compact} />
          ) : null}
          <PeriodChoice days={shown} fixed={fixed} onPick={(period) => choose(project, period)} />
        </span>
      </div>
      {projects.length === 0 ? (
        <small className="cx-t10f">There is no project to show.</small>
      ) : !compact && project === ALL ? (
        <AllRepos client={client} projects={projects} days={PERIODS.find((period) => period === shown) ?? 60} onOpen={(id) => choose(id, days)} />
      ) : (
        <>
          <ProjectView
            key={`${project}:${days}`}
            client={client}
            id={project}
            days={days}
            compact={compact === true}
            hideNeedsYou={hideNeedsYou}
            metric={metric}
            onMetric={setMetric}
            onWindow={setWindow}
          />
          {!sample && !compact && project !== "" && client.outcomeDigest ? (
            <OutcomeDigestCard projectId={project} days={shown} fetcher={client.outcomeDigest} />
          ) : null}
        </>
      )}
    </section>
  );
}
