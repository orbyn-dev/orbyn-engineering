import type { BranchInfo, Project, Thread } from "../../api/types";
import type { RepoRow } from "../../generated/RepoRow";
import type { ThreadRepo } from "../../generated/ThreadRepo";

export interface PublishSource {
  name: string | null;
  path: string | null;
  rootBranch: string | null;
  threadBranch: string | null;
  multiRepo: boolean;
}

export interface PublishEligibility {
  disabled: boolean;
  reason: string | undefined;
  source: PublishSource;
}

interface PublishChoiceState {
  settled: boolean;
  failed: boolean;
  multi: boolean;
  repos: readonly ThreadRepo[];
  selected: ThreadRepo | null;
}

export interface PublishStateInput {
  thread: Thread;
  project: Project | null | undefined;
  managedBranch: string | null | undefined;
  projectRepo: RepoRow | null | undefined;
  projectRepoSettled: boolean;
  choice: PublishChoiceState;
  branchesStatus: "loading" | "ready" | "error";
  branches: readonly BranchInfo[] | undefined;
  threadBranch: string | null;
}

/** Remote-tracking refs that indicate an `origin` remote (bare synthetic names without `/` count too). */
export const hasOriginRemoteRef = (branch: BranchInfo): boolean =>
  branch.remote && (branch.name.startsWith("origin/") || !branch.name.includes("/"));

export const targetsProjectRoot = (
  choice: Pick<PublishChoiceState, "settled" | "failed" | "repos" | "selected">,
  projectId: string,
): boolean => {
  if (!choice.settled || choice.failed) return false;
  const activeRepo = choice.selected ?? choice.repos[0] ?? null;
  return activeRepo === null || activeRepo.repo_id === projectId;
};

/** Computes `Publish repository` eligibility and the exact project-root source for `POST /api/projects/{id}/publish`. */
export function resolvePublishState({
  thread, project, managedBranch, projectRepo, projectRepoSettled, choice, branchesStatus, branches, threadBranch,
}: PublishStateInput): PublishEligibility {
  const activeRepo = choice.selected ?? choice.repos[0] ?? null;
  const hasThreadRepos = choice.repos.length > 0;
  const isSeparateCheckout = Boolean(thread.worktree) || hasThreadRepos;
  const resolvedThreadBranch = branches?.find((branch) => branch.current)?.name ?? threadBranch;
  const source: PublishSource = {
    name: projectRepo?.name ?? project?.name ?? null,
    path: projectRepo?.path ?? project?.path ?? (!isSeparateCheckout ? (thread.cwd ?? null) : null),
    rootBranch: projectRepo?.branch ?? managedBranch ?? (!isSeparateCheckout ? resolvedThreadBranch : null),
    threadBranch: resolvedThreadBranch,
    multiRepo: hasThreadRepos,
  };
  const fail = (reason?: string): PublishEligibility => ({ disabled: true, reason, source });

  if (!choice.settled) return fail("Checking repositories…");
  if (choice.failed) return fail("Couldn't check thread repositories.");
  if (thread.project_removed) return fail("Add the project folder back before publishing.");
  if (thread.scratch || project?.scratch) return fail("Scratch folders cannot be published.");
  if (activeRepo !== null && activeRepo.repo_id !== thread.project_id) {
    const projectInThread = choice.repos.some((repo) => repo.repo_id === thread.project_id);
    return fail(projectInThread
      ? "Publishing applies to the project's primary repository."
      : "Publishing applies to the project's primary repository (not in this thread).");
  }
  if (branchesStatus === "error") return fail("Git isn't available in this repository.");
  if (branchesStatus !== "ready" || !projectRepoSettled) return fail();
  if (projectRepo ? !projectRepo.is_git : project ? !project.is_git : false) return fail("Git isn't available in this repository.");
  if (projectRepo ? !projectRepo.trusted : project ? !project.trusted : false) return fail("Trust this repository before publishing it.");
  if (Boolean(projectRepo?.has_remote) || Boolean(branches?.some(hasOriginRemoteRef))) return fail("This project already has a remote.");
  return { disabled: false, reason: undefined, source };
}
