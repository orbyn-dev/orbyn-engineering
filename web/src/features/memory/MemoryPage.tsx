import { Plus, WifiOff } from "lucide-react";
import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import type { CreateMemoryInput } from "../../generated/CreateMemoryInput";
import type { MemoryEntry } from "../../generated/MemoryEntry";
import type { MemoryList } from "../../generated/MemoryList";
import type { UpdateMemoryInput } from "../../generated/UpdateMemoryInput";
import type { ApiFailure } from "../../api/client";
import { toFailure } from "../../lib/useAsync";
import { useConnectionKind } from "../../product/state/connection";
import { routeHref, useRoute } from "../../product/state/route";
import { useUi } from "../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { Empty, ErrorState, Loading, NarrowBack } from "../../product/ui/states";
import { NativeButton, NativeSelect, SearchPill, StatusPill } from "../../ui/native";
import { Segmented } from "../../ui/Segmented";
import { AddMemoryDialog, type ProjectOption } from "./AddMemoryDialog";
import {
  approveMemory,
  createMemory,
  forgetMemory,
  listMemories,
  restoreMemory,
  updateMemory,
} from "./api";
import { formatStamp, MemoryDrawer, statusLabel, statusTone } from "./MemoryDrawer";
import { MemoryForgetDialog } from "./MemoryForgetDialog";
import { useMemoryRetryFocus } from "./useMemoryRetryFocus";
import "./memory.css";

export type MemoryScopeFilter = "all" | "project" | "personal";

export interface MemoryViewProps {
  data: MemoryList | null;
  loading: boolean;
  error: ApiFailure | null;
  offline: boolean;
  readOnly?: boolean;
  scope: MemoryScopeFilter;
  search: string;
  projects: readonly ProjectOption[];
  selectedProjectId: string | null;
  selectedEntry: MemoryEntry | null;
  forgettingEntry: MemoryEntry | null;
  addingOpen: boolean;
  onScopeChange(scope: MemoryScopeFilter): void;
  onProjectChange(projectId: string): void;
  onSearchChange(query: string): void;
  onSelectEntry(entry: MemoryEntry | null): void;
  onOpenAdd(open: boolean): void;
  onRequestForget(entry: MemoryEntry | null): void;
  onRetry(): void;
  onCreate(input: CreateMemoryInput): Promise<void>;
  onUpdate(id: string, input: UpdateMemoryInput): Promise<void>;
  onApprove(entry: MemoryEntry): Promise<void>;
  onDiscard(entry: MemoryEntry): Promise<void>;
  onConfirmForget(entry: MemoryEntry): Promise<void>;
}

const SCOPE_OPTIONS: { value: MemoryScopeFilter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "project", label: "This project" },
  { value: "personal", label: "Personal" },
];

