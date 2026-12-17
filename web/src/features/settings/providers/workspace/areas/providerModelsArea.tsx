/** Settings → Providers → Models: live lists per account, advertised reasoning values, custom IDs and preserved stale choices (frame provider-codex). */
import { useEffect, useState } from "react";
import type { EngineStatus, ModelInfo } from "../../../../../api/types";
import type { ProviderInstanceRecord } from "../../providerInstanceData";
import { toFailure } from "../../../../../lib/useAsync";
import { effortOption, favouritesFact, favouritesLimitError, favouritesOf, nextModelFavourites, staleFavourites, staleFavouritesFact, useEngineModels, useModelStore } from "../../../../../product/state/modelStore";
import { useUi } from "../../../../../product/state/ui";
import { NativeButton, StatusPill, ToggleSwitch } from "../../../../../ui/native";
import { Callout, Facts, SummaryStrip } from "../providerReadinessUi";
import { familyOf, formatProbeTime, relativeFrom } from "../providerWorkspaceData";
import { useCustomModels } from "../../ProviderParts";
import type { MatrixEntry } from "../providerWorkspaceData";

export interface ModelsAreaProps {
  engine: EngineStatus;
  engines: readonly EngineStatus[];
  instances: readonly ProviderInstanceRecord[];
  matrix: MatrixEntry | null;
  onOpenConnections(): void;
  onOpenBehavior(): void;
  onOpenShared(): void;
}

