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
  const listRef = useRef<HTMLDivElement | null>(null);
  const checkboxRefs = useRef<Map<string, HTMLInputElement>>(new Map());
  const pendingDefaultFocusRef = useRef<string | null>(null);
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
  const needle = filter.trim().toLowerCase();
  const visibleModels = needle ? allModels.filter((m) => m.toLowerCase().includes(needle)) : allModels;
  const showChecklist = discoveredModels.length > 0 || selectedSet.size > 1;

  const toggleModel = (target: string) => {
    const next = new Set(selectedSet);
    if (next.has(target)) {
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
    pendingDefaultFocusRef.current = target;
    onModelIdChange(target);
    if (!selectedSet.has(target)) {
      onAllowedModelsChange([...selectedSet, target]);
    }
  };

  useLayoutEffect(() => {
    const target = pendingDefaultFocusRef.current;
    if (!target) return;
    pendingDefaultFocusRef.current = null;
    if (modelId.trim() !== target) return;
    const active = document.activeElement;
    const safeToFocus =
      !active || active === document.body || active === document.documentElement || listRef.current?.contains(active);
    if (safeToFocus) {
      checkboxRefs.current.get(target)?.focus();
    }
  }, [modelId]);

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
        <div className="oh-checklist-box">
          {allModels.length > 4 ? (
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

          <div ref={listRef} className="oh-checklist-list" role="group" aria-label="Enabled models">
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
                        ref={(node) => {
                          if (node) checkboxRefs.current.set(candidate, node);
                          else checkboxRefs.current.delete(candidate);
                        }}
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
                        aria-label={`Set default model ${candidate}`}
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
