/** Settings → Providers → Models: live lists per account, advertised reasoning values, custom IDs and preserved stale choices (frame provider-codex). */
import { useEffect, useId, useRef, useState } from "react";
import { ArrowDown, ArrowUp, Star } from "lucide-react";
import type { EngineStatus, ModelInfo } from "../../../../../api/types";
import type { EngineControlMatrixEntry } from "../../../../../generated/EngineControlMatrixEntry";
import type { ProviderInstanceRecord } from "../../providerInstanceData";
import { toFailure } from "../../../../../lib/useAsync";
import { arrangeModels, effortOption, favouritesFact, favouritesLimitError, favouritesOf, modelKey, nextModelFavourites, staleFavourites, staleFavouritesFact, useEngineModels, useModelStore } from "../../../../../product/state/modelStore";
import { IconButton } from "../../../../../ui/controls";
import { NativeButton, StatusPill, ToggleSwitch } from "../../../../../ui/native";
import { Callout, Facts, SummaryStrip } from "../providerReadinessUi";
import { familyOf, formatProbeTime, instanceLabel, relativeFrom } from "../providerWorkspaceData";
import { useCustomModels, useModelListPreferences } from "../../ProviderParts";
import { listEngineModelsIncludingHidden } from "../../../api";

export interface ModelsAreaProps {
  engine: EngineStatus;
  engines: readonly EngineStatus[];
  instances: readonly ProviderInstanceRecord[];
  matrix: EngineControlMatrixEntry | null;
  onOpenConnections(): void;
  onOpenBehavior(): void;
}

function effortText(model: ModelInfo | null): {
  values: string;
  note: string;
  advertised: string | null;
  optionLabel: string;
  defaultValue: string | null;
} {
  if (!model) return { values: "Unknown", note: "Not declared", advertised: null, optionLabel: "Effort", defaultValue: null };
  const option = effortOption(model);
  if (!option || option.values.length === 0) return { values: "Unknown", note: "Not declared", advertised: null, optionLabel: "Effort", defaultValue: null };
  const advertised = option.values.find((value) => value.default) ?? null;
  return {
    values: ["Default", ...option.values.map((value) => value.label)].join(", "),
    note: advertised ? `Default: ${advertised.label}` : "No default",
    advertised: advertised ? `${option.label} ${advertised.label}` : null,
    optionLabel: option.label,
    defaultValue: advertised ? advertised.label : null,
  };
}


/** Round-23 PR-B: per-model capabilities are shown only when the provider reports them; absent stays Unknown / not reported. */
type CapabilityModel = ModelInfo & { context_window?: unknown; supports_tools?: unknown };
type ToolsState = "supported" | "not-supported" | "not-reported";

