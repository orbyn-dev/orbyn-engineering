import { useEffect, useState } from "react";
import { api } from "./api";
import { canSendPersonKey } from "../../api/personKey";
import { toFailure } from "../../lib/useAsync";
import { navigate, routeHref, type Route } from "../../product/state/route";
import { useDraftStore } from "../../product/state/draftStore";
import { useConnectionKind } from "../../product/state/connection";
import { Logo } from "../../product/ui/Logo";
import { useWorkspace } from "../../product/state/workspace";
import { NativeButton } from "../../ui/native";
import { Empty, ErrorState, Loading } from "../../product/ui/states";
import { TRUST_CONFIRM, TRUST_DECLINE, TRUST_DESKTOP_ONLY, TRUST_TITLE, TrustBody } from "../../product/ui/TrustPrompt";
import "./onboarding.css";
import "./styles/start.css";

export function TrustFolder({ projectId, threadId }: { projectId: string; threadId: string | null }) {
  const project = useWorkspace((state) => state.projects.data?.find((p) => p.id === projectId));
  const loaded = useWorkspace((state) => state.projects.data !== null);
  const failure = useWorkspace((state) => state.projects.error);
  const putProject = useWorkspace((state) => state.putProject);
  const [selection] = useState(() => useDraftStore.getState().pendingTrust);
  useEffect(() => {
    // Claim it for this visit only. Leaving or declining cannot retarget a later draft.
    if (selection && useDraftStore.getState().pendingTrust === selection) useDraftStore.setState({ pendingTrust: null });
  }, [selection]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const next: Route = threadId
    ? { name: "thread", id: threadId }
    : { name: "new", projectId };
  const leave: Route = threadId ? { name: "thread", id: threadId } : { name: "home" };
  // Trusting is a `Person` route: only a page that holds the person key may ask. A browser tab says why instead of
  // offering a button the service would refuse.
  const disconnected = useConnectionKind() !== null;
  const canTrust = canSendPersonKey();

  useEffect(() => {
    if (project?.trusted && !failure) {
      if (!threadId && selection?.projectId === projectId) selection.apply();
      navigate(next);
    }
    // `next` is derived from the props in this effect's identity.
  }, [project?.trusted, failure, projectId, threadId, selection]); // eslint-disable-line react-hooks/exhaustive-deps

  if (!project || failure) {
    return (
      <div className="page page-narrow">
        {failure ? <ErrorState title="Couldn’t load this project" failure={failure}
          onRetry={() => void useWorkspace.getState().refreshProjects()} /> : loaded ? <Empty title="Project not found">
          <NativeButton onClick={() => void useWorkspace.getState().refreshProjects()}>Retry</NativeButton>
        </Empty> : <Loading label="Loading project" />}
        {(failure || loaded) && <a className="native-btn native-btn-secondary native-btn-md" href={routeHref(leave)}>Back to workspace</a>}
      </div>
    );
  }

  const trust = async () => {
    if (busy || disconnected || !canTrust) return;
    setBusy(true);
    setError(null);
    try {
      putProject(await api.trustProject(project.id));
    } catch (failure) {
      setError(`Couldn't trust this folder. ${toFailure(failure).message}`);
      setBusy(false);
    }
  };

  return (
    <div className="trust project-trust">
      <div className="trust-card" role="group" aria-labelledby="trust-title">
        <Logo size={48} />
        <h1 id="trust-title" tabIndex={-1} data-page-title>
          {TRUST_TITLE(project.name)}
        </h1>
        <TrustBody path={project.path} />
        {canTrust && disconnected && <p role="status">Reconnect before trusting this folder.</p>}
        {canTrust ? null : <p>{TRUST_DESKTOP_ONLY}</p>}
        {error ? (
          <p className="field-error" role="alert">
            {error}
          </p>
        ) : null}
        <div className="trust-actions">
          <a className="native-btn native-btn-secondary native-btn-md" href={routeHref(leave)}>{TRUST_DECLINE}</a>
          {canTrust ? (
            <NativeButton variant="primary" busy={busy} disabled={busy || disconnected} onClick={() => void trust()}>
              {TRUST_CONFIRM}
            </NativeButton>
          ) : null}
        </div>
      </div>
    </div>
  );
}
