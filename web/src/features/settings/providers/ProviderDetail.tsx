import { ArrowDown, ArrowUp, ChevronLeft, Info, Plus } from "lucide-react";
import { useState } from "react";
import { api } from "../api";
import type { EngineStatus } from "../../../api/types";
import { authLabels } from "../../../product/runs/stateLabels";
import { toFailure } from "../../../lib/useAsync";
import { arrangeModels, modelKey, useEngineModels, useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { navigate } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, CopyCommand, IconButton } from "../../../ui/controls";
import { ConfirmDialog, Dialog } from "../../../ui/Dialog";
import { useCrewFlag } from "../../crew";
import { CodeModeSetting } from "../../codemode";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { NativeSessions } from "../maintenance/NativeSessions";
import { SettingsBanner } from "../rows/SettingsBanner";
import { InstallBanner, InstallBody, InstallLog, useInstallView, VendorInstall } from "./InstallPanel";
import { FeedbackAction, hasFeedback, UpdateAction, useCustomModels } from "./ProviderParts";
import type { InstanceStore } from "./ProviderInstances";
import { patchInstance } from "./providerInstanceData";
import { EngineHostBanner, EngineHostCard } from "../engineHost/HostCard";
import { ClaudePathBanner, ClaudePathSettings } from "./ClaudePath";
import { KeyStorageRow } from "../engineHost/KeyStorage";
import { EngineGapCard } from "../engineHost/NeedsAttention";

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

