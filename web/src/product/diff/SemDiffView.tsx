import "./semDiff.css";
import { ChevronRight, FileDiff, Info, Lock } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { SemDiffChange } from "../../generated/SemDiffChange";
import type { SemDiffResponse } from "../../generated/SemDiffResponse";
import type { SemEntityRef } from "../../generated/SemEntityRef";
import { isAbortError, useAsync } from "../../lib/useAsync";
import {
  groupSemChangesByFile,
  semChangeKindBadge,
  semLineRangeLabel,
  semShortEntityType,
} from "../sem/semFormat";
import { semDiff, semImpact, type SemDiffParams } from "../../api/sem";

export type DiffSource = "worktree" | "staged" | "turn" | "thread" | "branch" | "commit";
export type DiffViewMode = "line" | "semantic";

export function buildSemDiffParams(
  threadId: string,
  source: DiffSource,
  base: string,
  sha: string | null,
): SemDiffParams {
  if (source === "staged") return { threadId, staged: true };
  if (source === "branch" && base) return { threadId, range: `${base}..HEAD` };
  if (source === "commit" && sha) return { threadId, range: `${sha}^..${sha}` };
  return { threadId };
}

export type SemDiffModeBarProps = {
  mode: DiffViewMode;
  onChange: (mode: DiffViewMode) => void;
  entityCount?: number;
  fileCount?: number;
  callerCount?: number;
  localOnly?: boolean;
  onPreviewCallers?: () => void;
};

export function SemDiffModeToggle({ mode, onChange }: { mode: DiffViewMode; onChange: (mode: DiffViewMode) => void }) {
  return (
    <div className="sem-seg" role="group" aria-label="Diff view mode">
      <button type="button" className="sem-seg-btn" aria-pressed={mode === "line"} onClick={() => onChange("line")}>
        Line
      </button>
      <button type="button" className="sem-seg-btn" aria-pressed={mode === "semantic"} onClick={() => onChange("semantic")}>
        Semantic
      </button>
    </div>
  );
}

