import { Button } from "../../../ui/controls";
import { repoKey, type PullRepo } from "../../pulls";

/**
 * The muted foot line of a multi-repository pull request list: each repository whose read failed is named, and
 * one Retry asks again for those repositories only. A thread in one repository keeps the chip's older whole-chip
 * failure instead, so it never shows this line.
 */
export function PullRepoFailures({ repos, busy, onRetry }: { repos: readonly PullRepo[]; busy: boolean; onRetry(): void }) {
  if (repos.length === 0) return null;
  return (
    <div className="pr-fails" role="status">
      {repos.map((repo) => (
        <p className="pr-fail" key={repoKey(repo)}>
          Couldn’t read {repo.name ?? repo.id ?? "the repository"}’s pull requests.
        </p>
      ))}
      <Button small className="pr-retry" disabled={busy} onClick={onRetry}>
        Retry
      </Button>
    </div>
  );
}
