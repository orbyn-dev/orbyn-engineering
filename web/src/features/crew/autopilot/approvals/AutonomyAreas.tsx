// Settings › Crew › Autopilot by area (Crew Designs v39, frames `autonomy-*`): each area of the code with the ceiling, the mode it is on now and
// its record, why it moved, the way back, and a person's override. Every figure comes from the areas and thresholds reads.
import { Info, Folder } from "lucide-react";
import { useEffect, useState } from "react";
import { plural } from "../../../../lib/format";
import { useAsync } from "../../../../lib/useAsync";
import { navigate, routeHref, useRoute } from "../../../../product/state/route";
import { useUi } from "../../../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../../../product/state/workspace";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import type { AutopilotAreaEvent } from "../../../../generated/AutopilotAreaEvent";
import type { AutopilotAreaRow } from "../../../../generated/AutopilotAreaRow";
import type { AutopilotAreas } from "../../../../generated/AutopilotAreas";
import type { AutopilotThresholds } from "../../../../generated/AutopilotThresholds";
import { Button } from "../../../../ui/controls";
import { crewApi } from "./api";
import { asOf, clock, frameOf, isLowered, modeName, quiet, recentPromotion, recentRestore, rowView, type RowView } from "./areas";
import { useAreaOverride } from "./areaOverride";
import { GUARD_WORKERS } from "./copy";
import { Chip, Facts } from "./parts";

const HISTORY_ROWS = 12;

/**
 * The repository the page is about: `?repo=` in the address, else the first visible git project.
 * `several` is the workspace's count of visible git projects, for the Repo chip: with more than one the page is
 * about one repo at a time, and the design draws that chip as a selector (still Planned: there is no menu yet).
 */
export function useRepo(): { id: string; name: string; several: boolean } | "loading" | null {
  const route = useRoute();
  const projects = useWorkspace((now) => now.projects.data);
  const visible = useVisibleProjects();
  const threadProject = useWorkspace((now) => route.name === "thread" ? now.threads[route.id]?.project_id : null);
  const draftProject = useUi((now) => now.draftProject);
  if (!projects || !visible) return "loading";
  const repos = visible.filter((project) => project.is_git);
  const wanted = route.name === "settings" || route.name === "crew" ? route.repo
    : route.name === "project" ? route.projectId
    : route.name === "new" ? route.projectId ?? draftProject
    : route.name === "home" ? draftProject : threadProject;
  const projectScope = route.name === "crew" || route.name === "project" || route.name === "thread" || route.name === "new" || route.name === "home";
  const one = wanted ? (projectScope ? visible : repos).find((project) => project.id === wanted)
    : repos[0] ?? (projectScope ? visible[0] : undefined);
  return one ? { id: one.id, name: one.name, several: repos.length > 1 } : null;
}

function ModeChip({ mode, ceiling, now }: { mode: AutopilotAreaRow["now"]; ceiling: AutopilotAreaRow["ceiling"]; now?: boolean }) {
  return <Chip tone={quiet(mode, ceiling, now === true) ? "dim" : "plain"}>{modeName(mode)}</Chip>;
}

function AreaRow({ row, view, showEscapes, open }: { row: AutopilotAreaRow; view: RowView; showEscapes: boolean; open(row: AutopilotAreaRow, anchor: HTMLElement): void }) {
  return (
    <div className="ar-row" role="row" data-state={row.state}>
      <span role="cell" className="ar-area"><b>{row.area}</b></span>
      <span role="cell" className="ar-now">
        <ModeChip mode={row.now} ceiling={row.ceiling} now />
        <small className="ar-why">{view.why}</small>
        {row.state === "overridden" ? <OverrideButton area={row.area} onOpen={(anchor) => open(row, anchor)} /> : null}
      </span>
      <span role="cell" className="ar-rev">{view.measured ? null : <span className="ar-n">Reverted: </span>}<b>{view.reverted}</b>{view.measured ? <span className="ar-n"> reverted</span> : null}</span>
      {showEscapes ? (
        <span role="cell" className="ar-esc">
          <span className="ar-n">Escaped: </span>
          <b>{row.record.escapes !== null && row.record.escapes !== undefined ? row.record.escapes : "—"}</b>
          {row.record.escapes !== null && row.record.escapes !== undefined ? <span className="ar-n"> escaped</span> : null}
        </span>
      ) : null}
      <span role="cell" className="ar-win">{view.days}<small>{view.merges}</small></span>
    </div>
  );
}

