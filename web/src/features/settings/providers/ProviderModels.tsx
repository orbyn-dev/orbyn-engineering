import { ArrowDown, ArrowUp, Plus, Search } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { EngineStatus, ModelInfo } from "../../../api/types";
import { arrangeModels, modelKey, useEngineModels, useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { Button, IconButton } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { groupModels, matchesModel, planBulk, restoreKeys, titleInGroup } from "./modelGroups";
import { useCustomModels } from "./ProviderParts";
import "./providerModels.css";

function AddModelDialog({ onClose, add, disabled, error }: { onClose(): void; add(id: string, label: string): Promise<boolean>; disabled: boolean; error: string | null }) {
  const [id, setId] = useState("");
  const [label, setLabel] = useState("");
  return (
    <Dialog title="Add custom model" onClose={onClose} className="provider-dialog"
      footer={<><Button data-dialog-focus onClick={onClose}>Cancel</Button>
        <Button tone="primary" disabled={disabled || !id.trim()} onClick={() => void add(id, label).then((saved) => { if (saved) onClose(); })}>Add model</Button></>}>
      <div className="fld"><label htmlFor="custom-model-id">Model id</label><input id="custom-model-id" value={id} spellCheck={false} onChange={(event) => setId(event.target.value)} /></div>
      <div className="fld"><label htmlFor="custom-model-label">Display name</label><input id="custom-model-label" value={label} onChange={(event) => setLabel(event.target.value)} /></div>
      {/* A refused save keeps the draft here, so its reason shows here and not behind the dialog. */}
      {error ? <p className="field-error" role="alert">{error}</p> : null}
    </Dialog>
  );
}

/** A native tri-state box: checked when every model is on, mixed when only some are. ARIA switches have no mixed state. */
function BulkBox({ on, total, label, onToggle }: { on: number; total: number; label?: string; onToggle(): void }) {
  const box = useRef<HTMLInputElement>(null);
  // `indeterminate` is a property, not an attribute, and a click clears it, so it is set after every render.
  useEffect(() => { if (box.current) box.current.indeterminate = on > 0 && on < total; });
  return <input ref={box} type="checkbox" aria-label={label} checked={total > 0 && on === total} disabled={total === 0} onChange={onToggle} />;
}

/** What the last bulk change did, so Undo can put back just those models. */
interface BulkUndo { text: string; keys: string[]; wasHidden: boolean }

/** The models list on a provider's page: search, vendor groups, bulk on/off and the person's own models. */
export function Models({ engine }: { engine: EngineStatus }) {
  const hidden = useUi((state) => state.modelHidden);
  const order = useUi((state) => state.modelOrder);
  const setPrefs = useUi((state) => state.setPrefs);
  const listed = useEngineModels(engine.id);
  const refreshing = useModelStore((state) => state.loading[engine.id] ?? false);
  const error = useModelStore((state) => state.errors[engine.id] ?? null);
  const reload = useModelStore((state) => state.reload);
  const custom = useCustomModels(engine);
  const [adding, setAdding] = useState(false);
  const [query, setQuery] = useState("");
  const [undo, setUndo] = useState<BulkUndo | null>(null);
  const models = arrangeModels(engine.id, listed?.models ?? [], [], order);
  const searching = query.trim() !== "";
  const matches = searching ? models.filter((model) => matchesModel(model, query)) : models;
  // Whether to draw vendor groups depends on the whole list, so a search never flips the layout.
  const grouped = groupModels(models).length >= 2;
  const groups = grouped ? groupModels(matches) : [{ vendor: null, models: matches }];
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
    setPrefs({ modelOrder: [...order.filter((entry) => !keys.includes(entry)), ...keys] });
  };
  const bulk = (scope: readonly ModelInfo[]) => {
    const plan = planBulk(engine.id, scope, hidden);
    setPrefs({ modelHidden: plan.next });
    const count = plan.changed.length;
    setUndo(count === 0 ? null : { text: `Turned ${plan.turnedOn ? "on" : "off"} ${count} ${count === 1 ? "model" : "models"}`, keys: plan.changed, wasHidden: plan.turnedOn });
  };
  const toggleOne = (model: ModelInfo) => {
    const key = modelKey(engine.id, model.id);
    setUndo(null);
    setPrefs({ modelHidden: isShown(model) ? [...hidden, key] : hidden.filter((entry) => entry !== key) });
  };
  const row = (group: readonly ModelInfo[], model: ModelInfo, flat: boolean) => {
    const mine = group.filter((entry) => customIds.has(entry.id));
    return (
    <SettingRow key={model.id} title={flat ? model.label : titleInGroup(model)}>
      {customIds.has(model.id) ? <>
        <span className="set-pill">Custom</span>
        {searching ? null : <span className="set-model-moves">
          <IconButton label={`Move ${model.label} up`} disabled={model === mine[0]} onClick={() => move(group, model, -1)}><ArrowUp size={14} aria-hidden /></IconButton>
          <IconButton label={`Move ${model.label} down`} disabled={model === mine[mine.length - 1]} onClick={() => move(group, model, 1)}><ArrowDown size={14} aria-hidden /></IconButton>
        </span>}
        <button type="button" className="set-red-link" aria-label={`Remove ${model.label}`} disabled={custom.disabled} onClick={() => void custom.remove(model.id)}>Remove</button>
      </> : null}
      <input type="checkbox" role="switch" aria-label={`Show ${model.label}`} checked={isShown(model)} onChange={() => toggleOne(model)} />
    </SettingRow>
    );
  };
  const allLabel = !searching ? "All models" : matches.length === 0 ? "No matches" : matches.length === 1 ? "1 match" : `All ${matches.length} matches`;
  return (
    <>
      <div className="set-models-head">
        <p className="set-grp">Models</p>
        {models.length > 0 ? <span className="set-models-count">{on} of {models.length} on</span> : null}
      </div>
      {error ? <p className="banner banner-warn" role="status">Couldn't refresh models. {error}{models.length > 0 ? " Showing the last available list." : " Try refreshing again."}</p> : null}
      {models.length > 0 ? (
        <div className="set-models-bar">
          <label className="set-find set-models-find">
            <Search size={14} aria-hidden />
            <input type="search" placeholder="Search models" aria-label="Search models" autoComplete="off" value={query}
              onChange={(event) => setQuery(event.target.value)}
              onKeyDown={(event) => { if (event.key === "Escape" && query !== "") { event.preventDefault(); event.stopPropagation(); setQuery(""); } }} />
          </label>
          <label className="set-models-all">
            <BulkBox on={countOn(matches)} total={matches.length} onToggle={() => bulk(matches)} />
            {allLabel}
          </label>
        </div>
      ) : null}
      <div className="set-models-status" role="status">
        {undo ? <>{undo.text}<Button small onClick={() => { setPrefs({ modelHidden: restoreKeys(hidden, undo.keys, undo.wasHidden) }); setUndo(null); }}>Undo</Button></> : null}
      </div>
      {models.length > 0 && on === 0 && !undo ? <p className="set-models-none">No models on. {engine.name} models won't appear in the model picker.</p> : null}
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
      {custom.error ? <p className="field-error" role="alert">{custom.error}{custom.retry ? <Button small onClick={custom.retry}>Retry</Button> : null}</p> : null}
      <div className="set-tools">
        <Button small disabled={custom.disabled} onClick={() => setAdding(true)}><Plus size={13} aria-hidden />Add custom model</Button>
        <Button small busy={refreshing} aria-label={`Refresh ${engine.name} models`} onClick={() => void reload(engine.id)}>Refresh models</Button>
      </div>
      {adding ? <AddModelDialog onClose={() => setAdding(false)} disabled={custom.disabled} add={custom.add} error={custom.error} /> : null}
    </>
  );
}
