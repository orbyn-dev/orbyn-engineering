import { create } from "zustand";
import { api } from "../api";
import type { CloneJob, Project } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { NativeButton } from "../../../ui/native";
import { cloneFailure } from "./cloneFailure";

const POLL_MS = 1000;

interface Tracked {
  job: CloneJob;
  onDone(project: Project): void;
}

const useClones = create<{ tracked: Tracked[] }>(() => ({ tracked: [] }));

const put = (tracked: Tracked[]) => useClones.setState({ tracked });
// A fast clone can already be done in the initial response. Reconcile that
// result once, after the picker closes, before choosing its destination.
const pending = (job: CloneJob) => job.state === "running" || job.state === "done";
const running = () => useClones.getState().tracked.some(({ job }) => pending(job));
const fail = (cause: unknown) => useUi.getState().pushToast(toFailure(cause).message);

function take(jobs: CloneJob[]) {
  const kept: Tracked[] = [];
  for (const entry of useClones.getState().tracked) {
    const job = jobs.find((candidate) => candidate.id === entry.job.id);
    if (job?.state === "done" && job.project) entry.onDone(job.project);
    else if (job && job.state !== "done" && job.state !== "cancelled") kept.push({ ...entry, job });
  }
  put(kept);
}

let polling = false;

/** Waits POLL_MS while visible; pauses timers while hidden and wakes immediately on visibilitychange. */
function waitPollDelay(): Promise<void> {
  if (typeof document === "undefined") {
    return new Promise((done) => setTimeout(done, POLL_MS));
  }
  return new Promise((done) => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    let settled = false;
    const cleanups: (() => void)[] = [];
    const finish = () => {
      if (settled) return;
      settled = true;
      if (timer !== undefined) {
        clearTimeout(timer);
        timer = undefined;
      }
      document.removeEventListener("visibilitychange", onVisibility);
      while (cleanups.length > 0) cleanups.pop()?.();
      done();
    };
    const onVisibility = () => {
      if (document.hidden) {
        if (timer !== undefined) {
          clearTimeout(timer);
          timer = undefined;
        }
      } else {
        finish();
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    cleanups.push(
      useClones.subscribe(() => {
        if (!running()) finish();
      }),
    );
    if (!running()) {
      finish();
      return;
    }
    if (!document.hidden) {
      timer = setTimeout(finish, POLL_MS);
    }
  });
}

async function follow() {
  if (polling) return;
  polling = true;
  try {
    // At least once, since a clone can end before its first answer reaches here.
    do {
      await waitPollDelay();
      if (!running()) break;
      const jobs = await api.clones().catch(() => null);
      if (jobs) take(jobs);
    } while (running());
  } finally {
    polling = false;
  }
}

/** A clone runs in the background and lands wherever the person is by then. */
export function trackClone(job: CloneJob, onDone: (project: Project) => void) {
  put([...useClones.getState().tracked, { job, onDone }]);
  void follow();
}

const retry = async (id: string) => {
  try {
    const job = await api.retryClone(id);
    put(useClones.getState().tracked.map((entry) => (entry.job.id === id ? { ...entry, job } : entry)));
    void follow();
  } catch (cause) {
    fail(cause);
  }
};

const dismiss = (id: string) => put(useClones.getState().tracked.filter((entry) => entry.job.id !== id));

/** What is cloning or stopped short, with the way forward. Stays until it is settled.
 *
 * Drawn inside the toast stack rather than in a layer of its own: the stack is the designed toast
 * position, and a failed clone is announced to assistive tech by that stack's live region. */
export function CloneJobs() {
  const tracked = useClones((state) => state.tracked);
  if (tracked.length === 0) return null;
  return (
    <div className="clone-jobs" role="group" aria-label="Project clones">
      {tracked.map(({ job }) => (
        <div key={job.id} className="toast clone-job">
          {pending(job) ? (
            <>
              <span className="clone-job-text">Cloning {job.name ?? job.url}</span>
              <NativeButton size="sm" onClick={() => void api.cancelClone(job.id).catch(fail)}>
                Cancel
              </NativeButton>
            </>
          ) : (
            <>
              <span className="clone-job-text">
                <strong>Clone failed</strong>
                {job.error ? ` ${cloneFailure(job.error)}` : null}
              </span>
              <NativeButton size="sm" onClick={() => void retry(job.id)}>
                Retry
              </NativeButton>
              <NativeButton size="sm" onClick={() => dismiss(job.id)}>
                Dismiss
              </NativeButton>
            </>
          )}
        </div>
      ))}
    </div>
  );
}
