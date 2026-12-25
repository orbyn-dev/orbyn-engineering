import type { Project, Thread } from "../../../api/types";
import type { NativeSelectOption } from "../../../ui/native";
import { TaskSelectField } from "./TaskView";

export interface CheckoutTargetOption extends NativeSelectOption {
  kind: "current" | "worktree" | "thread" | "saved";
  branch?: string | null;
  path?: string;
}

/** Builds checkout/worktree options for a project's scheduled task form. */
export function buildCheckoutOptions({
  project,
  threads,
  selectedThreadId,
  savedThreadId,
}: {
  project?: Project;
  threads: readonly Thread[];
  selectedThreadId: string;
  savedThreadId?: string | null;
}): CheckoutTargetOption[] {
  const projectName = project?.name ?? "";
  const prefix = projectName ? `${projectName} · ` : "";
  const options: CheckoutTargetOption[] = [
    {
      value: "",
      label: "Current checkout",
      description: project?.path ? `${project.path} · New thread each run` : "New thread each run",
      kind: "current",
      path: project?.path,
    },
  ];

  const eligible = threads.filter((thread) => !thread.scratch && !thread.lifecycle?.archived_at);
  const worktrees = eligible
    .filter((thread) => thread.worktree !== null)
    .sort((left, right) => {
      const branchOrder = (left.worktree?.branch ?? "").localeCompare(right.worktree?.branch ?? "");
      return branchOrder !== 0 ? branchOrder : left.title.localeCompare(right.title);
    });

  const seen = new Set<string>();
  for (const thread of worktrees) {
    const wt = thread.worktree!;
    seen.add(thread.id);
    options.push({
      value: thread.id,
      label: `${prefix}${wt.branch}`,
      description: thread.title ? `${wt.path} · ${thread.title}` : wt.path,
      kind: "worktree",
      branch: wt.branch,
      path: wt.path,
    });
  }

  for (const pinnedId of [selectedThreadId, savedThreadId ?? ""]) {
    if (!pinnedId || seen.has(pinnedId)) continue;
    const match = eligible.find((thread) => thread.id === pinnedId);
    seen.add(pinnedId);
    if (match) {
      options.push({
        value: match.id,
        label: `${prefix}${match.title || "Pinned checkout"}`,
        description: match.cwd,
        kind: "thread",
        path: match.cwd,
      });
    } else {
      options.push({
        value: pinnedId,
        label: "Saved checkout binding",
        description: `Existing thread (${pinnedId})`,
        kind: "saved",
      });
    }
  }

  return options;
}

function checkoutHint(selected: CheckoutTargetOption | undefined): string {
  if (!selected || selected.kind === "current") {
    return selected?.path
      ? `Runs in a new thread at ${selected.path}. Each run records the actual verified checkout and branch.`
      : "Scheduled runs target the chosen checkout and record the actual verified checkout and branch on each run.";
  }
  if (selected.kind === "worktree" && selected.branch && selected.path) {
    return `Pinned to ${selected.branch} (${selected.path}). Each run verifies this checkout before starting.`;
  }
  if (selected.kind === "thread" && selected.path) {
    return `Pinned to ${selected.path}. Each run verifies this checkout before starting.`;
  }
  return "Preserves this task's existing checkout binding unless you choose another target.";
}

/** Explicit checkout or managed worktree selector in the scheduled task create/edit dialog. */
export function TaskCheckoutField({
  project,
  threads,
  value,
  savedThreadId,
  onChange,
}: {
  project?: Project;
  threads: readonly Thread[];
  value: string;
  savedThreadId?: string | null;
  onChange(threadId: string): void;
}) {
  const options = buildCheckoutOptions({
    project,
    threads,
    selectedThreadId: value,
    savedThreadId,
  });
  const selected = options.find((option) => option.value === value) ?? options[0];
  return (
    <TaskSelectField
      label="Checkout or worktree"
      hint={checkoutHint(selected)}
      value={value}
      options={options}
      onChange={onChange}
    />
  );
}