function Panel({ title, children, rows }: { title: string; children?: React.ReactNode; rows?: { label: string; text: string }[] }) {
  return (
    <section className="ap-box" aria-label={title}>
      <h4>{title}</h4>
      {rows ? <Facts rows={rows} /> : null}
      {children}
    </section>
  );
}

function OverrideButton({ area, onOpen }: { area: string; onOpen(anchor: HTMLElement): void }) {
  return <Button small aria-label={`Override… ${area}`} onClick={(event) => onOpen(event.currentTarget)}>Override…</Button>;
}

type Panels = { row: AutopilotAreaRow; restored: AutopilotAreaEvent | null; promoted: AutopilotAreaEvent | null; t: AutopilotThresholds; open(row: AutopilotAreaRow, anchor: HTMLElement): void };

function AreaPanel({ row, restored, promoted, t, open }: Panels) {
  const record = row.record;
  const recovery = row.recovery;
  const ceilingWins = isLowered(row) && row.ceiling === "off";
  if (ceilingWins) {
    return (
      <Panel
        title={`${row.area}: the ceiling wins`}
        rows={[
          { label: "What the row shows", text: `Repo ceiling ${modeName(row.ceiling)}, Now ${modeName(row.now)}. An area never goes above its ceiling, so the demotion to On changes nothing.` },
          { label: "The record", text: `${record.reverts} of ${record.merges} merges reverted in ${record.window_days} days: still shown, and still counted` },
          { label: "While it is Off", text: `Everything in ${row.area} waits for you` },
          { label: "If you raise it", text: `To Full: ${row.area} follows the record again, so it is on On until it recovers. To On: it stays On.` },
        ]}
      >
        <div className="ar-acts"><OverrideButton area={row.area} onOpen={(anchor) => open(row, anchor)} /></div>
      </Panel>
    );
  }
  if (isLowered(row) && row.ceiling !== "full") return null;
  if (row.state === "demoted") {
    return (
      <Panel
        title={`Why ${row.area} moved from ${modeName(row.ceiling)} to ${modeName(row.now)}`}
        rows={[
          { label: "The record", text: `${plural(record.reverts, "revert")} in ${record.window_days} days, in ${plural(record.merges, "merge")} (a trip needs ${plural(t.min_merges, "merge")} and ${t.trip_reverts} reverted)` },
          { label: "What changed", text: `A High risk diff in ${row.area} waits for you at the merge gate. Low and Medium still merge by themselves. The risk tier itself is unchanged.` },
          { label: "It returns when", text: `${t.recovery_days} days have passed since the last revert with none, and ${t.recovery_merges} merges since then with none reverted${t.proposed ? " (Proposed)" : ""}` },
          { label: "Your ceiling", text: `${modeName(row.ceiling)}: the circuit breaker only demotes an area whose ceiling is Full, to On, and it never goes above the ceiling` },
        ]}
      >
        <div className="ar-acts"><OverrideButton area={row.area} onOpen={(anchor) => open(row, anchor)} /></div>
      </Panel>
    );
  }
  if (row.state === "recovering" && recovery) {
    return (
      <Panel title={`${row.area} is recovering`}>
        <ul className="ar-who">
          <li>{recovery.clean_days} of the {recovery.days_needed} days with no revert.</li>
          <li>{recovery.merges} of the {recovery.merges_needed} merges needed since then, none reverted. Nothing returns before both counts are met.</li>
        </ul>
        <p className="ap-muted">A new revert in this area starts the count again. A High risk diff in {row.area} still waits for you at the merge gate.</p>
        <div className="ar-acts"><OverrideButton area={row.area} onOpen={(anchor) => open(row, anchor)} /></div>
      </Panel>
    );
  }
  if (row.state === "criteria_met" && recovery) {
    return (
      <Panel title={`${row.area} meets the criteria, and returns at the next merge`}>
        <ul className="ar-who">
          <li>No revert for {Math.min(recovery.clean_days, recovery.days_needed)} of the {recovery.days_needed} days.</li>
          <li>{plural(recovery.merges, "merge")} since then, none reverted ({recovery.merges_needed} needed).</li>
        </ul>
        <p className="ap-muted">Counts are met, but restore checks happen on merge. {row.area} stays on {modeName(row.now)} and High-risk diffs still wait for you until the next merge.</p>
        <div className="ar-acts"><OverrideButton area={row.area} onOpen={(anchor) => open(row, anchor)} /></div>
      </Panel>
    );
  }
  if (restored && row.state === "follows") {
    return (
      <Panel title={`${row.area} is back on ${modeName(row.now)}`}>
        <p>
          {row.area} returned to your ceiling at the next merge, at {clock(restored.at)}. The reverts that tripped it stay in the ledger and in the dashboard history. If the record worsens again, it drops again.
        </p>
        <div className="ar-acts"><OverrideButton area={row.area} onOpen={(anchor) => open(row, anchor)} /></div>
      </Panel>
    );
  }
  if (promoted && row.state === "follows") {
    return (
      <Panel title={`${row.area} earned ${modeName(row.now)}`}>
        <p>
          {row.area} earned {modeName(row.now)} at {clock(promoted.at)} after {t.promote_merges || 10} consecutive clean merges in {t.promote_window_days || 30} days. A revert, confirmed escape, or requested change drops it back to On.
        </p>
        <div className="ar-acts"><OverrideButton area={row.area} onOpen={(anchor) => open(row, anchor)} /></div>
      </Panel>
    );
  }
  return null;
}

