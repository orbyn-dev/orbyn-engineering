import { ChevronLeft, Info } from "lucide-react";
import { useState } from "react";
import { api } from "../api";
import type { EngineStatus } from "../../../api/types";
import { authLabels } from "../../../product/runs/stateLabels";
import { toFailure } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { isPreviewProvider, ProviderLogo } from "../../../product/ui/ProviderLogo";
import { CopyCommand } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { NativeButton, StatusPill } from "../../../ui/native";
import { useCrewFlag } from "../../crew";
import { CodeModeSetting } from "../../codemode";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { NativeSessions } from "../maintenance/NativeSessions";
import { SettingsBanner } from "../rows/SettingsBanner";
import { InstallBanner, InstallBody, InstallLog, useInstallView, VendorInstall } from "./InstallPanel";
import { FeedbackAction, hasFeedback, UpdateAction } from "./ProviderParts";
import { Models } from "./ProviderModels";
import type { InstanceStore } from "./ProviderInstances";
import { patchInstance } from "./providerInstanceData";
import { EngineHostBanner, EngineHostCard } from "../engineHost/HostCard";
import { ClaudePathBanner, ClaudePathSettings } from "./ClaudePath";
import { ClaudeRouterTokenRow } from "./claude/ClaudeRouterTokenRow";
import { ClaudeSignInPanel } from "./claude/ClaudeSignInPanel";
import { GEMINI_ACP_DETAIL_NOTICE } from "./providerDetailFamily";
import { KeyStorageRow } from "../engineHost/KeyStorage";
import { EngineGapCard } from "../engineHost/NeedsAttention";
import { AntigravityCard } from "./antigravity/AntigravityCard";
import { CursorCard } from "./cursor/CursorCard";
import { CodexCard } from "./codex/CodexCard";
import "./providersUnified.css";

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
  const preview = isPreviewProvider(engine);
  const zeroKey = family === "deepseek";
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
  const deepseekInstallHint = !engine.installed && zeroKey
    ? (engine.install_command ?? install.installCommand ?? "npm i -g @deepseek-ai/dsh")
    : null;
  return (
    <>
      <div className="set-back">
        <NativeButton size="sm" variant="ghost" icon={<ChevronLeft size={13} strokeWidth={1.5} aria-hidden />} onClick={onBack}>Providers</NativeButton>
        <ProviderLogo engine={engine} size={16} decorative />
        <h2 className="set-back-title" tabIndex={-1}>{engine.name}</h2>
        {zeroKey ? <span className="sub mono" title="DeepSeek Harness (dsh) over ACP">dsh · ACP</span> : null}
        {preview ? <StatusPill tone="preview" label="Preview" /> : null}
        {instance && !opencode ? <NativeButton size="sm" className="set-back-end" onClick={onEdit}>Edit</NativeButton> : null}
      </div>
      {issue || engine.problem ? <SettingsBanner tone="err" actions={<NativeButton size="sm" busy={checking} onClick={() => void recheck()}>Check again</NativeButton>}>
        {issue ?? `${engine.path ? `Couldn’t run ${engine.path}. ` : ""}${engine.problem}`}
      </SettingsBanner> : null}
      {claudePath ? <ClaudePathBanner /> : <EngineHostBanner engineId={family} />}
      {failure ? <p className="field-error" role="alert">{failure}</p> : null}
      {!engine.installed ? <VendorInstall engine={engine} view={install} checking={checking} onCheck={() => void recheck()} /> : null}
      {deepseekInstallHint ? (
        <SettingRow title="Install command" description="Install DeepSeek Harness (dsh) globally, then check again.">
          <CopyCommand command={deepseekInstallHint} label="Copy install command" />
        </SettingRow>
      ) : null}
      <InstallBanner engine={engine} view={install} />
      {failed && install.shown ? <InstallLog command={install.shown.command ?? null} lines={install.shown.output} failed /> : null}
      {opencode && engine.compatibility ? <SettingsBanner icon={<Info size={16} aria-hidden />}>{engine.compatibility.message}</SettingsBanner> : null}
      <SettingGroup>
        <SettingRow
          title="Version"
          tag={openCodeLimited ? <StatusPill tone="waiting" label="Limited support" /> : undefined}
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
          {opencode ? <NativeButton size="sm" busy={checking} onClick={() => void recheck()}>Check for update</NativeButton> : <>
            <UpdateAction engine={engine} />
            {hasNewer || install.running ? null : <NativeButton size="sm" busy={checking} onClick={() => void recheck()}>Check for update</NativeButton>}
          </>}
        </SettingRow>
        {failed ? null : <InstallBody view={install} />}
        <SettingRow
          title="Login"
          stacked={family === "claude"}
          description={engine.auth === "logged_out" ? "Not signed in" : engine.auth === "logged_in" && engine.account ? `Signed in as ${engine.account}` : authLabels[engine.auth]}
        >
          {family === "claude" ? (
            <ClaudeSignInPanel
              engineId={engine.id}
              signedIn={engine.auth === "logged_in"}
              onChanged={() => void recheck()}
            />
          ) : null}
          {signIn && engine.sign_in_command ? <CopyCommand command={engine.sign_in_command} label="Copy sign-in command" /> : null}
          {engine.auth === "logged_out" ? <NativeButton size="sm" busy={checking} onClick={() => void recheck()}>Check again</NativeButton> : null}
        </SettingRow>
        {zeroKey ? (
          <SettingRow
            title="Credentials"
            description={
              <span className="prov-zero-key-note">
                Dynamic <code>DSH_PERMISSION_MODE</code> per run · zero keys stored in Orbyn
              </span>
            }
          />
        ) : (
          <KeyStorageRow engineId={engine.id} />
        )}
        {family === "claude" ? <ClaudeRouterTokenRow engineId={engine.id} /> : null}
        <SettingRow title="Location"><code className="set-path" title={engine.path ?? undefined}>{engine.path ?? "Not found"}</code></SettingRow>
        {claudePath ? <ClaudePathSettings /> : null}
      </SettingGroup>
      {family === "cursor" ? <CursorCard engine={engine} store={store} /> : null}
      {family === "codex" ? <CodexCard engine={engine} onChanged={recheck} /> : null}
      {family === "gemini" ? <p className="setting-line-desc">{GEMINI_ACP_DETAIL_NOTICE}</p> : null}
      {family === "antigravity" ? <AntigravityCard instanceId={engine.id} onRefresh={() => void recheck()} /> : null}
      {claudePath ? null : <EngineHostCard engineId={family} />}
      <EngineGapCard engine={engine} />
      {engine.installed && !engine.update_command && engine.manual_hint && !engine.compatibility ? <p className="setting-line-desc">{engine.manual_hint}</p> : null}
      {engine.installed && !opencode ? <CodeModeSetting engine={engine} /> : null}
      {engine.installed ? (engine.auth === "logged_out"
        ? <><p className="set-grp">Models</p><div className="set-card"><span className="t3">Sign in to see the models this account can use.</span></div></>
        : <Models engine={engine} />) : null}
      {showCrewTiers ? <SettingGroup>
        <SettingRow title="Crew tiers" description="Crew tier mapping in Settings › Crew.">
          <NativeButton size="sm" onClick={() => navigate({ name: "settings", section: "crew" })}>Open Settings › Crew</NativeButton>
        </SettingRow>
      </SettingGroup> : null}
      {engine.installed && !opencode ? <NativeSessions engine={engine} /> : null}
      {!opencode || instance !== undefined ? <SettingGroup>
        {!opencode && hasFeedback(engine) ? <FeedbackAction engine={engine} /> : null}
        {removable ? (
          <SettingRow title="Remove" description={running ? `A thread is running on ${engine.name}: “${running.title}”. Stop it, then remove it.` : "Removes this engine from Orbyn. Its sign-in and sessions stay with the engine."}>
            <NativeButton size="sm" variant="ghost" className="set-remove" aria-label={`Remove ${engine.name}`} disabled={running !== undefined} onClick={() => setRemoving(true)}>Remove…</NativeButton>
            {running ? <NativeButton size="sm" onClick={() => navigate({ name: "thread", id: running.id })}>Open thread</NativeButton> : null}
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
