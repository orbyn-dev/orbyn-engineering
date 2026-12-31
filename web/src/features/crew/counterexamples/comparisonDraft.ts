interface CandidateForm {
  label: string;
  revision: string;
  paths: string;
  behaviors: string;
}

export interface CompareForm {
  scenarioId: string;
  a: CandidateForm;
  b: CandidateForm;
}

type CandidateSide = "a" | "b";
export type CandidateField = keyof CandidateForm;
export type CompareFieldKey = "scenarioId" | `${CandidateSide}.${CandidateField}`;

const CANDIDATE_FIELDS: readonly CandidateField[] = ["label", "revision", "paths", "behaviors"];

const emptyCandidate = (): CandidateForm => ({ label: "", revision: "", paths: "", behaviors: "" });
export const emptyCompare = (): CompareForm => ({ scenarioId: "", a: emptyCandidate(), b: emptyCandidate() });

export function splitList(text: string): string[] {
  return text
    .split(/[,\n]/)
    .map((part) => part.trim())
    .filter(Boolean);
}

function clearUntouchedCandidate(
  current: CandidateForm,
  submitted: CandidateForm,
  side: CandidateSide,
  touched: ReadonlySet<CompareFieldKey>,
): CandidateForm {
  const next = emptyCandidate();
  for (const field of CANDIDATE_FIELDS) {
    const key: CompareFieldKey = `${side}.${field}`;
    if (touched.has(key) || current[field] !== submitted[field]) {
      next[field] = current[field];
    }
  }
  return next;
}

/** Clear submitted comparison fields while retaining any edits or scenario switches made after submit. */
export function clearUntouchedCompare(
  current: CompareForm,
  submitted: CompareForm,
  touched: ReadonlySet<CompareFieldKey>,
): CompareForm {
  return {
    scenarioId: touched.has("scenarioId") || current.scenarioId !== submitted.scenarioId ? current.scenarioId : "",
    a: clearUntouchedCandidate(current.a, submitted.a, "a", touched),
    b: clearUntouchedCandidate(current.b, submitted.b, "b", touched),
  };
}

/** True when focus dropped off the disabled control onto the document or enclosing dialog shell. */
export function isLostFocus(active: Element | null, button: HTMLElement | null): boolean {
  return (
    active === null ||
    active === document.body ||
    active === document.documentElement ||
    !active.isConnected ||
    (button !== null && active === button.closest("dialog"))
  );
}
