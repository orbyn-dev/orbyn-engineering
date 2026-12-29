import { useEffect } from "react";
import { api } from "../api/client";
import type { TaskRun } from "../api/types";
import { AWAKE, registerRefresh } from "../lib/dataRefresh";
import { navigate } from "../product/state/route";
import { useUi } from "../product/state/ui";

const FIRST_POLL_MS = 5_000;
const POLL_MS = 30_000;

/**
 * Tells you when a scheduled task's run finishes or fails, from the run history the
 * service keeps. On the first poll it reads every task's runs once, so a run already in
 * progress is announced when it ends. After that it reads a task's runs only when its last
 * run moved or one of its runs is still going, so an idle app costs one small request a poll.
 * Each run is announced once; a refused run counts as failed.
 */
export function useTaskRunNotifications() {
  const enabled = useUi((state) => state.taskRunNotifications);
  useEffect(() => {
    if (!enabled) return;
    const lastRun = new Map<string, string | null>();
    /** Every run seen, by id: still going, or over (announced or not meant to be). */
    const known = new Map<string, "active" | "over">();
    /** Runs seen going, with their task, to look at again until they end. */
    const going = new Map<string, string>();
    // Each startup task needs its own successful history read before announcing.
    let initial: Set<string> | undefined;
    let stopped = false;
    let inFlight = false;
    let nextDueAt = Date.now() + FIRST_POLL_MS;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const abort = new AbortController();

    const clearTimer = () => {
      if (timer === undefined) return;
      clearTimeout(timer);
      timer = undefined;
    };

    const announce = (run: TaskRun, name: string) => {
      const failed = run.outcome === "failed" || run.outcome === "refused";
      if (!failed && run.outcome !== "completed") return;
      const text = `Task “${name}” ${failed ? "failed" : "finished"}.`;
      const { threadNotifications, pushToast } = useUi.getState();
      const view = () => navigate({ name: "tasks", task: run.task_id });
      pushToast(text, failed ? "failed" : "done", { label: "View", run: view });
      // The same path thread notices take: the system notification, when the app is in the background.
      if (threadNotifications && (document.hidden || !document.hasFocus()) && "Notification" in window && Notification.permission === "granted") {
        new Notification("Orbyn", { body: text });
      }
    };
    const settle = async (taskId: string, name: string) => {
      const runs = await api.taskRuns(taskId, abort.signal);
      if (stopped) return;
      const baseline = initial?.has(taskId);
      for (const run of runs) {
        // A stale reconnect snapshot cannot reopen a terminal run.
        if (known.get(run.id) === "over") continue;
        if (run.outcome === "queued" || run.outcome === "running") {
          known.set(run.id, "active");
          going.set(run.id, taskId);
          continue;
        }
        known.set(run.id, "over");
        going.delete(run.id);
        if (!baseline) announce(run, name);
      }
    };
    const schedule = () => {
      if (stopped || document.hidden || inFlight) return;
      const remaining = nextDueAt - Date.now();
      if (remaining <= 0) {
        clearTimer();
        void poll();
        return;
      }
      if (timer !== undefined) return;
      timer = setTimeout(() => {
        timer = undefined;
        void poll();
      }, remaining);
    };
    const poll = async () => {
      if (stopped || document.hidden || inFlight) return;
      clearTimer();
      inFlight = true;
      try {
        const tasks = await api.tasks(abort.signal);
        if (stopped) return;
        initial ??= new Set(tasks.map((task) => task.id));
        const watched = new Set(going.values());
        for (const task of tasks) {
          if (stopped) return;
          const moved = lastRun.get(task.id) !== task.last_run_at;
          if (!moved && !watched.has(task.id)) continue;
          try {
            await settle(task.id, task.name);
            initial.delete(task.id);
            lastRun.set(task.id, task.last_run_at);
          } catch {
            // Keep the previous marker so this task retries without delaying the others.
          }
        }
      } catch {
        // The next poll tries again; a service that is down has its own banner.
      } finally {
        inFlight = false;
        nextDueAt = Date.now() + POLL_MS;
        schedule();
      }
    };
    const onVisibility = () => {
      if (document.hidden) clearTimer();
      else schedule();
    };
    document.addEventListener("visibilitychange", onVisibility);
    const stopAwake = registerRefresh((what) => what === AWAKE, schedule);
    schedule();
    return () => {
      stopped = true;
      abort.abort();
      clearTimer();
      document.removeEventListener("visibilitychange", onVisibility);
      stopAwake();
    };
  }, [enabled]);
}
