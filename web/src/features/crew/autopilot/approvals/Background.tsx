import { Plus, Workflow } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { toFailure } from "../../../../lib/useAsync";
import { Button } from "../../../../ui/controls";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { navigate } from "../../../../product/state/route";
import { useVisibleProjects } from "../../../../product/state/workspace";
import { useRepo } from "./AutonomyAreas";
import { BackgroundCreate } from "./BackgroundCreate";
import { backgroundView, type BackgroundCrew, type BackgroundRun, type BackgroundView } from "./backgroundModel";
import { RunPanel } from "./RunPanel";
import { useRunFocus } from "./runFocus";
import { useWatchFocus } from "./watchFocus";
import { WatchPanel } from "./WatchPanel";

export type { BackgroundCrew, BackgroundRun, BackgroundView } from "./backgroundModel";
import { crewApi } from "./api";
import { MODE_COPY, TEMPLATES, TRIGGERS } from "./copy";
import type { Mode, TemplateId, TriggerId } from "./model";
import { Chip } from "./parts";
import { useBackground } from "./useBackground";
import { whenLong } from "./when";

const templateName = (id: TemplateId) => TEMPLATES.find((one) => one.id === id)?.short ?? id;
/** A crew's state as the design draws it: Needs review, Running, Idle, and a stopped crew with its reason. */
// Crew Designs (background-list, background-narrow-panel): Needs review and Stopped are amber; Idle and Running are the plain outline
// chip, and Running has no spinner. background-runs draws the soft chip instead of amber. The shared Chip's dim tone is that outline
// chip, so Running and Idle take it.
export const statusTone = (status: string): "am" | "dim" => (status.startsWith("Stopped") || status === "Needs review" ? "am" : "dim");
const hasMode = (rows: { mode: Mode | null }[]) => rows.length > 0 && rows.every((row) => row.mode !== null);

function shouldRestoreFocus(detailNode: HTMLElement | null): boolean {
  const active = document.activeElement;
  if (!active || active === document.body || active === document.documentElement) return true;
  return detailNode ? detailNode.contains(active) : false;
}

function findReturnFocusTarget(listNode: HTMLElement, crewId: string | null): HTMLElement | null {
  if (crewId) {
    for (const button of listNode.querySelectorAll<HTMLButtonElement>("button[data-watch-id]")) {
      if (button.dataset.watchId === crewId && !button.disabled) return button;
    }
  }
  const table = listNode.querySelector<HTMLElement>('[role="table"][aria-label="Background crews"]');
  const firstWatch = table?.querySelector<HTMLElement>("button.ap-watch-name:not(:disabled)");
  if (firstWatch) return firstWatch;
  const firstRowControl = table?.querySelector<HTMLElement>('[role="row"] button:not(:disabled)');
  if (firstRowControl) return firstRowControl;
  const heading = listNode.querySelector<HTMLElement>('h2[tabindex="-1"]');
  if (heading) return heading;
  return listNode;
}

function CrewRows({ crews, onToggle, onOpenWatch, busy }: { crews: BackgroundCrew[]; onToggle?(crew: BackgroundCrew, enabled: boolean): void; onOpenWatch?(crew: BackgroundCrew): void; busy?: ReadonlySet<string> }) {
  const mode = hasMode(crews);
  return (
    <div className={mode ? "ap-bg ap-bg-crews" : "ap-bg ap-bg-solo ap-bg-crews"} role="table" aria-label="Background crews">
      <div className="ap-bg-row ap-head" role="row">
        {["Crew", "Starts when", "Last run or check", "State", "Switch", ...(mode ? ["Autopilot"] : [])].map((name) => <span key={name} role="columnheader">{name}</span>)}
      </div>
      {crews.map((crew) => (
        <div key={crew.id} className="ap-bg-row" role="row">
          <span role="cell">
            {crew.watch ? (
              <button type="button" className="ap-watch-name" data-watch-id={crew.id} aria-label={`Open the ${crew.name} watch`} onClick={() => onOpenWatch?.(crew)}>
                <b>{crew.name}</b>
                <small>{crew.watch.subLine}</small>
              </button>
            ) : (
              <><b>{crew.name}</b><small>Template: {templateName(crew.template)}</small></>
            )}
          </span>
          <span role="cell" className="ap-clip">{crew.startsWhen}</span>
          <span role="cell" className="ap-clip">
            {crew.lastRun ?? "Never run"}
            {crew.dailyBudgetReached && crew.nextWindowAt && !crew.lastRun?.includes("next window") ? (
              <small className="ap-muted">Next window {whenLong(crew.nextWindowAt)}</small>
            ) : null}
          </span>
          <span role="cell">
            {crew.watch ? (
              <span className="ap-chips">
                <Chip tone={crew.watch.chip.tone}>{crew.watch.chip.text}</Chip>
                {crew.watch.flaky ? <Chip tone="am">Flaky</Chip> : null}
                {crew.dailyBudgetReached ? <Chip tone="dim">Daily budget reached</Chip> : null}
              </span>
            ) : crew.status ? (
              <Chip tone={statusTone(crew.status)}>{crew.status}</Chip>
            ) : null}
          </span>
          <span role="cell">
            {/* aria-disabled, not disabled: the switch keeps focus while its write is in flight. */}
            <button type="button" role="switch" aria-checked={crew.enabled} aria-label={`${crew.name}, ${crew.enabled ? "On" : "Off"}`} className="ap-switch" disabled={!onToggle} aria-disabled={busy?.has(crew.id) || undefined} onClick={() => { if (!busy?.has(crew.id)) onToggle?.(crew, !crew.enabled); }}>
              {crew.enabled ? "On" : "Off"}
            </button>
          </span>
          {mode && crew.mode ? <span role="cell"><Chip tone="plain">{MODE_COPY[crew.mode].name}</Chip></span> : null}
        </div>
      ))}
    </div>
  );
}