function effortText(model: ModelInfo | null): { values: string; note: string; advertised: string | null } {
  if (!model) return { values: "Unknown", note: "Not declared", advertised: null };
  const option = effortOption(model);
  if (!option || option.values.length === 0) return { values: "Unknown", note: "Not declared", advertised: null };
  const advertised = option.values.find((value) => value.default) ?? null;
  return {
    values: ["Default", ...option.values.map((value) => value.label)].join(", "),
    note: advertised ? `Default: ${advertised.label}` : "No advertised default",
    advertised: advertised ? `${option.label} ${advertised.label} (advertised)` : null,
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
export function ModelsArea({ engine, engines, instances, matrix, onOpenConnections, onOpenBehavior, onOpenShared }: ModelsAreaProps) {
  const family = familyOf(engine);
  const instanceEngines = engines.filter((entry) => entry.instance_of === family);
  const showBase = instanceEngines.length === 0 || (engine.account !== null && engine.account !== undefined && !instanceEngines.some((entry) => entry.account === engine.account));
  const accounts = [...(showBase ? [engine] : []), ...instanceEngines];
  const [selectedId, setSelectedId] = useState(accounts[0]?.id ?? engine.id);
  const account = accounts.find((entry) => entry.id === selectedId) ?? accounts[0] ?? engine;
  const accountName = instances.find((entry) => entry.id === account.id)?.name ?? account.name;
  const models = useEngineModels(account.id);
  const refreshing = useModelStore((state) => state.loading[account.id] ?? false);
  const storeError = useModelStore((state) => state.errors[account.id] ?? null);
  const reload = useModelStore((state) => state.reload);
  const custom = useCustomModels(account);
  const hidden = useUi((state) => state.modelHidden);
  const setPrefs = useUi((state) => state.setPrefs);
  const [modelId, setModelId] = useState("");
  const [adding, setAdding] = useState(false);
  const saveFavorites = useModelStore((state) => state.saveFavorites);
  const [favouriteError, setFavouriteError] = useState<string | null>(null);
  const [savingFavourite, setSavingFavourite] = useState<string | null>(null);

  const list = models?.models ?? [];
  const remembered = models?.remembered ?? null;
  const staleModel = remembered?.model && !list.some((model) => model.id === remembered.model) ? remembered.model : null;
  const rememberedModel = remembered?.model ? list.find((model) => model.id === remembered.model) ?? null : null;
  const defaultModel = list.find((model) => model.is_default) ?? list[0] ?? null;
  const favourites = favouritesOf(models);
  const favouritesKnown = favourites !== null;
  const favouriteIds = favourites ?? [];
  const staleFavouriteIds = models ? staleFavourites(favouriteIds, list) : [];
  const staleFavouriteRows = staleFavouriteIds.filter((id) => id !== staleModel);
  const staleModelFavourite = staleModel !== null && favouriteIds.includes(staleModel);
  const staleFavouriteFact = staleFavouritesFact(staleFavouriteIds);
  useEffect(() => { setFavouriteError(null); setSavingFavourite(null); }, [account.id]);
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
  const modelKeyOf = (model: ModelInfo) => `${account.id}:${model.id}`;
  const isShown = (model: ModelInfo) => !hidden.includes(modelKeyOf(model));
  const toggle = (model: ModelInfo) => {
    const key = modelKeyOf(model);
    setPrefs({ modelHidden: isShown(model) ? [...hidden, key] : hidden.filter((entry) => entry !== key) });
  };
  const favouriteButton = (id: string, label: string, favorited: boolean) => (
    <button
      type="button"
      className="pw-link-button pw-favourite-toggle"
      data-favourite-toggle={id}
      data-favourite-state={favorited ? "favourited" : "not-favourited"}
      aria-pressed={favorited}
      disabled={!favouritesKnown || savingFavourite !== null}
      onClick={() => void toggleFavourite(id)}
    >
      {favorited ? "Remove favourite" : `Favourite ${label}`}
    </button>
  );
  // Favourites are per account/connection: read from this account's EngineModels, write a full ordered replace.
  const toggleFavourite = async (id: string) => {
    if (!models || !favouritesKnown || savingFavourite !== null) return;
    const add = !favouriteIds.includes(id);
    const next = nextModelFavourites(favouriteIds, id, add);
    const limit = favouritesLimitError(next);
    if (limit) { setFavouriteError(limit); return; }
    setSavingFavourite(id);
    setFavouriteError(null);
    try {
      await saveFavorites(account.id, next);
    } catch (failure) {
      setFavouriteError(toFailure(failure).message);
    } finally {
      setSavingFavourite(null);
    }
  };
  const addCustom = async () => {
    const id = modelId.trim();
    if (!id || custom.disabled || adding) return;
    setAdding(true);
    const saved = await custom.add(id, id);
    setAdding(false);
    if (saved) setModelId("");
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
              {instances.find((candidate) => candidate.id === entry.id)?.name ?? entry.name}
            </button>
          ))}
        </div>
      ) : null}
      <SummaryStrip>
        <span>Account <b>{accountName}{account.account ? ` · ${account.account}` : ""}</b></span>
        <span>Last refresh <b>{models ? `${formatProbeTime(models.checked_at)}${relativeFrom(models.checked_at) ? ` · ${relativeFrom(models.checked_at)}` : ""} (${sourceText})` : "Not read yet"}</b></span>
        <span>Default effort <b>{note.advertised ?? "Not advertised"}</b></span>
      </SummaryStrip>
      {favouriteError ? <p className="pw-error" role="alert" data-favourites-error>{favouriteError}</p> : null}
      <div className="pw-favourites-per-account">
        <Callout title="Favourites are per account">
          <p>
            Favourites are saved per account or connection and read back from this provider as <code>favorites</code>. They do not change the
            composer picker, Crew setup, Config ownership or Behavior; another account never borrows them. Browser-local show/hide remains separate.
          </p>
        </Callout>
      </div>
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
      {list.length > 0 || staleModel ? (
        <div className="pw-table-wrap">
          <table className="pw-table pw-models-table" aria-label={`Models for ${accountName}`}>
            <thead>
              <tr>
                <th scope="col">Model</th>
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
                    </th>
                    <td>{favouriteButton(model.id, model.label, isFavourite)}</td>
                    <td>
                      <b>{isCustom ? "Custom ID" : sourceText}</b>
                      <small>
                        {isCustom ? "Unverified" : models?.fallback || models?.error ? "Last known list" : `Refreshed ${formatProbeTime(models?.checked_at)}`}
                      </small>
                    </td>
                    <td data-capability="input" data-tools-state={toolsState}>
                      <b>{model.input_modalities?.length ? model.input_modalities.map((item) => item.charAt(0).toUpperCase() + item.slice(1)).join(", ") : "Unknown"}</b>
                      <small>{toolsLine(toolsState)}</small>
                    </td>
                    <td data-capability="context" data-context-window={contextWindow === null ? undefined : String(contextWindow)}>
                      <b>{contextWindow === null ? "Unknown" : contextWindowText(contextWindow)}</b>
                      <small>{contextWindow === null ? "Not reported" : "Reported by provider"}</small>
                    </td>
                    <td>
                      <b>{values.values}</b>
                      <small>{values.note}</small>
                    </td>
                    <td>
                      {isDefault ? (
                        <>
                          <b>{accountName} · Default model</b>
                          <small>{values.advertised ?? "No advertised effort"}</small>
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
                    <td>
                      {isCustom ? (
                        <button type="button" className="pw-link-button" aria-label={`Remove ${model.label}`} disabled={custom.disabled} onClick={() => void custom.remove(model.id)}>Remove</button>
                      ) : (
                        <ToggleSwitch checked={isShown(model)} onChange={() => toggle(model)} label={`Show ${model.label}`} className="setting-toggle-bare" />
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
                  </th>
                  <td>{favouriteButton(staleModel, staleModel, staleModelFavourite)}</td>
                  <td><b>Stale</b><small>Not in the last refresh</small></td>
                  <td><b>—</b></td>
                  <td><b>—</b></td>
                  <td><b>—</b></td>
                  <td>
                    <b>Saved choice preserved</b>
                    <small>Ask for a replacement before sending</small>
                  </td>
                  <td><b>—</b></td>
                </tr>
              ) : null}
              {staleFavouriteRows.map((id) => (
                <tr key={`saved-favourite-${id}`} className="pw-row-stale" data-model-id={id} data-favourite-state="favourited" data-stale-favourite="true">
                  <th scope="row">
                    <b>{id}</b>
                    <StatusPill tone="done" label="Favourited" className="pw-inline-pill" />
                    <small>Not in the current list</small>
                  </th>
                  <td>{favouriteButton(id, id, true)}</td>
                  <td><b>Saved favourite kept</b><small>Not in the last refresh</small></td>
                  <td><b>—</b></td>
                  <td><b>—</b></td>
                  <td><b>—</b></td>
                  <td><b>—</b></td>
                  <td><b>—</b></td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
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
      {favouritesKnown && favouriteIds.length === 0 ? (
        <div className="pw-favourites-empty" data-favourites-empty>
          <Callout title="Empty state">
            <p>Favourites: None yet. Toggling a star is the only write; removing the last favourite leaves None yet and never invents a default.</p>
          </Callout>
        </div>
      ) : null}
      {savedEffortMissing ? (
        <Callout
          title={`Saved choice ${savedEffortLabel ?? savedEffort} isn’t offered for ${effortSource?.label ?? "this model"}`}
          tone="warn"
          actions={<NativeButton size="sm" variant="primary" onClick={onOpenBehavior}>Review behavior</NativeButton>}
        >
          <p>
            {savedEffortLabel ?? savedEffort} stays preserved and visible. Orbyn will not downgrade it to another level. Choose a replacement before
            sending, or move to a model that offers it. The choice is kept until you change it.
          </p>
        </Callout>
      ) : null}
      {family === "codex" ? (
        <Callout title="No silent Medium override" tone="warn">
          <p>
            The selector shows each model’s advertised default and every supported effort value; the value sent is the one chosen,
            and the advertised default is sent as the default sentinel. Orbyn no longer hard-codes Medium for a model.
          </p>
        </Callout>
      ) : null}
      <Callout
        title="Stale and unavailable entries stay visible"
        actions={<NativeButton size="sm" onClick={onOpenShared}>Readiness states</NativeButton>}
      >
        <p>
          A model that is not in the last refresh keeps its saved choice and asks for a replacement before sending. Orbyn does not
          substitute a different paid model on failure.
        </p>
      </Callout>
      <h3 className="pw-h">Custom model IDs</h3>
      <div className="pw-inline-form">
        <label className="pw-field">
          <span>Model ID</span>
          <input
            value={modelId}
            spellCheck={false}
            placeholder="atlas-custom-1"
            onChange={(event) => setModelId(event.target.value)}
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
      <h3 className="pw-h">Accounts and defaults</h3>
      <Facts items={[
        ["Account", `${accountName}${account.account ? ` · ${account.account}` : ""}`],
        ["Default model", defaultModel ? `${defaultModel.label}${note.advertised ? ` · ${note.advertised}` : ""}` : "—"],
        ["Models", `${list.length} listed${list.filter((model) => model.custom).length > 0 ? ` · ${list.filter((model) => model.custom).length} custom` : ""}`],
        ["Saved choice", staleModel ? `${staleModel} · preserved, replacement requested` : rememberedModel ? `${rememberedModel.label}${savedEffort ? ` · ${savedEffort}` : ""}` : "None"],
        ["Favourites", favouritesFact(favourites)],
        ...(staleFavouriteFact ? [["Stale favourite", staleFavouriteFact] as [string, string]] : []),
        ["Last refresh", models ? `${formatProbeTime(models.checked_at)} · ${sourceText}${models.fallback ? " · unverified" : ""}` : "Not read yet"],
      ]} />
      <Callout
        title="Refresh does not spend tokens"
        actions={<>
          <NativeButton size="sm" busy={refreshing} onClick={() => void reload(account.id)}>Refresh models</NativeButton>
          <NativeButton size="sm" onClick={onOpenConnections}>Connection and binding</NativeButton>
        </>}
      >
        <p>
          Refresh models asks the provider for its model list and sends no paid model traffic. A failed refresh keeps the last known
          list and its timestamp. Favourites are saved per account or connection by the service; the picker’s show/hide choice is kept in
          this browser and stays separate.
        </p>
      </Callout>
    </div>
  );
}
