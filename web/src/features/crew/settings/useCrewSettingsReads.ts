import { useEffect, useRef, useState } from "react";
import { readProjects } from "../../../lib/async/readProjects";
import { useCrewProfiles } from "../home/crewProfileStore";

type Scope = string | null;
type Status = "loading" | "ready" | "failed";

/** Cached profiles are display hints. Only a successful read authorizes a full replacement. */
export function useCrewSettingsReads(projectIdsKey: string, selected: Scope) {
  const hydrateGlobal = useCrewProfiles((state) => state.hydrateGlobal);
  const hydrateProject = useCrewProfiles((state) => state.hydrateProject);
  const [reads, setReads] = useState<{ key: string; states: Map<Scope, Status> }>();
  const [revision, setRevision] = useState(0);
  const retryRead = useRef<(scope: Scope) => void>(() => {});
  useEffect(() => {
    const abort = new AbortController();
    const { signal } = abort;
    const ids = projectIdsKey ? projectIdsKey.split(",") : [];
    const states = new Map<Scope, Status>();
    const mark = (id: Scope, status: Status) => {
      if (signal.aborted) return;
      states.set(id, status);
      setReads({ key: projectIdsKey, states: new Map(states) });
    };
    const read = async (id: Scope) => {
      if (signal.aborted || states.get(id) === "loading") return;
      const loadProjects = id === null && states.get(null) !== "ready";
      mark(id, "loading");
      try {
        if (id === null) await hydrateGlobal(signal, "require-fresh");
        else await hydrateProject(id, signal, "require-fresh");
      } catch {
        mark(id, "failed");
        return;
      }
      mark(id, "ready");
      // Inherited project roles depend on the current global roster.
      if (loadProjects) await readProjects(ids, read, signal);
    };
    retryRead.current = read;
    void read(null);
    return () => abort.abort();
  }, [projectIdsKey, hydrateGlobal, hydrateProject]);

  const states = reads?.key === projectIdsKey ? reads.states : undefined;
  const globalReady = states?.get(null) === "ready";
  const scope = globalReady ? selected : null;
  const status = states?.get(scope) ?? "loading";
  return {
    // Native menus render in portals outside the disabled fieldset. Dispose them on refresh.
    editorKey: JSON.stringify([projectIdsKey, selected, revision]),
    globalReady,
    ready: status === "ready",
    failed: status === "failed",
    retry: () => retryRead.current(scope),
    refresh: (id: Scope) => {
      if (id === null || id === selected) setRevision((current) => current + 1);
      retryRead.current(id);
    },
  };
}