/** The 320 px side panel: each background crew is a small card with its trigger and state. */
export function BackgroundCards({ crews, onOpen }: { crews: BackgroundCrew[]; onOpen?(crew: BackgroundCrew): void }) {
  return (
    <ul className="ap-cards" aria-label="Background crews">
      {crews.map((crew) => (
        <li key={crew.id}>
          <button type="button" className="ap-card" onClick={() => onOpen?.(crew)}>
            <span className="ap-card-top">
              <b>{crew.name}</b>
              <span className="ap-chips">
                <Chip tone={crew.status ? statusTone(crew.status) : "plain"}>{crew.status ?? (crew.enabled ? "On" : "Off")}</Chip>
                {crew.watch?.flaky ? <Chip tone="am">Flaky</Chip> : null}
                {crew.watch && crew.dailyBudgetReached ? <Chip tone="dim">Daily budget reached</Chip> : null}
              </span>
            </span>
            <small>{crew.startsWhen}</small>
            {crew.dailyBudgetReached && crew.nextWindowAt ? <small>Next window {whenLong(crew.nextWindowAt)}</small> : null}
          </button>
        </li>
      ))}
    </ul>
  );
}

function Runs({ runs }: { runs: BackgroundRun[] }) {
  const mode = hasMode(runs);
  return (
    <section className="ap-block" aria-label="Recent runs">
      <header className="ap-set-head"><h3>Recent runs</h3><Chip tone="plain">Preview</Chip></header>
      <div className={mode ? "ap-bg" : "ap-bg ap-bg-solo"} role="table" aria-label="Recent runs">
        <div className="ap-bg-row ap-head" role="row">
          {["Run", "Started by", "Result", "State", ...(mode ? ["Autopilot"] : [])].map((name) => <span key={name} role="columnheader">{name}</span>)}
        </div>
        {runs.map((run) => (
          <div key={run.id} className="ap-bg-row" role="row">
            <span role="cell"><b>{run.name}</b><small>Template: {templateName(run.template)}</small></span>
            <span role="cell" className="ap-clip">{run.startedBy}</span>
            {run.note ? <span role="cell">{run.result ? <>{run.result}<br /></> : null}<small className="ap-muted">{run.note}</small></span> : <span role="cell" className="ap-clip">{run.result}</span>}
            <span role="cell">{run.state ? <Chip tone={run.state === "Stopped" || run.state === "Not started" ? "am" : run.state === "Failed" ? "no" : run.state === "Merged" ? "ok" : run.state === "Needs review" ? "plain" : "dim"}>{run.reason ? `${run.state} · ${run.reason}` : run.state}</Chip> : null}</span>
            {mode && run.mode ? <span role="cell"><Chip tone="plain">{MODE_COPY[run.mode].name}</Chip></span> : null}
          </div>
        ))}
      </div>
    </section>
  );
}

