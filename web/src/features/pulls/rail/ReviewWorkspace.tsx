import type { RefObject } from "react";
import { navigate } from "../../../product/state/route";
import { PageBar } from "../../../product/ui/PageBar";
import { PullDetail } from "../detail/PullDetail";
import { PullRepoScope } from "../detail/pullRepo";
import { NoPulls, OfflineBanner, RateLimitBanner, SignedOut } from "../list/PullStates";
import { PullListRail, type PullListRailProps } from "./PullListRail";

interface Props extends PullListRailProps {
  wide: boolean;
  run: boolean;
  signedOut: boolean;
  forge: string;
  checking: boolean;
  unfiltered: boolean;
  offlineAgo?: string | null;
  onOfflineRetry?(): void;
  paused?: readonly string[];
  resumeAt?: string | null;
  stillLimited?: boolean;
  nextCheckAt?: number | null;
  rootRef?: RefObject<HTMLDivElement | null>;
  onBack?(): void;
  onOpen(number: number): void;
}

export function ReviewWorkspace({
  wide,
  run,
  signedOut,
  forge,
  checking,
  unfiltered,
  offlineAgo = null,
  onOfflineRetry,
  paused = [],
  resumeAt = null,
  stillLimited = false,
  nextCheckAt = null,
  rootRef,
  onBack,
  onOpen,
  ...rail
}: Props) {
  const { selected, loading, onRetry } = rail;
  const heading = <PageBar><h1 tabIndex={-1} data-page-title>Reviews</h1></PageBar>;
  const offlineBanner =
    !signedOut && offlineAgo && onOfflineRetry ? (
      <OfflineBanner ago={offlineAgo} onRetry={onOfflineRetry} />
    ) : null;
  const rateLimitBanner =
    !signedOut && paused.length > 0 ? (
      <RateLimitBanner forge={forge} paused={paused} resumeAt={resumeAt} still={stillLimited} nextCheckAt={nextCheckAt} />
    ) : null;
  const detail = selected ? (
    <PullRepoScope repoId={selected.repo} key={JSON.stringify([selected, run])}>
      <PullDetail layout="page" projectId={selected.project} number={selected.number}
        initialTab={run ? "run" : undefined} topNotice={rateLimitBanner} onBack={onBack} onOpen={onOpen} />
    </PullRepoScope>
  ) : null;
  const notice = signedOut ? (
    <SignedOut forge={forge} onSignIn={() => navigate({ name: "settings", section: "source-control", tab: "forges" })}
      onLater={() => window.history.length > 1 ? window.history.back() : navigate({ name: "home" })} />
  ) : loading || checking ? <div className="pulls-rail-empty" role="status">Loading reviews…</div>
    : onRetry ? <div className="pulls-rail-empty" role="status">Reviews unavailable</div>
    : unfiltered ? <NoPulls />
    : <div className="pulls-rail-empty" role="status">No matching pull requests</div>;
  const list = (
    <PullListRail {...rail} loading={loading || checking}
      emptyLabel={signedOut ? "Sign in to see pull requests" : unfiltered ? "No open pull requests" : undefined} />
  );
  if (!wide) {
    return <div ref={rootRef} className="pulls-page pulls-compact">{detail ?? <>{heading}{offlineBanner}{rateLimitBanner}{signedOut ? notice : list}</>}</div>;
  }
  return (
    <div ref={rootRef} className="pulls-page pulls-workspace" data-layout="list-detail">
      {list}
      <div key={JSON.stringify(selected)} className="pulls-workspace-detail">{detail ?? <>{heading}{offlineBanner}{rateLimitBanner}{notice}</>}</div>
    </div>
  );
}
