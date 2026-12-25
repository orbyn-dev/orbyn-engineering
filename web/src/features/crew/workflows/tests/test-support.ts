export const step = (over: Record<string, unknown> = {}) => ({
  id: "step-fix",
  label: "Reproduce the failing case",
  kind: "work",
  role: "builder",
  depends_on: [],
  review: false,
  ...over,
});

export const bugFixWorkflow = (
  over: Record<string, unknown> = {},
  options: { checkCommand?: string; reviewDependsOn?: string[] } = {},
) => ({
  id: "wf-qa-1",
  project_id: "p1",
  name: "Bug fix",
  step_count: 3,
  counts: { work: 1, check: 1, review: 1, delivery: 0 },
  steps: [
    step(),
    step({
      id: "step-check",
      label: "Run the focused checks",
      kind: "check",
      role: "tester",
      depends_on: ["step-fix"],
      check: { kind: "command", commands: [options.checkCommand ?? "SECRET COMMAND"] },
    }),
    step({
      id: "step-review",
      label: "Review the fix",
      kind: "review",
      role: "reviewer",
      review: true,
      review_kind: "independent",
      ...(options.reviewDependsOn ? { depends_on: options.reviewDependsOn } : {}),
      prompt_template: "SECRET PROMPT {objective}",
    }),
  ],
  created_at: "2026-12-16T09:00:00Z",
  updated_at: "2026-12-16T10:00:00Z",
  ...over,
});
