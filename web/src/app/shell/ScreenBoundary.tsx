import { Component, useEffect, type ReactNode } from "react";
import { ApiFailure } from "../../api/client";
import { ErrorState } from "../../product/ui/states";
import { useCloseOnEscape } from "./closeOnEscape";
import { reloadPage } from "./pageReload";

/** What a failed import is drawn as: not a service refusal, so no request, no status, nothing retried by a read. */
const NOT_LOADED = new ApiFailure(
  "screen_not_loaded",
  "This screen's code did not arrive. Reload to open it again.",
  0,
);
const RENDER_FAILED = new ApiFailure(
  "screen_render_failed",
  "Something went wrong while showing this screen. Reload to open it again.",
  0,
);

const CHUNK_LOAD_PATTERNS = [
  /failed to fetch dynamically imported module/i,
  /importing a module script failed/i,
  /error loading dynamically imported module/i,
  /\bloading (?:css )?chunk\s+\S+\s+failed\b/i,
  /unable to preload css/i,
];

const MAX_CAUSE_DEPTH = 8;

function isErrorLike(value: unknown): value is Error {
  return (
    typeof value === "object" &&
    value !== null &&
    (value instanceof Error || Object.prototype.toString.call(value) === "[object Error]")
  );
}

/**
 * Reports whether an error (or a cause within its `cause` chain) caught by `ScreenBoundary`
 * is an established JS/CSS chunk or dynamic import download failure rather than an application
 * render exception.
 */
export function isScreenCodeLoadError(error: unknown): boolean {
  const visited = new Set<unknown>();
  let current: unknown = error;
  for (let depth = 0; depth <= MAX_CAUSE_DEPTH && isErrorLike(current); depth += 1) {
    if (visited.has(current) || current instanceof ApiFailure) return false;
    visited.add(current);
    if (current.name === "ChunkLoadError") return true;
    const { message } = current;
    if (typeof message === "string" && CHUNK_LOAD_PATTERNS.some((pattern) => pattern.test(message))) {
      return true;
    }
    current = (current as { cause?: unknown }).cause;
  }
  return false;
}

type ScreenBoundaryState = { failure: ApiFailure | null };

/**
 * Where a deferred screen's failed import or render exception lands.
 *
 * The route screens (`app/shell/routes.tsx`), Settings (`app/shell/Shell.tsx`) and the sign-in screen
 * (`app/App.tsx`) are their own chunks. A chunk that does not arrive (a redeploy while the window was open, a
 * cache that lost it) rejects its import, and React throws that rejection to the nearest error boundary: with
 * none, the whole app unmounts and the window stays blank. React also keeps the rejected import, so rendering
 * the screen again cannot retry it, and a page reload is the only way back, which is what the fallback offers.
 * Non-chunk render exceptions land here too, and receive a neutral recovery message without exposing raw
 * exception details.
 *
 * A caller that can move to another screen keys this by what identifies that screen, so the next screen is
 * tried instead of keeping this failure.
 */
export class ScreenBoundary extends Component<
  {
    children: ReactNode;
    /** The address whose screen this is, reported once the error state is on the page so focus can follow it. */
    screenKey?: string;
    onScreen?: (key: string) => void;
    /** Answers Escape while this screen's own page, which owns the key once it is up, is not. */
    onClose?: () => void;
  },
  ScreenBoundaryState
> {
  override state: ScreenBoundaryState = { failure: null };

  static getDerivedStateFromError(error: unknown): ScreenBoundaryState {
    return { failure: isScreenCodeLoadError(error) ? NOT_LOADED : RENDER_FAILED };
  }

  override render(): ReactNode {
    if (!this.state.failure) return this.props.children;
    return (
      <div className="page screen-boundary">
        <ScreenFailure
          failure={this.state.failure}
          screenKey={this.props.screenKey}
          onScreen={this.props.onScreen}
          onClose={this.props.onClose}
        />
      </div>
    );
  }
}

/**
 * The error state as the page that failed to open would have been: it reports its address, because the
 * screen never mounted to report it and focus would otherwise stay on the control that chose it, and it
 * answers Escape, because the page that owns the key never mounted either.
 */
function ScreenFailure({
  failure,
  screenKey,
  onScreen,
  onClose,
}: {
  failure: ApiFailure;
  screenKey?: string;
  onScreen?: (key: string) => void;
  onClose?: () => void;
}) {
  useCloseOnEscape(onClose);
  useEffect(() => {
    if (screenKey !== undefined && onScreen) onScreen(screenKey);
  }, [screenKey, onScreen]);
  return <ErrorState title="This screen did not open" failure={failure} onRetry={reloadPage} />;
}
