import { api, ApiFailure } from "../../../api/client";
import type { HarnessDestination } from "../../../api/endpoints/harness";
import type { Thread } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { isSnapShotSource } from "../types";
import { snapshotRefused } from "./uploads";

type Mode = "solo" | "team";
type Request = {
  thread: Thread;
  ids: string[];
  route: "run" | "queue" | "override";
  turn?: Parameters<typeof api.startRun>[3];
};
type Attempt = Request & { review: string; admission: { key: string; mode?: Mode; expectedHarness?: HarnessDestination } };

// The shelf survives a composer remount. Never persist a replay or keep a
// capture, its accessible text or the original composer closure alive.
const pending = new WeakMap<File, Attempt>();
export function hasSnapshotReplay(shots: readonly { file: File }[]) {
  return shots.some(({ file }) => pending.has(file));
}

const identities = new WeakMap<object, number>();
let serial = 0;
function identity(value: object) {
  if (!identities.has(value)) identities.set(value, ++serial);
  return identities.get(value);
}

/** Match the reviewed draft, independently of a new busy state or worktree name. */
export function snapshotSubmission(
  shots: readonly { file: File; source: unknown }[],
  prompt: string,
  mode: Mode | undefined,
  context: unknown,
  files: readonly File[],
  stillCurrent: () => boolean,
  includeText: boolean,
  expectedHarness?: HarnessDestination,
) {
  const includesText = includeText && shots.some(({ source }) => isSnapShotSource(source) && source.accessible_text !== undefined);
  const review = JSON.stringify([prompt, mode, expectedHarness, context, files.map(identity), includesText,
    shots.map(({ file, source }) => [identity(file), isSnapShotSource(source) && identity(source)])]);
  const previous = shots.map(({ file }) => pending.get(file)).find(Boolean);
  if (previous && (previous.review !== review || previous.route === "override")) {
    throw new ApiFailure("snapshot_uncertain", "Check whether the last message arrived. Remove the previous captures before sending a different message.", 409);
  }

  async function send(attempt: Attempt, override?: () => Promise<{ id: string } | null>) {
    if (!previous && hasSnapshotReplay(shots)) {
      throw new ApiFailure("snapshot_busy", "Review the previous send before retrying.", 409);
    }
    if (!stillCurrent() || (includesText && !useUi.getState().snapshotIncludeAccessibility)) {
      throw new ApiFailure("snapshot_changed", "The selection changed. Review it and send again.", 409);
    }
    const { thread, ids, route, turn, admission } = attempt;
    try {
      let run: { id: string } | null = null;
      if (route === "queue") await api.enqueue(thread.id, prompt, ids, admission);
      else if (override) run = await override();
      else run = await api.startRun(thread.id, prompt, ids, turn, admission);
      for (const { file } of shots) pending.delete(file);
      return run;
    } catch (failure) {
      // Once uncertain, even a later auth refusal cannot disprove admission.
      if (!snapshotRefused(failure)) for (const { file } of shots) pending.set(file, attempt);
      throw failure;
    }
  }
  return {
    replay: previous && { thread: previous.thread, send: () => send(previous) },
    submit: (request: Request, override?: () => Promise<{ id: string } | null>) =>
      send({ ...request, review, admission: { key: crypto.randomUUID(), mode, expectedHarness } }, override),
  };
}
