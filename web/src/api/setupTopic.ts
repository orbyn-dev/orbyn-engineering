import type { ThreadSetup } from "../generated/ThreadSetup";
import { followTopic, type HubStatus } from "./streamHub";

/** The topic of one thread's worktree setup on the window's shared stream: `setup:<thread>`. */
export const setupTopic = (threadId: string) => `setup:${threadId}`;

const PHASES = new Set(["preparing", "running", "finished", "stopped"]);
const isSetup = (value: unknown): value is ThreadSetup =>
  typeof value === "object" && value !== null
  && "name" in value && typeof value.name === "string"
  && "phase" in value && typeof value.phase === "string" && PHASES.has(value.phase);

/**
 * Follows one thread's worktree setup on the window's shared stream: the first frame is the setup as it stands (`null` when it
 * has none) and a later one follows each change, including its process ending. `onStatus` says whether the topic is live; a
 * service with no shared stream never goes live, so the caller keeps reading on its own. Returns a stop function.
 */
export function followSetup(threadId: string, onSetup: (setup: ThreadSetup | null) => void, onStatus: (live: boolean) => void): () => void {
  return followTopic(
    setupTopic(threadId),
    {
      frames: (events) => events.forEach((event) => { if (event === null || isSetup(event)) onSetup(event); }),
      status: (status: HubStatus) => onStatus(status === "live"),
      closed: () => onStatus(false),
      resync: () => onStatus(false),
    },
    () => () => undefined,
  );
}