function Templates({ onUse }: { onUse?(template: TemplateId): void }) {
  return (
    <section className="ap-block" id="ap-templates" aria-label="Templates">
      <header className="ap-set-head"><h3>Templates</h3><Chip tone="plain">Preview</Chip></header>
      <div className="ap-templates">
        {TEMPLATES.map((template) => (
          <article key={template.id} className="ap-box" aria-label={template.name}>
            <h4><Workflow size={14} aria-hidden />{template.name}</h4>
            <p className="ap-muted">Starts when: {template.starts}</p>
            <p>{template.does}</p>
            <Button small disabled={!onUse} onClick={() => onUse?.(template.id)} aria-label={`Use this template: ${template.name}`}>Use this template</Button>
          </article>
        ))}
      </div>
    </section>
  );
}

function Triggers({ configured }: { configured?: Partial<Record<TriggerId, string>> }) {
  return (
    <section className="ap-block" aria-label="Triggers">
      <header className="ap-set-head"><h3>Triggers</h3><Chip tone="plain">Preview</Chip></header>
      <div className="ap-bg ap-trig" role="table" aria-label="Triggers">
        <div className="ap-bg-row ap-head" role="row">
          {["Starts when", "Configured as", "How repeats are handled"].map((name) => <span key={name} role="columnheader">{name}</span>)}
        </div>
        {TRIGGERS.map((trigger) => (
          <div key={trigger.id} className="ap-bg-row" role="row">
            <span role="cell"><b>{trigger.name}</b></span>
            <span role="cell" className={configured?.[trigger.id] ? "ap-file" : "ap-muted"}>{configured?.[trigger.id] ?? "Not set"}</span>
            <span role="cell">{trigger.repeats}</span>
          </div>
        ))}
      </div>
    </section>
  );
}

interface PageProps {
  view: BackgroundView;
  onToggle?(crew: BackgroundCrew, enabled: boolean): void;
  /** The crews whose switch is being written. */
  busy?: ReadonlySet<string>;
  /** The repository the crews belong to, drawn as a plain label. */
  repo?: string;
  /** The page has no git project: nothing is listed, and Create and the templates say why they are off. */
  noRepo?: boolean;
  /** A line above the list, such as the read stopping before the end. */
  notice?: string;
  /** Opens the create dialog; without it the page draws its button disabled. */
  onCreate?(): void;
  onUseTemplate?(template: TemplateId): void;
  /** Opens one watch's page; a watch whose read answered only. */
  onOpenWatch?(crew: BackgroundCrew): void;
  /** Optional ref to the list page root for return-focus restoration. */
  sectionRef?: RefObject<HTMLElement | null>;
}

export function BackgroundPageView({ view, onToggle, busy, repo, noRepo, notice, onCreate, onUseTemplate, onOpenWatch, sectionRef }: PageProps) {
  const templates = useRef<HTMLDivElement>(null);
  const none = view.crews.length === 0;
  // Watches in this list: the frame's count line, its note, and (after a create) the baseline note for the one just made.
  const watches = view.crews.filter((crew) => crew.watch);
  const notChecked = watches.find((crew) => crew.watch?.chip.text === "Not checked yet");
  return (
    <section ref={sectionRef} className="ap-page" aria-label="Background crews" tabIndex={-1}>
      {noRepo ? (
        <Empty title="No git project">
          <p>Background crews belong to a git project, so Create and the templates are off until one is open.</p>
        </Empty>
      ) : none ? (
        <Empty title="No background crews yet">
          <p>A background crew starts when something happens in the repo, like CI failing or a dependency update, runs the whole flow, and waits for your review.</p>
          <Button small onClick={() => templates.current?.scrollIntoView?.({ block: "start" })}>See the templates</Button>
        </Empty>
      ) : (
        <>
          <header className="ap-set-head">
            <h2 tabIndex={-1}>Background crews<span className="ap-num"> {view.total ?? view.crews.length}</span></h2>
            {repo ? <span className="ap-muted ap-repo">{repo}</span> : null}
            <Chip tone="plain">Preview</Chip>
            <Chip tone="plain">This device</Chip>
            <span className="ap-spacer" />
            <Button small tone="primary" icon={<Plus size={14} aria-hidden />} disabled={!onCreate} onClick={onCreate}>New background crew</Button>
          </header>
          {notice ? <p className="ap-muted" role="status">{notice}</p> : null}
          <CrewRows crews={view.crews} onToggle={onToggle} onOpenWatch={onOpenWatch} busy={busy} />
          {watches.length ? (
            <>
              <p className="ap-bg-note">{watches.length} of 10 watches in this project.</p>
              <section className="ap-box" aria-label="A watch makes no model call">
                <h4>A watch makes no model call</h4>
                <p>Runs on schedule and acts once when status flips from passing to failing (Needs you row or crew start). Three consecutive errors raise one row.</p>
              </section>
              {notChecked ? (
                <section className="ap-box" aria-label="The first check is a baseline">
                  <h4>The first check is a baseline</h4>
                  <p>When you turn {notChecked.name} on, its first check is recorded and never raises, even if it fails. The row then reads Passing or Failing.</p>
                </section>
              ) : null}
            </>
          ) : null}
          <section className="ap-box">
            <h4>Each run has a budget</h4>
            <p>A background crew’s budget is set when it is created: a number of turns and a number of minutes for each run. A run that reaches either one is Stopped with the reason Budget.</p>
          </section>
          {view.runs.length ? <Runs runs={view.runs} /> : null}
        </>
      )}
      <div ref={templates}><Templates onUse={onUseTemplate} /></div>
      <Triggers configured={view.configured} />
    </section>
  );
}