function AreasView({ project, areas, t, reload }: { project: { id: string; name: string }; areas: AutopilotAreas; t: AutopilotThresholds; reload(): Promise<unknown> }) {
  const [trail, setTrail] = useState<Record<string, AutopilotAreaEvent[]>>({});
  // The same menu the Needs you inbox opens (needsyou-demoted): its words and warning live in areaOverride.tsx.
  const override = useAreaOverride({ project: project.id, reload: () => void reload() });

  // A return is a line in the trail, not a state of the row: read the trail of the rows that follow their ceiling, the first few only.
  useEffect(() => {
    const control = new AbortController();
    const wanted = areas.rows.filter((row) => row.state === "follows" && row.ceiling === "full").slice(0, HISTORY_ROWS);
    void Promise.all(wanted.map((row) => crewApi.areaHistory(project.id, row.area_key, control.signal).then((reply) => [row.area_key, reply.events] as const, () => null))).then((found) => {
      if (!control.signal.aborted) setTrail(Object.fromEntries(found.filter((one) => one !== null)));
    });
    return () => control.abort();
  }, [project.id, areas]);

  const rows = areas.rows;
  const showEscapes = rows.some((row) => row.record.escapes !== null && row.record.escapes !== undefined);
  const allThin = rows.length > 0 && rows.every((row) => row.state === "not_enough_data");
  const footerTarget = rows.find(isLowered);
  const hasRestored = rows.some((row) => recentRestore(trail[row.area_key], areas.as_of, t.window_days) !== null && row.state === "follows");
  const hasPromoted = rows.some((row) => recentPromotion(trail[row.area_key], areas.as_of, t.window_days) !== null && row.state === "follows");
  const columns = showEscapes ? ["Area", "Now", "Reverted", "Escaped", "Window"] : ["Area", "Now", "Reverted", "Window"];
  return (
    <section className="ap-set ar" aria-labelledby="ar-title" data-frame={override.frame ?? frameOf(rows, hasRestored, hasPromoted)}>
      <header className="ap-set-head">
        <h2 id="ar-title">Autopilot by area</h2>
      </header>
      <p className="ap-lead">
        Autopilot mode is the ceiling for each area (e.g. web/app). Under Full, areas start on On and earn Full after {t.promote_merges || 10} clean merges in {t.promote_window_days || 30} days. Reverts, confirmed escapes, or requested changes drop it to On; possible escapes do not. The Router doesn’t use escape counts.
      </p>
      <div className="ar-chips">
        <span className="ar-mk"><Folder size={12} aria-hidden />Repo: {project.name}</span>
        <span className="ar-mk">
          Repo ceiling: {modeName(areas.ceiling)} ·{" "}
          <a
            className="ar-link"
            href={routeHref({ name: "settings", section: "crew", repo: project.id })}
            onClick={(event) => {
              if (!event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) {
                event.preventDefault();
                navigate({ name: "settings", section: "crew", repo: project.id });
              }
            }}
          >
            Crew &amp; Bots
          </a>
        </span>
        <span className="ar-mk">Window: {plural(t.window_days, "day")}</span>
      </div>
      <small className="ar-sub">As of {asOf(areas.as_of)}</small>
      <div className="ar-table" role="table" aria-label="Autopilot by area" data-empty={rows.length === 0 ? "" : undefined} data-no-escapes={showEscapes ? undefined : ""}>
        <div className="ar-row ap-head" role="row">
          {columns.map((name) => <span key={name} role="columnheader">{name}</span>)}
        </div>
        {rows.map((row) => <AreaRow key={row.area_key} row={row} showEscapes={showEscapes} open={override.open} view={rowView(row, recentRestore(trail[row.area_key], areas.as_of, t.window_days) ?? recentPromotion(trail[row.area_key], areas.as_of, t.window_days), t, areas.ceiling)} />)}
      </div>
      {rows.length === 0 ? (
        <Panel title={`No area activity for ${project.name} in the last ${plural(t.window_days, "day")}`}>
          <p>
            Crew lists an area once merges are recorded for {project.name} in this {plural(t.window_days, "day")} window. Inspect recent approvals in the ledger or review repository settings in Crew &amp; Bots.
          </p>
          <div className="ar-acts">
            <Button small onClick={() => navigate({ name: "crew", tab: "approvals" })}>Open the ledger</Button>
            <Button small onClick={() => navigate({ name: "settings", section: "crew", repo: project.id })}>Crew &amp; Bots</Button>
          </div>
        </Panel>
      ) : null}
      {allThin ? (
        <Panel title={`Not enough data: each area has fewer than ${t.min_merges} merges`}>
          <p>A trip needs at least {t.min_merges} merges in the window. Below that Crew shows the merges themselves and changes nothing: no area is demoted on a handful of merges, and an area that was never measured says “Not measured”.</p>
        </Panel>
      ) : null}
      {rows.map((row) => (
        <AreaPanel
          key={row.area_key}
          row={row}
          restored={recentRestore(trail[row.area_key], areas.as_of, t.window_days)}
          promoted={recentPromotion(trail[row.area_key], areas.as_of, t.window_days)}
          t={t}
          open={override.open}
        />
      ))}
      {rows.length > 0 ? (
        <div className="ar-acts">
          <span className="ar-wide"><Button small onClick={() => navigate({ name: "crew", tab: "approvals" })}>Open the ledger</Button></span>
          {footerTarget ? <span className="ar-narrow"><OverrideButton area={footerTarget.area} onOpen={(anchor) => override.open(footerTarget, anchor)} /></span> : null}
        </div>
      ) : null}
      <p className="ar-note"><Info size={14} aria-hidden /><span>{GUARD_WORKERS}</span></p>
      {override.node}
    </section>
  );
}