export function SemDiffModeBar({
  mode,
  onChange,
  entityCount,
  fileCount,
  callerCount,
  localOnly,
  onPreviewCallers,
}: SemDiffModeBarProps) {
  return (
    <div className="sem-bar">
      <SemDiffModeToggle mode={mode} onChange={onChange} />
      {mode === "semantic" ? (
        <div className="sem-bar-meta">
          {entityCount != null && fileCount != null && entityCount > 0 ? (
            <span className="sem-summary">
              {entityCount} {entityCount === 1 ? "entity" : "entities"} · {fileCount}{" "}
              {fileCount === 1 ? "file" : "files"}
            </span>
          ) : null}
          {callerCount != null && callerCount > 0 ? (
            <button
              type="button"
              className="sem-caller-chip"
              title="Preview affected callers"
              onClick={onPreviewCallers}
            >
              <span className="sem-caller-dot" aria-hidden />
              {callerCount} {callerCount === 1 ? "caller" : "callers"}
            </button>
          ) : null}
          {localOnly !== false ? (
            <span className="sem-local-pill">
              <Lock size={10} aria-hidden />
              Local · Offline
            </span>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

type EntityImpactState =
  | { status: "loading" }
  | { status: "ready"; callers: SemEntityRef[] }
  | { status: "error" };

function FallbackCard({
  reason,
  unsupported,
  onFallbackToLine,
}: {
  reason: string | null;
  unsupported?: boolean;
  onFallbackToLine: () => void;
}) {
  const detail =
    reason ??
    (unsupported
      ? "No semantic entities were detected for these files. Unsupported file types fall back cleanly to standard Git Line diff."
      : "Unsupported file types or a missing sem helper fall back cleanly to standard Git Line diff without errors.");
  return (
    <div className="sem-fallback" role="note" aria-label="Graceful fallback to standard Git Line diff">
      <div className="sem-fb-top">
        <Info size={13} aria-hidden />
        <b>Graceful fallback</b>
        <span className="sem-fb-tag">{unsupported ? ".svg · .lock · unsupported" : ".svg · .lock · missing sem"}</span>
        <button type="button" className="sem-fb-mode" onClick={onFallbackToLine}>
          Line diff
        </button>
      </div>
      <p className="sem-fb-tx">{detail}</p>
    </div>
  );
}

function semChangeKey(change: SemDiffChange, index: number): string {
  return `${change.file_path}:${change.entity_type}:${change.entity_name}:${change.entity_id || index}:${change.start_line ?? ""}`;
}

type TaggedSemDiff =
  | { scopeKey: string; ok: true; data: SemDiffResponse }
  | { scopeKey: string; ok: false; errorMessage: string | null };

export type SemDiffViewProps = {
  projectId: string;
  threadId: string;
  source: DiffSource;
  base: string;
  sha: string | null;
  version: number;
  refreshKey?: number;
  lineFileCount: number;
  onModeChange?: (mode: DiffViewMode) => void;
  onJumpToLine: (filePath: string, line: number | null) => void;
  onFallbackToLine: () => void;
};

export function SemDiffView({
  projectId,
  threadId,
  source,
  base,
  sha,
  version,
  refreshKey = 0,
  lineFileCount,
  onModeChange,
  onJumpToLine,
  onFallbackToLine,
}: SemDiffViewProps) {
  const scopeParams = useMemo(
    () => buildSemDiffParams(threadId, source, base, sha),
    [threadId, source, base, sha],
  );
  const canFetchDiff = source !== "commit" || Boolean(sha);
  const scopeKey = `${projectId}:${threadId}:${source}:${base}:${sha ?? ""}:${version}:${refreshKey}`;

  const diffState = useAsync<TaggedSemDiff>(
    `sem-diff:${scopeKey}`,
    async (signal) => {
      try {
        const data = await semDiff(projectId, scopeParams, signal);
        return { scopeKey, ok: true, data };
      } catch (error) {
        if (isAbortError(error)) throw error;
        return {
          scopeKey,
          ok: false,
          errorMessage: error instanceof Error ? error.message || null : null,
        };
      }
    },
    { enabled: canFetchDiff },
  );

  const currentDiff =
    canFetchDiff && diffState.status === "ready" && diffState.data.scopeKey === scopeKey
      ? diffState.data
      : null;
  const diffData = currentDiff?.ok ? currentDiff.data : null;
  const diffError = currentDiff && !currentDiff.ok ? currentDiff.errorMessage : null;
  const diffLoading = !currentDiff;
  const hasChanges = Boolean(diffData?.available && diffData.changes.length > 0);
  const impactDiffRange = scopeParams.range ?? "HEAD";

  const diffImpactState = useAsync(
    `sem-diff-impact:${scopeKey}:${hasChanges ? impactDiffRange : "off"}`,
    async (signal) => {
      if (!hasChanges) return { scopeKey, data: null };
      try {
        const data = await semImpact(projectId, { threadId, diff: impactDiffRange }, signal);
        return { scopeKey, data };
      } catch (error) {
        if (isAbortError(error)) throw error;
        return { scopeKey, data: null };
      }
    },
    { enabled: hasChanges },
  );

  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [impactByEntity, setImpactByEntity] = useState<Record<string, EntityImpactState>>({});
  const controllersRef = useRef<Map<string, AbortController>>(new Map());

  useEffect(() => {
    setExpandedId(null);
    setImpactByEntity({});
    for (const controller of controllersRef.current.values()) controller.abort();
    controllersRef.current.clear();
  }, [scopeKey]);

  useEffect(() => {
    const controllers = controllersRef.current;
    return () => {
      for (const controller of controllers.values()) controller.abort();
      controllers.clear();
    };
  }, []);

  const toggleCallers = useCallback(
    (change: SemDiffChange, id: string) => {
      if (expandedId === id) {
        setExpandedId(null);
        return;
      }
      setExpandedId(id);
      if (impactByEntity[id]?.status === "ready" || impactByEntity[id]?.status === "loading") {
        return;
      }
      controllersRef.current.get(id)?.abort();
      const controller = new AbortController();
      controllersRef.current.set(id, controller);
      setImpactByEntity((prev) => ({ ...prev, [id]: { status: "loading" } }));
      void semImpact(
        projectId,
        { threadId, target: change.entity_name, file: change.file_path },
        controller.signal,
      ).then(
        (response) => {
          if (controller.signal.aborted) return;
          setImpactByEntity((prev) => ({
            ...prev,
            [id]: response.available
              ? { status: "ready", callers: response.affected_entities }
              : { status: "error" },
          }));
        },
        () => {
          if (controller.signal.aborted) return;
          setImpactByEntity((prev) => ({ ...prev, [id]: { status: "error" } }));
        },
      );
    },
    [expandedId, impactByEntity, projectId, threadId],
  );

  const groups = useMemo(
    () => (diffData?.available ? groupSemChangesByFile(diffData.changes) : []),
    [diffData],
  );

  const allRows = useMemo(
    () =>
      groups.flatMap((group) =>
        group.changes.map((change, index) => ({ change, key: semChangeKey(change, index) })),
      ),
    [groups],
  );

  const callerCount =
    hasChanges &&
    diffImpactState.status === "ready" &&
    diffImpactState.data.scopeKey === scopeKey &&
    diffImpactState.data.data?.available
      ? diffImpactState.data.data.affected_entities.length
      : undefined;

  const handleModeChange = (next: DiffViewMode) => {
    if (onModeChange) onModeChange(next);
    else if (next === "line") onFallbackToLine();
  };

  const handlePreviewCallers = () => {
    if (expandedId) return;
    const withCallers = allRows.find((row) => {
      const impact = impactByEntity[row.key];
      return impact?.status === "ready" && impact.callers.length > 0;
    });
    const target = withCallers ?? allRows[0];
    if (!target) return;
    toggleCallers(target.change, target.key);
  };

  return (
    <>
      <SemDiffModeBar
        mode="semantic"
        onChange={handleModeChange}
        entityCount={diffData?.available ? diffData.changes.length : undefined}
        fileCount={diffData?.available ? groups.length : undefined}
        callerCount={callerCount}
        localOnly={diffData?.local_only ?? true}
        onPreviewCallers={handlePreviewCallers}
      />
      <div className="sem-body">
        {diffLoading ? (
          <p className="sem-status" role="status">
            Analyzing semantic changes…
          </p>
        ) : currentDiff && !currentDiff.ok ? (
          <FallbackCard reason={diffError} onFallbackToLine={onFallbackToLine} />
        ) : !diffData || !diffData.available ? (
          <FallbackCard reason={diffData?.fallback_reason ?? null} onFallbackToLine={onFallbackToLine} />
        ) : diffData.changes.length === 0 ? (
          lineFileCount > 0 ? (
            <FallbackCard reason={diffData.fallback_reason} unsupported onFallbackToLine={onFallbackToLine} />
          ) : (
            <p className="sem-status">No semantic changes in this scope.</p>
          )
        ) : (
          groups.map((group) => (
            <div key={group.filePath} className="sem-fgrp" aria-label={group.filePath}>
              <div className="sem-fhd">
                <span className="sem-fhd-l">
                  <FileDiff size={13} aria-hidden />
                  <span className="sem-fname">{group.filePath}</span>
                </span>
                <span className="sem-fcnt">
                  {group.changes.length} {group.changes.length === 1 ? "entity" : "entities"}
                </span>
              </div>
              {group.changes.map((change, index) => {
                const rowKey = semChangeKey(change, index);
                const badge = semChangeKindBadge(change.change_type);
                const rangeLabel = semLineRangeLabel(change.start_line, change.end_line);
                const isOpen = expandedId === rowKey;
                const impact = impactByEntity[rowKey];
                const callerLabel =
                  impact?.status === "ready"
                    ? `${impact.callers.length} ${impact.callers.length === 1 ? "caller" : "callers"}`
                    : "Callers";

                return (
                  <div key={rowKey}>
                    <div className={isOpen ? "sem-erow is-active" : "sem-erow"}>
                      <span className="sem-ekind">{semShortEntityType(change.entity_type)}</span>
                      <span className="sem-ename" title={change.entity_name}>
                        {change.entity_name}
                      </span>
                      <span className="sem-erow-r">
                        <span className={`sem-ck ${badge.toneClass}`}>{badge.label}</span>
                        {change.old_entity_name ? (
                          <span className="sem-renfrom">from {change.old_entity_name}</span>
                        ) : null}
                        <button
                          type="button"
                          className={isOpen ? "sem-caller is-open" : "sem-caller"}
                          aria-expanded={isOpen}
                          aria-label={`${callerLabel} for ${change.entity_name}`}
                          onClick={() => toggleCallers(change, rowKey)}
                        >
                          {callerLabel}
                        </button>
                        {rangeLabel ? (
                          <button
                            type="button"
                            className="sem-jump"
                            aria-label={`Jump to ${change.entity_name} at ${rangeLabel}`}
                            onClick={() => onJumpToLine(change.file_path, change.start_line)}
                          >
                            {rangeLabel}
                            <ChevronRight size={11} aria-hidden />
                          </button>
                        ) : null}
                      </span>
                    </div>
                    {isOpen ? (
                      <div
                        className="sem-cprev"
                        aria-label={`Affected callers for ${change.entity_name}`}
                      >
                        {!impact || impact.status === "loading" ? (
                          <p className="sem-cprev-empty" role="status">
                            Checking callers…
                          </p>
                        ) : impact.status === "error" ? (
                          <p className="sem-cprev-empty">Couldn’t load callers.</p>
                        ) : impact.callers.length === 0 ? (
                          <p className="sem-cprev-empty">No static callers found.</p>
                        ) : (
                          <>
                            <div className="sem-cprev-hd">
                              <span>Affected callers ({impact.callers.length})</span>
                              <span>Jump to caller</span>
                            </div>
                            {impact.callers.map((caller, idx) => (
                              <button
                                key={`${caller.file_path}:${caller.start_line ?? idx}:${caller.name}`}
                                type="button"
                                className="sem-cprev-row"
                                onClick={() => onJumpToLine(caller.file_path, caller.start_line)}
                              >
                                <span className="sem-cprev-loc">
                                  {caller.file_path}
                                  {caller.start_line != null ? `:${caller.start_line}` : ""}
                                </span>
                                <span className="sem-cprev-sym">{caller.name} ›</span>
                              </button>
                            ))}
                          </>
                        )}
                      </div>
                    ) : null}
                  </div>
                );
              })}
            </div>
          ))
        )}
      </div>
    </>
  );
}
