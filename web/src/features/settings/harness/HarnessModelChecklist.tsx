import { useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { RefreshCw, Search } from "lucide-react";
import { NativeButton } from "../../../ui/native";

export interface HarnessModelChecklistProps {
  modelId: string;
  allowedModels: readonly string[];
  discoveredModels: readonly string[];
  discovering: boolean;
  discoverError: string | null;
  discoverUrl: string | null;
  offline: boolean;
  onManualAdd(id: string): void;
  onModelIdChange(next: string): void;
  onAllowedModelsChange(next: string[]): void;
  onFetchModels(): Promise<void>;
}

export function HarnessModelChecklist({
  modelId,
  allowedModels,
  discoveredModels,
  discovering,
  discoverError,
  discoverUrl,
  offline,
  onManualAdd,
  onModelIdChange,
  onAllowedModelsChange,
  onFetchModels,
}: HarnessModelChecklistProps) {
  const idPrefix = useId();
  const [manual, setManual] = useState("");
  const candidateId = manual.trim();
  const [filter, setFilter] = useState("");

  const allModels = useMemo(() => {
    const seen = new Set<string>();
    const out: string[] = [];
    const add = (candidate: string) => {
      const clean = candidate.trim();
      if (clean && !seen.has(clean)) {
        seen.add(clean);
        out.push(clean);
      }
    };
    for (const model of discoveredModels) add(model);
    for (const model of allowedModels) add(model);
    if (modelId.trim()) add(modelId);
    return out;
  }, [discoveredModels, allowedModels, modelId]);

  const selectedSet = new Set(allowedModels);
  if (modelId.trim()) selectedSet.add(modelId.trim());
  const canAdd = candidateId && !selectedSet.has(candidateId) && !offline;
  const addManual = () => {
    if (!canAdd) return;
    onAllowedModelsChange([...selectedSet, candidateId]);
    if (!modelId.trim()) onModelIdChange(candidateId);
    onManualAdd(candidateId);
    setManual("");
    setFilter("");
  };
  const showFilter = allModels.length > 4;
  // Never apply an invisible query or revive it when the list grows again.
  if (!showFilter && filter) setFilter("");
  const needle = filter.trim().toLowerCase();
  const visibleModels = needle ? allModels.filter((m) => m.toLowerCase().includes(needle)) : allModels;
  const showChecklist = discoveredModels.length > 0 || selectedSet.size > 1;

  const checklist = useRef<HTMLDivElement>(null);
  const defaultModel = useRef<HTMLInputElement>(null);
  const removedIndex = useRef<number | null>(null);
  useLayoutEffect(() => {
    const index = removedIndex.current;
    if (index === null) return;
    removedIndex.current = null;
    const rows = checklist.current?.querySelectorAll<HTMLInputElement>('input[type="checkbox"]');
    const next = rows?.[Math.min(index, rows.length - 1)];
    (next ?? checklist.current?.querySelector<HTMLInputElement>('input[type="search"]') ?? defaultModel.current)?.focus();
  });

  const toggleModel = (target: string) => {
    const next = new Set(selectedSet);
    if (next.has(target)) {
      // A manual row disappears when unchecked. Keep focus in the checklist.
      if (!discoveredModels.some((model) => model.trim() === target)) {
        removedIndex.current = (allModels.length === 5 ? allModels : visibleModels).indexOf(target);
      }
      next.delete(target);
      const list = [...next];
      onAllowedModelsChange(list);
      if (modelId.trim() === target) {
        onModelIdChange(list[0] ?? "");
      }
    } else {
      next.add(target);
      const list = [...next];
      onAllowedModelsChange(list);
      if (!modelId.trim()) onModelIdChange(target);
    }
  };

  const makeDefault = (target: string) => {
    onModelIdChange(target);
    if (!selectedSet.has(target)) {
      onAllowedModelsChange([...selectedSet, target]);
    }
  };

  return (
    <div className="oh-models-block">
      <div className="oh-models-head">
        <div className="oh-models-head-copy">
          <span className="oh-field-label">Models</span>
          <span className="oh-field-hint">
            Fetch models or add an exact ID.
          </span>
        </div>
        <NativeButton
          size="sm"
          type="button"
          busy={discovering}
          disabled={offline}
          icon={<RefreshCw size={13} aria-hidden />}
          onClick={() => void onFetchModels()}
        >
          Fetch models
        </NativeButton>
      </div>

      {discoverError ? (
        <p className="field-error" role="alert">
          {discoverError} You can still enter a model ID manually below.
        </p>
      ) : null}

      {discoveredModels.length > 0 && !discoverError ? (
        <p className="oh-discover-note" role="status">
          Found {discoveredModels.length} {discoveredModels.length === 1 ? "model" : "models"}
          {discoverUrl ? ` from ${discoverUrl}` : ""} · {selectedSet.size} enabled
        </p>
      ) : null}

      {showChecklist ? (
        <div className="oh-checklist-box" ref={checklist}>
          {showFilter ? (
            <div className="oh-checklist-search">
              <Search size={14} aria-hidden />
              <input
                type="search"
                aria-label="Filter discovered models"
                placeholder="Filter models…"
                value={filter}
                onChange={(event) => setFilter(event.target.value)}
              />
            </div>
          ) : null}

          <div className="oh-checklist-list" role="group" aria-label="Enabled models">
            {visibleModels.length === 0 ? (
              <p className="oh-muted oh-checklist-empty">No models match “{filter.trim()}”.</p>
            ) : (
              visibleModels.map((candidate) => {
                const checked = selectedSet.has(candidate);
                const isDefault = modelId.trim() === candidate;
                return (
                  <div key={candidate} className="oh-checklist-row" data-checked={checked ? "true" : undefined}>
                    <label className="oh-checklist-label">
                      <input
                        type="checkbox"
                        checked={checked}
                        disabled={offline}
                        onChange={() => toggleModel(candidate)}
                      />
                      <code className="oh-mono">{candidate}</code>
                    </label>
                    {isDefault ? (
                      <span className="oh-default-tag">Default</span>
                    ) : (
                      <button
                        type="button"
                        className="oh-set-default-btn"
                        disabled={offline}
                        onClick={() => makeDefault(candidate)}
                      >
                        Set default
                      </button>
                    )}
                  </div>
                );
              })
            )}
          </div>
        </div>
      ) : null}

      <div className="oh-field">
        <label className="oh-field-label" htmlFor={`${idPrefix}-default-model`}>
          Default model ID
        </label>
        <input
          ref={defaultModel}
          id={`${idPrefix}-default-model`}
          className="oh-input oh-input-mono"
          type="text"
          value={modelId}
          disabled={offline}
          placeholder="e.g. claude-sonnet-4-6 or gpt-5.2"
          onChange={(event) => onModelIdChange(event.target.value)}
          required
        />
      </div>
      <div className="oh-secret-input-row">
        <input
          className="oh-input oh-input-mono"
          aria-label="Additional model ID"
          placeholder="Additional model ID"
          value={manual}
          disabled={offline}
          onChange={(event) => setManual(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.nativeEvent.isComposing) {
              event.preventDefault();
              addManual();
            }
          }}
        />
        <NativeButton size="sm" type="button" disabled={!canAdd} onClick={addManual}>
          Add model
        </NativeButton>
      </div>
    </div>
  );
}