/** Background crews of the repo the page is about, read from the Crew routes. Without a git project nothing is read or listed. */
export function BackgroundTab() {
  const repo = useRepo();
  const visible = useVisibleProjects();
  // A watch or run asked for from another screen opens on that project; the pick outlives the one-shot ask.
  const askedWatch = useWatchFocus((state) => state.project);
  const askedRun = useRunFocus((state) => state.project);
  const asked = askedRun ?? askedWatch;
  const [picked, setPicked] = useState<string | null>(asked);
  if (asked && asked !== picked) setPicked(asked);
  // Without a git project, <Background /> never mounts to consume one-shot focuses; clear them once settled on null.
  const hasRunAsk = useRunFocus((state) => state.id !== null || state.project !== null);
  const hasWatchAsk = useWatchFocus((state) => state.id !== null || state.project !== null);
  useEffect(() => {
    if (repo !== null) return;
    if (hasRunAsk) useRunFocus.getState().clear();
    if (hasWatchAsk) useWatchFocus.getState().clear();
  }, [repo, hasRunAsk, hasWatchAsk]);
  if (repo === "loading") return <Loading label="Reading background crews" rows={4} />;
  if (!repo) return <BackgroundPageView view={{ crews: [], runs: [] }} noRepo />;
  const chosen = picked ? visible?.find((one) => one.id === picked && one.is_git) : undefined;
  // Keyed by project: a run or watch page opened in one project never shows over another.
  return <Background key={chosen?.id ?? repo.id} project={chosen?.id ?? repo.id} repo={chosen?.name ?? repo.name} />;
}

