/** Chosen executable: the Runtime warning/notice and the Locate executable dialog, backed by GET/PUT/DELETE /api/engines/{id}/executable. */
import { useState } from "react";
import type { EngineStatus } from "../../../../api/types";
import type { ProviderExecutableView } from "../../../../generated/ProviderExecutableView";
import { Dialog } from "../../../../ui/Dialog";
import { NativeButton } from "../../../../ui/native";
import { ApiFailure, api } from "../../api";
import { Callout, TonePill } from "./providerReadinessUi";
import { familyOf, shortenHome } from "./providerWorkspaceData";
import { useDraftValue } from "./state/providerDrafts";

const VALIDATION: Record<ProviderExecutableView["validation"], { tone: "good" | "wait" | "bad"; label: string }> = {
  ok: { tone: "good", label: "Executable found" },
  missing: { tone: "bad", label: "Missing" },
  not_executable: { tone: "bad", label: "Not executable" },
  incompatible: { tone: "bad", label: "Incompatible" },
};

export function ExecutableNotice({ engine, view, loading, error, onLocate }: {
  engine: EngineStatus;
  view: ProviderExecutableView | null;
  loading: boolean;
  error: string | null;
  onLocate(): void;
}) {
  if (familyOf(engine) === "deepseek") return null;
  if (error) {
    return (
      <Callout title="Couldn’t read the chosen executable" tone="alert">
        <p>{error} Orbyn keeps using the executable it already resolved and never switches paths silently.</p>
      </Callout>
    );
  }
  if (loading && !view) return null;
  if (!view || view.runtime.source === "bundled") return null;
  const path = view.override_path ?? view.runtime.path ?? null;
  if (view.override_path && view.validation !== "ok") {
    return (
      <Callout
        title="Chosen executable isn’t usable"
        tone="alert"
        actions={<NativeButton size="sm" variant="primary" onClick={onLocate}>Locate executable</NativeButton>}
      >
        <p>
          <b>{shortenHome(view.override_path)}</b> is saved for {engine.name}. {view.explanation ?? "The chosen file is not usable."} Orbyn
          keeps the saved choice, reports the problem in readiness and never falls back to another path silently; choose a different file or use
          the default.
        </p>
      </Callout>
    );
  }
  if (view.override_path) {
    return (
      <Callout
        title="Using a chosen executable"
        actions={<>
          <NativeButton size="sm" onClick={onLocate}>Change executable</NativeButton>
          <TonePill tone={VALIDATION[view.validation].tone} label={VALIDATION[view.validation].label} />
        </>}
      >
        <p>
          {engine.name} runs from <b>{shortenHome(view.override_path)}</b> instead of the discovered path. {view.explanation ?? "The file was found and runs."} A connection
          inherits its base engine’s override until it saves its own.
        </p>
      </Callout>
    );
  }
  return path ? null : null;
}

