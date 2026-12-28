import { CalendarClock, CirclePlay, Pause, Pencil, Play } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { listScheduledTasks, runScheduledTask, setScheduledTaskEnabled } from "../api";
import type { ScheduledTask } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useWaited } from "../../../lib/motion";
import { useNow } from "../../../lib/useNow";
import { scheduleLabel, taskStatus } from "../../../product/tasks/taskSchedule";
import { submitTaskAction, useTaskActions, useTaskListRefresh } from "../../../product/tasks/taskActions";
import { useConnectionKind } from "../../../product/state/connection";
import { DRow } from "../../../product/ui/DetailRows";
import { navigate, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { Button, IconButton } from "../../../ui/controls";


/** Tasks bound to this thread, with the same run, pause and edit controls as Settings. */
export function ThreadAutomations({ threadId }: { threadId: string }) {
  const tasks = useAsync(`details-tasks:${threadId}`, (signal) => listScheduledTasks(signal));
  // A write for another thread needs neither a render nor another task read here.
  const includesTask = useCallback((id: string) => (
    tasks.data === null || tasks.data.some((task) => task.thread_id === threadId && task.id === id)
  ), [tasks.data, threadId]);
  const actions = useTaskActions(useShallow((pending) => new Set([...pending.keys()].filter(includesTask))));
  const offline = useConnectionKind() !== null;
  const [pending, setPending] = useState<Record<string, boolean>>({});
  const [saved, setSaved] = useState<{
    threadId: string;
    name: string;
    enabled: boolean;
    rows: ScheduledTask[];
  } | null>(null);
  const rows = useRef(tasks.data);
  useEffect(() => { if (offline) setSaved(null); }, [offline]);
  const shownThread = useRef<string | null>(threadId);
  useLayoutEffect(() => {
    rows.current = tasks.data;
  });
  useLayoutEffect(() => {
    shownThread.current = threadId;
    return () => { shownThread.current = null; };
  }, [threadId]);
  const pushToast = useUi((state) => state.pushToast);
  const route = useRoute();
  const inSettings = route.name === "settings" || route.name === "tasks";
  const wasInSettings = useRef(inSettings);
  const bound = (tasks.data ?? []).filter((task) => task.thread_id === threadId);
  const now = useNow(bound.some((task) => task.enabled && task.next_run_at !== null), 30_000);
  const reload = tasks.reload;
  useTaskListRefresh(reload, includesTask);
  const dueAt = bound.reduce(
    (earliest, task) =>
      task.enabled && task.next_run_at ? Math.min(earliest, new Date(task.next_run_at).getTime()) : earliest,
    Number.POSITIVE_INFINITY,
  );
  const refreshedAt = useRef(Date.now());

  useEffect(() => {
    if (wasInSettings.current && !inSettings) void reload();
    wasInSettings.current = inSettings;
  }, [inSettings, reload]);

  // A fired task gets a new next_run_at in the service. Re-read once the old one
  // passes so the row cannot stay "overdue" while the task keeps running.
  useEffect(() => {
    if (!Number.isFinite(dueAt) || now < dueAt + 5_000 || now - refreshedAt.current < 60_000) return;
    refreshedAt.current = now;
    void reload();
  }, [dueAt, now, reload]);

  const [expanded, setExpanded] = useState(false);
  const timestampFormat = useUi((state) => state.timestampFormat);
  const waited = useWaited(tasks.status === "loading");
  const icon = <CalendarClock size={16} aria-hidden />;
  if (tasks.status === "loading") return <DRow icon={icon} label="Automations" loading waited={waited} />;
  if (tasks.status === "error" && (bound.length === 0 || saved?.rows !== tasks.data)) {
    return (
      <DRow
        icon={icon}
        label="Automations"
        title={tasks.error.message}
        value={<span className="t3">Couldn’t load automations.</span>}
        extra={
          <Button small tone="quiet" onClick={tasks.reload}>
            Retry
          </Button>
        }
      >
        <ManageLink />
      </DRow>
    );
  }
  if (bound.length === 0) return <DRow icon={icon} label="Automations" value={<span className="t3">None on this thread</span>} />;
  const clock = (iso: string) =>
    new Date(iso).toLocaleTimeString(undefined, {
      hour: "2-digit",
      minute: "2-digit",
      hour12: timestampFormat === "locale" ? undefined : timestampFormat === "12-hour",
    });
  const upcoming = bound
    .filter((task) => (pending[task.id] ?? task.enabled) && task.next_run_at)
    .map((task) => task.next_run_at as string)
    .sort()[0];

  const toggle = async (task: ScheduledTask, enabled: boolean) => {
    setPending((current) => ({ ...current, [task.id]: enabled }));
    let row: ScheduledTask;
    try {
      row = await setScheduledTaskEnabled(task.id, enabled);
    } catch (failure) {
      if (shownThread.current === threadId) {
        pushToast(`Couldn't ${enabled ? "resume" : "pause"} ${task.name}. ${toFailure(failure).message}`);
      }
      finish();
      return;
    }

    if (shownThread.current !== threadId) {
      finish();
      return;
    }
    if (rows.current) {
      // The POST returns the saved row. Keep it even when the follow-up GET
      // fails, and fence reads started before the save with setData.
      const next = rows.current.map((entry) => entry.id === row.id ? row : entry);
      rows.current = next;
      tasks.setData(next);
      setSaved({ threadId, name: row.name, enabled: row.enabled, rows: next });
    }
    finish();

    function finish() {
      setPending((current) => {
        const next = { ...current };
        delete next[task.id];
        return next;
      });
    }
  };

  const run = async (task: ScheduledTask) => {
    try {
      await runScheduledTask(task.id);
    } catch (failure) {
      pushToast(`Couldn't run ${task.name}. ${toFailure(failure).message}`);
    }
  };

  return (
    <DRow
      icon={icon}
      label="Automations"
      ariaLabel="Automations"
      expanded={expanded}
      onClick={() => setExpanded(!expanded)}
      value={<span className="t2">{bound.length === 1 ? "1 task" : `${bound.length} tasks`}</span>}
      sub={
        tasks.status === "error"
          ? "Couldn’t refresh automations."
          : upcoming
            ? `Next run ${clock(upcoming)}`
            : bound.every((task) => !(pending[task.id] ?? task.enabled))
              ? "Paused"
              : undefined
      }
    >
      {expanded ? (
        <>
          <ul className="dauto" aria-label="Automations">
            {bound.map((task) => {
              const blocked = offline || tasks.refreshing || actions.has(task.id);
              const { tone, text } = taskStatus(task);
              const enabled = pending[task.id] ?? task.enabled;
              const when = !enabled ? "Paused" : task.next_run_at ? `Next run ${clock(task.next_run_at)}` : null;
              return (
                <li key={task.id} className="dtask" role="group" aria-label={task.name}>
                  <span className="dtext">
                    <b title={task.name}>{task.name}</b>
                    <small className={tone === "fail" ? "is-failed" : undefined}>{[scheduleLabel(task.schedule), text, when].filter(Boolean).join(" · ")}</small>
                  </span>
                  <span className="end">
                    <IconButton label={enabled ? `Pause ${task.name}` : `Resume ${task.name}`} disabled={blocked} onClick={() => void submitTaskAction(task.id, "toggle", () => toggle(task, !enabled))}>
                      {enabled ? <Pause size={14} aria-hidden /> : <CirclePlay size={14} aria-hidden />}
                    </IconButton>
                    {task.schedule.kind === "webhook" ? null : (
                      <IconButton label={`Run now: ${task.name}`} disabled={blocked} onClick={() => void submitTaskAction(task.id, "run", () => run(task))}>
                        <Play size={14} aria-hidden />
                      </IconButton>
                    )}
                    <IconButton
                      label={`Edit ${task.name}`}
                      disabled={actions.has(task.id)}
                      onClick={() => navigate({ name: "tasks", task: task.id, edit: true })}
                    >
                      <Pencil size={14} aria-hidden />
                    </IconButton>
                  </span>
                </li>
              );
            })}
          </ul>
          <ManageLink />
          {tasks.status === "error" ? (
            <p className="detail-automation-error" role="alert">
              {saved?.threadId === threadId && saved.rows === tasks.data
                ? `${saved.enabled ? "Resumed" : "Paused"} ${saved.name}. `
                : ""}
              Couldn't refresh automations. {tasks.error.message}
            </p>
          ) : null}
        </>
      ) : null}
    </DRow>
  );
}

/** The last row of the open Automations row: the Scheduled tasks page. */
function ManageLink() {
  return (
    <div className="dauto">
      <div className="dmanage">
        <button type="button" className="dlink" onClick={() => navigate({ name: "tasks" })}>
          Manage scheduled tasks
        </button>
      </div>
    </div>
  );
}
