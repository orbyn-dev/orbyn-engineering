import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useRoute } from "../../../product/state/route";
import { useRepo } from "../autopilot/approvals/AutonomyAreas";
import { useCrewFlag } from "../../../product/state/connection";
import { SharedNeedsContext, useSharedNeeds, type SharedNeeds } from "../sharedNeeds";
import { refreshNeedsYou, useNeedsYou, useNeedsYouSummary } from "./useNeedsYou";

export { refreshNeedsYou, useSharedNeeds };

function useLiveSharedNeeds(): SharedNeeds {
  const repo = useRepo();
  const route = useRoute();
  // Crew and Activity use the work context even when Inbox itself is global.
  const project = repo === "loading" || repo === null ? null : repo.id;
  const entry = route.name === "crew" && route.tab === "inbox" ? route.repo ?? null : undefined;
  // Keep the scope the person last chose in the Inbox so the sidebar's Inbox row returns there.
  const [last, setLast] = useState<string | null>(null);
  const inboxProject = entry === undefined ? last : entry;
  // Only an Inbox address scopes the shared read; elsewhere every project's rows stay available.
  const state = useNeedsYou(entry ?? null);
  const previous = useRef(entry);
  // The provider survives route changes. Recheck before the cached empty state can paint.
  useLayoutEffect(() => {
    if (entry !== undefined) {
      setLast(entry);
      if (previous.current !== entry && state.status !== "loading" && !(state.status === "ready" && state.checking)) state.retry();
    }
    previous.current = entry;
  }, [entry, state]);
  // The shell remounts the screen on every address change. Keep the pending focus target above it.
  const [requestId, setRequestId] = useState<string>();
  return useMemo<SharedNeeds>(
    () => ({ project, inboxProject, state, requestId, setRequestId }),
    [project, inboxProject, state, requestId],
  );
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
  const value = useLiveSharedNeeds();
  return <SharedNeedsContext.Provider value={value}>{children}</SharedNeedsContext.Provider>;
}

interface RuntimeSlotProps {
  project: string | null;
  inboxProject: string | null;
  requestId: string | undefined;
  setRequestId: (id?: string) => void;
  onChange: (value: SharedNeeds | null) => void;
}

/** Sibling runtime mounted by Shell so shellContent stays synchronously mounted without blanking under Suspense. */
export function NeedsYouRuntime({ onChange }: { onChange: (value: SharedNeeds | null) => void }) {
  const active = useCrewFlag();
  return active ? <NeedsYouRuntimeActive onChange={onChange} /> : null;
}

function NeedsYouRuntimeActive({ onChange }: { onChange: (value: SharedNeeds | null) => void }) {
  const repo = useRepo();
  const route = useRoute();
  const project = repo === "loading" || repo === null ? null : repo.id;
  const isFullRoute = route.name === "crew" && (route.tab === "inbox" || route.tab === "team");
  const [openedFull, setOpenedFull] = useState(isFullRoute);
  useLayoutEffect(() => {
    if (isFullRoute) setOpenedFull(true);
  }, [isFullRoute]);
  const full = isFullRoute || openedFull;
  const entry = route.name === "crew" && route.tab === "inbox" ? route.repo ?? null : undefined;
  const [last, setLast] = useState<string | null>(null);
  const inboxProject = entry === undefined ? last : entry;
  const [requestId, setRequestId] = useState<string>();
  useLayoutEffect(() => {
    if (entry !== undefined) setLast(entry);
  }, [entry]);
  useEffect(() => () => onChange(null), [onChange]);
  return full
    ? <NeedsYouRuntimeFull project={project} entry={entry} inboxProject={inboxProject} requestId={requestId} setRequestId={setRequestId} onChange={onChange} />
    : <NeedsYouRuntimeSummary project={project} inboxProject={inboxProject} requestId={requestId} setRequestId={setRequestId} onChange={onChange} />;
}

function NeedsYouRuntimeFull({ project, entry, inboxProject, requestId, setRequestId, onChange }: RuntimeSlotProps & { entry: string | null | undefined }) {
  const state = useNeedsYou(entry ?? null);
  const previous = useRef(entry);
  useLayoutEffect(() => {
    if (entry !== undefined && previous.current !== entry && state.status !== "loading" && !(state.status === "ready" && state.checking)) {
      state.retry();
    }
    previous.current = entry;
  }, [entry, state]);
  const value = useMemo<SharedNeeds>(
    () => ({ project, inboxProject, state, requestId, setRequestId }),
    [project, inboxProject, state, requestId, setRequestId],
  );
  useLayoutEffect(() => {
    onChange(value);
  }, [value, onChange]);
  return null;
}

function NeedsYouRuntimeSummary({ project, inboxProject, requestId, setRequestId, onChange }: RuntimeSlotProps) {
  const state = useNeedsYouSummary();
  const value = useMemo<SharedNeeds>(
    () => ({ project, inboxProject, state, requestId, setRequestId }),
    [project, inboxProject, state, requestId, setRequestId],
  );
  useLayoutEffect(() => {
    onChange(value);
  }, [value, onChange]);
  return null;
}
