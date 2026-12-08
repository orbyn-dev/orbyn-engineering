import { useEffect, useMemo, useState, type JSX } from "react";
import type { Project } from "../../../api/types";
import type { BackgroundRun } from "../../../generated/BackgroundRun";
import type { BackgroundStopReason } from "../../../generated/BackgroundStopReason";
import type { FlowCrewRow } from "../../../generated/FlowCrewRow";
import { navigate, routeHref, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { Empty, Loading } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import type { BackgroundRead } from "../autopilot/approvals/backgroundModel";
import { useBackground } from "../autopilot/approvals/useBackground";
import { when } from "../flow/live/model";
import { useFlowCrews } from "../flow/live/useFlow";
import { runWrite, useWrites } from "../writes/store";
import { BotFace, type BotState } from "../bot-faces";
import { toCanonicalBotRole, type HomeBotRole as BotRole } from "./botRole";
import { useCrewProfiles } from "./crewProfileStore";

export type ActivityFilter = "all" | "reviewer";
export type ActivityOutcome = "running" | "passed" | "blocked" | "attention";

export interface ActivityItem {
  id: string;
  taskId: string | null;
  role: BotRole;
  roleLabel: string;
  title: string;
  meta: string;
  botState: BotState;
  active: boolean;
  outcome: ActivityOutcome;
  errorMessage: string | null;
}

const STOP_REASON_COPY: Record<BackgroundStopReason, string> = {
  budget: "Stopped at run budget.",
  repeated_failure: "Stopped after repeated failures.",
  engine_error: "Reviewer engine stopped with an error.",
  disabled: "Turned off.",
};

const NOT_STARTED_COPY: Record<string, string> = {
  disk_low: "Not started: not enough free disk space.",
  no_engine: "Not started: no Reviewer engine configured.",
  folder_untrusted: "Not started: project folder is not trusted.",
};

function runErrorMessage(run: BackgroundRun): string | null {
  const scrubbed = run.review_reason?.trim();
  if (scrubbed) return scrubbed;
  if (run.stop_reason) return STOP_REASON_COPY[run.stop_reason];
  if (run.reason_code && Object.hasOwn(NOT_STARTED_COPY, run.reason_code)) {
    return NOT_STARTED_COPY[run.reason_code]!;
  }
  if (run.state === "stopped") return "Reviewer run failed to complete.";
  return null;
}

export function buildActivityItems(
  flowCrews: readonly FlowCrewRow[] | null | undefined,
  bgRead: BackgroundRead | null | undefined,
): ActivityItem[] {
  const items: ActivityItem[] = [];

  for (const crew of flowCrews ?? []) {
    const active = crew.tasks > crew.finished;
    items.push({
      id: `flow:${crew.id}`,
      taskId: crew.id,
      role: active ? "build" : "review",
      roleLabel: active ? "Builder" : "Reviewer",
      title: crew.label,
      meta: `${crew.tasks} ${crew.tasks === 1 ? "task" : "tasks"} · ${crew.finished} finished · ${when(crew.updated_at)}`,
      botState: active ? "working" : "idle",
      active,
      outcome: active ? "running" : "passed",
      errorMessage: null,
    });
  }

  if (bgRead) {
    const crewMap = new Map(bgRead.crews.map((crew) => [crew.id, crew]));
    for (const [crewId, runs] of Object.entries(bgRead.runs)) {
      const crew = crewMap.get(crewId);
      for (const run of runs) {
        const running = run.state === "running";
        const waiting = run.state === "needs_review";
        const stopped = run.state === "stopped";
        const errorMessage = stopped || run.stop_reason === "engine_error" ? runErrorMessage(run) : null;
        const botState: BotState = running
          ? "working"
          : waiting
            ? "waiting"
            : stopped
              ? "failed"
              : "idle";
        const outcome: ActivityOutcome = running
          ? "running"
          : waiting
            ? "attention"
            : run.stop_reason === "engine_error" || run.reason_code === "no_engine"
              ? "attention"
              : "blocked";
        items.push({
          id: `bg:${run.id}`,
          taskId: run.task_id ?? null,
          role: running ? "build" : "review",
          roleLabel: running ? "Builder" : "Reviewer",
          title: crew ? crew.name : run.id,
          meta: `${run.turns_spent} turns · ${run.minutes_spent} min · ${run.state.replaceAll("_", " ")} · ${when(run.started_at)}`,
          botState,
          active: running,
          outcome,
          errorMessage,
        });
      }
    }
  }

  return items;
}

export function BackgroundActivityReader({
  projectId,
  onData,
}: {
  projectId: string;
  onData(data: BackgroundRead | null): void;
}): null {
  const read = useBackground(projectId);
  useEffect(() => {
    onData(read.data ?? null);
    return () => {
      onData(null);
    };
  }, [read.data, onData]);
  return null;
}

export interface CrewActivityTabProps {
  project: Project | null;
  flowCrews?: ReturnType<typeof useFlowCrews>;
  bgRead?: BackgroundRead | null;
  initialFilter?: ActivityFilter;
}

function OwnFlowCrewsActivity(
  props: Omit<CrewActivityTabProps, "flowCrews">,
): JSX.Element {
  const flowCrews = useFlowCrews();
  return <CrewActivityContent {...props} flowCrews={flowCrews} />;
}

export function CrewActivityTab(props: CrewActivityTabProps): JSX.Element {
  if (props.flowCrews === undefined) {
    return <OwnFlowCrewsActivity {...props} />;
  }
  return <CrewActivityContent {...props} flowCrews={props.flowCrews} />;
}

function CrewActivityContent({
  project,
  flowCrews,
  bgRead: providedBgRead,
  initialFilter,
}: Omit<CrewActivityTabProps, "flowCrews"> & {
  flowCrews: ReturnType<typeof useFlowCrews>;
}): JSX.Element {
  const route = useRoute();
  const routeFilter: ActivityFilter =
    route.name === "crew" && route.tab === "activity" && route.filter === "reviewer"
      ? "reviewer"
      : "all";
  const [filter, setFilter] = useState<ActivityFilter>(initialFilter ?? routeFilter);

  useEffect(() => {
    if (initialFilter !== undefined) {
      setFilter(initialFilter);
    } else {
      setFilter(routeFilter);
    }
  }, [initialFilter, routeFilter]);

  const [internalBg, setInternalBg] = useState<BackgroundRead | null>(null);
  const bgRead = providedBgRead !== undefined ? providedBgRead : internalBg;
  const botAnimations = useCrewProfiles((state) => state.global.botAnimations);
  const uiAnimations = useUi((state) => state.botAnimations);
  const ops = useWrites((state) => state.ops);
  const animated = uiAnimations && botAnimations !== "off";

  const items = useMemo(
    () => buildActivityItems(flowCrews.data, bgRead),
    [flowCrews.data, bgRead],
  );
  const reviewerItems = useMemo(
    () => items.filter((item) => item.role === "review"),
    [items],
  );
  const visibleItems = filter === "reviewer" ? reviewerItems : items;

  const passedCount = reviewerItems.filter((item) => item.outcome === "passed").length;
  const blockedCount = reviewerItems.filter((item) => item.outcome === "blocked").length;
  const attentionCount = reviewerItems.filter((item) => item.outcome === "attention").length;

  const loading = flowCrews.status === "loading" && items.length === 0;
  const setupHref = routeHref({
    name: "crew",
    tab: "setup",
    ...(project ? { repo: project.id } : {}),
  });

  const pickFilter = (next: ActivityFilter) => {
    setFilter(next);
    window.history.replaceState(
      window.history.state,
      "",
      routeHref(
        next === "reviewer"
          ? { name: "crew", tab: "activity", filter: "reviewer" }
          : { name: "crew", tab: "activity" },
      ),
    );
  };

  return (
    <div className="ch-body">
      {providedBgRead === undefined && project?.is_git ? (
        <BackgroundActivityReader projectId={project.id} onData={setInternalBg} />
      ) : null}

      <div className="ch-filter-bar" role="group" aria-label="Filter activity">
        <button
          type="button"
          className="ch-filter-pill"
          aria-pressed={filter === "all"}
          onClick={() => pickFilter("all")}
        >
          All
        </button>
        <button
          type="button"
          className="ch-filter-pill"
          aria-pressed={filter === "reviewer"}
          onClick={() => pickFilter("reviewer")}
        >
          Reviewer
        </button>
      </div>

      <section className="ch-reviewer-ledger" aria-label="Reviewer ledger">
        <div className="ch-ledger-head">
          <BotFace role="reviewer" state={attentionCount > 0 ? "waiting" : "idle"} size={24} halo animated={animated} />
          <strong>Reviewer ledger</strong>
        </div>
        <div className="ch-ledger-counts">
          <span className="ch-ledger-stat ch-ledger-tone-ok">
            Passed {passedCount}
          </span>
          <span className="ch-ledger-stat ch-ledger-tone-no">
            Blocked {blockedCount}
          </span>
          <span className="ch-ledger-stat ch-ledger-tone-am">
            Needs attention {attentionCount}
          </span>
        </div>
      </section>

      {loading ? (
        <Loading label="Reading crew activity" rows={3} />
      ) : visibleItems.length === 0 ? (
        <Empty
          title={
            filter === "reviewer"
              ? "No Reviewer runs yet"
              : "No delegated runs yet"
          }
        >
          <p>
            {filter === "reviewer"
              ? "Review gate outcomes and Reviewer bot checks will appear here."
              : "Active and recent bot tasks and background runs will appear here."}
          </p>
        </Empty>
      ) : (
        <div className="ch-pv-list" role="list" aria-label="Crew activity">
          {visibleItems.map((item) => {
            const op = item.taskId ? ops[item.taskId] : undefined;
            const busy = op?.phase === "busy";
            return (
              <article key={item.id} className="ch-pv-row" role="listitem">
                <BotFace
                  role={toCanonicalBotRole(item.role)}
                  state={item.botState}
                  size={24}
                  halo
                  animated={animated}
                />
                <div className="ch-pv-main">
                  <div className="ch-pv-title">
                    <b>{item.title}</b>
                    <span className="ch-pv-role">{item.roleLabel}</span>
                  </div>
                  <span className="ch-pv-meta">{item.meta}</span>
                  {item.errorMessage ? (
                    <div className="ch-pv-error" role="alert">
                      <span>{item.errorMessage}</span>
                      <a className="ch-fix-link" href={setupHref}>
                        Fix Reviewer model
                      </a>
                    </div>
                  ) : null}
                  {op?.phase === "failed" ? (
                    <p className="ch-error" role="alert">
                      {op.message}
                    </p>
                  ) : null}
                </div>
                <div className="ch-pv-actions">
                  {item.active ? (
                    <Button
                      tone="quiet"
                      small
                      disabled={busy}
                      onClick={() => {
                        if (item.taskId) {
                          void runWrite("cancel", item.taskId, "", () => {
                            void flowCrews.reload();
                          });
                        } else {
                          navigate({ name: "crew", tab: "flow" });
                        }
                      }}
                    >
                      Stop
                    </Button>
                  ) : (
                    <Button
                      tone="quiet"
                      small
                      disabled={busy}
                      onClick={() => {
                        if (item.taskId) {
                          navigate({ name: "crew", tab: "flow", task: item.taskId });
                        } else {
                          navigate({ name: "crew", tab: "flow" });
                        }
                      }}
                    >
                      Resume
                    </Button>
                  )}
                  <Button
                    tone="quiet"
                    small
                    onClick={() =>
                      navigate({
                        name: "crew",
                        tab: "setup",
                        ...(project ? { repo: project.id } : {}),
                      })
                    }
                  >
                    Reassign
                  </Button>
                </div>
              </article>
            );
          })}
        </div>
      )}
    </div>
  );
}
