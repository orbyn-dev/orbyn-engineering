import { useWorkspace } from "../../product/state/workspace";

// One load at a time: a remount (React's development double mount included) or a
// slow load meeting the next tick joins the load already running. A request for the
// other kind of load waits its turn instead of being dropped: the running load may
// have been asked for before the request, so its answer can already be too old.
let loading: Promise<void> | null = null;
let loadingQuick = false;
let queued: Promise<void> | null = null;
export let lastFull = 0;

const run = (quick: boolean): Promise<void> => {
  loadingQuick = quick;
  if (!quick) lastFull = Date.now();
  return (loading = useWorkspace
    .getState()
    .refreshAll({ quick })
    .finally(() => {
      loading = null;
    }));
};

export const loadAll = (quick = false): Promise<void> => {
  if (!loading) return run(quick);
  // A load of the same kind answers callers that arrive while it runs — the next poll tick,
  // a double mount, the focus and visibility wake of the same show — so it stays one read.
  if (quick === loadingQuick) return loading;
  // The other kind is not part of the running load, so queue it after that load and share the
  // queued pass with every caller that arrives while it waits: the read a woken window gets is
  // the only one it will make, and it must not swallow the request.
  return (queued ??= loading.then(() => {
    queued = null;
    return run(quick);
  }));
};
let loadingEngines: Promise<void> | null = null;
export const loadEngines = () =>
  (loadingEngines ??= useWorkspace.getState().refreshEngines().finally(() => {
    loadingEngines = null;
  }));
