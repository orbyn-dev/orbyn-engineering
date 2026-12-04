import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import type { EscapeCounts } from "../../../../generated/EscapeCounts";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { useVisibleProjects, useWorkspace } from "../../../../product/state/workspace";
import { useCrewPreview } from "../../autopilot/approvals/useCrew";
import { Planned } from "../../capacity/Planned";
import { Frame } from "../../shared/Frame";
import { useCrewHref } from "../../shared/nav";
import { Btn, Ic } from "../../shared/parts";
import { count, merges, WHY } from "./model";
import { ProjectChip } from "./parts";
import { useAreaCounts } from "./useEscapes";

type Variant = "counts" | "shifted";

/** The task the design draws for each frame. Only its area is used to read the counts; the rest is the design's sample. */
const SAMPLE = {
  counts: { title: "Add a keyboard shortcut to the web client", touches: "web/app/shortcuts.ts", area: "web/app" },
  shifted: { title: "Add pagination to the list endpoint", touches: "web/api/list.ts", area: "web/api" },
} as const;

/** What the address names: `?area=` is the area to read, `?project=` the project; each falls back to the frame's sample and the first project. */
const hashQuery = (): URLSearchParams => new URLSearchParams(window.location.hash.split("?")[1] ?? "");

/** One engine's three counts, apart: they are never added together, and the read carries no rate. */
function EngineRow({ engine }: { engine: EscapeCounts["engines"][number] }) {
  return (
    <div className="cx-rej">
      <Ic n="info" sm />
      <div>
        <b>{engine.engine}</b>
        <small>
          {merges(engine.merges)} · {count(engine.possible)} possible · {count(engine.confirmed)} confirmed · {count(engine.dismissed)} dismissed
          {engine.low_sample ? " · low sample" : ""} · Rate: Not measured
        </small>
      </div>
    </div>
  );
}

type Read = ReturnType<typeof useAreaCounts>;

/** The one read of the active project and area. Null with no project, so nothing under it can claim what no read shows. */
const ReadContext = createContext<Read | null>(null);

/** Reads the counts once for this project and area; the card's copy and its counts both take that read, so neither can outlive it. */
function Reader({ project, area, children }: { project: string; area: string; children: ReactNode }) {
  return <ReadContext.Provider value={useAreaCounts(project, area)}>{children}</ReadContext.Provider>;
}

/** The card's body under the one read of the active project, or under none when there is no project. */
function Scope({ project, area, children }: { project: string | undefined; area: string; children: ReactNode }) {
  return project === undefined ? <>{children}</> : <Reader key={`${project}:${area}`} project={project} area={area}>{children}</Reader>;
}

/** Only a ready read says anything about merges: some engine under the threshold, both enough (equal), or neither claim. */
const sampleOf = (read: Read | null): "low" | "equal" | "none" => {
  const engines = read?.status === "ready" ? read.data.engines : [];
  // One engine is never "not equal" to another: the unequal sentence names two engines, so it needs two.
  if (engines.length < 2) return "none";
  return engines.some((engine) => engine.low_sample) ? "low" : "equal";
};

/** "at least N merges" with the minimum the read carries (a stored setting), or "the minimum number of merges" while no read says. */
function AtLeast() {
  const read = useContext(ReadContext);
  return <>{read?.status === "ready" ? `at least ${count(read.data.min_merges)} merges` : "at least the minimum number of merges"}</>;
}

/** What the shifted card says of the two engines, from the current read alone. */
function ShiftedWhy() {
  const sample = sampleOf(useContext(ReadContext));
  const neutral = "The Router does not read escape counts in v1, so they did not decide, and you can pin either engine.";
  if (sample === "equal") return <>Both engines suit the task equally. The Router does not read escape counts in v1, so they did not decide between them, and you can pin either engine.</>;
  if (sample === "low") return <>The engines are not shown as equal here: both need <AtLeast /> in this area, and they don’t. {neutral}</>;
  return <>{neutral}</>;
}

/** The counts of one area: loading, a failed read (never a zero), no merge in the area, or one row per engine. */
function Counts({ area }: { area: string }) {
  const read = useContext(ReadContext);
  if (read === null) return null;
  if (read.status === "loading") return <Loading label="Reading the escape counts" rows={2} />;
  if (read.status === "error") return <ErrorState title="Can’t read the escape counts" failure={read.error} onRetry={read.reload} compact />;
  const counts = read.data;
  if (counts.engines.length === 0)
    return <Empty title={`No merge touched ${area} in the last ${counts.window_days} days`}>There is nothing to count here yet, and no rate to show.</Empty>;
  return (
    <>
      <small style={{ color: "var(--color-muted)" }}>
        {merges(counts.merges)} touched this area · possible, confirmed and dismissed are counted apart and never added · low sample is fewer than {count(counts.min_merges)} merges
      </small>
      {counts.engines.map((engine) => <EngineRow key={engine.engine} engine={engine} />)}
      {counts.truncated ? (
        <small style={{ color: "var(--color-muted)" }}>
          Only the {count(counts.engines.length)} engines with the most merges are listed; more engines had a merge in this area.
        </small>
      ) : null}
    </>
  );
}