function Background({ project, repo }: { project: string; repo: string }) {
  const read = useBackground(project);
  const [creating, setCreating] = useState<{ template?: TemplateId } | null>(null);
  const [openWatch, setOpenWatch] = useState<string | null>(null);
  const [openRun, setOpenRun] = useState<string | null>(null);
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set());
  const [refused, setRefused] = useState<string | null>(null);
  const detailRef = useRef<HTMLElement | null>(null);
  const listRef = useRef<HTMLElement | null>(null);
  const restoreFocusRef = useRef<{ crewId: string | null } | null>(null);
  const prevDetailCrewRef = useRef<string | null>(null);
  // A Needs you row (or another screen) asked for one watch: open it once the crews are read, then clear the ask.
  const asked = useWatchFocus((state) => state.id);
  useEffect(() => {
    if (!asked) return;
    setCreating(null);
    setOpenWatch(asked);
    setOpenRun(null);
    useWatchFocus.getState().clear();
  }, [asked]);
  // A Review queue row asked for one background run: open its run page once ready, then clear the ask.
  const askedRun = useRunFocus((state) => state.id);
  useEffect(() => {
    if (!askedRun) return;
    setCreating(null);
    setOpenRun(askedRun);
    setOpenWatch(null);
    useRunFocus.getState().clear();
  }, [askedRun]);
  // The open watch's page: only a watch whose own read answered draws one, and a crew gone from a later read falls back to the list.
  const opened = openWatch ? read.data?.crews.find((one) => one.id === openWatch) : undefined;
  const openedWatch = opened ? read.data?.watches?.[opened.id] : undefined;
  const runCrewId = openRun
    ? (openWatch ?? Object.entries(read.data?.runs ?? {}).find(([, runs]) => runs.some((run) => run.id === openRun))?.[0] ?? null)
    : null;
  const listMounted = read.status !== "loading" && Boolean(read.data) && !openRun && !(opened && openedWatch);
  const detailCrewId = openRun ? runCrewId : (opened && openedWatch ? opened.id : null);
  useLayoutEffect(() => {
    const prevCrew = prevDetailCrewRef.current;
    prevDetailCrewRef.current = listMounted ? null : detailCrewId;
    if (!listMounted) return;
    const pending = restoreFocusRef.current;
    restoreFocusRef.current = null;
    const targetCrewId = pending ? pending.crewId : (prevCrew !== null ? prevCrew : undefined);
    if (targetCrewId === undefined) return;
    const listNode = listRef.current;
    if (!listNode) return;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement && !listNode.contains(active)) return;
    findReturnFocusTarget(listNode, targetCrewId)?.focus({ preventScroll: true });
  }, [listMounted, detailCrewId]);
  if (read.status === "loading") return <Loading label="Reading background crews" rows={4} />;
  if (!read.data) return <ErrorState title="Can’t read background crews" failure={read.error!} onRetry={() => void read.reload()} />;
  const view = backgroundView(read.data, new Date());
  /** A switch writes for the crew by id; a watch's own page uses the same one. */
  const toggle = (crew: Pick<BackgroundCrew, "id" | "name" | "enabled">, enabled: boolean) => {
    const mark = (on: boolean) => setBusy((now) => { const next = new Set(now); if (on) next.add(crew.id); else next.delete(crew.id); return next; });
    mark(true);
    setRefused(null);
    void (enabled ? crewApi.backgroundEnable(crew.id) : crewApi.backgroundDisable(crew.id))
      .then(() => read.reload(), (failure: unknown) => setRefused(toFailure(failure).message))
      .finally(() => mark(false));
  };
  const more = read.data.total > read.data.crews.length;
  // "Open the run" opens the newest run of the watch's own runs read: the banner names the change that started it, and no run
  // id travels with a change row. A watch whose runs read holds none draws no button.
  const startedRun = opened ? read.data.runs[opened.id]?.[0] : undefined;
  // The run the newest started template created, when the change row names it; older rows name none, so the crew's newest run stands in.
  const changeRunId = openedWatch?.changes.find((change) => change.action === "started_template")?.run_id ?? undefined;
  const openRunId = changeRunId ?? startedRun?.id;
  const shared = (
    <>
      {refused ? <p className="ap-error" role="alert">{refused}</p> : null}
      {/* A read that failed after one that worked keeps the crews on screen and says so. */}
      {read.status === "error" ? <ErrorState compact title="Can’t refresh background crews" failure={read.error} onRetry={() => void read.reload()} /> : null}
    </>
  );
  // The run's own page replaces the list like the watch page does; its back control returns to Recent runs.
  if (openRun) {
    return (
      <>
        {shared}
        <RunPanel
          key={openRun}
          runId={openRun}
          sectionRef={detailRef}
          onBack={() => {
            if (shouldRestoreFocus(detailRef.current)) restoreFocusRef.current = { crewId: runCrewId };
            setOpenRun(null);
            setOpenWatch(null);
          }}
        />
      </>
    );
  }
  if (opened && openedWatch) {
    return (
      <>
        {shared}
        <WatchPanel
          crew={opened}
          watch={openedWatch}
          repo={repo}
          busy={busy.has(opened.id)}
          sectionRef={detailRef}
          onBack={() => {
            if (shouldRestoreFocus(detailRef.current)) restoreFocusRef.current = { crewId: opened.id };
            setOpenWatch(null);
          }}
          onToggle={toggle}
          onOpenNeeds={() => navigate({ name: "crew", tab: "inbox" })}
          onOpenRun={openRunId ? () => setOpenRun(openRunId) : undefined}
          taskId={startedRun?.task_id ?? null}
        />
      </>
    );
  }
  return (
    <>
      {shared}
      <BackgroundPageView
        view={view}
        repo={repo}
        notice={more ? `Showing ${read.data.crews.length} of ${read.data.total} background crews.` : undefined}
        onToggle={toggle}
        busy={busy}
        onCreate={() => setCreating({})}
        onUseTemplate={(template) => setCreating({ template })}
        onOpenWatch={(crew) => {
          restoreFocusRef.current = null;
          setOpenWatch(crew.id);
        }}
        sectionRef={listRef}
      />
      {creating ? <BackgroundCreate project={project} template={creating.template} onClose={() => setCreating(null)} onCreated={() => void read.reload()} /> : null}
    </>
  );
}
