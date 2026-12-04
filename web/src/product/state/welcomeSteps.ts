import { navigate } from "./route";
import { useUi } from "./ui";
import { useVisibleProjects, useWorkspace } from "./workspace";

/** The welcome step the wizard shows for each part of the setup: Agents, Add a project and Agent history. */
export const WELCOME_STEPS = [
  { id: "agents", title: "Agents", at: 1 },
  { id: "project", title: "Add a project", at: 2 },
  { id: "history", title: "Agent history", at: 4 },
] as const;

export type WelcomeStepId = (typeof WELCOME_STEPS)[number]["id"];

export interface WelcomeProgress {
  steps: { id: WelcomeStepId; title: string; at: number; done: boolean }[];
  /** The first step not yet finished, or null when all are. */
  next: { id: WelcomeStepId; title: string; at: number } | null;
}

/**
 * What is finished, read from the app's own state: an agent that can start a thread, a project that
 * is not the scratch folder, and an import that ran to the end. Skipping a step never counts.
 */
export function useWelcomeProgress(): WelcomeProgress {
  const engines = useWorkspace((state) => state.engines.data);
  // Not the scratch folder and not the skills library the app registers itself.
  const projects = useVisibleProjects();
  const historyDone = useUi((state) => state.welcomeHistoryDone);
  const done: Record<WelcomeStepId, boolean> = {
    agents: (engines ?? []).some((engine) => engine.installed && engine.auth !== "logged_out"),
    project: (projects ?? []).length > 0,
    history: historyDone,
  };
  const steps = WELCOME_STEPS.map((step) => ({ ...step, done: done[step.id] }));
  return { steps, next: steps.find((step) => !step.done) ?? null };
}

/** Opens the welcome steps on home at the first unfinished step, or at the start when every step is finished. */
export function reopenWelcome(at: number | null): void {
  useUi.getState().setWelcomeStep(at ?? 0);
  navigate({ name: "home" });
}
