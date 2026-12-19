import { ArrowDown, ArrowUp, Check, Minus, Plus, Search } from "lucide-react";
import { useId, useState } from "react";
import type { EngineStatus, ModelInfo } from "../../../api/types";
import { arrangeModels, modelKey, useEngineModels, useModelStore } from "../../../product/state/modelStore";
import { IconButton } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { NativeButton, StatusPill, ToggleSwitch } from "../../../ui/native";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { groupModels, matchesModel, planBulk, restoreKeys, titleInGroup } from "./modelGroups";
import { useCustomModels, useModelListPreferences } from "./ProviderParts";
import "./providerModels.css";

function AddModelDialog({ onClose, add, disabled, error }: { onClose(): void; add(id: string, label: string): Promise<boolean>; disabled: boolean; error: string | null }) {
  const [id, setId] = useState("");
  const [label, setLabel] = useState("");
  return (
    <Dialog title="Add custom model" onClose={onClose} className="provider-dialog"
      footer={<><NativeButton data-dialog-focus onClick={onClose}>Cancel</NativeButton>
        <NativeButton variant="primary" disabled={disabled || !id.trim()} onClick={() => void add(id, label).then((saved) => { if (saved) onClose(); })}>Add model</NativeButton></>}>
      <div className="fld"><label htmlFor="custom-model-id">Model id</label><input id="custom-model-id" value={id} spellCheck={false} onChange={(event) => setId(event.target.value)} /></div>
      <div className="fld"><label htmlFor="custom-model-label">Display name</label><input id="custom-model-label" value={label} onChange={(event) => setLabel(event.target.value)} /></div>
      {/* A refused save keeps the draft here, so its reason shows here and not behind the dialog. */}
      {error ? <p className="field-error" role="alert">{error}</p> : null}
    </Dialog>
  );
}

/** Accessible tri-state checkbox button (24x24 WCAG hit target): checked when every model is on, mixed when only some are. */
function BulkBox({ on, total, label, id, onToggle }: { on: number; total: number; label?: string; id?: string; onToggle(): void }) {
  const checked = total > 0 && on === total;
  const mixed = on > 0 && on < total;
  return (
    <button
      type="button"
      role="checkbox"
      id={id}
      aria-label={label}
      aria-checked={mixed ? "mixed" : checked}
      disabled={total === 0}
      className="native-checkbox-btn"
      onClick={onToggle}
    >
      <span className="native-checkbox-box" aria-hidden>
        {checked ? <Check size={12} strokeWidth={2} /> : mixed ? <Minus size={12} strokeWidth={2} /> : null}
      </span>
    </button>
  );
}

/** What the last bulk change did, so Undo can put back just those models. No keys: it has been undone. */
interface BulkUndo { text: string; keys: string[]; wasHidden: boolean }

