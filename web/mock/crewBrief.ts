/**
 * MOCK of `POST /api/crew/tasks`, the person's start from a brief (docs/crew.md, "Start a task from a brief"). It answers
 * every scenario so a screen test need not turn Crew Preview on first: the app hides the entry point while Preview is off.
 * The answer is `{ task_id, card: null }` by default; `setAnswer` supplies a card for the success path with one.
 * A test overrides a refusal the way it does every other mock error: `mock.fail("/api/crew/tasks", 1, status, code, message, "POST")`.
 */
import type { CrewTaskFromBrief } from "../src/generated/CrewTaskFromBrief.ts";
import type { CrewTaskFromBriefDone } from "../src/generated/CrewTaskFromBriefDone.ts";
import type { MockResponse } from "./api.ts";

export interface CrewBriefMock {
  handle(method: string, path: string, body: unknown): MockResponse | null;
  /** The answer the next start gets. */
  setAnswer(answer: CrewTaskFromBriefDone): void;
  reset(): void;
  /** The body of the last start, as the service received it. */
  readonly lastBody: CrewTaskFromBrief | null;
}

const DEFAULT: CrewTaskFromBriefDone = { task_id: "task-mock-1", card: null };

export function createCrewBriefMock(
  assign?: (request: CrewTaskFromBrief, answer: CrewTaskFromBriefDone) => MockResponse | null,
): CrewBriefMock {
  let answer: CrewTaskFromBriefDone = { ...DEFAULT };
  let nextId = 1;
  let lastBody: CrewTaskFromBrief | null = null;
  const mock: CrewBriefMock = {
    handle(method, path, body) {
      if (method !== "POST" || path !== "/api/crew/tasks") return null;
      lastBody = body as CrewTaskFromBrief;
      if (lastBody?.plan_step) {
        const problem = assign?.(lastBody, answer);
        if (problem) return problem;
        const result = { ...answer };
        answer = { task_id: `task-mock-${++nextId}`, card: null };
        return { status: 200, body: result };
      }
      return { status: 200, body: { ...answer } };
    },
    setAnswer(next) {
      answer = { ...next };
    },
    reset() {
      answer = { ...DEFAULT };
      nextId = 1;
      lastBody = null;
    },
    get lastBody() {
      return lastBody;
    },
  };
  return mock;
}