/** Settings › Crew › Autopilot by area. */
export function AutonomyAreas() {
  const repo = useRepo();
  const route = useRoute();
  if (repo === "loading") return <Loading label="Reading Autopilot by area" rows={4} />;
  if (!repo) return (
    <Empty title="Autopilot by area needs a Git repository">
      <p>Choose a Git project in Crew settings, or add one to your workspace.</p>
      <Button small onClick={() => navigate({ name: "settings", section: "crew", repo: route.name === "settings" ? route.repo : undefined })}>Back to Crew settings</Button>
    </Empty>
  );
  return <RepositoryAreas project={repo} />;
}

function RepositoryAreas({ project }: { project: { id: string; name: string; several: boolean } }) {
  const areas = useAsync(`crew-areas:${project.id}`, (signal) => crewApi.areas(project.id, signal));
  const limits = useAsync("crew-thresholds", (signal) => crewApi.thresholds(signal), { keep: true });
  if (areas.status === "loading" || limits.status === "loading") return <Loading label="Reading Autopilot by area" rows={4} />;
  if (areas.status === "error") return <ErrorState title="Can't read Autopilot by area" failure={areas.error} onRetry={areas.reload} />;
  if (limits.status === "error") return <ErrorState title="Can't read Autopilot by area" failure={limits.error} onRetry={limits.reload} />;
  return <AreasView project={project} areas={areas.data} t={limits.data} reload={areas.reloadNow} />;
}
