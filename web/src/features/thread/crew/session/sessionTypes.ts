/** Shared vocabulary for the session panel model. */

export type SectionKey = "workers" | "tasks" | "jobs";
export type Tone = "good" | "wait" | "info" | "bad" | "muted";
export type WorkerGroup = "attention" | "running" | "waiting" | "settled";

export const WORKER_GROUP_ORDER: readonly WorkerGroup[] = ["attention", "running", "waiting", "settled"];
