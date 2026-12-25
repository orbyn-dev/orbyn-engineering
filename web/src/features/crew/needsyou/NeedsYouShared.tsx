import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useRoute } from "../../../product/state/route";
import { useRepo } from "../autopilot/approvals/AutonomyAreas";
import { useCrewFlag } from "../flow/live/useCrewFlag";
import { SharedNeedsContext, useSharedNeeds, type SharedNeeds } from "../sharedNeeds";
import { refreshNeedsYou, useNeedsYou, useNeedsYouCount } from "./useNeedsYou";

export { refreshNeedsYou, useSharedNeeds };

function useScope() {
  const repo = useRepo();
  const route = useRoute();
  // Crew and Activity use the work context even when Inbox itself is global.
  const project = repo === "loading" || repo === null ? null : repo.id;
  const entry = route.name === "crew" && route.tab === "inbox" ? route.repo ?? null : undefined;
  // Keep the scope the person last chose in the Inbox so the sidebar's Inbox row returns there.
  const [last, setLast] = useState<string | null>(null);
  const inboxProject = entry === undefined ? last : entry;
  useLayoutEffect(() => {
    if (entry !== undefined) setLast(entry);
  }, [entry]);
  // Keep focus and project scope above both the route and the switch between count and details.
  const [requestId, setRequestId] = useState<string>();
  return useMemo(() => ({ project, inboxProject, requestId, setRequestId, entry }), [project, inboxProject, requestId, entry]);
}

type Scope = ReturnType<typeof useScope>;

function useDetailedNeeds(entry: Scope["entry"]) {
  // Only an Inbox address scopes the shared read; elsewhere every project's rows stay available.
  const state = useNeedsYou(entry ?? null);
  const previous = useRef(entry);
  // The provider survives route changes. Recheck before the cached empty state can paint.
  useLayoutEffect(() => {
    if (entry !== undefined) {
      if (previous.current !== entry && state.status !== "loading" && !(state.status === "ready" && state.checking)) state.retry();
    }
    previous.current = entry;
  }, [entry, state]);
  return state;
}

function useValue(scope: Scope, state: SharedNeeds["state"]): SharedNeeds {
  return useMemo(() => ({ ...scope, state }), [scope, state]);
}

/**
 * Mounted once above the shell. Reads nothing while Crew Preview is off or not known.
 *
 * The flag is the one the app read at start (`useCrewFlag`), never a Crew route: with Preview off a Crew route answers 404, which the
 * browser logs as an error. That read is part of the boot's own info, so the shell's first render already knows the answer and the
 * children keep their place; a route read would answer after the shell was up and move them under `Live`, remounting its subtree.
 */
export function NeedsYouShared({ children }: { children: ReactNode }) {
  return useCrewFlag() ? <Live>{children}</Live> : <>{children}</>;
}

function Live({ children }: { children: ReactNode }) {
  const scope = useScope();
  const value = useValue(scope, useDetailedNeeds(scope.entry));
  return <SharedNeedsContext.Provider value={value}>{children}</SharedNeedsContext.Provider>;
}

/** Sibling runtime mounted by Shell so shellContent stays synchronously mounted without blanking under Suspense. */
type RuntimeProps = { onChange: (value: SharedNeeds | null) => void; details: boolean };

export function NeedsYouRuntime(props: RuntimeProps) {
  return useCrewFlag() ? <NeedsYouRuntimeActive {...props} /> : null;
}

function NeedsYouRuntimeActive({ onChange, details }: RuntimeProps) {
  const scope = useScope();
  useEffect(() => () => onChange(null), [onChange]);
  const Reader = details ? Details : Count;
  return <Reader scope={scope} onChange={onChange} />;
}

type ReaderProps = { scope: Scope; onChange: RuntimeProps["onChange"] };

function Details({ scope, onChange }: ReaderProps) {
  const value = useValue(scope, useDetailedNeeds(scope.entry));
  useEffect(() => onChange(value), [value, onChange]);
  return null;
}

function Count({ scope, onChange }: ReaderProps) {
  const value = useValue(scope, useNeedsYouCount());
  useEffect(() => onChange(value), [value, onChange]);
  return null;
}