/** The models list on a provider's page: search, vendor groups, bulk on/off and the person's own models. */
export function Models({ engine }: { engine: EngineStatus }) {
  const visibility = useModelListPreferences();
  const hidden = visibility.hidden;
  const order = visibility.order;
  const listed = useEngineModels(engine.id);
  const refreshing = useModelStore((state) => state.loading[engine.id] ?? false);
  const error = useModelStore((state) => state.errors[engine.id] ?? null);
  const reload = useModelStore((state) => state.reload);
  const custom = useCustomModels(engine);
  const [adding, setAdding] = useState(false);
  const [query, setQuery] = useState("");
  const [undo, setUndo] = useState<BulkUndo | null>(null);
  const allId = useId();
  const listedModels = listed?.models ?? [];
  const models = arrangeModels(engine.id, listedModels, [], order);
  // With no models there is no search field, so what was typed no longer applies.
  const searching = models.length > 0 && query.trim() !== "";
  const matches = searching ? models.filter((model) => matchesModel(model, query)) : models;
  // Whether to draw vendor groups depends on the whole list, so a search never flips the layout.
  const grouped = groupModels(models, listedModels).filter((group) => group.vendor !== null).length >= 2;
  const groups = grouped ? groupModels(matches, listedModels) : matches.length > 0 ? [{ vendor: null, models: matches }] : [];
  const customIds = new Set(custom.mine.map((model) => model.id));
  const isShown = (model: ModelInfo) => !hidden.includes(modelKey(engine.id, model.id));
  const countOn = (list: readonly ModelInfo[]) => list.filter(isShown).length;
  const on = countOn(models);
  // A custom model moves past the next custom model in its group; built-in models keep their place.
  const move = (group: readonly ModelInfo[], model: ModelInfo, step: number) => {
    const inGroup = group.filter((entry) => customIds.has(entry.id));
    const target = inGroup[inGroup.indexOf(model) + step];
    if (!target) return;
    const keys = models.map((entry) => modelKey(engine.id, entry.id));
    const [key] = keys.splice(models.indexOf(model), 1);
    if (!key) return;
    keys.splice(models.indexOf(target), 0, key);
    void visibility.setOrder([...order.filter((entry) => !keys.includes(entry)), ...keys]);
  };
  const bulk = (scope: readonly ModelInfo[]) => {
    const plan = planBulk(engine.id, scope, hidden);
    void visibility.setHidden(plan.next);
    const count = plan.changed.length;
    setUndo(count === 0 ? null : { text: `Turned ${plan.turnedOn ? "on" : "off"} ${count} ${count === 1 ? "model" : "models"}`, keys: plan.changed, wasHidden: plan.turnedOn });
  };
  const undoBulk = ({ keys, wasHidden }: BulkUndo) => {
    void visibility.setHidden(restoreKeys(hidden, keys, wasHidden));
    setUndo({ text: "Change undone", keys: [], wasHidden });
    // The Undo button goes away, so the keyboard moves to the box that made the change possible.
    document.getElementById(allId)?.focus();
  };
  const toggleOne = (model: ModelInfo) => {
    const key = modelKey(engine.id, model.id);
    setUndo(null);
    void visibility.setHidden(isShown(model) ? [...hidden, key] : hidden.filter((entry) => entry !== key));
  };
  const row = (group: readonly ModelInfo[], model: ModelInfo, flat: boolean) => {
    const mine = group.filter((entry) => customIds.has(entry.id));
    return (
    <SettingRow key={model.id} title={flat ? model.label : titleInGroup(model)}>
      {customIds.has(model.id) ? <>
        <StatusPill tone="idle" label="Custom" />
        {searching ? null : <span className="set-model-moves">
          <IconButton label={`Move ${model.label} up`} disabled={model === mine[0]} onClick={() => move(group, model, -1)}><ArrowUp size={14} aria-hidden /></IconButton>
          <IconButton label={`Move ${model.label} down`} disabled={model === mine[mine.length - 1]} onClick={() => move(group, model, 1)}><ArrowDown size={14} aria-hidden /></IconButton>
        </span>}
        <button type="button" className="set-red-link" aria-label={`Remove ${model.label}`} disabled={custom.disabled} onClick={() => void custom.remove(model.id)}>Remove</button>
      </> : null}
      <ToggleSwitch checked={isShown(model)} onChange={() => toggleOne(model)} label={`Show ${model.label}`} className="setting-toggle-bare" />
    </SettingRow>
    );
  };
  const allLabel = !searching ? "All models" : matches.length === 0 ? "No matches" : matches.length === 1 ? "1 match" : `All ${matches.length} matches`;
  return (
    <>
      <p className="set-grp">Models</p>
      {error ? <p className="banner banner-warn" role="status">Couldn't refresh models. {error}{models.length > 0 ? " Showing the last available list." : " Try refreshing again."}</p> : null}
      {models.length > 0 ? (
        <div className="set-models-bar">
          <label className="set-find set-models-find">
            <Search size={14} aria-hidden />
            <input type="search" placeholder="Search models" aria-label="Search models" autoComplete="off" value={query}
              onChange={(event) => setQuery(event.target.value)}
              onKeyDown={(event) => { if (event.key === "Escape" && !event.nativeEvent.isComposing && query !== "") { event.preventDefault(); event.stopPropagation(); setQuery(""); } }} />
          </label>
          <label className="set-models-all">
            {allLabel}
            <BulkBox id={allId} on={countOn(matches)} total={matches.length} onToggle={() => bulk(matches)} />
          </label>
        </div>
      ) : null}
      {models.length > 0 ? (
        <div className="set-models-state">
          <div className="set-models-status" role="status">
            {undo ? <>{undo.text}{undo.keys.length > 0 ? <NativeButton size="sm" onClick={() => undoBulk(undo)}>Undo</NativeButton> : null}</>
              : on === 0 ? `No models on. ${engine.name} models won't appear in the model picker.` : null}
          </div>
          <span className="set-models-count">{on} of {models.length} on</span>
        </div>
      ) : null}
      <SettingGroup>
        {searching && matches.length === 0 ? <SettingRow title="No models match your search" /> : null}
        {groups.map((group) => (
          <div key={group.vendor?.toLowerCase() ?? "\0other"} className="set-models-group">
            {grouped ? (
              <div className="set-models-vendor">
                <span className="set-models-vendor-name">{group.vendor ?? "Other"}</span>
                <span className="set-models-count">{countOn(group.models)} of {group.models.length} on</span>
                <BulkBox on={countOn(group.models)} total={group.models.length} label={`All ${group.vendor ?? "Other"} models`} onToggle={() => bulk(group.models)} />
              </div>
            ) : null}
            {group.models.map((model) => row(group.models, model, !grouped))}
          </div>
        ))}
      </SettingGroup>
      {custom.error ? <p className="field-error" role="alert">{custom.error}{custom.retry ? <NativeButton size="sm" onClick={custom.retry}>Retry</NativeButton> : null}</p> : null}
      {visibility.error ? <p className="field-error" role="alert">{visibility.error}</p> : null}
      <div className="set-tools">
        <NativeButton size="sm" icon={<Plus size={13} strokeWidth={1.5} aria-hidden />} disabled={custom.disabled} onClick={() => setAdding(true)}>Add custom model</NativeButton>
        <NativeButton size="sm" busy={refreshing} aria-label={`Refresh ${engine.name} models`} onClick={() => void reload(engine.id)}>Refresh models</NativeButton>
      </div>
      {adding ? <AddModelDialog onClose={() => setAdding(false)} disabled={custom.disabled} add={custom.add} error={custom.error} /> : null}
    </>
  );
}