/**
 * Crew Designs v79, `escape-route-counts` and `escape-route-shifted`: the Route card's escape counts for one area, read from
 * `GET /api/crew/escapes/counts`. Display only: the Router reads no escape count in v1, so the counts decide nothing and the card
 * says so. No screen of the app has a chosen engine or a task's area to show yet, so the chosen engine and the task beside the
 * counts stay the design's sample and are labelled as such; the area comes from the address (`?area=`, the sample's own
 * area when absent) and the project from the project chip. Nothing is drawn, and nothing is read, while Crew Preview is off.
 */
export function LiveRouteCounts({ variant }: { variant: Variant }) {
  const on = useCrewPreview();
  const href = useCrewHref();
  const projects = useVisibleProjects();
  const failure = useWorkspace((state) => state.projects.error);
  const refresh = useWorkspace((state) => state.refreshProjects);
  const [chosen, setChosen] = useState<string | null>(() => hashQuery().get("project"));
  useEffect(() => {
    if (on) void refresh();
  }, [on, refresh]);
  if (!on) return null;
  const sample = SAMPLE[variant];
  const area = hashQuery().get("area")?.trim() || sample.area;
  const project = projects?.find((entry) => entry.id === chosen) ?? projects?.[0];
  return (
    <Frame live>
      <div className="cx-cwpg">
        <div className="cx-flcr">
          <span style={{ color: "var(--color-muted)" }}>Board</span>
          <Ic n="right" sm />
          <span style={{ color: "var(--color-muted)" }}>{sample.title}</span>
          <Ic n="right" sm />
          <b>Route</b>
        </div>
        <div style={{ padding: "12px 20px 0" }}>
          <div className="cx-frh"><b>Why codex · GPT-5.5 was picked</b><span className="cx-cwpv">Preview</span></div>
          <small style={{ color: "var(--color-muted)" }}>The chosen engine and the task are the design’s sample. Only the escape counts are read from this device.</small>
        </div>
        <Scope project={project?.id} area={area}>
        <div className="cx-rtc">
          <div className="cx-col">
            <div className="cx-fbx" style={{ boxShadow: "inset 0 0 0 1.5px var(--color-muted)" }}>
              <h6>{"Chosen: codex · GPT-5.5 · Medium "}<span className="cx-cwpv">Preview</span></h6>
              <p style={{ color: "var(--color-textSoft)" }}>
                {variant === "counts"
                  ? "It is signed in, the rules allow it, and it can be steered live. It passed this kind of task before in this repo (Sample data: 9 of 11 passed · last 30 days). Escape counts did not decide this: the Router does not read them in v1."
                  : <ShiftedWhy />}
              </p>
            </div>
            <div className="cx-fbx">
              <h6>The task, as Crew read it</h6>
              <div className="cx-fkv">
                <span>Kind</span>
                <b>implement</b>
                <span>Touches</span>
                <b>{sample.touches}</b>
                <span>Area</span>
                <b>{area}</b>
                <span>Needs</span>
                <b>write access, a worktree, a lease</b>
              </div>
            </div>
          </div>
          <div className="cx-col">
            <h5 style={{ margin: "0", fontSize: "12px", fontWeight: 500, color: "var(--color-text)" }}>
              Escape counts in {area}{project ? " · " : ""}
              {project ? <ProjectChip name={project.name} projects={projects ?? []} current={project.id} onPick={setChosen} /> : null}
            </h5>
            {projects === null ? (
              failure ? <ErrorState title="Can’t read the projects" failure={failure} onRetry={() => void refresh()} compact /> : <Loading label="Reading projects" rows={2} />
            ) : project ? (
              <Counts area={area} />
            ) : (
              <Empty title="No project to show" />
            )}
            <div className="cx-fbx">
              <h6>{variant === "counts" ? "How the router uses them" : "What this changes"}</h6>
              <p>
                {variant === "counts"
                  ? <>In v1 escape counts decide nothing: confirmed escapes do not feed the Router. A tie-break between engines that suit a task equally (both with <AtLeast /> in the area, one rate at least double the other) is Proposed and Planned.</>
                  : "In v1 it decides nothing: confirmed escapes do not feed the Router. A tie-break between equal engines is Planned. It won’t block claude, doesn’t change the risk tier, and you can pin either engine."}{" "}
                <Planned why={WHY.router} />
              </p>
            </div>
          </div>
        </div>
        </Scope>
        <div style={{ display: "flex", gap: "8px", padding: "0 20px 8px" }}>
          {project ? <a className="cx-ghost" href={href({ page: "escapes", project: project.id })}>Open the escape log</a> : <Btn className="cx-ghost" reason="Needs a project">Open the escape log</Btn>}
          <Btn className="cx-ghost" reason="Planned: the app has no page for the rule yet">Open the rule</Btn>
        </div>
        <div style={{ padding: "0 20px 14px" }}>
          <p style={{ margin: "0", color: "var(--color-muted)", fontSize: "12px", lineHeight: 1.5 }}>
            Rules run before any engine is scored. The Router does not read escape counts in v1, so they decide nothing yet; the decision is in the ledger.
          </p>
          <p style={{ margin: "2px 0 0", display: "flex", gap: "6px", alignItems: "flex-start", color: "var(--color-muted)", fontSize: "12px", lineHeight: 1.45 }}>
            <Ic n="info" sm />
            <span>Workers run as you, with your machine’s permissions.</span>
          </p>
        </div>
      </div>
    </Frame>
  );
}