function contextWindowOf(model: ModelInfo): number | bigint | null {
  const raw = (model as CapabilityModel).context_window;
  if (typeof raw === "bigint") return raw > 0n ? raw : null;
  if (typeof raw === "number" && Number.isFinite(raw) && raw > 0) return raw;
  return null;
}
function contextWindowText(value: number | bigint): string {
  return new Intl.NumberFormat("en-US").format(Number(value));
}
function toolsStateOf(model: ModelInfo): ToolsState {
  const raw = (model as CapabilityModel).supports_tools;
  return raw === true ? "supported" : raw === false ? "not-supported" : "not-reported";
}
function toolsLine(state: ToolsState): string {
  return state === "supported" ? "Tools: Supported" : state === "not-supported" ? "Tools: Not supported" : "Tools not reported";
}
export function ModelsArea({ engine, engines, instances, matrix, onOpenConnections, onOpenBehavior }: ModelsAreaProps) {
  const family = familyOf(engine);
  const instanceEngines = engines.filter((entry) => entry.instance_of === family);
  const showBase = instanceEngines.length === 0 || (engine.account !== null && engine.account !== undefined && !instanceEngines.some((entry) => entry.account === engine.account));
  const accounts = [...(showBase ? [engine] : []), ...instanceEngines];
  const [selectedId, setSelectedId] = useState(accounts[0]?.id ?? engine.id);
  const account = accounts.find((entry) => entry.id === selectedId) ?? accounts[0] ?? engine;
  const accountName = instances.find((entry) => entry.id === account.id)?.name ?? (account.instance_of ? instanceLabel(account) : account.name);
  const models = useEngineModels(account.id);
  const labels = useModelStore((state) => state.labels);
  const refreshing = useModelStore((state) => state.loading[account.id] ?? false);
  const storeError = useModelStore((state) => state.errors[account.id] ?? null);
  const reload = useModelStore((state) => state.reload);
  const custom = useCustomModels(account);
  const visibility = useModelListPreferences();
  const hidden = visibility.hidden;
  const order = visibility.order;
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [addingByAccount, setAddingByAccount] = useState<Record<string, boolean>>({});
  const draftEditGenRef = useRef<Record<string, number>>({});
  const modelId = drafts[account.id] ?? "";
  const adding = addingByAccount[account.id] ?? false;
  const setAccountDraft = (targetAccountId: string, value: string) => {
    draftEditGenRef.current[targetAccountId] = (draftEditGenRef.current[targetAccountId] ?? 0) + 1;
    setDrafts((current) => (current[targetAccountId] === value ? current : { ...current, [targetAccountId]: value }));
  };
  const saveFavorites = useModelStore((state) => state.saveFavorites);
  const [favouriteError, setFavouriteError] = useState<{ modelId: string; message: string } | null>(null);
  const [savingFavourite, setSavingFavourite] = useState<string | null>(null);
  const tableRef = useRef<HTMLTableElement>(null);
  const pendingFavouriteFocus = useRef<string | null>(null);
  const accountGenRef = useRef(0);
  const favErrorId = useId();

  const listed = models?.models ?? [];
  const list = arrangeModels(account.id, listed, hidden, order);
  const remembered = models?.remembered ?? null;
  const staleModel = remembered?.model && !listed.some((model) => model.id === remembered.model) ? remembered.model : null;
  const rememberedModel = remembered?.model ? listed.find((model) => model.id === remembered.model) ?? null : null;
  const defaultModel = list.find((model) => model.is_default) ?? list[0] ?? null;
  const favourites = favouritesOf(models);
  const favouritesKnown = favourites !== null;
  const favouriteIds = favourites ?? [];
  const staleFavouriteIds = models ? staleFavourites(favouriteIds, list) : [];
  const staleFavouriteRows = staleFavouriteIds.filter((id) => id !== staleModel);
  const staleModelFavourite = staleModel !== null && favouriteIds.includes(staleModel);
  const staleFavouriteFact = staleFavouritesFact(staleFavouriteIds);
  useEffect(() => { accountGenRef.current += 1; setFavouriteError(null); setSavingFavourite(null); pendingFavouriteFocus.current = null; }, [account.id]);
  useEffect(() => {
    if (savingFavourite !== null || !pendingFavouriteFocus.current) return;
    const targetId = pendingFavouriteFocus.current;
    pendingFavouriteFocus.current = null;
    const active = document.activeElement;
    if (active === null || active === document.body || active === document.documentElement) {
      const btn = Array.from(tableRef.current?.querySelectorAll<HTMLButtonElement>("button[data-favourite-toggle]") ?? [])
        .find((entry) => entry.getAttribute("data-favourite-toggle") === targetId);
      btn?.focus({ preventScroll: true });
    }
  }, [savingFavourite]);
  const savedEffort = remembered?.effort ?? remembered?.options?.effort ?? null;
  const effortSource = rememberedModel ?? defaultModel;
  const offeredEffortIds = effortSource ? (effortOption(effortSource)?.values ?? []).map((value) => value.id) : [];
  const savedEffortMissing = savedEffort !== null && effortSource !== null && !offeredEffortIds.includes(savedEffort);
  const savedEffortLabel = savedEffort === null ? null
    : effortSource ? (effortOption(effortSource)?.values.find((value) => value.id === savedEffort)?.label ?? matrix?.reasoning.values?.find((value) => value.id === savedEffort)?.label ?? savedEffort)
      : savedEffort;
  const note = effortText(defaultModel);
  const sourceText = models
    ? models.fallback || models.error ? "Stand-in list" : models.source === "engine" ? "Live list" : models.source === "documented" ? "Documented list" : "No list"
    : "Not read yet";
  const modelKeyOf = (model: ModelInfo) => modelKey(account.id, model.id);
  const isShown = (model: ModelInfo) => !hidden.includes(modelKeyOf(model));
  const toggle = (model: ModelInfo) => {
    const key = modelKeyOf(model);
    const next = isShown(model) ? [...hidden, key] : hidden.filter((entry) => entry !== key);
    void visibility.setHidden(next).then((saved) => { if (saved) void reload(account.id); });
  };
  const showHidden = (key: string) => {
    void visibility.setHidden(hidden.filter((entry) => entry !== key)).then((saved) => { if (saved) void reload(account.id); });
  };
  const move = (model: ModelInfo, step: number) => {
    const keys = list.map((entry) => modelKeyOf(entry));
    const at = keys.indexOf(modelKeyOf(model));
    const to = at + step;
    if (at < 0 || to < 0 || to >= keys.length) return;
    const [moved] = keys.splice(at, 1);
    if (!moved) return;
    keys.splice(to, 0, moved);
    const next = [...order.filter((entry) => !keys.includes(entry)), ...keys];
    void visibility.setOrder(next).then((saved) => { if (saved) void reload(account.id); });
  };
  const hiddenModels = hidden.filter((entry) => entry.startsWith(`${account.id}:`));
  const hiddenKey = hiddenModels.join("\n");
  const [hiddenLabels, setHiddenLabels] = useState<readonly ModelInfo[]>([]);
  const [hiddenLabelsError, setHiddenLabelsError] = useState<string | null>(null);
  useEffect(() => {
    if (hiddenKey === "") {
      setHiddenLabels([]);
      setHiddenLabelsError(null);
      return;
    }
    setHiddenLabels([]);
    setHiddenLabelsError(null);
    const abort = new AbortController();
    void listEngineModelsIncludingHidden(account.id, abort.signal).then(
      (listing) => {
        if (!abort.signal.aborted) setHiddenLabels(listing.models);
      },
      (failure: unknown) => {
        if (abort.signal.aborted) return;
        setHiddenLabels([]);
        setHiddenLabelsError(toFailure(failure).message);
      },
    );
    return () => abort.abort();
  }, [account.id, hiddenKey]);
  const favouriteErrorInRows = favouriteError !== null && (
    list.some((model) => model.id === favouriteError.modelId)
    || staleModel === favouriteError.modelId
    || staleFavouriteRows.includes(favouriteError.modelId)
  );
  const favouriteRowError = (id: string) => (
    favouriteError?.modelId === id
      ? <p id={favErrorId} className="pw-error pw-favourite-row-error" role="alert" data-favourites-error>{favouriteError.message}</p>
      : null
  );
  const favouriteButton = (id: string, label: string, favorited: boolean) => (
    <IconButton
      label={favorited ? `Remove ${label} from favourites` : `Favourite ${label}`}
      pressed={favorited}
      className="pw-favourite-toggle"
      aria-describedby={favouriteError?.modelId === id ? favErrorId : undefined}
      data-favourite-toggle={id}
      data-favourite-state={favorited ? "favourited" : "not-favourited"}
      disabled={!favouritesKnown || savingFavourite !== null}
      onClick={() => void toggleFavourite(id)}
    >
      <Star size={14} fill={favorited ? "currentColor" : "none"} aria-hidden />
    </IconButton>
  );
  // Favourites are per account/connection: read from this account's EngineModels, write a full ordered replace.
  const toggleFavourite = async (id: string) => {
    if (!models || !favouritesKnown || savingFavourite !== null) return;
    const add = !favouriteIds.includes(id);
    const next = nextModelFavourites(favouriteIds, id, add);
    const limit = favouritesLimitError(next);
    if (limit) { setFavouriteError({ modelId: id, message: limit }); return; }
    const generation = accountGenRef.current;
    setSavingFavourite(id);
    setFavouriteError(null);
    try {
      await saveFavorites(account.id, next);
    } catch (failure) {
      if (accountGenRef.current !== generation) return;
      pendingFavouriteFocus.current = id;
      setFavouriteError({ modelId: id, message: toFailure(failure).message });
    } finally {
      if (accountGenRef.current === generation) setSavingFavourite(null);
    }
  };
  const addCustom = async () => {
    const targetAccountId = account.id;
    const id = (drafts[targetAccountId] ?? "").trim();
    if (!id || custom.disabled || addingByAccount[targetAccountId]) return;
    const submittedGen = draftEditGenRef.current[targetAccountId] ?? 0;
    setAddingByAccount((current) => ({ ...current, [targetAccountId]: true }));
    try {
      const saved = await custom.add(id, id);
      if (saved && (draftEditGenRef.current[targetAccountId] ?? 0) === submittedGen) {
        setDrafts((current) => (current[targetAccountId] === "" ? current : { ...current, [targetAccountId]: "" }));
      }
    } finally {
      setAddingByAccount((current) => {
        if (!current[targetAccountId]) return current;
        const next = { ...current };
        delete next[targetAccountId];
        return next;
      });
    }
  };

  return (
    <div className="pw-models">
      {accounts.length > 1 ? (
        <div className="pw-account-tabs" role="group" aria-label="Account">
          {accounts.map((entry) => (
            <button
              key={entry.id}
              type="button"
              className="pw-account-tab"
              aria-pressed={entry.id === account.id}
              onClick={() => setSelectedId(entry.id)}
            >
              {instances.find((candidate) => candidate.id === entry.id)?.name ?? (entry.instance_of ? instanceLabel(entry) : entry.name)}
            </button>
          ))}
        </div>
      ) : null}
      <SummaryStrip>
        <span>Account <b>{accountName}{account.account ? ` · ${account.account}` : ""}</b></span>
        <span>Last refresh <b>{models ? `${formatProbeTime(models.checked_at)}${relativeFrom(models.checked_at) ? ` · ${relativeFrom(models.checked_at)}` : ""} (${sourceText})` : "Not read yet"}</b></span>
        <span>Default {note.optionLabel.toLowerCase()} <b>{note.defaultValue ?? "—"}</b></span>
      </SummaryStrip>
      {favouriteError && !favouriteErrorInRows ? <p className="pw-error" role="alert" data-favourites-error>{favouriteError.message}</p> : null}
      {visibility.error ? <p className="pw-error" role="alert">{visibility.error} {visibility.retry ? <NativeButton size="sm" onClick={visibility.retry}>Retry</NativeButton> : null}</p> : null}
      {storeError ? <p className="pw-error" role="alert">Couldn’t refresh models. {storeError} {list.length > 0 ? "Showing the last available list." : "Try refreshing again."}</p> : null}
      {models && models.error && !storeError ? <p className="pw-error" role="alert">Model discovery said: {models.error}</p> : null}
      {models === null ? <p className="pw-muted" role="status">Reading models…</p> : null}
      {models !== null && list.length === 0 && !staleModel ? (
        <Callout
          title="No models were returned"
          tone="warn"
          actions={<NativeButton size="sm" onClick={() => void reload(account.id)}>Refresh models</NativeButton>}
        >
          <p>
            {accountName} is signed in, but the provider returned no model list. If the provider declares a working default, it is shown
            as unverified rather than an empty list. A missing model list is different from a provider with no usable model.
          </p>
        </Callout>
      ) : null}
      {list.length > 0 || staleModel || staleFavouriteRows.length > 0 ? (
        <div className="pw-table-wrap">
          <table ref={tableRef} className="pw-table pw-models-table" aria-label={`Models for ${accountName}`}>
            <thead>
              <tr>
                <th scope="col">Model</th>
                <th scope="col">Order</th>
                <th scope="col">Favourite</th>
                <th scope="col">Source</th>
                <th scope="col">Input</th>
                <th scope="col">Context</th>
                <th scope="col">Reasoning values</th>
                <th scope="col">Default</th>
                <th scope="col">Picker</th>
              </tr>
            </thead>
            <tbody>
              {list.map((model) => {
                const values = effortText(model);
                const isCustom = model.custom;
                const isDefault = defaultModel !== null && model.id === defaultModel.id;
                const isFavourite = favouriteIds.includes(model.id);
                const contextWindow = contextWindowOf(model);
                const toolsState = toolsStateOf(model);
                return (
                  <tr key={model.id} data-model-id={model.id} data-favourite-state={isFavourite ? "favourited" : "not-favourited"} data-tools-state={toolsState} data-context-window={contextWindow === null ? undefined : String(contextWindow)}>
                    <th scope="row">
                      <b>{model.label}</b>
                      {isCustom ? <StatusPill tone="idle" label="Custom" className="pw-inline-pill" /> : null}
                      {isFavourite ? <StatusPill tone="done" label="Favourited" className="pw-inline-pill" /> : null}
                      {model.id !== model.label ? <small>{model.id}</small> : null}
                      {favouriteRowError(model.id)}
                    </th>
                    <td className="pw-model-order" data-label="Order">
                      <IconButton label={`Move ${model.label} up`} disabled={visibility.disabled || list.indexOf(model) === 0} onClick={() => move(model, -1)}><ArrowUp size={14} aria-hidden /></IconButton>
                      <IconButton label={`Move ${model.label} down`} disabled={visibility.disabled || list.indexOf(model) === list.length - 1} onClick={() => move(model, 1)}><ArrowDown size={14} aria-hidden /></IconButton>
                    </td>
                    <td className="pw-model-fav" data-label="Favourite">{favouriteButton(model.id, model.label, isFavourite)}</td>
                    <td data-label="Source">
                      <b>{isCustom ? "Custom ID" : sourceText}</b>
                      <small>
                        {isCustom ? "Unverified" : models?.fallback || models?.error ? "Last known list" : `Refreshed ${formatProbeTime(models?.checked_at)}`}
                      </small>
                    </td>
                    <td data-label="Input" data-capability="input" data-tools-state={toolsState}>
                      <b>{model.input_modalities?.length ? model.input_modalities.map((item) => item.charAt(0).toUpperCase() + item.slice(1)).join(", ") : "Unknown"}</b>
                      <small>{toolsLine(toolsState)}</small>
                    </td>
                    <td data-label="Context" data-capability="context" data-context-window={contextWindow === null ? undefined : String(contextWindow)}>
                      <b>{contextWindow === null ? "Unknown" : contextWindowText(contextWindow)}</b>
                      <small>{contextWindow === null ? "Not reported" : "Reported by provider"}</small>
                    </td>
                    <td data-label="Reasoning values">
                      <b>{values.values}</b>
                      <small>{values.note}</small>
                    </td>
                    <td data-label="Default">
                      {isDefault ? (
                        <>
                          <b>{accountName} · Default model</b>
                          {values.advertised ? <small>{values.advertised}</small> : null}
                        </>
                      ) : isCustom ? (
                        <>
                          <b>Not a default</b>
                          <small>Sent only after a successful request</small>
                        </>
                      ) : (
                        <><b>Available</b><small>Not a default</small></>
                      )}
                    </td>
                    <td data-label="Picker">
                      {isCustom ? (
                        <button type="button" className="pw-link-button" aria-label={`Remove ${model.label}`} disabled={custom.disabled} onClick={() => void custom.remove(model.id)}>Remove</button>
                      ) : (
                        <ToggleSwitch checked={isShown(model)} onChange={() => toggle(model)} label={`Show ${model.label}`} hideLabel disabled={visibility.disabled} />
                      )}
                    </td>
                  </tr>
                );
              })}
              {staleModel ? (
                <tr className="pw-row-stale" data-model-id={staleModel} data-favourite-state={staleModelFavourite ? "favourited" : "not-favourited"}>
                  <th scope="row">
                    <b>{staleModel}</b>
                    <StatusPill tone="waiting" label="Unavailable" className="pw-inline-pill" />
                    {staleModelFavourite ? <StatusPill tone="done" label="Favourited" className="pw-inline-pill" /> : null}
                    <small>Not in the current list</small>
                    {favouriteRowError(staleModel)}
                  </th>
                  <td className="pw-model-order" data-label="Order"><b>—</b></td>
                  <td className="pw-model-fav" data-label="Favourite">{favouriteButton(staleModel, staleModel, staleModelFavourite)}</td>
                  <td data-label="Source"><b>Stale</b><small>Not in the last refresh</small></td>
                  <td data-label="Input"><b>—</b></td>
                  <td data-label="Context"><b>—</b></td>
                  <td data-label="Reasoning values"><b>—</b></td>
                  <td data-label="Default">
                    <b>Saved choice preserved</b>
                    <small>Ask for a replacement before sending</small>
                  </td>
                  <td data-label="Picker"><b>—</b></td>
                </tr>
              ) : null}
              {staleFavouriteRows.map((id) => (
                <tr key={`saved-favourite-${id}`} className="pw-row-stale" data-model-id={id} data-favourite-state="favourited" data-stale-favourite="true">
                  <th scope="row">
                    <b>{id}</b>
                    <StatusPill tone="done" label="Favourited" className="pw-inline-pill" />
                    <small>Not in the current list</small>
                    {favouriteRowError(id)}
                  </th>
                  <td className="pw-model-order" data-label="Order"><b>—</b></td>
                  <td className="pw-model-fav" data-label="Favourite">{favouriteButton(id, id, true)}</td>
                  <td data-label="Source"><b>Saved favourite kept</b><small>Not in the last refresh</small></td>
                  <td data-label="Input"><b>—</b></td>
                  <td data-label="Context"><b>—</b></td>
                  <td data-label="Reasoning values"><b>—</b></td>
                  <td data-label="Default"><b>—</b></td>
                  <td data-label="Picker"><b>—</b></td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : null}
      {hiddenModels.length > 0 ? (
        <section className="pw-hidden-models" aria-label="Hidden models">
          <h3 className="pw-h">Hidden models</h3>
          {hiddenLabelsError ? <p className="pw-error" role="alert">Couldn’t read hidden model names: {hiddenLabelsError}</p> : null}
          <div className="pw-table-wrap">
            <table className="pw-table" aria-label={`Hidden models for ${accountName}`}>
              <tbody>
                {hiddenModels.map((key) => {
                  const id = key.slice(account.id.length + 1);
                  const known = listed.find((model) => model.id === id);
                  const label = known?.label ?? hiddenLabels.find((model) => model.id === id)?.label
                    ?? custom.mine.find((model) => model.id === id)?.label ?? labels[modelKey(account.id, id)] ?? id;
                  return (
                    <tr key={key} data-hidden-model={id}>
                      <th scope="row"><b>{label}</b>{label !== id ? <small>{id}</small> : null}</th>
                      <td>
                        <button type="button" className="pw-link-button" disabled={visibility.disabled} aria-label={`Show ${label}`} onClick={() => showHidden(key)}>Show</button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </section>
      ) : null}
      {favouritesKnown && staleFavouriteIds.length > 0 ? (
        <div className="pw-favourites-stale" data-favourites-stale>
          <Callout title="Saved favourites not in the current list are kept">
            <p>
              A saved model ID that is no longer listed stays saved and labelled Not in the current list — it is not silently removed or
              remapped. Custom models are included; a favourite never changes the effective model or the composer selection.
            </p>
          </Callout>
        </div>
      ) : null}
      {savedEffortMissing ? (
        <Callout
          title={`Saved choice ${savedEffortLabel ?? savedEffort} isn’t offered for ${effortSource?.label ?? "this model"}`}
          tone="warn"
          actions={<NativeButton size="sm" variant="primary" onClick={onOpenBehavior}>Advanced</NativeButton>}
        >
          <p>
            {savedEffortLabel ?? savedEffort} stays preserved and visible. Orbyn will not downgrade it to another level. Choose a replacement before
            sending, or move to a model that offers it. The choice is kept until you change it.
          </p>
        </Callout>
      ) : null}
      <h3 className="pw-h">Custom model IDs</h3>
      <div className="pw-inline-form">
        <label className="pw-field">
          <span>Model ID</span>
          <input
            value={modelId}
            spellCheck={false}
            placeholder="atlas-custom-1"
            onChange={(event) => setAccountDraft(account.id, event.target.value)}
            onKeyDown={(event) => { if (event.key === "Enter" && !event.nativeEvent.isComposing) { event.preventDefault(); void addCustom(); } }}
          />
        </label>
        <NativeButton size="sm" busy={adding} disabled={custom.disabled || modelId.trim() === ""} onClick={() => void addCustom()}>
          Add custom model ID
        </NativeButton>
      </div>
      <p className="pw-muted">
        Add a custom model ID only when the provider accepts it. A custom ID is unverified until a request succeeds; it never becomes
        a default automatically.
      </p>
      {custom.error ? <p className="pw-error" role="alert">{custom.error}{custom.retry ? <NativeButton size="sm" onClick={custom.retry}>Retry</NativeButton> : null}</p> : null}
      <details className="pw-disclosure">
        <summary>Accounts &amp; defaults</summary>
        <Facts items={[
          ["Account", `${accountName}${account.account ? ` · ${account.account}` : ""}`],
          ["Default model", defaultModel ? `${defaultModel.label}${note.advertised ? ` · ${note.advertised}` : ""}` : "—"],
          ["Models", `${list.length} listed${list.filter((model) => model.custom).length > 0 ? ` · ${list.filter((model) => model.custom).length} custom` : ""}`],
          ...(staleModel || rememberedModel ? [["Saved choice", staleModel ? `${staleModel} · preserved, replacement requested` : `${rememberedModel!.label}${savedEffort ? ` · ${savedEffort}` : ""}`] as [string, string]] : []),
          ...(favourites !== null ? [["Favourites", favouritesFact(favourites)] as [string, string]] : []),
          ...(staleFavouriteFact ? [["Stale favourite", staleFavouriteFact] as [string, string]] : []),
          ["Last refresh", models ? `${formatProbeTime(models.checked_at)} · ${sourceText}${models.fallback ? " · unverified" : ""}` : "Not read yet"],
        ]} />
      </details>
      <div className="pw-row-actions">
        <NativeButton size="sm" busy={refreshing} onClick={() => void reload(account.id)}>Refresh models</NativeButton>
        <NativeButton size="sm" onClick={onOpenConnections}>Account &amp; Connection</NativeButton>
      </div>
    </div>
  );
}