export function LocateDialog({ engine, view, loading, onClose, onChanged, onRecheck }: {
  engine: EngineStatus;
  view: ProviderExecutableView | null;
  loading: boolean;
  onClose(): void;
  onChanged(): void;
  onRecheck(): void;
}) {
  // An unsent path survives a readiness Recheck, Recheck all, model refresh or window refocus for this provider; a
  // successful save or clear commits it and clears the draft, and closing the dialog cancels the draft.
  const draftSlot = `executable-path:${engine.id}`;
  const [draftPath, setDraftPath, clearDraft] = useDraftValue<string | null>(draftSlot, null);
  const [busy, setBusy] = useState<"save" | "clear" | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [result, setResult] = useState<ProviderExecutableView | null>(null);
  const close = () => { clearDraft(); onClose(); };
  const shown = result ?? view;
  const path = draftPath ?? shown?.override_path ?? shown?.runtime.path ?? "";
  const source = shown?.runtime.source ?? "unknown";
  const currentPath = shown?.runtime.path ?? null;
  const validation = shown ? VALIDATION[shown.validation] : null;
  const canClear = Boolean(shown?.override_path) && busy === null;

  const save = async () => {
    setBusy("save");
    setFailure(null);
    try {
      const next = await api.setProviderExecutable(engine.id, {
        path: path.trim(),
        ...(view?.override_path ? { expected_current: view.override_path } : {}),
      });
      setResult(next);
      // The saved value is committed: clear the unsent draft so a later view refresh is not masked by it.
      clearDraft();
      onChanged();
    } catch (caught) {
      const apiFailure = caught instanceof ApiFailure ? caught : null;
      setFailure(apiFailure?.code === "executable_conflict"
        ? "Another window changed the chosen executable. The current choice is reloaded; review it and try again."
        : apiFailure?.message ?? "The chosen executable could not be saved.");
      if (apiFailure?.code === "executable_conflict") onChanged();
    } finally {
      setBusy(null);
    }
  };

  const clear = async () => {
    setBusy("clear");
    setFailure(null);
    try {
      const next = await api.clearProviderExecutable(engine.id);
      setResult(next);
      clearDraft();
      onChanged();
    } catch (caught) {
      setFailure(caught instanceof ApiFailure ? caught.message : "The chosen executable could not be cleared.");
    } finally {
      setBusy(null);
    }
  };

  return (
    <Dialog
      title="Locate executable"
      onClose={close}
      busy={busy !== null}
      footer={<>
        <NativeButton data-dialog-focus onClick={close} disabled={busy !== null}>Close</NativeButton>
        {/* Recheck refreshes readiness without closing: the typed path stays as the unsent draft until Save or Close. */}
        <NativeButton onClick={() => onRecheck()} disabled={busy !== null}>Recheck</NativeButton>
        <NativeButton busy={busy === "clear"} disabled={!canClear} onClick={() => void clear()}>Use default</NativeButton>
        <NativeButton variant="primary" busy={busy === "save"} disabled={busy !== null || path.trim() === ""} onClick={() => void save()}>Save executable</NativeButton>
      </>}
    >
      <p>
        Choose the executable {engine.name} should run. Orbyn validates the path, reports a missing or non-executable file instead of hiding it,
        and never switches paths silently. A connection inherits its base engine’s override until it saves its own.
      </p>
      {loading && !shown ? <p className="pw-muted" role="status">Reading the current executable…</p> : null}
      {shown ? (
        <div className="pw-box">
          <b>Current executable</b>
          <p>
            {currentPath ? shortenHome(currentPath) : "Not reported"} · {source === "bundled" ? "Bundled runtime" : source === "external" ? "External executable" : "Unknown source"}
            {shown.override_path ? " · chosen by you" : " · discovered default"}
          </p>
          <div className="pw-tags">
            {validation ? <TonePill tone={validation.tone} label={validation.label} /> : null}
            {shown.override_path ? <TonePill tone="wait" label="Chosen override" /> : <TonePill tone="muted" label="No override" />}
          </div>
          {shown.explanation ? <p>{shown.explanation}</p> : null}
        </div>
      ) : null}
      {failure ? <Callout title="Executable wasn’t saved" tone="alert" role="alert"><p>{failure}</p></Callout> : null}
      {result && result.validation !== "ok" ? (
        <Callout title="Saved, but not usable yet" tone="warn">
          <p>
            {result.override_path ? shortenHome(result.override_path) : "The chosen file"} was saved. {result.explanation ?? "Validation failed."} Readiness and the
            provider list now name the chosen path; fix it, choose another file, or use the default.
          </p>
        </Callout>
      ) : null}
      {result && result.validation === "ok" ? (
        <Callout title="Executable saved" tone="ok"><p>Recheck to probe the runtime, models and readiness with the chosen file.</p></Callout>
      ) : null}
      <div className="fld">
        <label htmlFor="pw-executable-path">Executable path</label>
        <input
          id="pw-executable-path"
          className="mono"
          value={path}
          spellCheck={false}
          placeholder="/opt/homebrew/bin/codex"
          disabled={busy !== null}
          onChange={(event) => setDraftPath(event.target.value)}
        />
        <small className="hint">Use an absolute path. A missing or non-executable file is saved and explained; it is never replaced silently.</small>
      </div>
      <p className="pw-muted">
        <b>Use default</b> clears the override and falls back to a base override, instance program or the product default. Changing an
        executable does not change models, effort or credentials.
      </p>
    </Dialog>
  );
}