function Models({ engine }: { engine: EngineStatus }) {
  const hidden = useUi((state) => state.modelHidden);
  const order = useUi((state) => state.modelOrder);
  const setPrefs = useUi((state) => state.setPrefs);
  const listed = useEngineModels(engine.id);
  const refreshing = useModelStore((state) => state.loading[engine.id] ?? false);
  const error = useModelStore((state) => state.errors[engine.id] ?? null);
  const reload = useModelStore((state) => state.reload);
  const custom = useCustomModels(engine);
  const [adding, setAdding] = useState(false);
  const models = arrangeModels(engine.id, listed?.models ?? [], [], order);
  const customIds = new Set(custom.mine.map((model) => model.id));
  // A custom model moves past the next custom model; built-in models keep their place.
  const customAt = models.flatMap((model, at) => customIds.has(model.id) ? [at] : []);
  const move = (at: number, step: number) => {
    const target = customAt[customAt.indexOf(at) + step];
    if (target === undefined) return;
    const keys = models.map((model) => modelKey(engine.id, model.id));
    const [key] = keys.splice(at, 1);
    if (!key) return;
    keys.splice(target, 0, key);
    setPrefs({ modelOrder: [...order.filter((entry) => !keys.includes(entry)), ...keys] });
  };
  return (
    <>
      <p className="set-grp">Models</p>
      {error ? <p className="banner banner-warn" role="status">Couldn't refresh models. {error}{models.length > 0 ? " Showing the last available list." : " Try refreshing again."}</p> : null}
      <SettingGroup>
        {models.map((model, at) => {
          const key = modelKey(engine.id, model.id);
          const shown = !hidden.includes(key);
          return (
            <SettingRow key={model.id} title={model.label}>
              {customIds.has(model.id) ? <>
                <span className="set-pill">Custom</span>
                <span className="set-model-moves">
                  <IconButton label={`Move ${model.label} up`} disabled={at === customAt[0]} onClick={() => move(at, -1)}><ArrowUp size={14} aria-hidden /></IconButton>
                  <IconButton label={`Move ${model.label} down`} disabled={at === customAt[customAt.length - 1]} onClick={() => move(at, 1)}><ArrowDown size={14} aria-hidden /></IconButton>
                </span>
                <button type="button" className="set-red-link" aria-label={`Remove ${model.label}`} disabled={custom.disabled} onClick={() => void custom.remove(model.id)}>Remove</button>
              </> : null}
              <input type="checkbox" role="switch" aria-label={`Show ${model.label}`} checked={shown}
                onChange={() => setPrefs({ modelHidden: shown ? [...hidden, key] : hidden.filter((entry) => entry !== key) })} />
            </SettingRow>
          );
        })}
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

/** True when an OpenCode version string reports a major version below the 2.0.0 minimum. */
function isOpenCodeOneX(version: string | null): boolean {
  if (!version) return false;
  const match = /^v?(\d+)/i.exec(version.trim());
  return match !== null && Number(match[1]) < 2;
}

/** One provider, opened from its row: version, login, location, models, feedback and removal. */
export function ProviderDetail({ engine, store, onBack, onEdit }: {
  engine: EngineStatus;
  store: InstanceStore;
  onBack(): void;
  onEdit(): void;
}) {
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const [checking, setChecking] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const [removing, setRemoving] = useState(false);
  // Remove is refused while a thread runs on this engine; the row says which one and links to it.
  const running = useWorkspace((state) => Object.values(state.threads).find((thread) => thread.engine === engine.id && thread.active_run !== null));
  const instance = store.instances.find((entry) => entry.id === engine.id);
  const family = engine.instance_of ?? engine.id;
  const opencode = family === "opencode";
  const claudePath = engine.id === "claude";
  // Crew tiers, and the page that holds them, exist only while the service says Crew is on: the
  // tier read answers 404 otherwise, so the row is left out rather than linking to a page this device lacks.
  const crewOn = useCrewFlag();
  const showCrewTiers = crewOn && ["claude", "codex", "opencode"].includes(family);
  const openCodeLimited = opencode && engine.installed && (isOpenCodeOneX(engine.version) || (engine.version !== null && engine.support === "below_minimum"));
  const removable = instance !== undefined || engine.tier !== "native";
  const hasNewer = engine.latest !== null && engine.latest !== engine.version;
  const recheck = async () => {
    setChecking(true);
    setFailure(null);
    try { await api.refreshEngines(); await refreshEngines(); } catch (reason) { setFailure(toFailure(reason).message); } finally { setChecking(false); }
  };
  const install = useInstallView(engine);
  const failed = install.shown !== null && !install.shown.ok;
  // The service's own sentence for a failed or signed-out start already says what happened: it is shown alone, not after the path.
  const issue = engine.start_issue?.message ? engine.start_issue.message.slice(0, 300) : null;
  const signIn = engine.sign_in_command && (engine.auth === "logged_out" || engine.tier === "acp");
  return (
    <>
      <div className="set-back">
        <Button small tone="quiet" icon={<ChevronLeft size={13} aria-hidden />} onClick={onBack}>Providers</Button>
        <h2 className="set-back-title">{engine.name}</h2>
        {instance && !opencode ? <Button small className="set-back-end" onClick={onEdit}>Edit</Button> : null}
      </div>
      {issue || engine.problem ? <SettingsBanner tone="err" actions={<Button small busy={checking} onClick={() => void recheck()}>Check again</Button>}>
        {issue ?? `${engine.path ? `Couldn’t run ${engine.path}. ` : ""}${engine.problem}`}
      </SettingsBanner> : null}
      {claudePath ? <ClaudePathBanner /> : <EngineHostBanner engineId={family} />}
      {failure ? <p className="field-error" role="alert">{failure}</p> : null}
      {!engine.installed ? <VendorInstall engine={engine} view={install} checking={checking} onCheck={() => void recheck()} /> : null}
      <InstallBanner engine={engine} view={install} />
      {failed && install.shown ? <InstallLog command={install.shown.command ?? null} lines={install.shown.output} failed /> : null}
      {opencode && engine.compatibility ? <SettingsBanner icon={<Info size={16} aria-hidden />}>{engine.compatibility.message}</SettingsBanner> : null}
      <SettingGroup>
        <SettingRow
          title="Version"
          tag={openCodeLimited ? <span className="set-pill warn">Limited support</span> : undefined}
          description={
            engine.version === null
              ? (opencode ? <span className="t3">Version not reported</span> : "Unknown")
              : install.running && engine.latest
                ? `${engine.version} · updating to ${engine.latest}`
                : hasNewer
                  ? `${engine.version} · ${engine.latest} is available`
                  : engine.version
          }
          note={openCodeLimited ? "OpenCode 1.x has limited support; upgrade to 2.0+ for full tool support" : undefined}
        >
          {opencode ? <Button small busy={checking} onClick={() => void recheck()}>Check for update</Button> : <>
            <UpdateAction engine={engine} />
            {hasNewer || install.running ? null : <Button small busy={checking} onClick={() => void recheck()}>Check for update</Button>}
          </>}
        </SettingRow>
        {failed ? null : <InstallBody view={install} />}
        <SettingRow title="Login" description={engine.auth === "logged_out" ? "Not signed in" : engine.auth === "logged_in" && engine.account ? `Signed in as ${engine.account}` : authLabels[engine.auth]}>
          {signIn && engine.sign_in_command ? <CopyCommand command={engine.sign_in_command} label="Copy sign-in command" /> : null}
          {engine.auth === "logged_out" ? <Button small busy={checking} onClick={() => void recheck()}>Check again</Button> : null}
        </SettingRow>
        <KeyStorageRow engineId={engine.id} />
        <SettingRow title="Location"><code className="set-path" title={engine.path ?? undefined}>{engine.path ?? "Not found"}</code></SettingRow>
        {claudePath ? <ClaudePathSettings /> : null}
      </SettingGroup>
      {claudePath ? null : <EngineHostCard engineId={family} />}
      <EngineGapCard engine={engine} />
      {engine.installed && !engine.update_command && engine.manual_hint && !engine.compatibility ? <p className="setting-line-desc">{engine.manual_hint}</p> : null}
      {engine.installed && !opencode ? <CodeModeSetting engine={engine} /> : null}
      {engine.installed ? (engine.auth === "logged_out"
        ? <><p className="set-grp">Models</p><div className="set-card"><span className="t3">Sign in to see the models this account can use.</span></div></>
        : <Models engine={engine} />) : null}
      {showCrewTiers ? <SettingGroup>
        <SettingRow title="Crew tiers" description="Crew tier mapping in Settings › Crew.">
          <Button small onClick={() => navigate({ name: "settings", section: "crew" })}>Open Settings › Crew</Button>
        </SettingRow>
      </SettingGroup> : null}
      {engine.installed && !opencode ? <NativeSessions engine={engine} /> : null}
      {!opencode || instance !== undefined ? <SettingGroup>
        {!opencode && hasFeedback(engine) ? <FeedbackAction engine={engine} /> : null}
        {removable ? (
          <SettingRow title="Remove" description={running ? `A thread is running on ${engine.name}: “${running.title}”. Stop it, then remove it.` : "Removes this engine from Orbyn. Its sign-in and sessions stay with the engine."}>
            <Button small tone="quiet" className="set-remove" aria-label={`Remove ${engine.name}`} disabled={running !== undefined} onClick={() => setRemoving(true)}>Remove…</Button>
            {running ? <Button small onClick={() => navigate({ name: "thread", id: running.id })}>Open thread</Button> : null}
          </SettingRow>
        ) : null}
      </SettingGroup> : null}
      {removing ? (
        <ConfirmDialog title={`Remove ${engine.name}?`} confirmLabel="Remove" tone="danger" onClose={() => setRemoving(false)}
          onConfirm={async () => {
            if (instance) {
              const reason = await store.save(patchInstance(store.raw, instance.id, {}).filter((value) => (value as { id?: string }).id !== instance.id));
              if (reason) throw new Error(reason);
            } else await api.removeCustomEngine(engine.id);
            await refreshEngines();
            onBack();
          }}>
          <p>It leaves Orbyn’s list. Its sign-in and sessions stay with the engine.</p>
        </ConfirmDialog>
      ) : null}
    </>
  );
}