export function MemoryView({
  data,
  loading,
  error,
  offline,
  readOnly = false,
  scope,
  search,
  projects,
  selectedProjectId,
  selectedEntry,
  forgettingEntry,
  addingOpen,
  onScopeChange,
  onProjectChange,
  onSearchChange,
  onSelectEntry,
  onOpenAdd,
  onRequestForget,
  onRetry: onRetryProp,
  onCreate,
  onUpdate,
  onApprove,
  onDiscard,
  onConfirmForget,
}: MemoryViewProps) {
  const [busyId, setBusyId] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const savedHeadingId = useId();
  const needsYouHeadingRef = useRef<HTMLHeadingElement>(null);
  const savedHeadingRef = useRef<HTMLHeadingElement>(null);
  const viewQueryKey = `${scope}\0${scope === "project" ? (selectedProjectId ?? "") : ""}\0${search}`;
  const retryFocus = useMemoryRetryFocus({
    queryKey: viewQueryKey,
    isLoading: loading && !data,
    isError: !loading && Boolean(error) && !data,
    error,
    onRetry: onRetryProp,
    primaryTargetRef: needsYouHeadingRef,
    fallbackTargetRef: savedHeadingRef,
  });
  const onRetry = retryFocus.onRetry;

  const projectNames = useMemo(
    () => new Map(projects.map((project) => [project.id, project.name])),
    [projects],
  );

  const entries = useMemo(() => data?.entries ?? [], [data?.entries]);
  const pendingEntries = useMemo(
    () => entries.filter((entry) => entry.status === "pending"),
    [entries],
  );
  const savedEntries = entries.filter((entry) => entry.status !== "pending");
  const totalCount = data?.total_count ?? 0;
  const isFiltered = scope !== "all" || search.trim() !== "";
  const countLabel =
    totalCount > 0 && (isFiltered || entries.length !== totalCount)
      ? `${entries.length} shown · ${totalCount} total`
      : totalCount === 1
        ? "1 memory"
        : `${totalCount} memories`;
  const emptyList = Boolean(data && entries.length === 0 && totalCount === 0);

  const runPendingAction = async (entry: MemoryEntry, action: (item: MemoryEntry) => Promise<void>) => {
    if (busyId) return;
    setBusyId(entry.id);
    setActionError(null);
    try {
      await action(entry);
    } catch (failure) {
      setActionError(toFailure(failure).message);
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="mem-host">
    <div className="mem-shell">
      <div className="mem-main">
        {readOnly ? <p className="mem-banner" role="status">Memory service unavailable. Changes are paused until it reconnects.</p> : offline ? (
          <div className="mem-banner mem-banner-offline" role="status">
            <WifiOff size={15} strokeWidth={1.5} aria-hidden />
            <div>
              <strong>Working offline</strong>
              <p>Memory is stored on this device and works without a connection.</p>
            </div>
          </div>
        ) : null}

        <header className="mem-head">
          <div className="mem-head-title">
            <NarrowBack />
            <h1 tabIndex={-1} data-page-title>
              Memory
            </h1>
            {data ? <span className="mem-count">{countLabel}</span> : null}
          </div>
          {emptyList ? null : (
            <NativeButton
              variant="primary"
              size="sm"
              icon={<Plus size={15} strokeWidth={1.5} aria-hidden />}
              disabled={readOnly}
              onClick={() => onOpenAdd(true)}
            >
              Add memory
            </NativeButton>
          )}
        </header>

        <div className="mem-controls">
          <Segmented<MemoryScopeFilter>
            label="Memory scope filter"
            value={scope}
            options={SCOPE_OPTIONS.map((option) => option.value === "project" && !projects.length
              ? { ...option, disabled: true, why: "Open a project first." } : option)}
            onChange={onScopeChange}
          />
          {scope === "project" && projects.length > 0 ? (
            <NativeSelect
              className="mem-project-select"
              ariaLabel="Filter project"
              value={selectedProjectId ?? ""}
              onChange={onProjectChange}
              options={projects.map((project) => ({ value: project.id, label: project.name }))}
            />
          ) : null}
          <SearchPill
            className="mem-search-wrap"
            ariaLabel="Search memory"
            placeholder="Search memory"
            value={search}
            onChange={onSearchChange}
          />
        </div>

        {actionError ? (
          <p className="field-error" role="alert">
            {actionError}
          </p>
        ) : null}

        {loading && !data ? (
          <Loading label="Loading memory" rows={4} />
        ) : error && !data ? (
          <div ref={retryFocus.errorHostRef}>
          <ErrorState title="Couldn't load memory" failure={error} onRetry={onRetry} />
          </div>
        ) : (
          <>
            {pendingEntries.length > 0 ? (
              <section className="mem-needs-you" aria-labelledby="mem-needs-you-heading">
                <div className="mem-section-head">
                  <h2 ref={needsYouHeadingRef} id="mem-needs-you-heading" tabIndex={-1}>Needs you</h2>
                  <StatusPill tone="waiting" label={String(pendingEntries.length)} />
                </div>
                <ul className="mem-pending-list" aria-label="Pending memory suggestions">
                  {pendingEntries.map((entry) => {
                    const cardLabel = entry.title.trim() || entry.id;
                    return (
                    <li key={entry.id} className="mem-pending-card">
                      <button
                        type="button"
                        className="mem-pending-select"
                        onClick={() => onSelectEntry(entry)}
                      >
                        <span className="mem-row-title">{entry.title}</span>
                        <span className="mem-row-lesson">{entry.lesson}</span>
                        <span className="mem-row-meta">
                          {entry.scope === "project"
                            ? (projectNames.get(entry.project_id ?? "") ?? "This project")
                            : "Personal"}
                          {" · "}
                          Suggested by {entry.saved_by}
                        </span>
                      </button>
                      <div className="mem-pending-actions">
                        <NativeButton
                          size="sm"
                          variant="secondary"
                          aria-label={`Discard: ${cardLabel}`}
                          disabled={readOnly || busyId !== null}
                          onClick={() => void runPendingAction(entry, onDiscard)}
                        >
                          Discard
                        </NativeButton>
                        <NativeButton
                          size="sm"
                          variant="primary"
                          aria-label={`Save: ${cardLabel}`}
                          disabled={readOnly || busyId !== null}
                          busy={busyId === entry.id}
                          onClick={() => void runPendingAction(entry, onApprove)}
                        >
                          Save
                        </NativeButton>
                      </div>
                    </li>
                    );
                  })}
                </ul>
              </section>
            ) : null}

            <section className="mem-section" aria-labelledby={savedHeadingId}>
              <div className="mem-section-head">
                <h2 ref={savedHeadingRef} id={savedHeadingId} tabIndex={-1}>Saved memories</h2>
              </div>
              {!savedEntries.length && pendingEntries.length ? (
                <p className="mem-row-meta">Suggestions appear here after you save them.</p>
              ) : savedEntries.length === 0 ? (
                totalCount === 0 ? (
                  <Empty title="No memories yet">
                    <NativeButton variant="primary" size="sm" disabled={readOnly} onClick={() => onOpenAdd(true)}>
                      Add memory
                    </NativeButton>
                  </Empty>
                ) : (
                  <Empty title="No matching memories">
                    <NativeButton
                      size="sm"
                      variant="secondary"
                      onClick={() => {
                        onScopeChange("all");
                        onSearchChange("");
                      }}
                    >
                      Clear filters
                    </NativeButton>
                  </Empty>
                )
              ) : (
                <ul className="mem-list" aria-label="Saved memories">
                  {savedEntries.map((entry) => {
                    const scopeName =
                      entry.scope === "project"
                        ? (projectNames.get(entry.project_id ?? "") ?? "This project")
                        : "Personal";
                    const agentLabel = entry.saved_by === "user" ? "You" : entry.saved_by;
                    const active = selectedEntry?.id === entry.id;
                    return (
                      <li key={entry.id}>
                        <button
                          type="button"
                          className="mem-row"
                          aria-pressed={active}
                          onClick={() => onSelectEntry(entry)}
                        >
                          <div className="mem-row-top">
                            <span className="mem-row-title">{entry.title}</span>
                            <StatusPill tone={statusTone[entry.status]} label={statusLabel[entry.status]} />
                          </div>
                          <p className="mem-row-lesson">{entry.lesson}</p>
                          <div className="mem-row-meta">
                            <span>{scopeName}</span>
                            <span>·</span>
                            <span>{agentLabel}</span>
                            <span>·</span>
                            <time dateTime={entry.updated_at} title={entry.updated_at}>
                              {formatStamp(entry.updated_at)}
                            </time>
                          </div>
                        </button>
                      </li>
                    );
                  })}
                </ul>
              )}
            </section>
          </>
        )}
      </div>

      {selectedEntry ? (
        <MemoryDrawer
          readOnly={readOnly}
          entry={selectedEntry}
          projectName={selectedEntry.project_id ? projectNames.get(selectedEntry.project_id) ?? null : null}
          onClose={() => onSelectEntry(null)}
          onUpdate={onUpdate}
          onApprove={onApprove}
          onDiscard={onDiscard}
          onForget={(entry) => onRequestForget(entry)}
        />
      ) : null}

      {addingOpen ? (
        <AddMemoryDialog
          unavailable={readOnly}
          projects={projects}
          defaultProjectId={selectedProjectId}
          defaultScope={scope === "personal" ? "personal" : undefined}
          onSave={onCreate}
          onClose={() => onOpenAdd(false)}
        />
      ) : null}

      {forgettingEntry ? (
        <MemoryForgetDialog
          unavailable={readOnly}
          entry={forgettingEntry}
          onConfirm={() => onConfirmForget(forgettingEntry)}
          onClose={() => onRequestForget(null)}
        />
      ) : null}
    </div>
    </div>
  );
}

export function MemoryPage() {
  const visible = useVisibleProjects();
  const projectError = useWorkspace((state) => state.projects.error);
  const projects = visible ?? [];
  const route = useRoute();
  const linkedProject = route.name === "memory" ? route.projectId : undefined;
  const draftProject = useUi((state) => state.draftProject);
  const connection = useConnectionKind();
  const offline = connection === "offline";

  const [prevLinkedProject, setPrevLinkedProject] = useState(linkedProject);
  const [scope, setScope] = useState<MemoryScopeFilter>(linkedProject ? "project" : "all");
  const [selectedProjectId, setSelectedProjectId] = useState<string | null>(linkedProject ?? null);
  const [search, setSearch] = useState("");
  const [data, setData] = useState<MemoryList | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<ApiFailure | null>(null);
  const [selectedEntry, setSelectedEntry] = useState<MemoryEntry | null>(null);
  const [forgettingEntry, setForgettingEntry] = useState<MemoryEntry | null>(null);
  const [addingOpen, setAddingOpen] = useState(false);
  const [reloadTick, setReloadTick] = useState(0);

  if (prevLinkedProject !== linkedProject) {
    setPrevLinkedProject(linkedProject);
    setScope(linkedProject ? "project" : "all");
    setSelectedProjectId(linkedProject ?? null);
    setSelectedEntry(null);
    setForgettingEntry(null);
    setError(null);
  }

  const effectiveProjectId = selectedProjectId ?? projects.find((project) => project.id === draftProject)?.id ?? projects[0]?.id ?? null;
  const unavailable = scope === "project" && !projects.some((project) => project.id === effectiveProjectId);
  const queryKey = JSON.stringify([scope, scope === "project" ? effectiveProjectId : null, search]);
  const [loadedKey, setLoadedKey] = useState<string>();

  const reload = useCallback(() => setReloadTick((tick) => tick + 1), []);

  useEffect(() => {
    if (unavailable) return;
    const abort = new AbortController();
    setLoading(true);
    setError(null);
    listMemories(
      {
        scope: scope === "all" ? undefined : scope,
        project_id: scope === "project" ? effectiveProjectId ?? undefined : undefined,
        q: search || undefined,
      },
      abort.signal,
    ).then(
      (next) => {
        if (abort.signal.aborted) return;
        setLoadedKey(queryKey);
        setData(next);
        setSelectedEntry((current) =>
          current ? next.entries.find((item) => item.id === current.id) ?? null : null,
        );
        setLoading(false);
      },
      (failure) => {
        if (abort.signal.aborted) return;
        setError(toFailure(failure));
        setLoading(false);
      },
    );
    return () => abort.abort();
  }, [scope, effectiveProjectId, search, reloadTick, unavailable, queryKey]);

  const handleCreate = async (input: CreateMemoryInput) => {
    const created = await createMemory(input);
    setSelectedEntry(created);
    reload();
  };

  const handleUpdate = async (id: string, input: UpdateMemoryInput) => {
    const updated = await updateMemory(id, input);
    setSelectedEntry(updated);
    reload();
  };

  const handleApprove = async (entry: MemoryEntry) => {
    const updated = await approveMemory(entry.id);
    setSelectedEntry((current) => (current?.id === entry.id ? updated : current));
    reload();
  };

  const handleDiscard = async (entry: MemoryEntry) => {
    await forgetMemory(entry.id);
    setSelectedEntry((current) => (current?.id === entry.id ? null : current));
    reload();
  };

  const handleConfirmForget = async (entry: MemoryEntry) => {
    await forgetMemory(entry.id);
    setSelectedEntry((current) => (current?.id === entry.id ? null : current));
    reload();
    useUi.getState().pushToast(
      `Forgot “${entry.title}”.`,
      "done",
      {
        label: "Undo",
        run: () => {
          void restoreMemory(entry.id).then(
            () => reload(),
            (failure) =>
              useUi
                .getState()
                .pushToast(`Couldn't undo forget. ${toFailure(failure).message}`, "failed"),
          );
        },
      },
      { durationMs: 10_000 },
    );
  };

  if (unavailable) {
    if (!visible && !projectError) return <Loading label="Loading project" />;
    return <Empty title="Project unavailable">
      <p>Choose another scope to review saved memories.</p>
      <a className="native-btn native-btn-secondary" href={routeHref({ name: "memory" })}>All memories</a>
    </Empty>;
  }

  return (
    <MemoryView
      data={loadedKey === queryKey ? data : null}
      loading={loading}
      error={error}
      offline={offline}
      readOnly={connection === "service-down"}
      scope={scope}
      search={search}
      projects={projects}
      selectedProjectId={effectiveProjectId}
      selectedEntry={selectedEntry}
      forgettingEntry={forgettingEntry}
      addingOpen={addingOpen}
      onScopeChange={(next) => {
        if (next !== scope) setSelectedEntry(null);
        setScope(next);
      }}
      onProjectChange={(id) => { setSelectedEntry(null); setSelectedProjectId(id); }}
      onSearchChange={setSearch}
      onSelectEntry={setSelectedEntry}
      onOpenAdd={setAddingOpen}
      onRequestForget={setForgettingEntry}
      onRetry={reload}
      onCreate={handleCreate}
      onUpdate={handleUpdate}
      onApprove={handleApprove}
      onDiscard={handleDiscard}
      onConfirmForget={handleConfirmForget}
    />
  );
}
